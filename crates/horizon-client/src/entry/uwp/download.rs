//! Cache the official artifacts independently of the prepared resources in the package.
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::{Component, Path};
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, Ordering},
    mpsc::{self, Receiver, Sender},
};

use serde_json::Value;
use sha1::{Digest, Sha1};
use windows::{
    Foundation::Uri,
    Storage::{NameCollisionOption, StorageFile, Streams::DataReader},
    Web::Http::{
        Filters::HttpBaseProtocolFilter, HttpClient, HttpCompletionOption, HttpMethod,
        HttpRequestMessage,
    },
    Win32::System::WinRT::{RO_INIT_MULTITHREADED, RoInitialize, RoUninitialize},
    core::HSTRING,
};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;
const VERSION_LIST: &str = "https://piston-meta.mojang.com/mc/game/version_manifest_v2.json";
const VERSION: &str = horizon_core::version::VERSION_ID;
const CHUNK: usize = 64 * 1024;

pub(crate) struct Download {
    pub progress: Receiver<String>,
    cancelled: Arc<AtomicBool>,
}

impl Drop for Download {
    fn drop(&mut self) {
        self.cancelled.store(true, Ordering::Relaxed);
    }
}

pub(crate) fn start() -> Option<Download> {
    let account = horizon_client::auth::current()?;
    let root = super::super::local_folder()
        .map_err(|error| {
            log::warn!("Mojang download: {error}");
        })
        .ok()?
        .join("minecraft");
    let (tx, rx) = mpsc::channel();
    let cancelled = Arc::new(AtomicBool::new(false));
    let worker_cancelled = cancelled.clone();
    match std::thread::Builder::new()
        .name("mojang-download".into())
        .spawn(move || {
            // A new account can sign in while the old worker is finishing a file.
            static CACHE: Mutex<()> = Mutex::new(());
            let _cache = CACHE.lock().unwrap_or_else(|error| error.into_inner());
            if worker_cancelled.load(Ordering::Relaxed) {
                return;
            }
            let _ = tx.send(format!(
                "Checking Minecraft {VERSION} ownership and metadata…"
            ));
            let final_status = match download(&root, account.access_token(), &tx, &worker_cancelled)
            {
                Ok(()) => format!("Minecraft {VERSION} download complete"),
                Err(_) if worker_cancelled.load(Ordering::Relaxed) => return,
                Err(error) => {
                    log::warn!("Mojang download: {error}");
                    "Minecraft download interrupted. Restart to retry.".into()
                }
            };
            let _ = tx.send(final_status);
        }) {
        Ok(_) => Some(Download {
            progress: rx,
            cancelled,
        }),
        Err(error) => {
            log::warn!("Starting Mojang download: {error}");
            None
        }
    }
}

fn download(
    root: &Path,
    token: &str,
    progress: &Sender<String>,
    cancelled: &AtomicBool,
) -> Result<()> {
    let check_cancelled = || -> Result<()> {
        if cancelled.load(Ordering::Relaxed) {
            return Err("Mojang download cancelled".into());
        }
        Ok(())
    };
    // Each successful initialization is balanced on this worker, after COM objects drop.
    struct Apartment;
    impl Drop for Apartment {
        fn drop(&mut self) {
            unsafe { RoUninitialize() };
        }
    }
    unsafe { RoInitialize(RO_INIT_MULTITHREADED)? };
    let _apartment = Apartment;
    let filter = HttpBaseProtocolFilter::new()?;
    filter.SetAllowAutoRedirect(false)?;
    filter.SetAllowUI(false)?;
    let http = HttpClient::Create(&filter)?;

    let entitlements = json(
        &http,
        "https://api.minecraftservices.com/entitlements/mcstore",
        Some(token),
    )?;
    if !entitlements["items"].as_array().is_some_and(|items| {
        items.iter().any(|item| {
            matches!(
                item["name"].as_str(),
                Some("game_minecraft" | "product_minecraft")
            )
        })
    }) {
        return Err("Minecraft: Java Edition entitlement required".into());
    }

    let lock: Value = serde_json::from_str(include_str!("../../../../../research-lock.json"))?;
    let pins = &lock["minecraft"];
    if pins["version"] != VERSION {
        return Err("Minecraft version does not match the research lock".into());
    }
    let primary = field(pins, "manifest_sha1")?;
    let mut accepted = vec![primary];
    if let Some(alternates) = pins["accepted_manifest_sha1"].as_array() {
        accepted.extend(alternates.iter().filter_map(Value::as_str));
    }

    let versions = root.join("versions").join(VERSION);
    let manifest_path = versions.join(format!("{VERSION}.json"));
    if !accepted.iter().any(|sha| valid(&manifest_path, sha, None)) {
        let list = json(&http, VERSION_LIST, None)?;
        let published = list["versions"]
            .as_array()
            .and_then(|entries| entries.iter().find(|entry| entry["id"] == VERSION))
            .ok_or("Pinned Minecraft version is absent from the official list")?;
        let published_sha = field(published, "sha1")?;
        let (url, hash) = if accepted.contains(&published_sha) {
            (field(published, "url")?.to_owned(), published_sha)
        } else {
            (
                format!("https://piston-meta.mojang.com/v1/packages/{primary}/{VERSION}.json"),
                primary,
            )
        };
        install(&http, &manifest_path, &url, hash, None)?;
    }

    let manifest: Value = serde_json::from_reader(File::open(manifest_path)?)?;
    let client = &manifest["downloads"]["client"];
    if field(client, "sha1")? != field(pins, "client_sha1")? {
        return Err("Minecraft client SHA-1 differs from the research lock".into());
    }

    let index = &manifest["assetIndex"];
    let index_path = root
        .join("assets/indexes")
        .join(relative(field(index, "id")?)?)
        .with_extension("json");
    artifact(&http, &index_path, index)?;
    let assets: Value = serde_json::from_reader(File::open(index_path)?)?;
    let objects = assets["objects"]
        .as_object()
        .ok_or("Asset index has no objects")?;

    let libraries = manifest["libraries"]
        .as_array()
        .ok_or("Version has no libraries")?;
    let libraries: Vec<_> = libraries
        .iter()
        .filter(|library| {
            library["rules"].as_array().is_none_or(|rules| {
                rules
                    .iter()
                    .rfind(|rule| rule["os"]["name"].as_str().is_none_or(|os| os == "windows"))
                    .is_some_and(|rule| rule["action"] == "allow")
            })
        })
        .filter_map(|library| library["downloads"].get("artifact"))
        .collect();

    let total = 1 + libraries.len() + objects.len();
    let mut done = 0;
    let mut completed = || {
        done += 1;
        if done == 1 || done % 32 == 0 || done == total {
            let _ = progress.send(format!(
                "Minecraft {VERSION} · {done}/{total} files verified"
            ));
        }
    };
    check_cancelled()?;
    progress.send(format!("Minecraft {VERSION} · 0/{total} files verified"))?;
    artifact(&http, &versions.join(format!("{VERSION}.jar")), client)?;
    completed();
    for library in libraries {
        check_cancelled()?;
        let path = root
            .join("libraries")
            .join(relative(field(library, "path")?)?);
        artifact(&http, &path, library)?;
        completed();
    }
    for object in objects.values() {
        check_cancelled()?;
        let hash = field(object, "hash")?;
        check_hash(hash)?;
        let prefix = &hash[..2];
        let path = root.join("assets/objects").join(prefix).join(hash);
        install(
            &http,
            &path,
            &format!("https://resources.download.minecraft.net/{prefix}/{hash}"),
            hash,
            Some(size(object)?),
        )?;
        completed();
    }
    Ok(())
}

fn field<'a>(value: &'a Value, key: &str) -> Result<&'a str> {
    value[key]
        .as_str()
        .ok_or_else(|| format!("Missing manifest field {key}").into())
}

fn size(value: &Value) -> Result<u64> {
    value["size"]
        .as_u64()
        .ok_or_else(|| "Missing artifact size".into())
}

fn relative(text: &str) -> Result<&Path> {
    let path = Path::new(text);
    if text.is_empty()
        || text.contains([':', '\\'])
        || !path
            .components()
            .all(|part| matches!(part, Component::Normal(_)))
    {
        return Err("Invalid Mojang artifact path".into());
    }
    Ok(path)
}

fn check_hash(sha: &str) -> Result<()> {
    if sha.len() != 40 || !sha.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return Err("Invalid Mojang SHA-1".into());
    }
    Ok(())
}

fn valid(path: &Path, sha: &str, size: Option<u64>) -> bool {
    let check = || -> io::Result<bool> {
        let mut file = File::open(path)?;
        if size.is_some_and(|size| file.metadata().map_or(true, |meta| meta.len() != size)) {
            return Ok(false);
        }
        let mut hash = Sha1::new();
        let mut buffer = [0; CHUNK];
        loop {
            let len = file.read(&mut buffer)?;
            if len == 0 {
                break;
            }
            hash.update(&buffer[..len]);
        }
        Ok(format!("{:x}", hash.finalize()) == sha)
    };
    check().unwrap_or(false)
}

fn artifact(http: &HttpClient, path: &Path, value: &Value) -> Result<()> {
    install(
        http,
        path,
        field(value, "url")?,
        field(value, "sha1")?,
        Some(size(value)?),
    )
}

fn install(http: &HttpClient, path: &Path, url: &str, sha: &str, size: Option<u64>) -> Result<()> {
    check_hash(sha)?;
    if valid(path, sha, size) {
        return Ok(());
    }
    fs::create_dir_all(path.parent().ok_or("Invalid download destination")?)?;
    let partial = path.with_added_extension("part");
    let result = (|| -> Result<()> {
        let mut output = File::create(&partial)?;
        let mut hash = Sha1::new();
        let count = read(http, url, None, size.unwrap_or(8 * 1024 * 1024), |chunk| {
            hash.update(chunk);
            output.write_all(chunk)?;
            Ok(())
        })?;
        if size.is_some_and(|expected| count != expected) || format!("{:x}", hash.finalize()) != sha
        {
            return Err(format!("Invalid size or SHA-1 for {}", path.display()).into());
        }
        output.sync_all()?;
        drop(output);
        let filename = path.file_name().ok_or("Missing Mojang artifact filename")?;
        let filename = HSTRING::from(filename);
        let partial_path = HSTRING::from(partial.as_path());
        StorageFile::GetFileFromPathAsync(&partial_path)?
            .join()?
            .RenameAsync(&filename, NameCollisionOption::ReplaceExisting)?
            .join()?;
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(partial);
    }
    result
}

fn json(http: &HttpClient, url: &str, token: Option<&str>) -> Result<Value> {
    let mut bytes = Vec::new();
    read(http, url, token, 8 * 1024 * 1024, |chunk| {
        bytes.extend_from_slice(chunk);
        Ok(())
    })?;
    Ok(serde_json::from_slice(&bytes)?)
}

fn read(
    http: &HttpClient,
    url: &str,
    token: Option<&str>,
    max: u64,
    mut consume: impl FnMut(&[u8]) -> Result<()>,
) -> Result<u64> {
    if !url.starts_with("https://") {
        return Err("Mojang download requires HTTPS".into());
    }
    let uri = Uri::CreateUri(&HSTRING::from(url))?;
    let request = HttpRequestMessage::Create(&HttpMethod::Get()?, &uri)?;
    if let Some(token) = token {
        use windows::Web::Http::Headers::HttpCredentialsHeaderValue;
        let auth = HttpCredentialsHeaderValue::CreateFromSchemeWithToken(
            &HSTRING::from("Bearer"),
            &HSTRING::from(token),
        )?;
        request.Headers()?.SetAuthorization(&auth)?;
    }
    let response = http
        .SendRequestWithOptionAsync(&request, HttpCompletionOption::ResponseHeadersRead)?
        .join()?;
    response.EnsureSuccessStatusCode()?;
    let stream = response.Content()?.ReadAsInputStreamAsync()?.join()?;
    let reader = DataReader::CreateDataReader(&stream)?;
    let mut buffer = [0; CHUNK];
    let mut count = 0;
    loop {
        let len = reader.LoadAsync(CHUNK as u32)?.join()? as usize;
        if len == 0 {
            return Ok(count);
        }
        count += len as u64;
        if count > max {
            return Err("Mojang response exceeds its size limit".into());
        }
        reader.ReadBytes(&mut buffer[..len])?;
        consume(&buffer[..len])?;
    }
}

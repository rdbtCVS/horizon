//! Microsoft device authorization for the Xbox title screen. Network and credential
//! operations run on a worker while the CoreWindow continues to pump input.
use std::{
    cell::Cell,
    sync::mpsc::{self, Receiver, Sender, TryRecvError},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use horizon_client::{auth::AuthSession, lang, text::Text};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use windows::{
    Foundation::Uri,
    Security::Credentials::{PasswordCredential, PasswordVault},
    Storage::{
        ApplicationData, CreationCollisionOption, FileIO, NameCollisionOption,
        Streams::UnicodeEncoding,
    },
    Web::Http::{
        Filters::{HttpBaseProtocolFilter, HttpCacheReadBehavior, HttpCacheWriteBehavior},
        Headers::HttpCredentialsHeaderValue,
        HttpClient, HttpMethod, HttpRequestMessage, HttpStringContent,
    },
    Win32::System::WinRT::{RO_INIT_MULTITHREADED, RoInitialize, RoUninitialize},
    core::HRESULT,
};

const CLIENT_ID: Option<&str> = option_env!("HORIZON_MSA_CLIENT_ID");
const FILE: &str = "launch-session.json";
const TEMP: &str = "launch-session.tmp";
const VAULT: &str = "Horizon Xbox Java";
const OAUTH: &str = "https://login.microsoftonline.com/consumers/oauth2/v2.0";
const SCOPE: &str = "XboxLive.signin offline_access";
const MINECRAFT: &str = "https://api.minecraftservices.com";
const RENEW_BEFORE: u64 = 300;

thread_local! { static REQUEST: Cell<Option<Work>> = const { Cell::new(None) }; }

pub(crate) fn request_sign_in() {
    REQUEST.set(Some(Work::SignIn));
}

pub(crate) fn request_offline() {
    REQUEST.set(Some(Work::Offline));
}

#[derive(Clone, Copy, PartialEq)]
enum Failure {
    Missing,
    Invalid,
    Expired,
    Configuration,
    Network,
    Denied,
    Ownership,
    Profile,
    Storage,
}

impl Failure {
    fn key(self) -> &'static str {
        match self {
            Self::Missing => "horizon.uwp.account.missing",
            Self::Invalid => "horizon.uwp.account.invalid",
            Self::Expired => "horizon.uwp.account.expired",
            Self::Configuration => "horizon.uwp.account.configuration",
            Self::Network => "horizon.uwp.account.network",
            Self::Denied => "horizon.uwp.account.denied",
            Self::Ownership => "horizon.uwp.account.ownership",
            Self::Profile => "horizon.uwp.account.profile",
            Self::Storage => "horizon.uwp.account.storage",
        }
    }
}

type Result<T> = std::result::Result<T, Failure>;

#[derive(Clone, Copy)]
enum Work {
    Initial,
    Refresh,
    SignIn,
    Offline,
}

enum Event {
    Code { uri: String, code: String },
    Complete(Result<Account>),
}

enum Account {
    Online(SignedIn),
    Offline(String),
}

struct SignedIn {
    session: AuthSession,
    refresh_at: Option<u64>,
    saved_credential: bool,
}

pub(crate) struct Controller {
    work: Option<(Work, Receiver<Event>)>,
    refresh_at: Option<u64>,
    status: Vec<String>,
    had_session: bool,
    offline: bool,
}

impl Controller {
    pub fn new() -> Self {
        let mut controller = Self {
            work: None,
            refresh_at: None,
            status: Vec::new(),
            had_session: false,
            offline: false,
        };
        controller.start(Work::Initial);
        controller
    }

    fn start(&mut self, work: Work) {
        let (sender, receiver) = mpsc::channel();
        let started = std::thread::Builder::new()
            .name("xbox-java-session".into())
            .spawn(move || {
                let result = run(work, &sender);
                let _ = sender.send(Event::Complete(result));
            });
        if started.is_ok() {
            self.work = Some((work, receiver));
            self.status = vec![lang::get("horizon.uwp.account.checking")];
        } else {
            self.status = vec![lang::get(Failure::Network.key())];
        }
    }

    /// Install a fresh session on the view thread and return its profile name to the game.
    pub fn tick(&mut self, title: Option<&mut horizon_client::title::Title>) -> Option<String> {
        // A new identity takes effect at the title screen, after the old local
        // or remote world has closed. Renewals keep the verified profile UUID.
        if title.is_none()
            && self
                .work
                .as_ref()
                .is_some_and(|(work, _)| !matches!(work, Work::Refresh))
        {
            return None;
        }
        let mut name = None;
        let event = self.work.as_ref().and_then(|(_, rx)| match rx.try_recv() {
            Ok(event) => Some(event),
            Err(TryRecvError::Empty) => None,
            Err(TryRecvError::Disconnected) => Some(Event::Complete(Err(Failure::Network))),
        });
        match event {
            Some(Event::Code { uri, code }) => {
                self.status = vec![
                    Text::translate("horizon.uwp.account.open", &[Text::literal(uri)]).plain(),
                    Text::translate("horizon.uwp.account.code", &[Text::literal(code)]).plain(),
                ];
            }
            Some(Event::Complete(result)) => {
                self.work = None;
                match result {
                    Ok(Account::Offline(player)) => {
                        self.refresh_at = None;
                        self.had_session = false;
                        self.offline = true;
                        horizon_client::auth::clear_current();
                        self.status = vec![
                            Text::translate(
                                "horizon.uwp.account.offline_ready",
                                &[Text::literal(player.clone())],
                            )
                            .plain(),
                        ];
                        name = Some(player);
                    }
                    Ok(Account::Online(signed)) => {
                        self.offline = false;
                        self.refresh_at = signed.refresh_at;
                        self.status = vec![
                            Text::translate(
                                "horizon.uwp.account.ready",
                                &[Text::literal(signed.session.name.clone())],
                            )
                            .plain(),
                        ];
                        if !signed.saved_credential {
                            self.status
                                .push(lang::get("horizon.uwp.account.memory_only"));
                        }
                        self.had_session = true;
                        name = Some(signed.session.name.clone());
                        horizon_client::auth::set_current(signed.session);
                        horizon_client::auth::prepare_chat_keys(true);
                    }
                    Err(failure) => {
                        self.refresh_at = (failure == Failure::Network
                            && self.refresh_at.is_some())
                        .then(|| now() + 60);
                        self.status = vec![lang::get(failure.key())];
                    }
                }
            }
            None => {}
        }
        let current = horizon_client::auth::current().is_some();
        if self.had_session && !current {
            self.had_session = false;
            if self.work.is_none() {
                self.status = vec![lang::get(Failure::Expired.key())];
            }
        }
        let requested = REQUEST.take();
        if self.work.is_none() {
            if let Some(work) = requested {
                if matches!(work, Work::SignIn) && client_id().is_none() {
                    self.status = vec![lang::get(Failure::Configuration.key())];
                } else {
                    self.start(work);
                }
            } else if self.refresh_at.is_some_and(|at| at <= now()) {
                self.refresh_at = Some(now() + 60);
                self.start(Work::Refresh);
            }
        }
        if let Some(title) = title {
            title.uwp_sign_in(
                self.work.is_none() && !current,
                self.work.is_none() && !self.offline,
                &self.status,
            );
        }
        name
    }
}

#[derive(Serialize, Deserialize)]
struct Saved {
    refresh: String,
    uuid: String,
}

fn client_id() -> Option<&'static str> {
    CLIENT_ID.map(str::trim).filter(|id| !id.is_empty())
}

fn run(work: Work, out: &Sender<Event>) -> Result<Account> {
    struct Apartment;
    impl Drop for Apartment {
        fn drop(&mut self) {
            // SAFETY: this worker successfully initialized its own apartment.
            unsafe { RoUninitialize() };
        }
    }
    // SAFETY: the worker owns this thread and balances successful initialization on drop.
    unsafe { RoInitialize(RO_INIT_MULTITHREADED) }.map_err(|_| Failure::Network)?;
    let _apartment = Apartment;
    if matches!(work, Work::Initial)
        && let Some(name) = read_offline()?
    {
        return Ok(Account::Offline(name));
    }
    if matches!(work, Work::Offline) {
        let name =
            horizon_client::offline_name::load_or_create(&horizon_client::logging::player_dir());
        write_session(&json!({
            "user_type": "offline",
            "name": name,
            "uuid": format!("{:032x}", horizon_protocol::crypto::offline_uuid(&name)),
            "access_token": "",
        }))?;
        return Ok(Account::Offline(name));
    }
    let http = client().map_err(|_| Failure::Network)?;
    let id = client_id();
    let mut imported = Failure::Missing;
    if matches!(work, Work::Initial) {
        match import(&http) {
            Ok(session) => return Ok(Account::Online(session)),
            Err(failure) => imported = failure,
        }
    }
    let Some(id) = id else {
        return Err(
            if matches!(work, Work::Initial) && imported != Failure::Missing {
                imported
            } else {
                Failure::Configuration
            },
        );
    };
    let vault = PasswordVault::new();
    let (tokens, expected) = if matches!(work, Work::SignIn) {
        (device_login(&http, id, out)?, None)
    } else {
        let saved = match vault
            .as_ref()
            .map_err(|_| Failure::Storage)
            .and_then(|vault| load(vault, id))
        {
            Ok(saved) => saved,
            Err(Failure::Missing) if matches!(work, Work::Initial) => return Err(imported),
            Err(error) => return Err(error),
        };
        let (status, body) = form(
            &http,
            "token",
            &[
                ("grant_type", "refresh_token"),
                ("client_id", id),
                ("scope", SCOPE),
                ("refresh_token", &saved.refresh),
            ],
        )?;
        if body["error"] == "invalid_grant" {
            if let Ok(vault) = &vault
                && let Ok(credential) = credential(vault, id)
            {
                let _ = vault.Remove(&credential);
            }
            return Err(Failure::Expired);
        }
        (
            tokens(status, &body, Some(saved.refresh))?,
            Some(saved.uuid),
        )
    };
    // Persist a rotated refresh token before the Xbox requests in case the network
    // fails after Microsoft has issued it. Retain the verified UUID on renewal.
    if let Some(uuid) = &expected
        && let Ok(vault) = &vault
    {
        let _ = save(vault, id, &tokens.refresh, uuid);
    }
    let (body, expires_at) = minecraft(&http, &tokens.access)?;
    let uuid = required(&body, "uuid")?;
    if expected.as_deref().is_some_and(|expected| expected != uuid) {
        return Err(Failure::Profile);
    }
    let saved_credential = vault
        .as_ref()
        .is_ok_and(|vault| save(vault, id, &tokens.refresh, uuid).is_ok());
    let session = publish(&body)?;
    Ok(Account::Online(SignedIn {
        session,
        refresh_at: saved_credential.then(|| expires_at.saturating_sub(RENEW_BEFORE)),
        saved_credential,
    }))
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |time| time.as_secs())
}

fn import(http: &HttpClient) -> Result<SignedIn> {
    let path = super::super::local_folder().map_err(|_| Failure::Storage)?;
    let _ = std::fs::remove_file(path.join(TEMP));
    let path = path.join(FILE);
    match std::fs::metadata(&path) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Err(Failure::Missing),
        Err(_) => return Err(Failure::Storage),
        Ok(meta) => {
            if meta.len() > 32 * 1024 {
                let _ = std::fs::remove_file(path);
                return Err(Failure::Invalid);
            }
            if meta
                .modified()
                .ok()
                .and_then(|time| time.elapsed().ok())
                .is_some_and(|age| age > Duration::from_secs(120))
            {
                let _ = std::fs::remove_file(path);
                return Err(Failure::Expired);
            }
        }
    }
    let session = AuthSession::load(&path).map_err(|_| Failure::Invalid)?;
    if session.expired() {
        return Err(Failure::Expired);
    }
    let profile = profile(http, session.access_token())?;
    if horizon_client::auth::parse_uuid(required(&profile, "id")?) != Some(session.uuid)
        || required(&profile, "name")? != session.name
    {
        return Err(Failure::Invalid);
    }
    ownership(http, session.access_token())?;
    Ok(SignedIn {
        session,
        refresh_at: None,
        saved_credential: true,
    })
}

// A local profile persists across launches. Only the transient Microsoft
// session goes through AuthSession::load and its one-time consumption.
fn read_offline() -> Result<Option<String>> {
    let path = super::super::local_folder()
        .map_err(|_| Failure::Storage)?
        .join(FILE);
    let metadata = match std::fs::metadata(&path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(_) => return Err(Failure::Storage),
    };
    if metadata.len() > 32 * 1024 {
        return Ok(None);
    }
    let bytes = std::fs::read(path).map_err(|_| Failure::Storage)?;
    let Ok(body) = serde_json::from_slice::<Value>(&bytes) else {
        return Ok(None);
    };
    if body["user_type"] != "offline" {
        return Ok(None);
    }
    let name = required(&body, "name")?;
    if !horizon_client::offline_name::is_valid(name) || body["access_token"] != "" {
        return Err(Failure::Invalid);
    }
    // The name is editable. Always derive the identity from it instead of
    // accepting a UUID supplied in the file.
    let uuid = format!("{:032x}", horizon_protocol::crypto::offline_uuid(name));
    if body["uuid"] != uuid {
        write_session(&json!({
            "user_type": "offline", "name": name, "uuid": uuid, "access_token": "",
        }))?;
    }
    Ok(Some(name.to_owned()))
}

fn write_session(body: &Value) -> Result<()> {
    let folder = ApplicationData::Current()
        .and_then(|data| data.LocalFolder())
        .map_err(|_| Failure::Storage)?;
    let file = folder
        .CreateFileAsync(&TEMP.into(), CreationCollisionOption::ReplaceExisting)
        .and_then(|op| op.join())
        .map_err(|_| Failure::Storage)?;
    let write = (|| -> windows::core::Result<()> {
        FileIO::WriteBytesAsync(&file, body.to_string().as_bytes())?.join()?;
        file.RenameAsync(&FILE.into(), NameCollisionOption::ReplaceExisting)?
            .join()
    })();
    if write.is_err() {
        let _ = file
            .DeleteAsyncOverloadDefaultOptions()
            .and_then(|op| op.join());
        return Err(Failure::Storage);
    }
    Ok(())
}

fn publish(body: &Value) -> Result<AuthSession> {
    write_session(body)?;
    let path = super::super::local_folder()
        .map_err(|_| Failure::Storage)?
        .join(FILE);
    let session = AuthSession::load(&path).map_err(|_| Failure::Invalid)?;
    if session.expired() {
        return Err(Failure::Expired);
    }
    Ok(session)
}

fn credential(vault: &PasswordVault, id: &str) -> Result<PasswordCredential> {
    vault.Retrieve(&VAULT.into(), &id.into()).map_err(|error| {
        if error.code() == HRESULT(0x80070490u32 as i32) {
            Failure::Missing
        } else {
            Failure::Storage
        }
    })
}

fn load(vault: &PasswordVault, id: &str) -> Result<Saved> {
    let entry = credential(vault, id)?;
    entry.RetrievePassword().map_err(|_| Failure::Storage)?;
    let body = entry.Password().map_err(|_| Failure::Storage)?;
    serde_json::from_str(&body.to_string_lossy()).map_err(|_| Failure::Invalid)
}

fn save(vault: &PasswordVault, id: &str, refresh: &str, uuid: &str) -> Result<()> {
    let body = json!({ "refresh": refresh, "uuid": uuid });
    let entry = PasswordCredential::CreatePasswordCredential(
        &VAULT.into(),
        &id.into(),
        &body.to_string().into(),
    )
    .map_err(|_| Failure::Storage)?;
    vault.Add(&entry).map_err(|_| Failure::Storage)
}

struct Tokens {
    access: String,
    refresh: String,
}

fn tokens(status: u16, body: &Value, previous: Option<String>) -> Result<Tokens> {
    if status != 200 {
        return Err(service_error(status));
    }
    let refresh = body["refresh_token"]
        .as_str()
        .map(str::to_owned)
        .or(previous)
        .ok_or(Failure::Denied)?;
    Ok(Tokens {
        access: required(body, "access_token")?.to_owned(),
        refresh,
    })
}

fn device_login(http: &HttpClient, id: &str, out: &Sender<Event>) -> Result<Tokens> {
    let (status, response) = form(http, "devicecode", &[("client_id", id), ("scope", SCOPE)])?;
    if status != 200 {
        return Err(service_error(status));
    }
    let user_code = required(&response, "user_code")?;
    let uri = required(&response, "verification_uri")?;
    if !matches!(
        uri,
        "https://www.microsoft.com/link"
            | "https://microsoft.com/devicelogin"
            | "https://www.microsoft.com/devicelogin"
    ) || !user_code
        .bytes()
        .all(|c| c.is_ascii_alphanumeric() || c == b'-')
        || user_code.len() > 16
    {
        return Err(Failure::Denied);
    }
    out.send(Event::Code {
        uri: uri.into(),
        code: user_code.into(),
    })
    .map_err(|_| Failure::Denied)?;
    let device_code = required(&response, "device_code")?;
    let expires = Instant::now()
        + Duration::from_secs(response["expires_in"].as_u64().unwrap_or(900).min(3600));
    let mut interval = response["interval"].as_u64().unwrap_or(5).clamp(1, 3600);
    loop {
        std::thread::sleep(
            Duration::from_secs(interval).min(expires.saturating_duration_since(Instant::now())),
        );
        if Instant::now() >= expires {
            return Err(Failure::Expired);
        }
        let (status, response) = form(
            http,
            "token",
            &[
                ("client_id", id),
                ("device_code", device_code),
                ("grant_type", "urn:ietf:params:oauth:grant-type:device_code"),
            ],
        )?;
        match response["error"].as_str() {
            Some("authorization_pending") => {}
            Some("slow_down") => interval += 5,
            Some("expired_token") => return Err(Failure::Expired),
            _ => return tokens(status, &response, None),
        }
    }
}

fn minecraft(http: &HttpClient, ms: &str) -> Result<(Value, u64)> {
    let xbl = post(
        http,
        "https://user.auth.xboxlive.com/user/authenticate",
        json!({
            "Properties": { "AuthMethod": "RPS", "SiteName": "user.auth.xboxlive.com", "RpsTicket": format!("d={ms}") },
            "RelyingParty": "http://auth.xboxlive.com", "TokenType": "JWT"
        }),
    )?;
    let xsts = post(
        http,
        "https://xsts.auth.xboxlive.com/xsts/authorize",
        json!({
            "Properties": { "SandboxId": "RETAIL", "UserTokens": [required(&xbl, "Token")?] },
            "RelyingParty": "rp://api.minecraftservices.com/", "TokenType": "JWT"
        }),
    )?;
    let claims = xsts
        .pointer("/DisplayClaims/xui/0")
        .ok_or(Failure::Denied)?;
    let identity = format!(
        "XBL3.0 x={};{}",
        required(claims, "uhs")?,
        required(&xsts, "Token")?
    );
    let launcher = post(
        http,
        &format!("{MINECRAFT}/launcher/login"),
        json!({
            "xtoken": identity, "platform": "PC_LAUNCHER"
        }),
    );
    let answer = match launcher {
        Ok(answer) if answer["access_token"].is_string() => answer,
        Err(Failure::Network) => return Err(Failure::Network),
        _ => post(
            http,
            &format!("{MINECRAFT}/authentication/login_with_xbox"),
            json!({"identityToken": identity}),
        )?,
    };
    let access = required(&answer, "access_token")?;
    ownership(http, access)?;
    let profile = profile(http, access)?;
    let uuid =
        horizon_client::auth::parse_uuid(required(&profile, "id")?).ok_or(Failure::Profile)?;
    let expires = now()
        + answer["expires_in"]
            .as_u64()
            .unwrap_or(86_400)
            .min(7 * 86_400);
    Ok((
        json!({
            "name": required(&profile, "name")?, "uuid": format!("{uuid:032x}"),
            "access_token": access, "user_type": "msa", "xuid": claims["xid"], "expires_at": expires
        }),
        expires,
    ))
}

fn ownership(http: &HttpClient, token: &str) -> Result<()> {
    let (status, body) = request(
        http,
        &format!("{MINECRAFT}/entitlements/mcstore"),
        None,
        Some(token),
    )?;
    if status != 200 {
        return Err(service_error(status));
    }
    body["items"]
        .as_array()
        .filter(|items| {
            items.iter().any(|item| {
                matches!(
                    item["name"].as_str(),
                    Some("game_minecraft" | "product_minecraft")
                )
            })
        })
        .map(|_| ())
        .ok_or(Failure::Ownership)
}

fn profile(http: &HttpClient, token: &str) -> Result<Value> {
    let (status, body) = request(
        http,
        &format!("{MINECRAFT}/minecraft/profile"),
        None,
        Some(token),
    )?;
    match status {
        200 => Ok(body),
        404 => Err(Failure::Profile),
        _ => Err(service_error(status)),
    }
}

fn required<'a>(body: &'a Value, key: &str) -> Result<&'a str> {
    body[key]
        .as_str()
        .filter(|value| !value.is_empty())
        .ok_or(Failure::Invalid)
}

fn service_error(status: u16) -> Failure {
    match status {
        401 => Failure::Expired,
        429 | 500..=599 => Failure::Network,
        _ => Failure::Denied,
    }
}

fn form(http: &HttpClient, path: &str, values: &[(&str, &str)]) -> Result<(u16, Value)> {
    let mut body = String::new();
    for (index, (key, value)) in values.iter().enumerate() {
        if index != 0 {
            body.push('&');
        }
        body.push_str(key);
        body.push('=');
        for byte in value.bytes() {
            if byte.is_ascii_alphanumeric() || b"-._~".contains(&byte) {
                body.push(char::from(byte));
            } else {
                use std::fmt::Write;
                let _ = write!(body, "%{byte:02X}");
            }
        }
    }
    request(
        http,
        &format!("{OAUTH}/{path}"),
        Some((&body, "application/x-www-form-urlencoded")),
        None,
    )
}

fn post(http: &HttpClient, url: &str, body: Value) -> Result<Value> {
    let (status, result) = request(
        http,
        url,
        Some((&body.to_string(), "application/json")),
        None,
    )?;
    if (200..300).contains(&status) {
        Ok(result)
    } else {
        Err(service_error(status))
    }
}

fn client() -> windows::core::Result<HttpClient> {
    let filter = HttpBaseProtocolFilter::new()?;
    filter.SetAllowAutoRedirect(false)?;
    filter.SetAllowUI(false)?;
    let cache = filter.CacheControl()?;
    cache.SetReadBehavior(HttpCacheReadBehavior::NoCache)?;
    cache.SetWriteBehavior(HttpCacheWriteBehavior::NoCache)?;
    HttpClient::Create(&filter)
}

fn request(
    http: &HttpClient,
    url: &str,
    body: Option<(&str, &str)>,
    bearer: Option<&str>,
) -> Result<(u16, Value)> {
    let send = || -> windows::core::Result<(u16, String)> {
        let uri = Uri::CreateUri(&url.into())?;
        let method = if body.is_some() {
            HttpMethod::Post()?
        } else {
            HttpMethod::Get()?
        };
        let request = HttpRequestMessage::Create(&method, &uri)?;
        if let Some((body, media)) = body {
            let content = HttpStringContent::CreateFromStringWithEncodingAndMediaType(
                &body.into(),
                UnicodeEncoding::Utf8,
                &media.into(),
            )?;
            request.SetContent(&content)?;
        }
        if let Some(token) = bearer {
            request.Headers()?.SetAuthorization(
                &HttpCredentialsHeaderValue::CreateFromSchemeWithToken(
                    &"Bearer".into(),
                    &token.into(),
                )?,
            )?;
        }
        let response = http.SendRequestAsync(&request)?.join()?;
        Ok((
            response.StatusCode()?.0 as u16,
            response
                .Content()?
                .ReadAsStringAsync()?
                .join()?
                .to_string_lossy(),
        ))
    };
    let (status, body) = send().map_err(|_| Failure::Network)?;
    let body = serde_json::from_str(&body).unwrap_or(Value::Null);
    Ok((status, body))
}

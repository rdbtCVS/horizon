use super::JoinError;
use windows::{
    Foundation::Uri,
    Storage::Streams::UnicodeEncoding,
    Web::Http::{
        Filters::HttpBaseProtocolFilter, HttpClient, HttpMethod, HttpRequestMessage,
        HttpStringContent,
    },
    Win32::System::WinRT::{RO_INIT_MULTITHREADED, RoInitialize, RoUninitialize},
    core::{HRESULT, HSTRING},
};

pub(super) fn request(url: &str, body: Option<&str>) -> Result<(u16, String), JoinError> {
    if !url.starts_with("https://") {
        return Err(JoinError::Unavailable);
    }
    exchange(url, body).map_err(|error| {
        log::warn!(
            "Minecraft session service WinRT HTTP error: {}",
            error.code()
        );
        JoinError::Unavailable
    })
}

// The caller can be the discovery or connection worker, with or without
// an existing apartment. Only successful RoInitialize calls are balanced.
fn exchange(url: &str, body: Option<&str>) -> windows::core::Result<(u16, String)> {
    struct Apartment;
    impl Drop for Apartment {
        fn drop(&mut self) {
            unsafe { RoUninitialize() };
        }
    }
    let _apartment = match unsafe { RoInitialize(RO_INIT_MULTITHREADED) } {
        Ok(()) => Some(Apartment),
        // The calling thread already uses a single-threaded apartment.
        Err(error) if error.code() == HRESULT(0x80010106u32 as i32) => None,
        Err(error) => return Err(error),
    };
    let filter = HttpBaseProtocolFilter::new()?;
    filter.SetAllowAutoRedirect(false)?;
    filter.SetAllowUI(false)?;
    let http = HttpClient::Create(&filter)?;
    let uri = Uri::CreateUri(&HSTRING::from(url))?;
    let method = if body.is_some() {
        HttpMethod::Post()?
    } else {
        HttpMethod::Get()?
    };
    let request = HttpRequestMessage::Create(&method, &uri)?;
    if let Some(body) = body {
        let content = HttpStringContent::CreateFromStringWithEncodingAndMediaType(
            &HSTRING::from(body),
            UnicodeEncoding::Utf8,
            &HSTRING::from("application/json"),
        )?;
        request.SetContent(&content)?;
    }
    let response = http.SendRequestAsync(&request)?.join()?;
    let status = response.StatusCode()?.0 as u16;
    let text = if status == 204 {
        String::new()
    } else {
        response
            .Content()?
            .ReadAsStringAsync()?
            .join()?
            .to_string_lossy()
    };
    Ok((status, text))
}

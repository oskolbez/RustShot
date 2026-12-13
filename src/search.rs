use crate::capture::encode_png;
use crate::toolbar::SearchEngine;
use std::ffi::c_void;
use windows::core::{PCWSTR, w};
use windows::Win32::Networking::WinHttp::{
    WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, WINHTTP_ADDREQ_FLAG_ADD, WINHTTP_ADDREQ_FLAG_REPLACE,
    WINHTTP_FLAG_SECURE, WINHTTP_QUERY_FLAG_NUMBER, WINHTTP_QUERY_STATUS_CODE,
    WinHttpAddRequestHeaders, WinHttpCloseHandle, WinHttpConnect, WinHttpOpen, WinHttpOpenRequest,
    WinHttpQueryDataAvailable, WinHttpQueryHeaders, WinHttpReadData, WinHttpReceiveResponse,
    WinHttpSendRequest, WinHttpSetTimeouts,
};
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

/// Performs an optional reverse image search in a background thread.
/// Network traffic ONLY occurs when the user explicitly clicks a search engine.
pub fn start_reverse_image_search<F>(
    engine: SearchEngine,
    width: u32,
    height: u32,
    rgba: Vec<u8>,
    freeimage_api_key: Option<String>,
    on_result: F,
) where
    F: FnOnce(Result<String, String>) + Send + 'static,
{
    std::thread::spawn(move || {
        let res = (|| -> Result<String, String> {
            let png_bytes = encode_png(width, height, &rgba)?;
            let image_url = match upload_to_freeimage(&png_bytes, freeimage_api_key.as_deref()) {
                Ok(url) => url,
                Err(freeimage_err) => upload_to_litterbox(&png_bytes).map_err(|litterbox_err| {
                    format!("{freeimage_err}; резервный сервис: {litterbox_err}")
                })?,
            };
            let encoded = url_encode(&image_url);
            let search_url = match engine {
                SearchEngine::Yandex => {
                    format!("https://yandex.ru/images/search?rpt=imageview&url={encoded}")
                }
                SearchEngine::GoogleLens => {
                    format!("https://lens.google.com/uploadbyurl?url={encoded}")
                }
                SearchEngine::Bing => {
                    format!(
                        "https://www.bing.com/images/search?view=detailv2&iss=sbi&form=SBIVSP&q=imgurl:{encoded}"
                    )
                }
                SearchEngine::SauceNao => format!("https://saucenao.com/search.php?url={encoded}"),
                SearchEngine::TraceMoe => format!("https://trace.moe/?url={encoded}"),
                SearchEngine::Iqdb => format!("https://iqdb.org/?url={encoded}"),
            };
            open_url_in_browser(&search_url)?;
            Ok(search_url)
        })();
        on_result(res);
    });
}

/// Resolves the freeimage.host API key: the environment variable wins over the
/// value stored in the config file. Never hardcode a key in the binary.
fn resolve_freeimage_key(config_key: Option<&str>) -> Option<String> {
    std::env::var("RUSTSHOT_FREEIMAGE_KEY")
        .ok()
        .map(|k| k.trim().to_string())
        .filter(|k| !k.is_empty())
        .or_else(|| {
            config_key
                .map(str::trim)
                .filter(|k| !k.is_empty())
                .map(str::to_owned)
        })
}

fn upload_to_freeimage(png_bytes: &[u8], config_key: Option<&str>) -> Result<String, String> {
    let Some(api_key) = resolve_freeimage_key(config_key) else {
        return Err(
            "API-ключ freeimage.host не задан: установите RUSTSHOT_FREEIMAGE_KEY \
             или freeimage_api_key в config.json"
                .into(),
        );
    };
    let boundary = "----RustShotFreeImgBoundary7MA4YWxkTrZu0gW";
    let mut body = Vec::with_capacity(png_bytes.len() + 640);
    body.extend_from_slice(
        format!(
            "--{boundary}\r\nContent-Disposition: form-data; name=\"key\"\r\n\r\n{api_key}\r\n"
        )
        .as_bytes(),
    );
    body.extend_from_slice(
        format!(
            "--{boundary}\r\nContent-Disposition: form-data; name=\"action\"\r\n\r\nupload\r\n"
        )
        .as_bytes(),
    );
    body.extend_from_slice(
        format!(
            "--{boundary}\r\nContent-Disposition: form-data; name=\"format\"\r\n\r\njson\r\n"
        )
        .as_bytes(),
    );
    body.extend_from_slice(
        format!(
            "--{boundary}\r\nContent-Disposition: form-data; name=\"source\"; filename=\"screenshot.png\"\r\nContent-Type: image/png\r\n\r\n"
        )
        .as_bytes(),
    );
    body.extend_from_slice(png_bytes);
    body.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());

    let resp = winhttp_post_multipart(
        w!("freeimage.host"),
        w!("/api/1/upload"),
        boundary,
        &body,
        10_000,
    )?;

    let json: serde_json::Value =
        serde_json::from_slice(&resp).map_err(|e| format!("Invalid JSON from freeimage: {e}"))?;
    if let Some(url) = json
        .get("image")
        .and_then(|img| img.get("url"))
        .and_then(|u| u.as_str())
    {
        if url.starts_with("https://") || url.starts_with("http://") {
            return Ok(url.to_string());
        }
    }
    Err("freeimage.host не вернул URL изображения".into())
}

fn upload_to_litterbox(png_bytes: &[u8]) -> Result<String, String> {
    let boundary = "----RustShotBoundary7MA4YWxkTrZu0gW";
    let mut body = Vec::with_capacity(png_bytes.len() + 512);
    body.extend_from_slice(
        format!(
            "--{boundary}\r\nContent-Disposition: form-data; name=\"reqtype\"\r\n\r\nfileupload\r\n"
        )
        .as_bytes(),
    );
    body.extend_from_slice(
        format!(
            "--{boundary}\r\nContent-Disposition: form-data; name=\"time\"\r\n\r\n1h\r\n"
        )
        .as_bytes(),
    );
    body.extend_from_slice(
        format!(
            "--{boundary}\r\nContent-Disposition: form-data; name=\"fileToUpload\"; filename=\"screenshot.png\"\r\nContent-Type: image/png\r\n\r\n"
        )
        .as_bytes(),
    );
    body.extend_from_slice(png_bytes);
    body.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());

    let resp = winhttp_post_multipart(
        w!("litterbox.catbox.moe"),
        w!("/resources/internals/api.php"),
        boundary,
        &body,
        8_000,
    )?;

    let url = String::from_utf8_lossy(&resp).trim().to_string();
    if url.starts_with("https://") || url.starts_with("http://") {
        Ok(url)
    } else {
        Err(format!("Неожиданный ответ сервиса загрузки: {url}"))
    }
}

fn winhttp_post_multipart(
    host: PCWSTR,
    path: PCWSTR,
    boundary: &str,
    body: &[u8],
    timeout_ms: i32,
) -> Result<Vec<u8>, String> {
    let content_type = format!("Content-Type: multipart/form-data; boundary={boundary}\r\n");
    let ct_wide: Vec<u16> = content_type.encode_utf16().collect();

    unsafe {
        let session = WinHttpOpen(
            w!("RustShot/1.0"),
            WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
            PCWSTR::null(),
            PCWSTR::null(),
            0,
        );
        if session.is_null() {
            return Err("WinHttpOpen failed".into());
        }

        // Without explicit timeouts a hung server could block the worker
        // thread forever, so treat a failure here as fatal for the request.
        if WinHttpSetTimeouts(session, timeout_ms, timeout_ms, timeout_ms, timeout_ms).is_err() {
            let _ = WinHttpCloseHandle(session);
            return Err("WinHttpSetTimeouts failed".into());
        }

        let connect = WinHttpConnect(session, host, 443, 0);
        if connect.is_null() {
            let _ = WinHttpCloseHandle(session);
            return Err("WinHttpConnect failed".into());
        }

        let request = WinHttpOpenRequest(
            connect,
            w!("POST"),
            path,
            PCWSTR::null(),
            PCWSTR::null(),
            std::ptr::null_mut(),
            WINHTTP_FLAG_SECURE,
        );
        if request.is_null() {
            let _ = WinHttpCloseHandle(connect);
            let _ = WinHttpCloseHandle(session);
            return Err("WinHttpOpenRequest failed".into());
        }

        let headers_ok = WinHttpAddRequestHeaders(
            request,
            &ct_wide,
            WINHTTP_ADDREQ_FLAG_ADD | WINHTTP_ADDREQ_FLAG_REPLACE,
        )
        .is_ok();

        let send_ok = headers_ok
            && WinHttpSendRequest(
            request,
            None,
            Some(body.as_ptr() as *const c_void),
            body.len() as u32,
            body.len() as u32,
            0,
        )
        .is_ok();

        let recv_ok = send_ok && WinHttpReceiveResponse(request, std::ptr::null_mut()).is_ok();

        // Query the HTTP status code so a 4xx/5xx body is never mistaken for a
        // successful upload.
        let mut status_code = 0u32;
        let mut status_ok = false;
        if recv_ok {
            let mut len = std::mem::size_of::<u32>() as u32;
            status_ok = WinHttpQueryHeaders(
                request,
                WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
                PCWSTR::null(),
                Some(&mut status_code as *mut u32 as *mut c_void),
                &mut len,
                std::ptr::null_mut(),
            )
            .is_ok();
        }

        // Upload endpoints return a tiny JSON/URL body; cap the response so a
        // hostile or broken server cannot make us allocate unbounded memory.
        const MAX_RESPONSE_BYTES: usize = 2 * 1024 * 1024;
        let mut response_bytes = Vec::new();
        let mut response_truncated = false;
        if recv_ok {
            loop {
                let mut avail = 0u32;
                if WinHttpQueryDataAvailable(request, &mut avail).is_err() || avail == 0 {
                    break;
                }
                if (avail as usize) > MAX_RESPONSE_BYTES - response_bytes.len() {
                    response_truncated = true;
                    break;
                }
                let mut chunk = vec![0u8; avail as usize];
                let mut read = 0u32;
                if WinHttpReadData(
                    request,
                    chunk.as_mut_ptr() as *mut c_void,
                    avail,
                    &mut read,
                )
                .is_err()
                    || read == 0
                {
                    break;
                }
                response_bytes.extend_from_slice(&chunk[..read as usize]);
            }
        }

        let _ = WinHttpCloseHandle(request);
        let _ = WinHttpCloseHandle(connect);
        let _ = WinHttpCloseHandle(session);

        if !recv_ok {
            return Err(
                "Не удалось загрузить изображение для поиска (нет сети или сервер недоступен)"
                    .into(),
            );
        }
        if !status_ok {
            return Err("Не удалось получить HTTP-статус ответа сервера".into());
        }
        if !(200..300).contains(&status_code) {
            let body = String::from_utf8_lossy(&response_bytes);
            let preview: String = body.chars().take(200).collect();
            return Err(format!("Сервер вернул HTTP {status_code}: {preview}"));
        }
        if response_truncated {
            return Err("Ответ сервера слишком большой".into());
        }

        Ok(response_bytes)
    }
}

fn open_url_in_browser(url: &str) -> Result<(), String> {
    let wide: Vec<u16> = url.encode_utf16().chain(std::iter::once(0)).collect();
    unsafe {
        let res = ShellExecuteW(
            None,
            w!("open"),
            PCWSTR(wide.as_ptr()),
            PCWSTR::null(),
            PCWSTR::null(),
            SW_SHOWNORMAL,
        );
        if (res.0 as isize) <= 32 {
            Err("Не удалось открыть браузер".into())
        } else {
            Ok(())
        }
    }
}

fn url_encode(s: &str) -> String {
    let mut out = String::with_capacity(s.len() * 2);
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(b as char);
            }
            _ => {
                out.push_str(&format!("%{:02X}", b));
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn url_encode_escapes_special_chars() {
        assert_eq!(
            url_encode("https://iili.io/a b.png"),
            "https%3A%2F%2Fiili.io%2Fa%20b.png"
        );
    }
}

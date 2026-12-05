//! Manual update check. Runs only when the person clicks the button in
//! Settings, asks the GitHub releases API once over WinHTTP and reports back.

use std::ffi::c_void;
use std::ptr::{null, null_mut};
use windows_sys::Win32::Foundation::GetLastError;
use windows_sys::Win32::Networking::WinHttp::*;

pub const RELEASES_PAGE: &str = "https://github.com/frederickzyb/scatterbrain/releases/latest";
const API_HOST: &str = "api.github.com";
const API_PATH: &str = "/repos/frederickzyb/scatterbrain/releases/latest";

pub struct Latest {
    pub version: String,
    pub url: String,
}

pub fn fetch_latest() -> Result<Latest, String> {
    let body = get(API_HOST, API_PATH)?;
    let v: serde_json::Value =
        serde_json::from_slice(&body).map_err(|_| "GitHub sent an unexpected reply".to_string())?;
    let tag = v["tag_name"]
        .as_str()
        .ok_or_else(|| "GitHub sent an unexpected reply".to_string())?;
    Ok(Latest {
        version: tag.trim_start_matches('v').to_string(),
        url: v["html_url"].as_str().unwrap_or(RELEASES_PAGE).to_string(),
    })
}

/// Numeric compare of dotted versions, so 1.10.0 is newer than 1.9.0.
pub fn is_newer(latest: &str, current: &str) -> bool {
    let parse = |s: &str| -> Vec<u64> {
        s.split('.')
            .map(|p| p.trim().parse().unwrap_or(0))
            .collect()
    };
    parse(latest) > parse(current)
}

fn get(host: &str, path: &str) -> Result<Vec<u8>, String> {
    let wide = crate::win::wide;
    let fail = |what: &str| {
        Err(format!("{what} (Windows error {})", unsafe {
            GetLastError()
        }))
    };
    let ua = wide(&format!("Scatterbrain/{}", env!("CARGO_PKG_VERSION")));
    let host = wide(host);
    let path = wide(path);
    let verb = wide("GET");
    let accept = wide("Accept: application/vnd.github+json\r\n");
    unsafe {
        let session = WinHttpOpen(
            ua.as_ptr(),
            WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
            null(),
            null(),
            0,
        );
        if session.is_null() {
            return fail("could not start the connection");
        }
        let result = (|| {
            let conn = WinHttpConnect(session, host.as_ptr(), INTERNET_DEFAULT_HTTPS_PORT, 0);
            if conn.is_null() {
                return fail("could not reach GitHub");
            }
            let req = WinHttpOpenRequest(
                conn,
                verb.as_ptr(),
                path.as_ptr(),
                null(),
                null(),
                null(),
                WINHTTP_FLAG_SECURE,
            );
            if req.is_null() {
                WinHttpCloseHandle(conn);
                return fail("could not reach GitHub");
            }
            WinHttpAddRequestHeaders(req, accept.as_ptr(), u32::MAX, WINHTTP_ADDREQ_FLAG_ADD);
            let r = (|| {
                if WinHttpSendRequest(req, null(), 0, null(), 0, 0, 0) == 0
                    || WinHttpReceiveResponse(req, null_mut()) == 0
                {
                    return fail("no answer from GitHub");
                }
                let mut status: u32 = 0;
                let mut len = std::mem::size_of::<u32>() as u32;
                WinHttpQueryHeaders(
                    req,
                    WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
                    null(),
                    &mut status as *mut u32 as *mut c_void,
                    &mut len,
                    null_mut(),
                );
                if status != 200 {
                    return Err(format!("GitHub answered with status {status}"));
                }
                let mut body = Vec::new();
                loop {
                    let mut avail: u32 = 0;
                    if WinHttpQueryDataAvailable(req, &mut avail) == 0 || avail == 0 {
                        break;
                    }
                    let start = body.len();
                    body.resize(start + avail as usize, 0);
                    let mut read: u32 = 0;
                    if WinHttpReadData(
                        req,
                        body[start..].as_mut_ptr() as *mut c_void,
                        avail,
                        &mut read,
                    ) == 0
                    {
                        break;
                    }
                    body.truncate(start + read as usize);
                }
                Ok(body)
            })();
            WinHttpCloseHandle(req);
            WinHttpCloseHandle(conn);
            r
        })();
        WinHttpCloseHandle(session);
        result
    }
}

#[cfg(test)]
mod tests {
    use super::is_newer;

    #[test]
    fn version_order_is_numeric() {
        assert!(is_newer("1.0.1", "1.0.0"));
        assert!(is_newer("1.10.0", "1.9.0"));
        assert!(!is_newer("1.0.0", "1.0.0"));
        assert!(!is_newer("0.9.9", "1.0.0"));
    }
}

//! Manual update. Runs only when the person clicks in Settings: one request
//! to the GitHub releases API, and on a second click the setup file is
//! downloaded, checked against the size and SHA-256 digest GitHub lists for
//! it, and run silently. The installer closes the app, replaces it and starts
//! it again.

use std::ffi::c_void;
use std::ptr::{null, null_mut};
use windows_sys::Win32::Foundation::GetLastError;
use windows_sys::Win32::Networking::WinHttp::*;

const API: &str = "https://api.github.com/repos/frederickzyb/scatterbrain/releases/latest";

#[derive(Clone)]
pub struct Latest {
    pub version: String,
    setup: Option<Asset>,
}

#[derive(Clone)]
struct Asset {
    url: String,
    size: usize,
    sha256: Option<String>,
}

pub fn fetch_latest() -> Result<Latest, String> {
    let body = get(API, "application/vnd.github+json")?;
    let v: serde_json::Value =
        serde_json::from_slice(&body).map_err(|_| "GitHub sent an unexpected reply".to_string())?;
    let tag = v["tag_name"]
        .as_str()
        .ok_or_else(|| "GitHub sent an unexpected reply".to_string())?;
    let setup = v["assets"].as_array().and_then(|a| {
        a.iter()
            .find(|a| {
                a["name"]
                    .as_str()
                    .is_some_and(|n| n.ends_with("_x64-setup.exe"))
            })
            .and_then(|a| {
                Some(Asset {
                    url: a["browser_download_url"].as_str()?.to_string(),
                    size: a["size"].as_u64()? as usize,
                    sha256: a["digest"]
                        .as_str()
                        .and_then(|d| d.strip_prefix("sha256:"))
                        .map(str::to_lowercase),
                })
            })
    });
    Ok(Latest {
        version: tag.trim_start_matches('v').to_string(),
        setup,
    })
}

/// The running version, or the one set in SCATTERBRAIN_PRETEND_VERSION so the
/// update path can be exercised against an existing release.
pub fn current_version() -> String {
    std::env::var("SCATTERBRAIN_PRETEND_VERSION")
        .unwrap_or_else(|_| env!("CARGO_PKG_VERSION").to_string())
}

/// Download the setup file, check it and start it silently. The installer
/// then asks this copy to quit, so this returns while the app is still up.
pub fn install(latest: &Latest) -> Result<(), String> {
    let a = latest
        .setup
        .as_ref()
        .ok_or_else(|| "the release has no setup file".to_string())?;
    let data = get(&a.url, "application/octet-stream")?;
    if data.len() != a.size {
        return Err("the download was incomplete".into());
    }
    let want = a
        .sha256
        .as_ref()
        .ok_or_else(|| "the release lists no checksum".to_string())?;
    if sha256_hex(&data)? != *want {
        return Err("the download did not match its checksum".into());
    }
    let path = std::env::temp_dir().join(format!("Scatterbrain_{}_x64-setup.exe", latest.version));
    std::fs::write(&path, &data).map_err(|e| format!("could not save the download ({e})"))?;
    std::process::Command::new(&path)
        .arg("/S")
        .spawn()
        .map_err(|e| format!("could not start the installer ({e})"))?;
    Ok(())
}

fn sha256_hex(data: &[u8]) -> Result<String, String> {
    use windows_sys::Win32::Security::Cryptography::{BCryptHash, BCRYPT_SHA256_ALG_HANDLE};
    let mut out = [0u8; 32];
    let status = unsafe {
        BCryptHash(
            BCRYPT_SHA256_ALG_HANDLE,
            null(),
            0,
            data.as_ptr(),
            data.len() as u32,
            out.as_mut_ptr(),
            32,
        )
    };
    if status != 0 {
        return Err("could not check the download".into());
    }
    Ok(out.iter().map(|b| format!("{b:02x}")).collect())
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

// HTTPS GET of a full URL. WinHTTP follows GitHub's redirect to its file host.
fn get(url: &str, accept: &str) -> Result<Vec<u8>, String> {
    let (host, path) = url
        .strip_prefix("https://")
        .and_then(|r| r.find('/').map(|i| r.split_at(i)))
        .ok_or_else(|| "bad address".to_string())?;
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
    let accept = wide(&format!("Accept: {accept}\r\n"));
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
    use super::{is_newer, sha256_hex};

    #[test]
    fn sha256_matches_the_standard_vector() {
        assert_eq!(
            sha256_hex(b"abc").unwrap(),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }

    #[test]
    fn version_order_is_numeric() {
        assert!(is_newer("1.0.1", "1.0.0"));
        assert!(is_newer("1.10.0", "1.9.0"));
        assert!(!is_newer("1.0.0", "1.0.0"));
        assert!(!is_newer("0.9.9", "1.0.0"));
    }
}

//! HTTPS GET over WinHTTP. Certificate validation is left at its default (on).

use crate::locales::current;
use crate::name::wide;
use std::ffi::c_void;
use std::ptr::{null, null_mut};
use std::time::{Duration, Instant};
use windows_sys::Win32::Foundation::GetLastError;
use windows_sys::Win32::Networking::WinHttp::*;

const MAX_BODY: usize = 2 * 1024 * 1024;
const TIMEOUT_MS: i32 = 15_000;

struct Handle(*mut c_void);

impl Handle {
    fn new(h: *mut c_void) -> Result<Self, String> {
        if h.is_null() {
            Err(error())
        } else {
            Ok(Self(h))
        }
    }
}

impl Drop for Handle {
    fn drop(&mut self) {
        // SAFETY: this struct owns the handle and closes it once.
        unsafe { WinHttpCloseHandle(self.0) };
    }
}

fn error() -> String {
    // SAFETY: only reads the thread's last error code.
    let code = unsafe { GetLastError() };
    match code {
        ERROR_WINHTTP_TIMEOUT => current().timeout.into(),
        ERROR_WINHTTP_NAME_NOT_RESOLVED => current().name_not_resolved.into(),
        ERROR_WINHTTP_CANNOT_CONNECT => current().cannot_connect.into(),
        ERROR_WINHTTP_SECURE_FAILURE => current().tls_failure.into(),
        _ => (current().network_error)(code),
    }
}

fn set(handle: &Handle, option: u32, value: u32) -> bool {
    // SAFETY: the option takes a DWORD and the size matches.
    unsafe { WinHttpSetOption(handle.0, option, (&raw const value).cast(), 4) != 0 }
}

/// (host, port, path)
fn split_url(url: &str) -> Option<(&str, u16, &str)> {
    let rest = url.strip_prefix("https://")?;
    let (authority, path) = match rest.find('/') {
        Some(i) => rest.split_at(i),
        None => (rest, "/"),
    };
    let (host, port) = match authority.split_once(':') {
        Some((h, p)) => (h, p.parse().ok()?),
        None => (authority, 443),
    };
    let ok = !host.is_empty()
        && host
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-')
        && path.bytes().all(|b| b.is_ascii_graphic());
    ok.then_some((host, port, path))
}

pub fn get(url: &str, accept: &str) -> Result<(u16, String), String> {
    let (host, port, path) = split_url(url).ok_or(current().invalid_server_url)?;
    let deadline = Instant::now() + Duration::from_secs(30);
    let agent = wide(concat!("Tldwarden/", env!("CARGO_PKG_VERSION")));
    // SAFETY: all strings are NUL-terminated and outlive the calls; buffer sizes are correct.
    unsafe {
        let session = Handle::new(WinHttpOpen(
            agent.as_ptr(),
            WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
            null(),
            null(),
            0,
        ))?;
        if WinHttpSetTimeouts(session.0, TIMEOUT_MS, TIMEOUT_MS, TIMEOUT_MS, TIMEOUT_MS) == 0 {
            return Err(error());
        }
        // Older Windows rejects the TLS 1.3 flag; use 1.2 only then.
        if !set(
            &session,
            WINHTTP_OPTION_SECURE_PROTOCOLS,
            WINHTTP_FLAG_SECURE_PROTOCOL_TLS1_2 | WINHTTP_FLAG_SECURE_PROTOCOL_TLS1_3,
        ) && !set(
            &session,
            WINHTTP_OPTION_SECURE_PROTOCOLS,
            WINHTTP_FLAG_SECURE_PROTOCOL_TLS1_2,
        ) {
            return Err(error());
        }
        if !set(
            &session,
            WINHTTP_OPTION_REDIRECT_POLICY,
            WINHTTP_OPTION_REDIRECT_POLICY_DISALLOW_HTTPS_TO_HTTP,
        ) {
            return Err(error());
        }
        let connect = Handle::new(WinHttpConnect(session.0, wide(host).as_ptr(), port, 0))?;
        let request = Handle::new(WinHttpOpenRequest(
            connect.0,
            wide("GET").as_ptr(),
            wide(path).as_ptr(),
            null(),
            null(),
            null(),
            WINHTTP_FLAG_SECURE,
        ))?;
        let headers = wide(&format!("Accept: {accept}\r\n"));
        if WinHttpSendRequest(request.0, headers.as_ptr(), u32::MAX, null(), 0, 0, 0) == 0
            || WinHttpReceiveResponse(request.0, null_mut()) == 0
        {
            return Err(error());
        }
        let mut status = 0u32;
        let mut size = 4u32;
        if WinHttpQueryHeaders(
            request.0,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            null(),
            (&raw mut status).cast(),
            &mut size,
            null_mut(),
        ) == 0
        {
            return Err(error());
        }
        let mut body = Vec::new();
        let mut chunk = [0u8; 16 * 1024];
        loop {
            let mut read = 0u32;
            if WinHttpReadData(
                request.0,
                chunk.as_mut_ptr().cast(),
                chunk.len() as u32,
                &mut read,
            ) == 0
            {
                return Err(error());
            }
            if read == 0 {
                break;
            }
            body.extend_from_slice(&chunk[..read as usize]);
            if body.len() > MAX_BODY {
                return Err(current().response_too_large.into());
            }
            if Instant::now() > deadline {
                return Err(current().timeout.into());
            }
        }
        Ok((status as u16, String::from_utf8_lossy(&body).into_owned()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_https_urls() {
        assert_eq!(
            split_url("https://a.example/x/y"),
            Some(("a.example", 443, "/x/y"))
        );
        assert_eq!(
            split_url("https://a.example:8443"),
            Some(("a.example", 8443, "/"))
        );
        for bad in [
            "http://a.example/",
            "https://u@a.example/",
            "https:///x",
            "https://a/ b",
        ] {
            assert_eq!(split_url(bad), None, "{bad}");
        }
    }
}

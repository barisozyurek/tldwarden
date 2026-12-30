//! Domain name normalization and punycode.

use crate::locales::current;
use windows_sys::Win32::Globalization::{IdnToAscii, IdnToUnicode};

pub fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}

type Convert = unsafe extern "system" fn(u32, *const u16, i32, *mut u16, i32) -> i32;

fn idn(convert: Convert, s: &str) -> Option<String> {
    let input: Vec<u16> = s.encode_utf16().collect();
    let mut out = [0u16; 512];
    if input.is_empty() || input.len() > out.len() {
        return None;
    }
    // SAFETY: the lengths are the real buffer sizes.
    let n = unsafe {
        convert(
            0,
            input.as_ptr(),
            input.len() as i32,
            out.as_mut_ptr(),
            out.len() as i32,
        )
    };
    (n > 0).then(|| String::from_utf16_lossy(&out[..n as usize]))
}

pub fn display(name: &str) -> String {
    idn(IdnToUnicode, name).unwrap_or_else(|| name.to_string())
}

pub fn normalize(input: &str) -> Result<String, String> {
    let bad = || current().invalid_domain.to_string();
    let mut s = input.trim();
    if s.is_empty() {
        return Err(current().empty_domain.into());
    }
    if let Some(i) = s.find("://") {
        s = &s[i + 3..];
    }
    s = s.trim_start_matches('/');
    s = s.split(['/', '\\', '?', '#']).next().unwrap_or("");
    s = s.rsplit('@').next().unwrap_or("");
    if let Some((host, port)) = s.rsplit_once(':')
        && port.bytes().all(|b| b.is_ascii_digit())
    {
        s = host;
    }
    if s.contains([':', '[', ']']) || s.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Err(bad());
    }
    // Lowercasing U+0130 adds a combining dot; a plain 'i' is wanted.
    let lower = s.replace('\u{130}', "i").to_lowercase();
    let ascii = idn(IdnToAscii, &lower)
        .ok_or_else(bad)?
        .to_ascii_lowercase();
    let mut name = ascii.strip_suffix('.').unwrap_or(&ascii);
    if let Some(rest) = name.strip_prefix("www.")
        && rest.contains('.')
    {
        name = rest;
    }
    if !valid_host(name) {
        return Err(bad());
    }
    Ok(name.to_string())
}

/// ASCII host name with at least two labels; not an IP address.
pub fn valid_host(name: &str) -> bool {
    let labels: Vec<&str> = name.split('.').collect();
    name.len() <= 253
        && labels.len() >= 2
        && labels.iter().all(|l| {
            (1..=63).contains(&l.len())
                && !l.starts_with('-')
                && !l.ends_with('-')
                && l.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        })
        // A numeric last label means IPv4 (including the 0x form).
        && labels.last().is_some_and(|l| {
            !l.bytes().all(|b| b.is_ascii_digit()) && !l.starts_with("0x")
        })
}

/// Does this look like a subdomain of a registered name? Registries report those as not found,
/// but calling them available would be wrong.
pub fn looks_like_subdomain(name: &str) -> bool {
    const SECOND: &[&str] = &[
        "com", "net", "org", "gov", "edu", "co", "ac", "gen", "k12", "bel", "pol", "av", "dr",
        "web", "info", "name", "tv", "tsk", "kep", "bbs", "tel", "or", "ne", "me", "ltd", "plc",
        "sch", "nhs", "mil", "in",
    ];
    let labels: Vec<&str> = name.split('.').collect();
    match labels.len() {
        0..=2 => false,
        3 => !SECOND.contains(&labels[1]),
        _ => true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes() {
        for (input, want) in [
            (
                "  HTTPS://User:pw@WWW.Example.COM:8443/path?a=1#b ",
                "example.com",
            ),
            ("example.com.", "example.com"),
            ("//www.example.com.tr/", "example.com.tr"),
            ("\u{130}STANBUL.com", "istanbul.com"),
            ("\u{e7}a\u{11f}r\u{131}.com.tr", "xn--ar-2ia4a68a.com.tr"),
            ("www.com", "www.com"),
        ] {
            let got = normalize(input);
            if want.starts_with("xn--") {
                let got = got.unwrap();
                assert!(got.starts_with("xn--") && got.ends_with(".com.tr"), "{got}");
                assert_eq!(display(&got), "\u{e7}a\u{11f}r\u{131}.com.tr");
            } else {
                assert_eq!(got.as_deref(), Ok(want), "{input}");
            }
        }
    }

    #[test]
    fn rejects() {
        let long = format!("{}.com", "a".repeat(64));
        for s in [
            "",
            "   ",
            "localhost",
            "192.168.1.1",
            "http://[::1]/",
            "::1",
            "a..com",
            "-a.com",
            "a-.com",
            "a_b.com",
            "a b.com",
            "exa\r\nmple.com",
            ".com",
            "com.",
            &long,
        ] {
            assert!(normalize(s).is_err(), "{s:?}");
        }
    }

    #[test]
    fn subdomains() {
        assert!(!looks_like_subdomain("example.com"));
        assert!(!looks_like_subdomain("example.com.tr"));
        assert!(!looks_like_subdomain("example.co.uk"));
        assert!(looks_like_subdomain("blog.example.com"));
        assert!(looks_like_subdomain("a.example.com.tr"));
    }
}

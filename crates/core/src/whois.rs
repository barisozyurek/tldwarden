//! WHOIS (port 43) for TLDs without RDAP.

use crate::json::{self, Value};
use crate::locales::current;
use crate::name::{display, valid_host};
use crate::{LookupResult, Registration, TransferLock, date, store};
use std::io::{Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::time::{Duration, Instant};

const TIMEOUT: Duration = Duration::from_secs(15);
const MAX_REPLY: usize = 256 * 1024;

pub fn ask(server: &str, query: &str) -> Result<String, String> {
    let fail = |e: std::io::Error| match e.kind() {
        std::io::ErrorKind::TimedOut | std::io::ErrorKind::WouldBlock => {
            current().whois_timeout.to_string()
        }
        _ => (current().whois_unreachable)(server),
    };
    let deadline = Instant::now() + TIMEOUT * 2;
    let addresses = (server, 43).to_socket_addrs().map_err(fail)?;
    let mut stream = None;
    let mut last = std::io::Error::from(std::io::ErrorKind::NotFound);
    // Host names can come from replies; never talk to this machine.
    let remote = addresses.filter(|a| !a.ip().is_loopback() && !a.ip().is_unspecified());
    for a in remote.take(3) {
        match TcpStream::connect_timeout(&a, TIMEOUT) {
            Ok(s) => {
                stream = Some(s);
                break;
            }
            Err(e) => last = e,
        }
    }
    let Some(mut stream) = stream else {
        return Err(fail(last));
    };
    stream.set_read_timeout(Some(TIMEOUT)).map_err(fail)?;
    stream.set_write_timeout(Some(TIMEOUT)).map_err(fail)?;
    stream
        .write_all(format!("{query}\r\n").as_bytes())
        .map_err(fail)?;
    let mut reply = Vec::new();
    let mut chunk = [0u8; 8192];
    loop {
        let n = stream.read(&mut chunk).map_err(fail)?;
        if n == 0 {
            break;
        }
        reply.extend_from_slice(&chunk[..n]);
        if reply.len() > MAX_REPLY || Instant::now() > deadline {
            return Err(current().whois_oversize.into());
        }
    }
    // Treat non-UTF-8 as Latin-1.
    Ok(String::from_utf8(reply)
        .unwrap_or_else(|e| e.into_bytes().iter().map(|&b| b as char).collect()))
}

fn referral(reply: &str) -> Option<String> {
    reply.lines().find_map(|l| {
        let (key, value) = l.split_once(':')?;
        let host = value.trim().to_ascii_lowercase();
        (key.trim().eq_ignore_ascii_case("whois") && valid_host(&host)).then_some(host)
    })
}

/// WHOIS server of the TLD (from whois.iana.org, cached for 30 days).
pub fn server(tld: &str) -> Result<String, String> {
    let dir = store::data_dir()?;
    let path = dir.join(store::WHOIS_CACHE);
    let mut cache = match std::fs::read_to_string(&path)
        .ok()
        .and_then(|t| json::parse(&t))
    {
        Some(Value::Obj(o)) => o,
        _ => Vec::new(),
    };
    let now = crate::now();
    let entry = cache.iter().find(|(k, _)| k == tld).and_then(|(_, v)| {
        let host = v.get("host")?.str()?.to_string();
        let at = v.get("at")?.int()?;
        valid_host(&host).then_some((host, at))
    });
    if let Some((host, at)) = &entry
        && (0..30 * 86_400).contains(&now.saturating_sub(*at))
    {
        return Ok(host.clone());
    }
    let host = ask("whois.iana.org", tld)
        .and_then(|r| referral(&r).ok_or_else(|| (current().no_whois_server)(tld)));
    let host = match host {
        Ok(h) => h,
        Err(e) => return entry.map(|(h, _)| h).ok_or(e),
    };
    cache.retain(|(k, _)| k != tld);
    cache.push((
        tld.to_string(),
        Value::Obj(vec![
            ("host".into(), Value::Str(host.clone())),
            ("at".into(), Value::Num(now as f64)),
        ]),
    ));
    let mut text = String::new();
    Value::Obj(cache).write(&mut text);
    store::write_cache(&dir, store::WHOIS_CACHE, text.as_bytes());
    Ok(host)
}

pub fn lookup(name: &str) -> Result<LookupResult, String> {
    let tld = name.rsplit('.').next().unwrap_or(name);
    let reply = ask(&server(tld)?, name)?;
    parse(name, &reply)
}

/// "** Expires on....: x" -> ("expires on", "x")
fn field(line: &str) -> Option<(String, &str)> {
    let (key, value) = line.split_once(':')?;
    let key = key
        .trim()
        .trim_start_matches('*')
        .trim_end_matches(['.', ' ', '\t'])
        .trim()
        .to_ascii_lowercase();
    Some((key, value.trim()))
}

fn not_found(line: &str) -> bool {
    let l = line.trim().to_ascii_lowercase();
    [
        "no match for",
        "no match found",
        "domain not found",
        "the queried object does not exist",
        "no data found",
        "no entries found",
    ]
    .iter()
    .any(|p| l.starts_with(p))
        || l == "not found"
        || l == "not found."
        || (l.starts_with("the domain ") && l.ends_with(" was not found."))
        || matches!(field(&l), Some((k, "free" | "available")) if k == "status")
}

fn rate_limited(reply: &str) -> bool {
    let l = reply.to_ascii_lowercase();
    [
        "limit exceeded",
        "quota exceeded",
        "too many",
        "rate limit",
        "exceeded the",
        "try again later",
        "access denied",
        "blacklisted",
        "number of allowed queries",
    ]
    .iter()
    .any(|p| l.contains(p))
}

/// The "Registrar:" line or the block below it.
fn registrar(lines: &[&str]) -> Option<String> {
    for (i, line) in lines.iter().enumerate() {
        let Some((key, value)) = field(line) else {
            continue;
        };
        if key != "registrar" && key != "sponsoring registrar" {
            continue;
        }
        if !value.is_empty() {
            return crate::clean(value);
        }
        let block = lines[i + 1..].iter().take_while(|l| !l.trim().is_empty());
        for l in block.clone() {
            if let Some((k, v)) = field(l)
                && (k == "organization name" || k == "name" || k == "organization")
            {
                return crate::clean(v);
            }
        }
        // .uk style: the name alone on the next line.
        return block
            .map(|l| l.trim())
            .find(|l| !l.contains(':'))
            .and_then(crate::clean);
    }
    None
}

fn lock(fields: &[(String, &str)]) -> TransferLock {
    // TRABIS (.tr)
    if let Some((_, v)) = fields.iter().find(|(k, _)| k == "transfer status") {
        let v = v.to_ascii_lowercase();
        return if v.contains("unlocked") || v.contains("not locked") {
            TransferLock::Unlocked
        } else if v.contains("locked") {
            TransferLock::Locked
        } else {
            TransferLock::Unknown
        };
    }
    // EPP statuses. Free words like "Active" say nothing.
    let mut epp = false;
    for (k, v) in fields {
        if k != "domain status" && k != "status" {
            continue;
        }
        let v = v.to_ascii_lowercase();
        let compact: String = v.chars().filter(char::is_ascii_alphabetic).collect();
        if compact.contains("clienttransferprohibited")
            || compact.contains("servertransferprohibited")
        {
            return TransferLock::Locked;
        }
        epp |= v == "ok" || compact.contains("prohibited") || v.contains("icann.org/epp");
    }
    if epp {
        TransferLock::Unlocked
    } else {
        TransferLock::Unknown
    }
}

pub fn parse(name: &str, reply: &str) -> Result<LookupResult, String> {
    let lines: Vec<&str> = reply.lines().collect();
    let fields: Vec<(String, &str)> = lines.iter().filter_map(|l| field(l)).collect();
    // The first of the keys that has a readable date.
    let dated = |keys: &[&str]| {
        keys.iter().find_map(|key| {
            fields
                .iter()
                .filter(|(k, _)| k == key)
                .find_map(|(_, v)| date::parse(v))
        })
    };
    let expires = dated(&[
        "registry expiry date",
        "expires on",
        "expiry date",
        "expiration date",
        "expiration time",
        "registrar registration expiration date",
        "expire date",
        "expires",
        "paid-till",
    ]);
    let registered_on = dated(&[
        "creation date",
        "created on",
        "created",
        "created date",
        "registered on",
        "registration time",
        "registration date",
    ]);
    // Only the domain's own record: never the database or server time stamps.
    let updated_on = dated(&[
        "updated date",
        "last updated",
        "last modified",
        "changed",
        "modified",
    ]);
    let registrar = registrar(&lines);
    let unicode = display(name);
    let named = fields.iter().any(|(k, v)| {
        let v = v.trim_end_matches('.');
        (k == "domain name" || k == "domain")
            && (v.eq_ignore_ascii_case(name) || v.to_lowercase() == unicode)
    });
    // Neither registered nor available: reserved, quarantined, invalid.
    let special = fields.iter().any(|(k, v)| {
        k == "status"
            && [
                "invalid",
                "reserved",
                "quarantine",
                "not allowed",
                "revoked",
                "withdrawn",
            ]
            .iter()
            .any(|s| v.eq_ignore_ascii_case(s))
    });
    let absent = lines.iter().any(|l| not_found(l));
    let evidence = expires.is_some() || registrar.is_some();

    let registration = if absent && !evidence {
        Registration::Available
    } else if !absent && !special && named {
        Registration::Registered
    } else if rate_limited(reply) && !named {
        return Err(current().rate_limited.into());
    } else if reply.trim().is_empty() {
        return Err(current().whois_empty.into());
    } else {
        Registration::Unknown
    };
    let registered = registration == Registration::Registered;
    Ok(LookupResult {
        registration,
        expires: expires.filter(|_| registered),
        lock: if registered {
            lock(&fields)
        } else {
            TransferLock::Unknown
        },
        registrar: registrar.filter(|_| registered),
        registered_on: registered_on.filter(|_| registered),
        updated_on: updated_on.filter(|_| registered),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use Registration::{Available, Registered, Unknown};
    use TransferLock::{Locked, Unlocked};

    macro_rules! fixture {
        ($n:literal) => {
            include_str!(concat!("../tests/fixtures/whois_", $n, ".txt"))
        };
    }

    #[test]
    fn registered() {
        let none = TransferLock::Unknown;
        for (name, reply, expiry, locked, registrar) in [
            (
                "google.com.tr",
                fixture!("tr"),
                Some("2027-08-22"),
                Locked,
                "Example Registrar",
            ),
            (
                "google.im",
                fixture!("im"),
                Some("2027-08-16 23:59:39"),
                none,
                "",
            ),
            (
                "nic.io",
                fixture!("io"),
                Some("2027-05-01T00:00:02Z"),
                Locked,
                "Registry",
            ),
            (
                "google.co",
                fixture!("co"),
                Some("2027-02-24T23:59:59.0Z"),
                Locked,
                "MarkMonitor",
            ),
            ("google.de", fixture!("de"), None, none, ""),
            ("google.eu", fixture!("eu"), None, none, "Markmonitor"),
        ] {
            let r = parse(name, reply).unwrap();
            assert_eq!(r.registration, Registered, "{name}");
            assert_eq!(r.expires, expiry.and_then(date::parse), "{name}");
            assert_eq!(r.lock, locked, "{name}");
            assert_eq!(r.registrar.is_some(), !registrar.is_empty(), "{name}");
            assert!(
                r.registrar.unwrap_or_default().starts_with(registrar),
                "{name}"
            );
        }
    }

    #[test]
    fn registration_dates() {
        for (name, reply, created) in [
            ("google.com.tr", fixture!("tr"), Some("2001-08-23")),
            ("google.im", fixture!("im"), None),
            ("nic.io", fixture!("io"), Some("2003-09-15T11:13:53Z")),
            ("google.co", fixture!("co"), Some("2010-02-25T01:04:59.0Z")),
            ("google.de", fixture!("de"), None),
            ("google.eu", fixture!("eu"), None),
        ] {
            let r = parse(name, reply).unwrap();
            assert_eq!(r.registered_on, created.and_then(date::parse), "{name}");
        }
        for key in ["Registered on", "Registration Time", "created"] {
            let reply = format!("Domain Name: a.com\n{key}: 2001-08-23");
            let r = parse("a.com", &reply).unwrap();
            assert_eq!(r.registered_on, date::parse("2001-08-23"), "{key}");
        }
        // Only for registered names.
        let reply = "Domain: a.de\nStatus: reserved\nCreation Date: 2001-08-23";
        assert_eq!(parse("a.de", reply).unwrap().registered_on, None);
    }

    #[test]
    fn update_dates() {
        // .com, with the database stamp that follows the record.
        let com = parse("google.com", fixture!("com")).unwrap();
        assert_eq!(com.updated_on, date::parse("2019-09-09T15:39:04Z"));
        let without = fixture!("com").replace("Updated Date:", "Other Date:");
        assert!(without.contains(">>> Last update of whois database:"));
        assert_eq!(parse("google.com", &without).unwrap().updated_on, None);
        // TRABIS only stamps its own server.
        assert!(fixture!("tr").contains("Last Update Time:"));
        assert_eq!(
            parse("google.com.tr", fixture!("tr")).unwrap().updated_on,
            None
        );
        for key in ["Last Updated", "Last modified", "changed", "Modified"] {
            let reply = format!("Domain Name: a.com\n{key}: 2025-03-04");
            let r = parse("a.com", &reply).unwrap();
            assert_eq!(r.updated_on, date::parse("2025-03-04"), "{key}");
        }
        let reserved = "Domain: a.de\nStatus: reserved\nChanged: 2025-03-04";
        assert_eq!(parse("a.de", reserved).unwrap().updated_on, None);
    }

    #[test]
    fn available() {
        for (tld, reply) in [
            ("com.tr", fixture!("tr_nx")),
            ("im", fixture!("im_nx")),
            ("io", fixture!("io_nx")),
            ("co", fixture!("co_nx")),
            ("de", fixture!("de_nx")),
            ("eu", fixture!("eu_nx")),
        ] {
            let r = parse(&format!("zqxv7k3-nonexist-9f2a.{tld}"), reply).unwrap();
            assert_eq!(r.registration, Available, "{tld}");
        }
    }

    #[test]
    fn doubtful_is_never_available() {
        for reply in [
            "Welcome to the server.",
            "Domain: a.de\nStatus: invalid",
            "Domain: a.de\nStatus: QUARANTINE",
            "Domain Name: other.com\n",
            "Error: this name is not found in our allow list",
        ] {
            assert_eq!(
                parse("a.de", reply).unwrap().registration,
                Unknown,
                "{reply}"
            );
        }
        for reply in [
            "",
            "  \r\n",
            "Query limit exceeded.",
            "%% Too many requests, try again later",
        ] {
            assert!(parse("a.de", reply).is_err(), "{reply:?}");
        }
    }

    #[test]
    fn transfer_lock_wording() {
        let tr = |status: &str| {
            let reply = fixture!("tr").replace("The domain is LOCKED to transfer.", status);
            parse("google.com.tr", &reply).unwrap().lock
        };
        assert_eq!(tr("The domain is UNLOCKED to transfer."), Unlocked);
        assert_eq!(tr("The domain is NOT LOCKED to transfer."), Unlocked);
        assert_eq!(tr("-"), TransferLock::Unknown);
        let generic = |status: &str| {
            let reply = format!("Domain Name: a.com\nDomain Status: {status}");
            parse("a.com", &reply).unwrap().lock
        };
        assert_eq!(generic("ok https://icann.org/epp#ok"), Unlocked);
        assert_eq!(generic("Active"), TransferLock::Unknown);
        assert_eq!(generic("serverTransferProhibited"), Locked);
    }

    #[test]
    fn iana_referral() {
        assert_eq!(
            referral("refer: x\nwhois:        WHOIS.nic.example\n").as_deref(),
            Some("whois.nic.example")
        );
        for bad in [
            "whois:\n",
            "whois: localhost",
            "whois: 10.0.0.1",
            "whois: a b.com",
            "x: y",
        ] {
            assert_eq!(referral(bad), None, "{bad}");
        }
    }
}

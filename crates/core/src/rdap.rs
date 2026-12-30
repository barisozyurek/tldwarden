//! IANA RDAP bootstrap list and RDAP domain responses.

use crate::json::{self, Value};
use crate::locales::current;
use crate::{LookupResult, Registration, TransferLock, date, http, store};
use std::path::Path;
use std::time::{Duration, SystemTime};

const BOOTSTRAP: &str = "https://data.iana.org/rdap/dns.json";
const FRESH: Duration = Duration::from_secs(30 * 86_400);

/// RDAP base URL for the TLD; None if it is not listed.
pub fn server(name: &str) -> Result<Option<String>, String> {
    let dir = store::data_dir()?;
    let path = dir.join(store::RDAP_CACHE);
    let cached = cached(&dir);
    let fresh = std::fs::metadata(&path)
        .and_then(|m| m.modified())
        .is_ok_and(|t| {
            SystemTime::now()
                .duration_since(t)
                .is_ok_and(|age| age < FRESH)
        });
    let list = match cached {
        Some(v) if fresh => v,
        stale => match download() {
            Ok((text, v)) => {
                store::write_cache(&dir, store::RDAP_CACHE, text.as_bytes());
                v
            }
            Err(e) => stale.ok_or_else(|| (current().bootstrap_failed)(&e))?,
        },
    };
    Ok(find(&list, name))
}

fn cached(dir: &Path) -> Option<Value> {
    std::fs::read_to_string(dir.join(store::RDAP_CACHE))
        .ok()
        .and_then(|t| json::parse(&t))
        .filter(|v| v.get("services").is_some())
}

/// Whether the cached list has a server for the name; None without a cached list.
pub fn listed(name: &str) -> Option<bool> {
    Some(find(&cached(&store::data_dir().ok()?)?, name).is_some())
}

fn download() -> Result<(String, Value), String> {
    let (status, text) = http::get(BOOTSTRAP, "application/json")?;
    let v = json::parse(&text)
        .filter(|v| status == 200 && v.get("services").is_some())
        .ok_or(current().unexpected_response)?;
    Ok((text, v))
}

fn find(list: &Value, name: &str) -> Option<String> {
    let services = list.get("services")?.arr()?;
    let mut suffix = name;
    while let Some((_, rest)) = suffix.split_once('.') {
        for s in services {
            let [tlds, urls] = s.arr()? else { continue };
            if tlds.arr()?.iter().any(|t| t.str() == Some(rest)) {
                let url = urls.arr()?.iter().filter_map(Value::str);
                let url = url.into_iter().find(|u| u.starts_with("https://"))?;
                return Some(format!("{}/", url.trim_end_matches('/')));
            }
        }
        suffix = rest;
    }
    None
}

pub fn query(base: &str, name: &str) -> Result<LookupResult, String> {
    let (status, body) = http::get(&format!("{base}domain/{name}"), "application/rdap+json")?;
    interpret(status, &body)
}

/// Only for replies of a registry server from the list: 404 = available.
fn interpret(status: u16, body: &str) -> Result<LookupResult, String> {
    match status {
        200 => parse(body).ok_or(current().unreadable_reply.into()),
        404 => Ok(LookupResult {
            registration: Registration::Available,
            expires: None,
            lock: TransferLock::Unknown,
            registrar: None,
            registered_on: None,
            updated_on: None,
        }),
        429 => Err(current().rate_limited.into()),
        _ => Err((current().rdap_status)(status)),
    }
}

pub(crate) fn parse(body: &str) -> Option<LookupResult> {
    let v = json::parse(body)?;
    let is_domain = v.get("objectClassName").and_then(Value::str) == Some("domain")
        || v.get("ldhName").is_some();
    if !is_domain {
        return None;
    }
    let event = |action: &str| {
        v.get("events")?
            .arr()?
            .iter()
            .filter(|e| e.get("eventAction").and_then(Value::str) == Some(action))
            .find_map(|e| date::parse(e.get("eventDate")?.str()?))
    };
    let lock = match v.get("status").and_then(Value::arr) {
        Some(list) if !list.is_empty() => {
            let locked = list.iter().filter_map(Value::str).any(|s| {
                let s: String = s
                    .chars()
                    .filter(char::is_ascii_alphabetic)
                    .collect::<String>()
                    .to_ascii_lowercase();
                matches!(
                    s.as_str(),
                    "clienttransferprohibited" | "servertransferprohibited" | "transferprohibited"
                )
            });
            if locked {
                TransferLock::Locked
            } else {
                TransferLock::Unlocked
            }
        }
        _ => TransferLock::Unknown,
    };
    Some(LookupResult {
        registration: Registration::Registered,
        expires: event("expiration"),
        lock,
        registrar: registrar(&v),
        registered_on: event("registration"),
        updated_on: event("last changed"),
    })
}

fn registrar(v: &Value) -> Option<String> {
    let entity = v.get("entities")?.arr()?.iter().find(|e| {
        e.get("roles")
            .and_then(Value::arr)
            .is_some_and(|r| r.iter().any(|r| r.str() == Some("registrar")))
    })?;
    let fields = entity.get("vcardArray")?.arr()?.get(1)?.arr()?;
    let fn_field = fields
        .iter()
        .filter_map(Value::arr)
        .find(|f| f.first().and_then(Value::str) == Some("fn"))?;
    crate::clean(fn_field.get(3)?.str()?)
}

#[cfg(test)]
mod tests {
    use super::*;

    const GOOGLE: &str = include_str!("../tests/fixtures/rdap_google_com.json");

    #[test]
    fn parses_fixture() {
        let r = interpret(200, GOOGLE).unwrap();
        assert_eq!(r.registration, Registration::Registered);
        assert_eq!(r.expires, date::parse("2028-09-14T04:00:00Z"));
        assert_eq!(r.lock, TransferLock::Locked);
        assert_eq!(r.registrar.as_deref(), Some("MarkMonitor Inc."));
        assert_eq!(r.registered_on, date::parse("1997-09-15T04:00:00Z"));
        assert_eq!(r.updated_on, date::parse("2019-09-09T15:39:04Z"));
        // The database's own time stamp is not a change to the domain.
        let stamp = r#"{"objectClassName":"domain","events":[
            {"eventAction":"last update of RDAP database","eventDate":"2026-12-30T00:00:00Z"}]}"#;
        assert_eq!(parse(stamp).unwrap().updated_on, None);
    }

    #[test]
    fn lock_states() {
        let lock = |status: &str| {
            parse(&format!(r#"{{"objectClassName":"domain"{status}}}"#))
                .unwrap()
                .lock
        };
        assert_eq!(lock(""), TransferLock::Unknown);
        assert_eq!(lock(r#","status":[]"#), TransferLock::Unknown);
        assert_eq!(lock(r#","status":["active"]"#), TransferLock::Unlocked);
        assert_eq!(
            lock(r#","status":["Server Transfer  Prohibited"]"#),
            TransferLock::Locked
        );
        assert_eq!(
            lock(r#","status":["clientTransferProhibited"]"#),
            TransferLock::Locked
        );
    }

    #[test]
    fn errors_are_never_available() {
        assert_eq!(
            interpret(404, "").unwrap().registration,
            Registration::Available
        );
        for status in [301, 400, 403, 429, 500, 503] {
            assert!(interpret(status, "").is_err(), "{status}");
        }
        for body in ["", "<html>", "{}", "[]", r#"{"errorCode":404}"#] {
            assert!(interpret(200, body).is_err(), "{body}");
        }
    }

    #[test]
    fn bootstrap_lookup() {
        let list = json::parse(
            r#"{"services":[[["com","net"],["http://a.example/","https://a.example/v1"]],
                [["uk"],["https://b.example/uk/"]]]}"#,
        )
        .unwrap();
        assert_eq!(
            find(&list, "x.com").as_deref(),
            Some("https://a.example/v1/")
        );
        assert_eq!(
            find(&list, "x.co.uk").as_deref(),
            Some("https://b.example/uk/")
        );
        assert_eq!(find(&list, "x.tr"), None);
    }
}

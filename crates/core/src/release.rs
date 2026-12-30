//! The latest published version. The reply only says which version it is; nothing else in it is
//! used, and no address is taken from it.

use crate::json::{self, Value};
use crate::locales::current;
use crate::{Timestamp, http};

const LATEST: &str = "https://api.github.com/repos/barisozyurek/tldwarden/releases/latest";

/// An answer stands for this long before an opening window asks again.
const FRESH: i64 = 24 * 60 * 60;

/// The last answer, kept so that the next start knows it without asking.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Release {
    pub version: String,
    pub checked: Timestamp,
}

/// Whether an opening window asks. A time ahead of the clock (it was set back) does not count.
pub fn check_due(checked: Option<Timestamp>, now: Timestamp) -> bool {
    checked.is_none_or(|t| t > now.saturating_add(300) || now.saturating_sub(t) >= FRESH)
}

/// The newer version to point out, if there is one: what this run was told, else what was
/// remembered. Compared each time, so that an update ends it.
pub fn newer_release<'a>(
    answer: Option<&'a str>,
    remembered: Option<&'a str>,
    current: &str,
) -> Option<&'a str> {
    answer.or(remembered).filter(|v| is_newer(v, current))
}

/// Up to four dot separated numbers; missing ones count as zero.
pub fn parse_version(version: &str) -> Option<[u64; 4]> {
    let mut parts = [0; 4];
    for (i, part) in version.split('.').enumerate() {
        if !part.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        *parts.get_mut(i)? = part.parse().ok()?;
    }
    Some(parts)
}

pub fn is_newer(version: &str, than: &str) -> bool {
    matches!((parse_version(version), parse_version(than)), (Some(a), Some(b)) if a > b)
}

/// The version a reply announces, like "0.3.0". None for an error status, a draft, a
/// prerelease, or a tag that is not `v` and a version.
fn announced(status: u16, body: &str) -> Option<String> {
    if status != 200 {
        return None;
    }
    let release = json::parse(body)?;
    let is_false = |key| release.get(key).and_then(Value::bool) == Some(false);
    let version = release.get("tag_name")?.str()?.strip_prefix('v')?;
    (is_false("draft") && is_false("prerelease") && parse_version(version).is_some())
        .then(|| version.to_string())
}

/// Asks GitHub and remembers the answer. Blocks, so not for a UI thread.
pub fn check_release() -> Result<String, String> {
    let (status, body) = http::get(LATEST, "application/vnd.github+json")?;
    let version = announced(status, &body).ok_or_else(|| current().unreadable_reply.to_string())?;
    let release = Release {
        version: version.clone(),
        checked: crate::now(),
    };
    // Not being able to keep it only means asking again.
    let _ = crate::update(|data| data.release = Some(release));
    Ok(version)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn reply(tag: &str) -> String {
        format!(r#"{{"tag_name":"{tag}","draft":false,"prerelease":false,"html_url":"x"}}"#)
    }

    #[test]
    fn newer_same_older() {
        let latest = |tag| announced(200, &reply(tag)).unwrap();
        assert!(is_newer(&latest("v0.3.0"), "0.2.0"));
        assert!(!is_newer(&latest("v0.2.0"), "0.2.0"));
        assert!(!is_newer(&latest("v0.1.0"), "0.2.0"));
        assert!(is_newer(&latest("v0.10.0"), "0.9.0"));
        assert!(!is_newer(&latest("v0.9.0"), "0.10.0"));
        assert!(!is_newer(&latest("v0.2"), "0.2.0"));
    }

    #[test]
    fn only_a_plain_version_tag_counts() {
        for tag in [
            "",
            "v",
            "0.3.0",
            "V0.3.0",
            "v0.3.0-beta",
            "v1..0",
            "v+1.0",
            "v1.0.0.0.0",
            "v1.0/../x",
            "v99999999999999999999",
        ] {
            assert_eq!(announced(200, &reply(tag)), None, "{tag}");
        }
    }

    #[test]
    fn a_window_asks_once_a_day() {
        let now = 1_800_000_000;
        assert!(check_due(None, now));
        assert!(!check_due(Some(now), now));
        assert!(!check_due(Some(now - 23 * 3600), now));
        assert!(check_due(Some(now - 25 * 3600), now));
        // A small correction of the clock is nothing; a clock set back does not block.
        assert!(!check_due(Some(now + 60), now));
        assert!(check_due(Some(now + 30 * 86_400), now));
    }

    #[test]
    fn what_is_pointed_out() {
        assert_eq!(newer_release(None, Some("0.3.0"), "0.2.0"), Some("0.3.0"));
        assert_eq!(newer_release(None, Some("0.2.0"), "0.2.0"), None);
        assert_eq!(newer_release(None, Some("0.1.0"), "0.2.0"), None);
        assert_eq!(newer_release(None, Some("x/../9"), "0.2.0"), None);
        assert_eq!(newer_release(None, None, "0.2.0"), None);
        // This run's answer wins over an older memory.
        assert_eq!(newer_release(Some("0.2.0"), Some("0.3.0"), "0.2.0"), None);
    }

    #[test]
    fn drafts_prereleases_errors_and_junk_are_refused() {
        for body in [
            r#"{"tag_name":"v9.0.0","draft":true,"prerelease":false}"#,
            r#"{"tag_name":"v9.0.0","draft":false,"prerelease":true}"#,
            r#"{"tag_name":"v9.0.0"}"#,
            r#"{"tag_name":9,"draft":false,"prerelease":false}"#,
            r#"{"message":"Not Found"}"#,
            "[]",
            "<html>",
            "",
        ] {
            assert_eq!(announced(200, body), None, "{body}");
        }
        for status in [403, 404, 429, 500] {
            assert_eq!(announced(status, &reply("v9.0.0")), None, "{status}");
        }
    }
}

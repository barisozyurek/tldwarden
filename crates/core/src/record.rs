//! The full WHOIS or RDAP record of a domain, as text. Nothing here is written to disk.

use crate::locales::current;
use crate::name::valid_host;
use crate::{FullRecord, RecordSource, http, json, rdap, sections, whois};

pub fn default_source(name: &str) -> RecordSource {
    let name = crate::name::normalize(name).unwrap_or_default();
    source_for(rdap::listed(&name))
}

/// RDAP unless the cached list says the TLD has none.
fn source_for(listed: Option<bool>) -> RecordSource {
    match listed {
        Some(false) => RecordSource::Whois,
        _ => RecordSource::Rdap,
    }
}

pub fn fetch(name: &str, source: RecordSource) -> Result<FullRecord, String> {
    let tld = name.rsplit('.').next().unwrap_or(name);
    match source {
        RecordSource::Rdap => from_rdap(name, tld),
        RecordSource::Whois => from_whois(name, tld),
    }
}

fn from_rdap(name: &str, tld: &str) -> Result<FullRecord, String> {
    let base = rdap::server(name)?.ok_or_else(|| (current().no_rdap_server)(tld))?;
    let (status, body) = http::get(&format!("{base}domain/{name}"), "application/rdap+json")?;
    let raw = match status {
        200 => readable(&body),
        // "Not found" is an answer worth reading, with or without a body.
        404 if body.trim().is_empty() => "HTTP 404".to_string(),
        404 => readable(&body),
        429 => return Err(current().rate_limited.into()),
        _ => return Err((current().rdap_status)(status)),
    };
    let sections = sections::rdap(name, status == 404, &body, crate::locale());
    Ok(FullRecord {
        source: RecordSource::Rdap,
        server: base,
        raw,
        sections,
    })
}

fn from_whois(name: &str, tld: &str) -> Result<FullRecord, String> {
    let server = whois::server(tld)?;
    // Without the keyword Verisign also lists name servers that merely start with the name.
    let query = if server == "whois.verisign-grs.com" {
        format!("domain {name}")
    } else {
        name.to_string()
    };
    let mut raw = clean_text(&whois::ask(&server, &query)?);
    if raw.trim().is_empty() {
        return Err(current().whois_empty.into());
    }
    // One step to the registrar's own server, never further.
    if let Some(next) = registrar_server(&raw).filter(|next| *next != server) {
        let reply = whois::ask(&next, name).map_or_else(|e| e, |r| clean_text(&r));
        raw.push_str(&format!("\n\n---------- {next} ----------\n\n{reply}"));
    }
    let sections = sections::whois(name, &raw, crate::locale());
    Ok(FullRecord {
        source: RecordSource::Whois,
        server,
        raw,
        sections,
    })
}

fn registrar_server(reply: &str) -> Option<String> {
    reply.lines().find_map(|line| {
        let (key, value) = line.split_once(':')?;
        if !key.trim().eq_ignore_ascii_case("registrar whois server") {
            return None;
        }
        let value = value.trim().to_ascii_lowercase();
        let host = value.strip_prefix("whois://").unwrap_or(&value);
        let host = host.trim_end_matches(['/', '.']);
        safe_host(host).then(|| host.to_string())
    })
}

/// A public-looking host name: no IP literal, no single label, not this machine.
fn safe_host(host: &str) -> bool {
    valid_host(host) && !host.ends_with(".localhost") && !host.ends_with(".localdomain")
}

/// An RDAP body for reading: indented if it is JSON, otherwise as received.
fn readable(body: &str) -> String {
    clean_text(&indent(body).unwrap_or_else(|| body.to_string()))
}

/// Re-indents valid JSON token by token, so nothing is reinterpreted.
fn indent(source: &str) -> Option<String> {
    json::parse(source)?;
    let mut out = String::with_capacity(source.len() * 2);
    let mut depth = 0usize;
    let mut chars = source.chars().peekable();
    let newline = |out: &mut String, depth: usize| {
        out.push('\n');
        out.extend(std::iter::repeat_n("  ", depth));
    };
    while let Some(c) = chars.next() {
        match c {
            ' ' | '\t' | '\r' | '\n' => {}
            '{' | '[' => {
                out.push(c);
                while chars.next_if(|c| c.is_ascii_whitespace()).is_some() {}
                // Empty containers stay on one line.
                match chars.next_if(|&c| c == '}' || c == ']') {
                    Some(close) => out.push(close),
                    None => {
                        depth += 1;
                        newline(&mut out, depth);
                    }
                }
            }
            '}' | ']' => {
                depth = depth.saturating_sub(1);
                newline(&mut out, depth);
                out.push(c);
            }
            ',' => {
                out.push(c);
                newline(&mut out, depth);
            }
            ':' => out.push_str(": "),
            '"' => {
                let mut literal = String::from('"');
                while let Some(c) = chars.next() {
                    literal.push(c);
                    match c {
                        '\\' => literal.extend(chars.next()),
                        '"' => break,
                        _ => {}
                    }
                }
                push_readable(&literal, &mut out);
            }
            _ => out.push(c),
        }
    }
    Some(out)
}

/// Copies a JSON string literal, writing escaped printable non-ASCII characters as themselves.
fn push_readable(literal: &str, out: &mut String) {
    let mut rest = literal;
    while let Some(i) = rest.find('\\') {
        out.push_str(&rest[..i]);
        rest = &rest[i..];
        // One \uXXXX, two for a surrogate pair; any other escape is two characters.
        let length = match rest.get(1..3) {
            Some("uD" | "ud")
                if matches!(
                    rest.as_bytes().get(3),
                    Some(b'8'..=b'9' | b'a'..=b'b' | b'A'..=b'B')
                ) =>
            {
                12
            }
            _ if rest[1..].starts_with('u') => 6,
            _ => 2,
        };
        let escape = &rest[..length.min(rest.len())];
        let decoded = json::parse(&format!("\"{escape}\""));
        match decoded.as_ref().and_then(json::Value::str) {
            Some(s) if s.chars().all(|c| !c.is_ascii() && !c.is_control()) => out.push_str(s),
            _ => out.push_str(escape),
        }
        rest = &rest[escape.len()..];
    }
    out.push_str(rest);
}

/// Unix line ends, and no control characters other than newline and tab.
fn clean_text(text: &str) -> String {
    text.replace("\r\n", "\n")
        .chars()
        .map(|c| if c == '\r' { '\n' } else { c })
        .filter(|&c| !c.is_control() || c == '\n' || c == '\t')
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn json_is_indented_without_reinterpreting() {
        let minified = r#"{"z":1.50,"a":[10e+2,-0,123456789012345678901234567890,{}],"e":[ ],"o":{"p":[[1],{"q":null}]},"s":"x, {y}: [\"q\"] \\ \/ ","t":true}"#;
        let want = r#"{
  "z": 1.50,
  "a": [
    10e+2,
    -0,
    123456789012345678901234567890,
    {}
  ],
  "e": [],
  "o": {
    "p": [
      [
        1
      ],
      {
        "q": null
      }
    ]
  },
  "s": "x, {y}: [\"q\"] \\ \/ ",
  "t": true
}"#;
        assert_eq!(readable(minified), want);
        // Already indented input, with either line end, comes out the same.
        assert_eq!(readable(want), want);
        assert_eq!(readable(&want.replace('\n', "\r\n\t")), want);
        assert_eq!(readable("{}"), "{}");
    }

    #[test]
    fn json_strings_show_non_ascii() {
        let source = "\"\\u00e7\\uD83D\\ude00 \u{e7} \\u0041 \\u0009 \\u0085 \\n\"";
        let want = "\"\u{e7}\u{1f600} \u{e7} \\u0041 \\u0009 \\u0085 \\n\"";
        assert_eq!(readable(source), want);
    }

    #[test]
    fn invalid_json_stays_as_received() {
        for body in ["<html>\n <p>x</p>", "{\"a\":1", "{\"a\":1}{", ""] {
            assert_eq!(readable(body), body);
        }
    }

    #[test]
    fn whois_lines_are_kept() {
        assert_eq!(
            clean_text("Domain: a.de\r\nStatus: connect\r\n\r\n  indented\n"),
            "Domain: a.de\nStatus: connect\n\n  indented\n"
        );
    }

    #[test]
    fn text_is_cleaned() {
        assert_eq!(
            clean_text("a\r\nb\rc\td\u{1b}[0m\u{0}\u{7f}\u{85}"),
            "a\nb\nc\td[0m"
        );
    }

    #[test]
    fn registrar_referral() {
        for (line, want) in [
            (
                "   Registrar WHOIS Server: WHOIS.Example.COM",
                "whois.example.com",
            ),
            (
                "Registrar WHOIS Server: whois://whois.example.com/",
                "whois.example.com",
            ),
        ] {
            let reply = format!("Domain Name: a.com\n{line}\n");
            assert_eq!(registrar_server(&reply).as_deref(), Some(want), "{line}");
        }
        for bad in [
            "",
            "localhost",
            "a.localhost",
            "intranet",
            "127.0.0.1",
            "10.0.0.5",
            "0x7f.0x1",
            "[::1]",
            "http://example.com/whois",
            "whois.example.com:4343",
            "a b.example.com",
        ] {
            let reply = format!("Registrar WHOIS Server: {bad}");
            assert_eq!(registrar_server(&reply), None, "{bad}");
        }
        assert_eq!(registrar_server("Whois Server: whois.example.com"), None);
    }

    #[test]
    fn source_choice() {
        assert_eq!(source_for(Some(true)), RecordSource::Rdap);
        assert_eq!(source_for(Some(false)), RecordSource::Whois);
        assert_eq!(source_for(None), RecordSource::Rdap);
    }
}

//! The list filter: by domain name (Unicode or ASCII form) and registrar, ignoring case.

use tldwarden_core::{self as core, Domain};

/// Lower case, with every dotted or dotless I folded to "i" so that Turkish and English typing
/// find the same names.
fn fold(text: &str) -> String {
    text.chars()
        .map(|c| {
            if matches!(c, 'I' | '\u{130}' | '\u{131}') {
                'i'
            } else {
                c
            }
        })
        .flat_map(char::to_lowercase)
        .collect()
}

pub fn matches(query: &str, name: &str, registrar: Option<&str>) -> bool {
    let query = fold(query.trim());
    let contains = |text: &str| fold(text).contains(&query);
    query.is_empty()
        || contains(name)
        || contains(&core::display_domain(name))
        || registrar.is_some_and(contains)
}

pub fn domain_matches(query: &str, domain: &Domain) -> bool {
    let registrar = domain.result.as_ref().and_then(|r| r.registrar.as_deref());
    // A pasted address finds its card through the name it normalises to.
    matches(query, &domain.name, registrar)
        || core::normalize_domain(query).is_ok_and(|name| name == domain.name)
}

#[cfg(test)]
mod tests {
    use super::matches;

    #[test]
    fn filters_by_name_and_registrar() {
        assert!(matches("", "example.com", None));
        assert!(matches(" EXAM ", "example.com", None));
        assert!(matches("markmon", "google.com", Some("MarkMonitor Inc.")));
        assert!(!matches("zzz", "google.com", Some("MarkMonitor Inc.")));
        // Turkish letters, in both the Unicode and the ASCII form of a name.
        let ascii = tldwarden_core::normalize_domain("\u{e7}i\u{e7}ek.com").unwrap();
        assert!(matches("\u{c7}\u{130}\u{c7}EK", &ascii, None));
        assert!(matches("\u{e7}I\u{e7}", &ascii, None));
        assert!(matches("xn--", &ascii, None));
        assert!(matches(
            "\u{131}stanbul",
            "google.com",
            Some("\u{130}stanbul Registrar")
        ));
    }
}

//! Every user-facing text, one file per language. A text missing from a language does not compile.

mod en;
mod tr;

use crate::Locale;
use std::fmt::Display;

pub struct Texts {
    pub record: RecordTexts,
    pub months: [&'static str; 12],
    pub months_short: [&'static str; 12],

    pub empty_domain: &'static str,
    pub invalid_domain: &'static str,
    pub subdomain: &'static str,

    pub invalid_server_url: &'static str,
    pub timeout: &'static str,
    pub name_not_resolved: &'static str,
    pub cannot_connect: &'static str,
    pub tls_failure: &'static str,
    pub response_too_large: &'static str,
    pub unexpected_response: &'static str,
    pub unreadable_reply: &'static str,
    pub rate_limited: &'static str,
    pub network_error: fn(u32) -> String,
    pub rdap_status: fn(u16) -> String,
    pub bootstrap_failed: fn(&dyn Display) -> String,

    pub whois_timeout: &'static str,
    pub whois_oversize: &'static str,
    pub whois_empty: &'static str,
    pub whois_unreachable: fn(&str) -> String,
    pub no_whois_server: fn(&str) -> String,
    pub no_rdap_server: fn(&str) -> String,

    pub no_appdata: &'static str,
    pub unexpected_folder: &'static str,
    pub lock_failed: &'static str,
    pub lock_busy: &'static str,
    pub newer_version: &'static str,
    pub read_failed: fn(&dyn Display) -> String,
    pub write_failed: fn(&dyn Display) -> String,
    pub delete_failed: fn(&dyn Display) -> String,
    pub corrupt_backed_up: fn(&dyn Display) -> String,
    pub corrupt_not_backed_up: fn(&dyn Display) -> String,
}

/// EPP and RDAP status codes that get an explanation, in the order of `RecordTexts::statuses`.
pub const STATUS_CODES: [&str; 22] = [
    "ok",
    "active",
    "inactive",
    "clienttransferprohibited",
    "servertransferprohibited",
    "clientdeleteprohibited",
    "serverdeleteprohibited",
    "clientupdateprohibited",
    "serverupdateprohibited",
    "clientrenewprohibited",
    "serverrenewprohibited",
    "clienthold",
    "serverhold",
    "redemptionperiod",
    "pendingdelete",
    "pendingtransfer",
    "pendingupdate",
    "pendingrenew",
    "addperiod",
    "autorenewperiod",
    "renewperiod",
    "transferperiod",
];

/// Titles and labels of the readable record view.
pub struct RecordTexts {
    pub domain: &'static str,
    pub dates: &'static str,
    pub status: &'static str,
    pub registrar: &'static str,
    pub name_servers: &'static str,
    pub dnssec: &'static str,
    pub other: &'static str,
    pub notices: &'static str,

    pub registrant: &'static str,
    pub admin_contact: &'static str,
    pub technical_contact: &'static str,
    pub billing_contact: &'static str,
    pub abuse_contact: &'static str,
    pub reseller: &'static str,

    pub name: &'static str,
    pub ascii_name: &'static str,
    pub registry_id: &'static str,
    pub state: &'static str,
    pub state_registered: &'static str,
    pub state_available: &'static str,
    pub state_unknown: &'static str,
    pub transfer_lock: &'static str,
    pub locked: &'static str,
    pub not_locked: &'static str,
    pub registered: &'static str,
    pub updated: &'static str,
    pub expires: &'static str,
    pub registrar_expires: &'static str,
    /// Marks a label the registrar's reply repeats with another value.
    pub from_registrar: &'static str,
    /// The registry's expiry date as the registrar reports it, next to the registrar's own.
    pub registry_expires_per_registrar: &'static str,
    /// The registrar's name as its own reply gives it, when it differs from the registry's.
    pub registrar_own_reply: &'static str,
    pub transferred: &'static str,
    pub database_updated: &'static str,
    pub iana_id: &'static str,
    pub url: &'static str,
    pub whois_server: &'static str,
    pub abuse_email: &'static str,
    pub abuse_phone: &'static str,
    pub name_server: &'static str,
    pub signed: &'static str,
    pub unsigned: &'static str,
    pub ds_record: &'static str,
    pub organization: &'static str,
    pub address: &'static str,
    pub phone: &'static str,
    pub fax: &'static str,
    pub email: &'static str,
    pub id: &'static str,
    pub details: &'static str,
    pub notice: &'static str,

    pub statuses: [&'static str; STATUS_CODES.len()],
}

pub fn texts(locale: Locale) -> &'static Texts {
    match locale {
        Locale::En => &en::TEXTS,
        Locale::Tr => &tr::TEXTS,
    }
}

/// Texts of the language in use.
pub fn current() -> &'static Texts {
    texts(crate::locale())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_language_has_its_own_non_empty_texts() {
        let all = |t: &Texts| {
            let mut list: Vec<String> = [
                t.empty_domain,
                t.invalid_domain,
                t.subdomain,
                t.invalid_server_url,
                t.timeout,
                t.name_not_resolved,
                t.cannot_connect,
                t.tls_failure,
                t.response_too_large,
                t.unexpected_response,
                t.unreadable_reply,
                t.rate_limited,
                t.whois_timeout,
                t.whois_oversize,
                t.whois_empty,
                t.no_appdata,
                t.unexpected_folder,
                t.lock_failed,
                t.lock_busy,
                t.newer_version,
            ]
            .map(str::to_string)
            .into();
            list.extend([(t.network_error)(7), (t.rdap_status)(7)]);
            list.extend([(t.whois_unreachable)("7"), (t.no_whois_server)("7")]);
            list.push((t.no_rdap_server)("7"));
            for f in [
                t.bootstrap_failed,
                t.read_failed,
                t.write_failed,
                t.delete_failed,
                t.corrupt_backed_up,
                t.corrupt_not_backed_up,
            ] {
                list.push(f(&7));
            }
            // Every parameterized text must use its argument.
            assert!(list[20..].iter().all(|s| s.contains('7')));
            assert!(
                list.iter()
                    .chain(&t.months.map(str::to_string))
                    .chain(&t.months_short.map(str::to_string))
                    .all(|s| !s.is_empty())
            );
            list
        };
        let en = all(texts(Locale::En));
        let tr = all(texts(Locale::Tr));
        assert!(en.iter().zip(&tr).all(|(a, b)| a != b));
    }
}

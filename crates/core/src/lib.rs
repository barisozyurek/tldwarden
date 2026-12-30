//! Tldwarden core: domain lookup, storage and alert logic. Independent of the UI.
//! The signatures here are the contract with the app crate.

use std::sync::atomic::{AtomicU8, Ordering};
use windows_sys::Win32::Globalization::GetUserDefaultUILanguage;

mod date;
mod http;
mod json;
mod locales;
mod name;
mod rdap;
mod record;
mod release;
mod sections;
mod store;
mod whois;

/// Seconds since the Unix epoch (UTC).
pub type Timestamp = i64;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Registration {
    Registered,
    Available,
    Unknown,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TransferLock {
    Locked,
    Unlocked,
    Unknown,
}

/// Result of one successful lookup.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LookupResult {
    pub registration: Registration,
    pub expires: Option<Timestamp>,
    pub lock: TransferLock,
    pub registrar: Option<String>,
    /// When the name was first registered, if the registry says.
    pub registered_on: Option<Timestamp>,
    /// When the registration record of this domain last changed, if the registry says.
    pub updated_on: Option<Timestamp>,
}

/// Protocol a full record is read with.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RecordSource {
    Rdap,
    Whois,
}

/// The complete reply about a domain, for reading. Never stored: it may contain personal data.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FullRecord {
    pub source: RecordSource,
    pub server: String,
    /// The reply as text: line ends normalised, control characters removed. RDAP JSON is
    /// re-indented (order, numbers and strings unchanged, non-ASCII escapes shown as characters);
    /// anything that is not valid JSON, and all WHOIS text, keeps the server's layout.
    pub raw: String,
    /// Readable view in the language in use; empty if the reply cannot be structured.
    pub sections: Vec<RecordSection>,
}

/// One titled group of the readable view.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RecordSection {
    pub title: String,
    /// (label, value)
    pub rows: Vec<(String, String)>,
}

/// Fetches the full record over the network; blocks. A "not found" reply is returned as text.
pub fn full_record(name: &str, source: RecordSource) -> Result<FullRecord, String> {
    record::fetch(&name::normalize(name)?, source)
}

/// The source to offer first. Does not use the network.
pub fn default_source(name: &str) -> RecordSource {
    record::default_source(name)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Domain {
    /// ASCII (punycode), lower case; unique key.
    pub name: String,
    /// Last successful result. Kept when a lookup fails.
    pub result: Option<LookupResult>,
    pub last_success: Option<Timestamp>,
    pub last_attempt: Option<Timestamp>,
    /// Message to show if the last attempt failed, in the language in use back then.
    pub last_error: Option<String>,
    /// The last reminder that was given.
    pub announced: Option<Announced>,
}

/// A reminder given for one expiry date.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Announced {
    pub expires: Timestamp,
    /// One of `REMINDER_STEPS`.
    pub step: u32,
}

/// Language chosen by the user.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Language {
    /// Follow the Windows display language.
    #[default]
    System,
    English,
    Turkish,
}

/// Colour theme chosen by the user.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Theme {
    /// Follow the Windows app theme.
    #[default]
    System,
    Dark,
    Light,
}

/// Language actually in use.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Locale {
    En,
    Tr,
}

static LANGUAGE: AtomicU8 = AtomicU8::new(Language::System as u8);

/// Sets the language for this process.
pub fn set_language(language: Language) {
    LANGUAGE.store(language as u8, Ordering::Relaxed);
}

pub fn locale() -> Locale {
    let language = match LANGUAGE.load(Ordering::Relaxed) {
        x if x == Language::English as u8 => Language::English,
        x if x == Language::Turkish as u8 => Language::Turkish,
        _ => Language::System,
    };
    // SAFETY: takes no arguments and only reads a user setting.
    resolve(language, unsafe { GetUserDefaultUILanguage() })
}

/// `ui` is a Windows LANGID; its low 10 bits are the primary language (0x1f = Turkish).
fn resolve(language: Language, ui: u16) -> Locale {
    match language {
        Language::English => Locale::En,
        Language::Turkish => Locale::Tr,
        Language::System if ui & 0x3ff == 0x1f => Locale::Tr,
        Language::System => Locale::En,
    }
}

/// Order of the domain list.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SortOrder {
    RegisteredOldest,
    RegisteredNewest,
    #[default]
    ExpiryEarliest,
    ExpiryLatest,
}

/// Sorts the list. Domains without the relevant date go last in every order; ties go by name.
pub fn sort_domains(domains: &mut [Domain], order: SortOrder) {
    use SortOrder::*;
    let key = |d: &Domain| {
        let date = d.result.as_ref().and_then(|r| match order {
            RegisteredOldest | RegisteredNewest => r.registered_on,
            ExpiryEarliest | ExpiryLatest => r.expires,
        });
        let date = date.map(|t| match order {
            RegisteredNewest | ExpiryLatest => t.saturating_neg(),
            RegisteredOldest | ExpiryEarliest => t,
        });
        (date.is_none(), date)
    };
    domains.sort_by(|a, b| key(a).cmp(&key(b)).then_with(|| a.name.cmp(&b.name)));
}

/// Allowed values of `Settings.check_hours`.
pub const CHECK_HOURS: [u32; 5] = [6, 12, 24, 72, 168];
const DEFAULT_CHECK_HOURS: u32 = 24;
/// Days before the expiry date at which a reminder is due; 0 also covers the time after it.
pub const REMINDER_STEPS: [u32; 8] = [90, 60, 30, 14, 7, 3, 1, 0];

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Settings {
    pub background_checks: bool,  // default false
    pub start_with_windows: bool, // default false
    pub close_to_tray: bool,      // default true
    pub reminders: bool,          // default true
    pub language: Language,       // default System
    pub sort: SortOrder,          // default ExpiryEarliest
    pub check_hours: u32,         // default 24, one of CHECK_HOURS
    pub theme: Theme,             // default System
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            background_checks: false,
            start_with_windows: false,
            close_to_tray: true,
            reminders: true,
            language: Language::System,
            sort: SortOrder::default(),
            check_hours: DEFAULT_CHECK_HOURS,
            theme: Theme::System,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Data {
    pub settings: Settings,
    pub domains: Vec<Domain>,
    /// The latest published version, as last heard.
    pub release: Option<Release>,
}

/// Turns user input (URL, www, upper case, non-ASCII letters) into a domain name.
pub fn normalize_domain(input: &str) -> Result<String, String> {
    name::normalize(input)
}
/// Converts a punycode name to Unicode for display.
pub fn display_domain(name: &str) -> String {
    name::display(name)
}
/// Looks the name up over the network; blocks.
pub fn lookup(name: &str) -> Result<LookupResult, String> {
    let name = name::normalize(name)?;
    let result = match rdap::server(&name)? {
        // If the TLD has RDAP, a network error never falls back to guessing over WHOIS.
        Some(base) => rdap::query(&base, &name)?,
        None => whois::lookup(&name)?,
    };
    if result.registration == Registration::Available && name::looks_like_subdomain(&name) {
        return Err(locales::current().subdomain.into());
    }
    Ok(result)
}
pub use release::{Release, check_due, check_release, newer_release, parse_version};

/// Reads the data. Defaults if there is no file; a corrupt file is backed up and reported,
/// never silently overwritten.
pub fn load() -> Result<Data, String> {
    store::load(&store::data_dir()?)
}
/// Atomic read-modify-write under a cross-process lock. The closure must not do network work.
pub fn update<R>(change: impl FnOnce(&mut Data) -> R) -> Result<R, String> {
    store::update(&store::data_dir()?, change)
}
/// Stamp for cheaply detecting that the data file changed.
pub fn data_stamp() -> Option<std::time::SystemTime> {
    store::data_stamp(&store::data_dir().ok()?)
}
/// Looks the name up and stores the result or error with `update` (no-op if the name was removed).
pub fn refresh(name: &str) -> Result<(), String> {
    if !load()?.domains.iter().any(|d| d.name == name) {
        return Ok(());
    }
    // The network lookup happens outside the lock.
    let outcome = lookup(name);
    update(
        |data| match data.domains.iter_mut().find(|d| d.name == name) {
            Some(domain) => record(domain, outcome, now()),
            None => Ok(()),
        },
    )?
}
/// Names last tried at least `check_hours` ago (1 hour after a failure).
pub fn due_domains(data: &Data, now: Timestamp) -> Vec<String> {
    data.domains
        .iter()
        .filter(|d| {
            let hours = if d.last_error.is_some() {
                1
            } else {
                data.settings.check_hours
            };
            let wait = i64::from(hours) * 3600;
            // Also check if the clock was set back (stamp in the future).
            d.last_attempt
                .is_none_or(|t| t > now.saturating_add(300) || now.saturating_sub(t) >= wait)
        })
        .map(|d| d.name.clone())
        .collect()
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Alert {
    pub name: String,
    pub expires: Timestamp,
    pub days_left: i64,
    pub step: u32,
}

/// The smallest step that the time left has reached; none while it is longer than them all.
pub fn current_step(days_left: i64) -> Option<u32> {
    let left = days_left.max(0);
    REMINDER_STEPS
        .into_iter()
        .filter(|&step| i64::from(step) >= left)
        .min()
}

/// Names with a reminder to give: the current step only, so that steps missed while nothing ran
/// are not repeated one by one.
pub fn pending_alerts(data: &Data, now: Timestamp) -> Vec<Alert> {
    if !data.settings.reminders {
        return Vec::new();
    }
    data.domains
        .iter()
        .filter_map(|d| {
            let result = d.result.as_ref()?;
            let expires = result.expires?;
            let days_left = days_left(expires, now);
            let step = current_step(days_left)?;
            let given = d
                .announced
                .is_some_and(|a| a.expires == expires && a.step <= step);
            (result.registration != Registration::Available && !given).then(|| Alert {
                name: d.name.clone(),
                expires,
                days_left,
                step,
            })
        })
        .collect()
}

/// Records reminders that reached the user. A name whose date changed meanwhile is left alone.
pub fn mark_announced(data: &mut Data, alerts: &[Alert]) {
    for alert in alerts {
        if let Some(domain) = data.domains.iter_mut().find(|d| d.name == alert.name)
            && domain.result.as_ref().and_then(|r| r.expires) == Some(alert.expires)
        {
            domain.announced = Some(Announced {
                expires: alert.expires,
                step: alert.step,
            });
        }
    }
}

pub fn now() -> Timestamp {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as Timestamp)
}
/// Days left by local calendar day; negative once past.
pub fn days_left(expires: Timestamp, now: Timestamp) -> i64 {
    date::days_left(expires, now)
}
/// Local date in the language in use, like "22 August 2027".
pub fn format_date(t: Timestamp) -> String {
    date::format_date_in(t, locale())
}
/// Local date with a short month name, like "22 Aug 2027".
pub fn format_date_short(t: Timestamp) -> String {
    date::format_date_short_in(t, locale())
}
/// Local date and time, like "30 December 2026 01:07".
pub fn format_datetime(t: Timestamp) -> String {
    date::format_datetime_in(t, locale())
}

/// Deletes the application data. The default folder (`%APPDATA%\Tldwarden`) is removed with
/// everything in it. If `TLDWARDEN_DATA_DIR` points elsewhere, only files Tldwarden created are
/// deleted, and the folder is removed if it ends up empty.
pub fn delete_all_data() -> Result<(), String> {
    store::delete_data()
}

/// Free text from a server: no control characters, limited length.
fn clean(s: &str) -> Option<String> {
    let s: String = s.chars().filter(|c| !c.is_control()).take(200).collect();
    let s = s.trim();
    (!s.is_empty()).then(|| s.to_string())
}

/// Applies a lookup outcome to a record; a failure keeps the old result.
fn record(
    domain: &mut Domain,
    outcome: Result<LookupResult, String>,
    at: Timestamp,
) -> Result<(), String> {
    domain.last_attempt = Some(at);
    // An unreadable reply must not erase a known result (and its alert).
    let outcome = outcome.and_then(|r| {
        let known = domain
            .result
            .as_ref()
            .is_some_and(|old| old.registration != Registration::Unknown);
        if r.registration == Registration::Unknown && known {
            Err(locales::current().unreadable_reply.to_string())
        } else {
            Ok(r)
        }
    });
    match outcome {
        Ok(result) => {
            // A changed expiry date can alert again, even if it later changes back.
            if result
                .expires
                .is_some_and(|new| domain.announced.is_some_and(|a| a.expires != new))
            {
                domain.announced = None;
            }
            domain.result = Some(result);
            domain.last_success = Some(at);
            domain.last_error = None;
            Ok(())
        }
        Err(e) => {
            domain.last_error = Some(e.clone());
            Err(e)
        }
    }
}

#[cfg(test)]
mod tests;

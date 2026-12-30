//! data.json: versioned format, cross-process lock, atomic writes, deletion.
//! Every file the core writes is in the data folder, under a name `is_ours` recognizes.

use crate::json::{self, Value};
use crate::locales::current;
use crate::name::wide;
use crate::{
    Announced, CHECK_HOURS, Data, Domain, Language, LookupResult, Registration, Release, Settings,
    SortOrder, Theme, TransferLock, parse_version,
};
use std::io::{ErrorKind, Write};
use std::os::windows::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;
use windows_sys::Win32::Foundation::{CloseHandle, HANDLE, WAIT_ABANDONED, WAIT_OBJECT_0};
use windows_sys::Win32::System::Threading::{CreateMutexW, ReleaseMutex, WaitForSingleObject};

const VERSION: i64 = 1;
const FILE: &str = "data.json";
const BACKUP: &str = "data.json.corrupt-";
pub const RDAP_CACHE: &str = "rdap-dns.json";
pub const WHOIS_CACHE: &str = "whois-servers.json";
const REPARSE_POINT: u32 = 0x400;

const FOLDER: &str = "Tldwarden";

fn override_dir() -> Option<PathBuf> {
    std::env::var_os("TLDWARDEN_DATA_DIR")
        .filter(|d| !d.is_empty())
        .map(PathBuf::from)
}

fn default_dir() -> Result<PathBuf, String> {
    std::env::var_os("APPDATA")
        .map(PathBuf::from)
        // An empty or relative base could make deletion target the wrong folder.
        .filter(|d| d.is_absolute())
        .map(|d| d.join(FOLDER))
        .ok_or(current().no_appdata.into())
}

pub fn data_dir() -> Result<PathBuf, String> {
    override_dir().map_or_else(default_dir, Ok)
}

pub fn delete_data() -> Result<(), String> {
    match override_dir() {
        Some(dir) => delete_known(&dir),
        None => delete_folder(&default_dir()?),
    }
}

fn delete_error(e: std::io::Error) -> String {
    (current().delete_failed)(&e)
}

/// Removes the application's own folder entirely. remove_dir_all does not enter the targets of
/// junctions and symlinks; it removes only the link itself.
fn delete_folder(dir: &Path) -> Result<(), String> {
    if !dir.is_absolute() || dir.file_name() != Some(FOLDER.as_ref()) {
        return Err(current().unexpected_folder.into());
    }
    let _lock = Lock::take(dir)?;
    let mut tries = 0;
    loop {
        match std::fs::remove_dir_all(dir) {
            Ok(()) => return Ok(()),
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(()),
            // A virus scanner or similar may hold a file open briefly.
            Err(_) if tries < 20 => {
                tries += 1;
                std::thread::sleep(Duration::from_millis(50));
            }
            Err(e) => return Err(delete_error(e)),
        }
    }
}

pub fn data_stamp(dir: &Path) -> Option<std::time::SystemTime> {
    std::fs::metadata(dir.join(FILE)).ok()?.modified().ok()
}

/// Writes a temporary file, flushes it to disk, then moves it over the target.
fn write_atomic(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    static NEXT: AtomicU32 = AtomicU32::new(0);
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let mut temp = path.as_os_str().to_owned();
    temp.push(format!(
        ".{}-{}.tmp",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let temp = PathBuf::from(temp);
    let result = (|| {
        let mut file = std::fs::File::create(&temp)?;
        file.write_all(bytes)?;
        file.sync_all()?;
        drop(file);
        // A virus scanner or similar may hold the target open briefly.
        let mut tries = 0;
        loop {
            match std::fs::rename(&temp, path) {
                Err(e) if e.kind() == ErrorKind::PermissionDenied && tries < 20 => {
                    tries += 1;
                    std::thread::sleep(Duration::from_millis(50));
                }
                other => return other,
            }
        }
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&temp);
    }
    result
}

/// A cache is written only while data.json exists, so a lookup still running after deletion (in
/// this or another process) does not recreate the folder. Failing to write it is harmless.
pub fn write_cache(dir: &Path, file: &str, bytes: &[u8]) {
    if let Ok(_lock) = Lock::take(dir)
        && dir.join(FILE).exists()
    {
        let _ = write_atomic(&dir.join(file), bytes);
    }
}

/// Is this a file name Tldwarden creates?
fn is_ours(name: &str) -> bool {
    let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    if name.strip_prefix(BACKUP).is_some_and(digits) {
        return true;
    }
    [FILE, RDAP_CACHE, WHOIS_CACHE].iter().any(|base| {
        name.strip_prefix(base).is_some_and(|rest| {
            rest.is_empty()
                || rest
                    .strip_prefix('.')
                    .and_then(|r| r.strip_suffix(".tmp"))
                    .and_then(|r| r.split_once('-'))
                    .is_some_and(|(pid, n)| digits(pid) && digits(n))
        })
    })
}

/// In an overridden folder, deletes only the known files.
fn delete_known(dir: &Path) -> Result<(), String> {
    let _lock = Lock::take(dir)?;
    let fail = delete_error;
    let entries = match std::fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(fail(e)),
    };
    let mut first_error = None;
    for entry in entries {
        let entry = entry.map_err(fail)?;
        if !entry.file_name().to_str().is_some_and(is_ours) {
            continue;
        }
        // metadata() does not follow links; folders and reparse points are left alone.
        let removed = entry.metadata().and_then(|m| {
            if m.is_file() && m.file_attributes() & REPARSE_POINT == 0 {
                std::fs::remove_file(entry.path())
            } else {
                Ok(())
            }
        });
        if let Err(e) = removed
            && e.kind() != ErrorKind::NotFound
        {
            first_error.get_or_insert(e);
        }
    }
    if let Some(e) = first_error {
        return Err(fail(e));
    }
    // A folder that is a link is kept; remove_dir fails anyway on a non-empty one.
    if std::fs::symlink_metadata(dir).is_ok_and(|m| m.file_attributes() & REPARSE_POINT == 0) {
        match std::fs::remove_dir(dir) {
            Err(e) if !matches!(e.kind(), ErrorKind::NotFound | ErrorKind::DirectoryNotEmpty) => {
                return Err(fail(e));
            }
            _ => {}
        }
    }
    Ok(())
}

struct Lock(HANDLE);

impl Lock {
    fn take(dir: &Path) -> Result<Self, String> {
        // The name is derived from the path (FNV-1a), which keeps tests apart.
        let path = std::path::absolute(dir).unwrap_or_else(|_| dir.to_path_buf());
        let hash = path
            .to_string_lossy()
            .to_lowercase()
            .bytes()
            .fold(0xcbf2_9ce4_8422_2325u64, |h, b| {
                (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3)
            });
        let name = wide(&format!("Local\\Tldwarden-data-{hash:016x}"));
        // SAFETY: the name is NUL-terminated; Lock owns the handle and closes it once.
        unsafe {
            let handle = CreateMutexW(std::ptr::null(), 0, name.as_ptr());
            if handle.is_null() {
                return Err(current().lock_failed.into());
            }
            match WaitForSingleObject(handle, 10_000) {
                WAIT_OBJECT_0 | WAIT_ABANDONED => Ok(Self(handle)),
                _ => {
                    CloseHandle(handle);
                    Err(current().lock_busy.into())
                }
            }
        }
    }
}

impl Drop for Lock {
    fn drop(&mut self) {
        // SAFETY: the lock was taken on this thread (the struct is not Send).
        unsafe {
            ReleaseMutex(self.0);
            CloseHandle(self.0);
        }
    }
}

/// Reads; the caller holds the lock.
fn read(dir: &Path) -> Result<Data, String> {
    let bytes = match std::fs::read(dir.join(FILE)) {
        Ok(b) => b,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(Data::default()),
        Err(e) => return Err((current().read_failed)(&e)),
    };
    let value = std::str::from_utf8(&bytes)
        .ok()
        .and_then(|t| json::parse(t.trim_start_matches('\u{feff}')));
    if let Some(v) = &value
        && v.get("version")
            .and_then(Value::int)
            .is_some_and(|n| n > VERSION)
    {
        return Err(current().newer_version.into());
    }
    value
        .as_ref()
        .and_then(decode)
        .ok_or_else(|| match back_up(dir, &bytes) {
            Ok(copy) => (current().corrupt_backed_up)(&copy.display()),
            Err(e) => (current().corrupt_not_backed_up)(&e),
        })
}

fn back_up(dir: &Path, bytes: &[u8]) -> std::io::Result<PathBuf> {
    // Do not duplicate a backup with the same content.
    for entry in std::fs::read_dir(dir)?.flatten() {
        if entry.file_name().to_string_lossy().starts_with(BACKUP)
            && std::fs::read(entry.path()).is_ok_and(|b| b == bytes)
        {
            return Ok(entry.path());
        }
    }
    let mut stamp = crate::now();
    loop {
        let path = dir.join(format!("{BACKUP}{stamp}"));
        match std::fs::File::create_new(&path) {
            Ok(mut f) => {
                f.write_all(bytes)?;
                f.sync_all()?;
                return Ok(path);
            }
            Err(e) if e.kind() == ErrorKind::AlreadyExists => stamp += 1,
            Err(e) => return Err(e),
        }
    }
}

pub fn load(dir: &Path) -> Result<Data, String> {
    let _lock = Lock::take(dir)?;
    read(dir)
}

/// Writes nothing if the data did not change (deleted data stays deleted).
pub fn update<R>(dir: &Path, change: impl FnOnce(&mut Data) -> R) -> Result<R, String> {
    let _lock = Lock::take(dir)?;
    let mut data = read(dir)?;
    let before = data.clone();
    let result = change(&mut data);
    data.settings.check_hours = check_hours(data.settings.check_hours.into());
    if data != before {
        let mut text = String::new();
        encode(&data).write(&mut text);
        write_atomic(&dir.join(FILE), text.as_bytes()).map_err(|e| (current().write_failed)(&e))?;
    }
    Ok(result)
}

/// An allowed check frequency; anything else becomes the default.
fn check_hours(hours: i64) -> u32 {
    CHECK_HOURS
        .into_iter()
        .find(|&h| i64::from(h) == hours)
        .unwrap_or(Settings::default().check_hours)
}

fn time(t: Option<i64>) -> Value {
    t.map_or(Value::Null, |t| Value::Num(t as f64))
}

fn text(s: &Option<String>) -> Value {
    s.clone().map_or(Value::Null, Value::Str)
}

fn object<const N: usize>(fields: [(&str, Value); N]) -> Value {
    Value::Obj(fields.map(|(k, v)| (k.to_string(), v)).into())
}

fn encode(data: &Data) -> Value {
    let s = &data.settings;
    let domains = data.domains.iter().map(|d| {
        let result = d.result.as_ref().map_or(Value::Null, |r| {
            let registration = match r.registration {
                Registration::Registered => "registered",
                Registration::Available => "available",
                Registration::Unknown => "unknown",
            };
            let lock = match r.lock {
                TransferLock::Locked => "locked",
                TransferLock::Unlocked => "unlocked",
                TransferLock::Unknown => "unknown",
            };
            object([
                ("registration", Value::Str(registration.into())),
                ("expires", time(r.expires)),
                ("lock", Value::Str(lock.into())),
                ("registrar", text(&r.registrar)),
                ("registered_on", time(r.registered_on)),
                ("updated_on", time(r.updated_on)),
            ])
        });
        object([
            ("name", Value::Str(d.name.clone())),
            ("result", result),
            ("last_success", time(d.last_success)),
            ("last_attempt", time(d.last_attempt)),
            ("last_error", text(&d.last_error)),
            ("announced_expiry", time(d.announced.map(|a| a.expires))),
            ("announced_step", time(d.announced.map(|a| a.step.into()))),
        ])
    });
    object([
        ("version", Value::Num(VERSION as f64)),
        (
            "settings",
            object([
                ("background_checks", Value::Bool(s.background_checks)),
                ("start_with_windows", Value::Bool(s.start_with_windows)),
                ("close_to_tray", Value::Bool(s.close_to_tray)),
                ("reminders", Value::Bool(s.reminders)),
                ("check_hours", Value::Num(s.check_hours.into())),
                (
                    "language",
                    Value::Str(
                        match s.language {
                            Language::System => "system",
                            Language::English => "en",
                            Language::Turkish => "tr",
                        }
                        .into(),
                    ),
                ),
                (
                    "theme",
                    Value::Str(
                        match s.theme {
                            Theme::System => "system",
                            Theme::Dark => "dark",
                            Theme::Light => "light",
                        }
                        .into(),
                    ),
                ),
                (
                    "sort",
                    Value::Str(
                        match s.sort {
                            SortOrder::RegisteredOldest => "registered_oldest",
                            SortOrder::RegisteredNewest => "registered_newest",
                            SortOrder::ExpiryEarliest => "expiry_earliest",
                            SortOrder::ExpiryLatest => "expiry_latest",
                        }
                        .into(),
                    ),
                ),
            ]),
        ),
        ("domains", Value::Arr(domains.collect())),
        (
            "latest_version",
            text(&data.release.as_ref().map(|r| r.version.clone())),
        ),
        (
            "latest_checked",
            time(data.release.as_ref().map(|r| r.checked)),
        ),
    ])
}

/// Missing or mistyped fields fall back to defaults. None (corrupt) if the shape is unknown.
fn decode(v: &Value) -> Option<Data> {
    if !matches!(v, Value::Obj(_)) {
        return None;
    }
    let mut settings = Settings::default();
    if let Some(s) = v.get("settings") {
        let flag = |key, default| s.get(key).and_then(Value::bool).unwrap_or(default);
        settings.background_checks = flag("background_checks", settings.background_checks);
        settings.start_with_windows = flag("start_with_windows", settings.start_with_windows);
        settings.close_to_tray = flag("close_to_tray", settings.close_to_tray);
        settings.reminders = flag("reminders", settings.reminders);
        if let Some(n) = s.get("check_hours").and_then(Value::int) {
            settings.check_hours = check_hours(n);
        }
        settings.language = match s.get("language").and_then(Value::str) {
            Some("en") => Language::English,
            Some("tr") => Language::Turkish,
            _ => Language::System,
        };
        settings.theme = match s.get("theme").and_then(Value::str) {
            Some("dark") => Theme::Dark,
            Some("light") => Theme::Light,
            _ => Theme::System,
        };
        settings.sort = match s.get("sort").and_then(Value::str) {
            Some("registered_oldest") => SortOrder::RegisteredOldest,
            Some("registered_newest") => SortOrder::RegisteredNewest,
            Some("expiry_latest") => SortOrder::ExpiryLatest,
            _ => SortOrder::default(),
        };
    }
    let domains = match v.get("domains") {
        None => Vec::new(),
        // Silently dropping a nameless record would lose data; treat it as corrupt.
        Some(list) => list.arr()?.iter().map(domain).collect::<Option<_>>()?,
    };
    let release = v
        .get("latest_version")
        .and_then(Value::str)
        .filter(|version| parse_version(version).is_some())
        .zip(v.get("latest_checked").and_then(Value::int))
        .map(|(version, checked)| Release {
            version: version.to_string(),
            checked,
        });
    Some(Data {
        settings,
        domains,
        release,
    })
}

fn domain(v: &Value) -> Option<Domain> {
    let name = v.get("name")?.str().filter(|n| !n.is_empty())?.to_string();
    let int = |v: &Value, key| v.get(key).and_then(Value::int);
    let string = |v: &Value, key| v.get(key).and_then(Value::str).map(str::to_string);
    let result = v
        .get("result")
        .filter(|r| matches!(r, Value::Obj(_)))
        .map(|r| LookupResult {
            registration: match r.get("registration").and_then(Value::str) {
                Some("registered") => Registration::Registered,
                Some("available") => Registration::Available,
                _ => Registration::Unknown,
            },
            expires: int(r, "expires"),
            lock: match r.get("lock").and_then(Value::str) {
                Some("locked") => TransferLock::Locked,
                Some("unlocked") => TransferLock::Unlocked,
                _ => TransferLock::Unknown,
            },
            registrar: string(r, "registrar"),
            registered_on: int(r, "registered_on"),
            updated_on: int(r, "updated_on"),
        });
    Some(Domain {
        name,
        result,
        last_success: int(v, "last_success"),
        last_attempt: int(v, "last_attempt"),
        last_error: string(v, "last_error"),
        announced: int(v, "announced_expiry")
            .zip(int(v, "announced_step").and_then(|s| u32::try_from(s).ok()))
            .map(|(expires, step)| Announced { expires, step }),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Temp(PathBuf);

    impl Temp {
        fn new(tag: &str) -> Self {
            let dir =
                std::env::temp_dir().join(format!("tldwarden-test-{}-{tag}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }
        fn backups(&self) -> usize {
            std::fs::read_dir(&self.0)
                .unwrap()
                .flatten()
                .filter(|e| e.file_name().to_string_lossy().contains("corrupt"))
                .count()
        }
    }

    impl Drop for Temp {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn sample(name: &str) -> Domain {
        Domain {
            name: name.into(),
            result: Some(LookupResult {
                registration: Registration::Registered,
                expires: Some(1_900_000_000),
                lock: TransferLock::Unlocked,
                registrar: Some("\u{dc}ml\u{e4}ut \"Inc.\"\t".into()),
                registered_on: Some(1_000_000_000),
                updated_on: Some(1_500_000_000),
            }),
            last_success: Some(1),
            last_attempt: Some(2),
            last_error: Some("Error\n\u{e7}\u{11f}".into()),
            announced: Some(Announced {
                expires: 1_900_000_000,
                step: 7,
            }),
        }
    }

    #[test]
    fn round_trip() {
        let t = Temp::new("round");
        assert_eq!(load(&t.0).unwrap(), Data::default());
        assert_eq!(data_stamp(&t.0), None);
        let mut want = Data::default();
        want.settings.background_checks = true;
        want.settings.close_to_tray = false;
        want.settings.reminders = false;
        want.settings.check_hours = 72;
        want.settings.language = Language::Turkish;
        want.settings.sort = SortOrder::RegisteredNewest;
        want.domains = vec![sample("example.com")];
        want.release = Some(Release {
            version: "1.2.3".into(),
            checked: 5,
        });
        update(&t.0, |d| *d = want.clone()).unwrap();
        assert_eq!(load(&t.0).unwrap(), want);
        assert!(data_stamp(&t.0).is_some());
    }

    #[test]
    fn missing_fields_default() {
        let t = Temp::new("defaults");
        std::fs::write(
            t.0.join(FILE),
            "\u{feff}{\"extra\":1,\"settings\":{},\"domains\":[{\"name\":\"a.com\"}]}",
        )
        .unwrap();
        let data = load(&t.0).unwrap();
        assert!(data.settings.close_to_tray);
        assert!(data.settings.reminders);
        // Files written without the field, or with an unknown value.
        assert_eq!(data.settings.language, Language::System);
        for (stored, want) in [
            (r#""en""#, Language::English),
            (r#""tr""#, Language::Turkish),
            (r#""system""#, Language::System),
            (r#""de""#, Language::System),
            ("7", Language::System),
        ] {
            let text = format!(r#"{{"settings":{{"language":{stored}}}}}"#);
            std::fs::write(t.0.join(FILE), text).unwrap();
            let got = load(&t.0).unwrap().settings.language;
            assert_eq!(got, want, "{stored}");
        }
        assert_eq!(data.domains[0].result, None);
    }

    #[test]
    fn a_file_with_a_day_count_keeps_the_list_and_the_other_settings() {
        let t = Temp::new("daycount");
        std::fs::write(
            t.0.join(FILE),
            r#"{"version":1,"settings":{"background_checks":true,"start_with_windows":true,
            "close_to_tray":false,"notify_days":200,"check_hours":72,"language":"tr",
            "theme":"dark","sort":"expiry_latest"},"domains":[{"name":"a.com","result":
            {"registration":"registered","expires":1900000000,"lock":"locked","registrar":"R",
            "registered_on":1,"updated_on":2},"last_success":3,"last_attempt":4,
            "last_error":null,"notified_expiry":1900000000},{"name":"b.com"}]}"#,
        )
        .unwrap();
        let old = load(&t.0).unwrap();
        let s = &old.settings;
        assert!(s.background_checks && s.start_with_windows && !s.close_to_tray && s.reminders);
        assert_eq!((s.check_hours, s.language), (72, Language::Turkish));
        assert_eq!((s.theme, s.sort), (Theme::Dark, SortOrder::ExpiryLatest));
        assert_eq!(old.domains.len(), 2);
        assert_eq!(old.domains[0].last_success, Some(3));
        assert_eq!(old.domains[0].announced, None);
        assert_eq!(old.release, None);
        // The old fields are gone after the next write; nothing else is.
        update(&t.0, |d| d.settings.reminders = false).unwrap();
        let text = std::fs::read_to_string(t.0.join(FILE)).unwrap();
        assert!(!text.contains("notif"), "{text}");
        let new = load(&t.0).unwrap();
        assert_eq!(new.domains, old.domains);
        assert!(text.contains("\"version\":1"), "{text}");
    }

    #[test]
    fn a_remembered_version_must_be_a_version() {
        let t = Temp::new("release");
        for (stored, want) in [
            (r#""0.3.0""#, Some("0.3.0")),
            (r#""v0.3.0""#, None),
            (r#""0.3.0/../x""#, None),
            (r#""""#, None),
            ("3", None),
            ("null", None),
        ] {
            let text = format!(r#"{{"latest_version":{stored},"latest_checked":7}}"#);
            std::fs::write(t.0.join(FILE), text).unwrap();
            let got = load(&t.0).unwrap().release;
            assert_eq!(got.as_ref().map(|r| r.version.as_str()), want, "{stored}");
        }
    }

    #[test]
    fn sort_order_and_registration_date_storage() {
        let t = Temp::new("sort");
        for order in [
            SortOrder::RegisteredOldest,
            SortOrder::RegisteredNewest,
            SortOrder::ExpiryEarliest,
            SortOrder::ExpiryLatest,
        ] {
            update(&t.0, |d| {
                d.settings.background_checks = !d.settings.background_checks;
                d.settings.sort = order;
            })
            .unwrap();
            assert_eq!(load(&t.0).unwrap().settings.sort, order);
        }
        // Missing or unknown values fall back to the defaults.
        for text in [
            r#"{"domains":[{"name":"a.com","result":{}}]}"#,
            r#"{"settings":{"sort":"size"},"domains":[{"name":"a.com","result":{}}]}"#,
        ] {
            std::fs::write(t.0.join(FILE), text).unwrap();
            let data = load(&t.0).unwrap();
            assert_eq!(data.settings.sort, SortOrder::ExpiryEarliest);
            let result = data.domains[0].result.as_ref().unwrap();
            assert_eq!((result.registered_on, result.updated_on), (None, None));
        }
    }

    #[test]
    fn theme_is_stored_as_a_stable_string() {
        let t = Temp::new("theme");
        for (theme, stored) in [(Theme::Dark, "dark"), (Theme::Light, "light")] {
            update(&t.0, |d| d.settings.theme = theme).unwrap();
            assert_eq!(load(&t.0).unwrap().settings.theme, theme);
            let text = std::fs::read_to_string(t.0.join(FILE)).unwrap();
            assert!(text.contains(&format!(r#""theme":"{stored}""#)), "{text}");
        }
        std::fs::write(t.0.join(FILE), r#"{"settings":{"theme":"blue"}}"#).unwrap();
        assert_eq!(load(&t.0).unwrap().settings.theme, Theme::System);
    }

    #[test]
    fn check_hours_allows_only_listed_values() {
        let t = Temp::new("hours");
        for hours in CHECK_HOURS {
            update(&t.0, |d| {
                d.settings.background_checks = !d.settings.background_checks;
                d.settings.check_hours = hours;
            })
            .unwrap();
            assert_eq!(load(&t.0).unwrap().settings.check_hours, hours);
        }
        for bad in [0, 1, 25, 169, u32::MAX] {
            update(&t.0, |d| {
                d.settings.background_checks = !d.settings.background_checks;
                d.settings.check_hours = bad;
            })
            .unwrap();
            assert_eq!(load(&t.0).unwrap().settings.check_hours, 24, "{bad}");
        }
        for stored in [
            "",
            r#""check_hours":0"#,
            r#""check_hours":-6"#,
            r#""check_hours":"6""#,
            r#""check_hours":6.5"#,
        ] {
            let text = format!(r#"{{"settings":{{{stored}}}}}"#);
            std::fs::write(t.0.join(FILE), text).unwrap();
            assert_eq!(load(&t.0).unwrap().settings.check_hours, 24, "{stored}");
        }
    }

    #[test]
    fn corrupt_is_kept_and_never_overwritten() {
        for (i, bad) in [
            "{\"domains\":[",
            "[]",
            "{\"domains\":{}}",
            "{\"domains\":[{}]}",
            "",
        ]
        .iter()
        .enumerate()
        {
            let t = Temp::new(&format!("corrupt{i}"));
            std::fs::write(t.0.join(FILE), bad).unwrap();
            assert!(load(&t.0).unwrap_err().contains("data.json.corrupt-"));
            assert!(update(&t.0, |_| panic!("must not be called")).is_err());
            assert_eq!(std::fs::read_to_string(t.0.join(FILE)).unwrap(), *bad);
            assert_eq!(t.backups(), 1);
        }
    }

    #[test]
    fn newer_version_is_left_alone() {
        let t = Temp::new("newer");
        std::fs::write(t.0.join(FILE), "{\"version\":2}").unwrap();
        assert!(update(&t.0, |_| ()).is_err());
        assert_eq!(
            std::fs::read_to_string(t.0.join(FILE)).unwrap(),
            "{\"version\":2}"
        );
        assert_eq!(t.backups(), 0);
    }

    #[test]
    fn concurrent_updates() {
        let t = Temp::new("concurrent");
        std::thread::scope(|s| {
            for i in 0..8 {
                let dir = &t.0;
                s.spawn(move || {
                    for j in 0..10 {
                        update(dir, |d| d.domains.push(sample(&format!("d{i}-{j}.com")))).unwrap();
                        load(dir).unwrap();
                    }
                });
            }
        });
        assert_eq!(load(&t.0).unwrap().domains.len(), 80);
        assert_eq!(std::fs::read_dir(&t.0).unwrap().count(), 1);
    }

    #[test]
    fn delete_folder_removes_everything_but_not_link_targets() {
        let t = Temp::new("folder");
        let dir = t.0.join(FOLDER);
        let outside = t.0.join("outside");
        std::fs::create_dir_all(dir.join("sub")).unwrap();
        std::fs::create_dir_all(&outside).unwrap();
        for f in [
            dir.join(FILE),
            dir.join("sub/foreign.txt"),
            outside.join("keep.txt"),
        ] {
            std::fs::write(f, "x").unwrap();
        }
        // A junction needs no administrator rights.
        let made = std::process::Command::new("cmd")
            .args(["/C", "mklink", "/J"])
            .arg(dir.join("link"))
            .arg(&outside)
            .output()
            .unwrap();
        assert!(made.status.success());
        delete_folder(&dir).unwrap();
        assert!(!dir.exists());
        assert!(outside.join("keep.txt").exists());
        delete_folder(&dir).unwrap();
        write_cache(&dir, RDAP_CACHE, b"{}");
        assert!(!dir.exists());
    }

    #[test]
    fn delete_folder_refuses_other_paths() {
        let t = Temp::new("refuse");
        std::fs::write(t.0.join("keep.txt"), "x").unwrap();
        for bad in [t.0.clone(), PathBuf::from(FOLDER), PathBuf::new()] {
            assert!(delete_folder(&bad).is_err(), "{bad:?}");
        }
        assert!(t.0.join("keep.txt").exists());
    }

    #[test]
    fn delete_removes_only_our_files() {
        let t = Temp::new("delete");
        let ours = [
            FILE,
            "data.json.12-0.tmp",
            "data.json.corrupt-1800000000",
            RDAP_CACHE,
            "rdap-dns.json.7-3.tmp",
            WHOIS_CACHE,
        ];
        let others = [
            "notes.txt",
            "data.json.backup",
            "data.json.corrupt-manual",
            "data.json.a-b.tmp",
        ];
        for f in ours.iter().chain(&others) {
            std::fs::write(t.0.join(f), "x").unwrap();
        }
        // A folder with a matching name, and its content, is kept.
        let sub = t.0.join("data.json.corrupt-1");
        std::fs::create_dir(&sub).unwrap();
        std::fs::write(sub.join(FILE), "x").unwrap();
        delete_known(&t.0).unwrap();
        for f in ours {
            assert!(!t.0.join(f).exists(), "{f}");
        }
        for f in others {
            assert!(t.0.join(f).exists(), "{f}");
        }
        assert!(sub.join(FILE).exists());
    }

    #[test]
    fn delete_removes_empty_folder_and_it_stays_gone() {
        let t = Temp::new("gone");
        update(&t.0, |d| d.domains.push(sample("a.com"))).unwrap();
        write_cache(&t.0, RDAP_CACHE, b"{}");
        assert!(t.0.join(RDAP_CACHE).exists());
        delete_known(&t.0).unwrap();
        assert!(!t.0.exists());
        delete_known(&t.0).unwrap();
        // A lookup ending after deletion: neither a cache write nor a no-op update revives the folder.
        write_cache(&t.0, WHOIS_CACHE, b"[]");
        update(&t.0, |d| d.domains.retain(|x| x.name != "a.com")).unwrap();
        load(&t.0).unwrap();
        assert!(!t.0.exists());
    }
}

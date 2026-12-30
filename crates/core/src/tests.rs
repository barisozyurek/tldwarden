use super::*;

const DAY: i64 = 86_400;

fn result(registration: Registration, expires: Option<Timestamp>) -> LookupResult {
    LookupResult {
        registration,
        expires,
        lock: TransferLock::Unknown,
        registrar: None,
        registered_on: None,
        updated_on: None,
    }
}

fn domain(name: &str) -> Domain {
    Domain {
        name: name.into(),
        result: None,
        last_success: None,
        last_attempt: None,
        last_error: None,
        announced: None,
    }
}

/// Noon UTC: the day boundary does not depend on the time zone.
const NOON: Timestamp = 20_800 * DAY + DAY / 2;

fn expiring(name: &str, registration: Registration, days: i64) -> Domain {
    Domain {
        result: Some(result(registration, Some(NOON + days * DAY))),
        ..domain(name)
    }
}

fn one(days: i64) -> Data {
    Data {
        domains: vec![expiring("a.com", Registration::Registered, days)],
        ..Data::default()
    }
}

/// The steps given when looking at `data` that many days after `NOON`.
fn look(data: &mut Data, day: i64) -> Vec<u32> {
    let alerts = pending_alerts(data, NOON + day * DAY);
    mark_announced(data, &alerts);
    alerts.iter().map(|a| a.step).collect()
}

#[test]
fn step_boundaries() {
    for (days, step) in [
        (91, None),
        (90, Some(90)),
        (61, Some(90)),
        (60, Some(60)),
        (31, Some(60)),
        (30, Some(30)),
        (15, Some(30)),
        (14, Some(14)),
        (8, Some(14)),
        (7, Some(7)),
        (4, Some(7)),
        (3, Some(3)),
        (2, Some(3)),
        (1, Some(1)),
        (0, Some(0)),
        (-1, Some(0)),
    ] {
        assert_eq!(current_step(days), step, "{days}");
        let got: Vec<_> = pending_alerts(&one(days), NOON)
            .iter()
            .map(|a| a.step)
            .collect();
        assert_eq!(got, Vec::from_iter(step), "{days}");
    }
}

#[test]
fn each_step_is_given_once() {
    let mut data = one(100);
    let given: Vec<_> = (0..105).flat_map(|day| look(&mut data, day)).collect();
    assert_eq!(given, [90, 60, 30, 14, 7, 3, 1, 0]);
}

#[test]
fn missed_steps_give_one_reminder() {
    let mut data = one(40);
    assert_eq!(look(&mut data, 11), [30]);
    // Nothing ran for a fortnight.
    assert_eq!(look(&mut data, 35), [7]);
    assert!(look(&mut data, 35).is_empty());
    // Added with little time left.
    assert_eq!(look(&mut one(5), 0), [7]);
}

#[test]
fn a_renewed_name_starts_over() {
    let mut data = one(2);
    assert_eq!(look(&mut data, 0), [3]);
    data.domains[0].result = Some(result(Registration::Registered, Some(NOON + 20 * DAY)));
    assert_eq!(look(&mut data, 0), [30]);
}

#[test]
fn a_reminder_that_did_not_show_stays_pending() {
    let data = one(7);
    let alerts = pending_alerts(&data, NOON);
    // Not marked, so it is there again.
    assert_eq!(pending_alerts(&data, NOON), alerts);
    let mut data = data;
    data.domains[0].result = Some(result(Registration::Registered, Some(NOON + 6 * DAY)));
    // The date changed between showing and marking.
    mark_announced(&mut data, &alerts);
    assert_eq!(data.domains[0].announced, None);
}

#[test]
fn who_is_never_reminded() {
    let mut data = Data {
        domains: vec![
            expiring("free.com", Registration::Available, 1),
            domain("noresult.com"),
            Domain {
                result: Some(result(Registration::Registered, None)),
                ..domain("nodate.com")
            },
        ],
        ..Data::default()
    };
    assert!(pending_alerts(&data, NOON).is_empty());
    data = one(1);
    data.settings.reminders = false;
    assert!(pending_alerts(&data, NOON).is_empty());
}

#[test]
fn due() {
    let now = 1_800_000_000;
    let at = |name: &str, ago: i64, error: bool| Domain {
        last_attempt: Some(now - ago),
        last_error: error.then(|| "x".into()),
        ..domain(name)
    };
    let data = Data {
        domains: vec![
            domain("new.com"),
            at("fresh.com", DAY - 1, false),
            at("old.com", DAY, false),
            at("error-fresh.com", 3599, true),
            at("error-old.com", 3600, true),
            at("future.com", -DAY, false),
        ],
        ..Data::default()
    };
    assert_eq!(
        due_domains(&data, now),
        ["new.com", "old.com", "error-old.com", "future.com"]
    );
}

#[test]
fn sorting() {
    let dated = |name: &str, registered_on, expires| Domain {
        result: Some(LookupResult {
            registered_on,
            ..result(Registration::Registered, expires)
        }),
        ..domain(name)
    };
    let mut list = vec![
        domain("z-none.com"),
        dated("b.com", Some(10), Some(500)),
        dated("no-registration.com", None, Some(50)),
        dated("c.com", Some(30), Some(100)),
        dated("a.com", Some(10), Some(500)),
        dated("no-expiry.com", Some(20), None),
        dated("a-none.com", None, None),
    ];
    use SortOrder::*;
    for (order, want) in [
        (
            RegisteredOldest,
            "a b no-expiry c a-none no-registration z-none",
        ),
        (
            RegisteredNewest,
            "c no-expiry a b a-none no-registration z-none",
        ),
        (
            ExpiryEarliest,
            "no-registration c a b a-none no-expiry z-none",
        ),
        (
            ExpiryLatest,
            "a b c no-registration a-none no-expiry z-none",
        ),
    ] {
        sort_domains(&mut list, order);
        let got: Vec<_> = list
            .iter()
            .map(|d| d.name.trim_end_matches(".com"))
            .collect();
        assert_eq!(got.join(" "), want, "{order:?}");
    }
    assert_eq!(Settings::default().sort, ExpiryEarliest);
}

#[test]
fn due_follows_check_hours() {
    let now = 1_800_000_000;
    let at = |name: &str, ago: i64, error: bool| Domain {
        last_attempt: Some(now - ago),
        last_error: error.then(|| "x".into()),
        ..domain(name)
    };
    for hours in CHECK_HOURS {
        let wait = i64::from(hours) * 3600;
        let mut data = Data {
            domains: vec![
                at("fresh.com", wait - 1, false),
                at("due.com", wait, false),
                // The retry after a failure does not depend on the setting.
                at("error-fresh.com", 3599, true),
                at("error-due.com", 3600, true),
            ],
            ..Data::default()
        };
        data.settings.check_hours = hours;
        assert_eq!(
            due_domains(&data, now),
            ["due.com", "error-due.com"],
            "{hours}"
        );
    }
    assert_eq!(Settings::default().check_hours, 24);
}

#[test]
fn language_resolution() {
    // 0x041f tr-TR, 0x0409 en-US, 0x0407 de-DE.
    assert_eq!(resolve(Language::System, 0x041f), Locale::Tr);
    assert_eq!(resolve(Language::System, 0x0409), Locale::En);
    assert_eq!(resolve(Language::System, 0x0407), Locale::En);
    assert_eq!(resolve(Language::English, 0x041f), Locale::En);
    assert_eq!(resolve(Language::Turkish, 0x0409), Locale::Tr);
}

#[test]
fn record_keeps_old_and_rearms() {
    let mut d = domain("a.com");
    let good = result(Registration::Registered, Some(100));
    record(&mut d, Ok(good.clone()), 1).unwrap();
    let announced = Some(Announced {
        expires: 100,
        step: 7,
    });
    d.announced = announced;

    assert!(record(&mut d, Err("network error".into()), 2).is_err());
    assert!(record(&mut d, Ok(result(Registration::Unknown, None)), 3).is_err());
    assert_eq!(d.result, Some(good.clone()));
    assert_eq!((d.last_success, d.last_attempt), (Some(1), Some(3)));
    assert!(d.last_error.is_some());

    record(&mut d, Ok(good.clone()), 4).unwrap();
    assert_eq!((d.announced, d.last_error.clone()), (announced, None));
    record(&mut d, Ok(result(Registration::Registered, Some(200))), 5).unwrap();
    assert_eq!(d.announced, None);
}

/// Live network: `cargo test -p tldwarden-core -- --ignored --nocapture`
#[test]
#[ignore]
fn live() {
    let free = "zqxv7k3-nonexist-9f2a";
    let registered = [
        "google.com",
        "google.com.tr",
        "google.im",
        "nic.io",
        "google.me",
        "google.co",
        "google.de",
        "google.eu",
        "google.co.uk",
    ];
    let missing = ["com", "com.tr", "im", "io", "me", "co", "de", "eu", "co.uk"]
        .map(|tld| format!("{free}.{tld}"));
    let mut failures = Vec::new();
    let all = registered
        .iter()
        .map(|n| (n.to_string(), Registration::Registered))
        .chain(missing.into_iter().map(|n| (n, Registration::Available)));
    for (name, want) in all {
        let got = lookup(&name);
        match &got {
            Ok(r) => println!(
                "{name}: {:?} | registered {} | updated {} | expires {} | {:?} | {}",
                r.registration,
                r.registered_on.map_or("-".into(), format_datetime),
                r.updated_on.map_or("-".into(), format_datetime),
                r.expires.map_or("-".into(), format_datetime),
                r.lock,
                r.registrar.as_deref().unwrap_or("-")
            ),
            Err(e) => println!("{name}: ERROR {e}"),
        }
        if got.map(|r| r.registration) != Ok(want) {
            failures.push(name);
        }
        std::thread::sleep(std::time::Duration::from_secs(2));
    }
    assert!(failures.is_empty(), "{failures:?}");
}

/// Live network. Prints only sizes and headers: records may contain personal data.
#[test]
#[ignore]
fn live_full_records() {
    use RecordSource::{Rdap, Whois};
    for (name, source) in [
        ("google.com", Rdap),
        ("google.com", Whois),
        ("google.com.tr", Whois),
        ("google.im", Whois),
        ("google.dev", Rdap),
    ] {
        let r = full_record(name, source).unwrap_or_else(|e| panic!("{name} {source:?}: {e}"));
        let separators: Vec<_> = r.raw.lines().filter(|l| l.starts_with("-----")).collect();
        println!(
            "{name} {source:?}: {} | {} lines, {} bytes {separators:?}",
            r.server,
            r.raw.lines().count(),
            r.raw.len()
        );
        let outline: Vec<_> = r
            .sections
            .iter()
            .map(|s| (s.title.as_str(), s.rows.len()))
            .collect();
        println!("    {outline:?}");
        assert!(r.raw.to_lowercase().contains(name), "{name}");
        assert!(!r.raw.contains('\r') && !r.sections.is_empty(), "{name}");
        std::thread::sleep(std::time::Duration::from_secs(2));
    }
}

//! Turns an RDAP or WHOIS reply into titled rows for reading.

use crate::json::{self, Value};
use crate::locales::{RecordTexts, STATUS_CODES, texts};
use crate::{Locale, RecordSection, Registration, TransferLock, date, name, rdap, whois};

type Rows = Vec<(String, String)>;

/// Sections in display order.
struct View {
    locale: Locale,
    t: &'static RecordTexts,
    domain: Rows,
    dates: Rows,
    status: Rows,
    registrar: Rows,
    name_servers: Rows,
    dnssec: Rows,
    contacts: Vec<(String, Rows)>,
    other: Rows,
    notices: Rows,
}

/// Adds a single-line row unless it is empty or already there.
fn add(rows: &mut Rows, label: &str, value: &str) {
    let value: String = value
        .chars()
        .map(|c| if c == '\n' || c == '\t' { ' ' } else { c })
        .filter(|c| !c.is_control())
        .collect();
    let value = value.trim();
    let repeated = rows
        .iter()
        .any(|(l, v)| l == label && v.eq_ignore_ascii_case(value));
    if !value.is_empty() && !repeated {
        rows.push((label.to_string(), value.to_string()));
    }
}

impl View {
    fn new(locale: Locale) -> Self {
        Self {
            locale,
            t: &texts(locale).record,
            domain: Vec::new(),
            dates: Vec::new(),
            status: Vec::new(),
            registrar: Vec::new(),
            name_servers: Vec::new(),
            dnssec: Vec::new(),
            contacts: Vec::new(),
            other: Vec::new(),
            notices: Vec::new(),
        }
    }

    fn identity(&mut self, name: &str, state: Registration) {
        let t = self.t;
        let unicode = name::display(name);
        add(&mut self.domain, t.name, &unicode);
        if unicode != name {
            add(&mut self.domain, t.ascii_name, name);
        }
        let state = match state {
            Registration::Registered => t.state_registered,
            Registration::Available => t.state_available,
            Registration::Unknown => t.state_unknown,
        };
        add(&mut self.domain, t.state, state);
    }

    /// Readable local date; the original text if it cannot be parsed.
    fn date(&mut self, label: &str, sent: &str) {
        let value = match date::parse(sent) {
            Some(at) if sent.contains(':') => date::format_datetime_in(at, self.locale),
            Some(at) => date::format_date_in(at, self.locale),
            None => sent.to_string(),
        };
        add(&mut self.dates, label, &value);
    }

    /// The transfer lock as a plain row ahead of the status codes.
    fn lock(&mut self, lock: TransferLock) {
        let value = match lock {
            TransferLock::Locked => self.t.locked,
            TransferLock::Unlocked => self.t.not_locked,
            TransferLock::Unknown => self.t.state_unknown,
        };
        add(&mut self.status, self.t.transfer_lock, value);
    }

    /// A status code with its explanation, if it is a common one.
    fn status_code(&mut self, code: &str) {
        let compact: String = code
            .chars()
            .filter(char::is_ascii_alphabetic)
            .collect::<String>()
            .to_ascii_lowercase();
        let explanation = STATUS_CODES
            .iter()
            .position(|c| *c == compact)
            .map_or("", |i| self.t.statuses[i]);
        // The registry and the registrar spell the same code alike; keep one.
        if !self
            .status
            .iter()
            .any(|(c, _)| c.eq_ignore_ascii_case(code))
        {
            self.status
                .push((code.to_string(), explanation.to_string()));
        }
    }

    fn contact(&mut self, role: &str) -> &mut Rows {
        let at = match self.contacts.iter().position(|(r, _)| r == role) {
            Some(at) => at,
            None => {
                self.contacts.push((role.to_string(), Vec::new()));
                self.contacts.len() - 1
            }
        };
        &mut self.contacts[at].1
    }

    /// Adds the rows of the registrar's reply. A label the registry already used gets a mark,
    /// unless the value is the same, which then appears once.
    fn merge(&mut self, registrar: View) {
        let t = self.t;
        merge_rows(&mut self.domain, registrar.domain, t);
        merge_rows(&mut self.dates, registrar.dates, t);
        merge_rows(&mut self.status, registrar.status, t);
        merge_rows(&mut self.registrar, registrar.registrar, t);
        merge_rows(&mut self.name_servers, registrar.name_servers, t);
        merge_rows(&mut self.dnssec, registrar.dnssec, t);
        for (role, rows) in registrar.contacts {
            merge_rows(self.contact(&role), rows, t);
        }
        merge_rows(&mut self.other, registrar.other, t);
        merge_rows(&mut self.notices, registrar.notices, t);
    }

    fn finish(mut self) -> Vec<RecordSection> {
        let t = self.t;
        // Registered, updated, expires, the registry's others, then the registrar's, and the
        // database time stamps last.
        self.dates.sort_by_key(|(label, _)| date_rank(label, t));
        let mut list = vec![
            (t.domain.to_string(), self.domain),
            (t.dates.to_string(), self.dates),
            (t.status.to_string(), self.status),
            (t.registrar.to_string(), self.registrar),
            (t.name_servers.to_string(), self.name_servers),
            (t.dnssec.to_string(), self.dnssec),
        ];
        list.extend(self.contacts);
        list.push((t.other.to_string(), self.other));
        list.push((t.notices.to_string(), self.notices));
        list.into_iter()
            .filter(|(_, rows)| !rows.is_empty())
            .map(|(title, rows)| RecordSection { title, rows })
            .collect()
    }
}

/// Equal apart from case, spacing and punctuation ("Example Inc." and "Example, Inc.").
fn same_value(a: &str, b: &str) -> bool {
    let plain = |s: &str| {
        s.chars()
            .filter(|c| c.is_alphanumeric())
            .flat_map(char::to_lowercase)
            .collect::<String>()
    };
    plain(a) == plain(b)
}

fn marked(label: &str, t: &RecordTexts) -> String {
    format!("{label} ({})", t.from_registrar)
}

fn merge_rows(rows: &mut Rows, registrar: Rows, t: &RecordTexts) {
    let registry = rows.len();
    // A registrar may give its own expiry date and a differing copy of the registry's.
    let own_expiry = registrar.iter().any(|(l, _)| l == t.registrar_expires);
    for (label, value) in registrar {
        let copy = own_expiry && label == t.expires;
        let marked_label = if copy {
            t.registry_expires_per_registrar.to_string()
        } else if label == t.registrar {
            t.registrar_own_reply.to_string()
        } else {
            marked(&label, t)
        };
        // Either expiry date often only repeats the other.
        let other_name = if label == t.registrar_expires {
            Some(t.expires)
        } else {
            (label == t.expires).then_some(t.registrar_expires)
        };
        let names = |l: &str| {
            l.eq_ignore_ascii_case(&label)
                || l == marked_label
                || other_name.is_some_and(|other| l == other)
        };
        if rows.iter().any(|(l, v)| names(l) && same_value(v, &value)) {
            continue;
        }
        let repeated = rows[..registry]
            .iter()
            .any(|(l, _)| l.eq_ignore_ascii_case(&label));
        rows.push((if repeated { marked_label } else { label }, value));
    }
}

/// Where a row of the dates section goes.
fn date_rank(label: &str, t: &RecordTexts) -> (u8, u8) {
    let suffix = format!(" ({})", t.from_registrar);
    let (name, registrar) = match label.strip_suffix(&suffix) {
        _ if label == t.registrar_expires || label == t.registry_expires_per_registrar => {
            (t.expires, true)
        }
        Some(name) => (name, true),
        None => (label, false),
    };
    let kind = [t.registered, t.updated, t.expires]
        .iter()
        .position(|&known| known == name)
        .map_or(3, |at| at as u8);
    let group = if name == t.database_updated {
        2
    } else {
        u8::from(registrar)
    };
    (
        group,
        if group == 2 {
            u8::from(registrar)
        } else {
            kind
        },
    )
}

// ---- RDAP ----

pub fn rdap(name: &str, not_found: bool, body: &str, locale: Locale) -> Vec<RecordSection> {
    let v = json::parse(body);
    let is_domain = v.as_ref().is_some_and(|v| {
        text(v, "objectClassName") == Some("domain") || v.get("ldhName").is_some()
    });
    if !not_found && !is_domain {
        return Vec::new();
    }
    let mut view = View::new(locale);
    let t = view.t;
    view.identity(
        name,
        if not_found {
            Registration::Available
        } else {
            Registration::Registered
        },
    );
    let Some(v) = v else {
        return view.finish();
    };
    if not_found {
        let title = text(&v, "title").unwrap_or(t.notice);
        add(&mut view.notices, title, &joined(&v, "description"));
    }
    add(
        &mut view.domain,
        t.registry_id,
        text(&v, "handle").unwrap_or(""),
    );
    for event in list(&v, "events") {
        let (Some(action), Some(when)) = (text(event, "eventAction"), text(event, "eventDate"))
        else {
            continue;
        };
        let label = match action {
            "registration" => t.registered,
            "last changed" => t.updated,
            "expiration" => t.expires,
            "registrar expiration" => t.registrar_expires,
            "transfer" => t.transferred,
            "last update of RDAP database" => t.database_updated,
            other => other,
        };
        view.date(label, when);
    }
    if !not_found {
        view.lock(rdap::parse(body).map_or(TransferLock::Unknown, |r| r.lock));
    }
    for code in list(&v, "status").iter().filter_map(Value::str) {
        view.status_code(code);
    }
    for entity in list(&v, "entities") {
        rdap_entity(&mut view, entity, 0);
    }
    for server in list(&v, "nameservers") {
        add(
            &mut view.name_servers,
            t.name_server,
            text(server, "ldhName").unwrap_or(""),
        );
    }
    if let Some(secure) = v.get("secureDNS") {
        if let Some(signed) = secure.get("delegationSigned").and_then(Value::bool) {
            let state = if signed { t.signed } else { t.unsigned };
            add(&mut view.dnssec, t.dnssec, state);
        }
        for ds in list(secure, "dsData") {
            let fields = ["keyTag", "algorithm", "digestType", "digest"].map(|key| {
                let value = ds.get(key);
                let number = value.and_then(Value::int).map(|n| n.to_string());
                number.unwrap_or_else(|| value.and_then(Value::str).unwrap_or("").to_string())
            });
            add(&mut view.dnssec, t.ds_record, &fields.join(" "));
        }
    }
    for key in ["remarks", "notices"] {
        for notice in list(&v, key) {
            let title = text(notice, "title").unwrap_or(t.notice);
            add(&mut view.notices, title, &joined(notice, "description"));
        }
    }
    view.finish()
}

fn text<'a>(v: &'a Value, key: &str) -> Option<&'a str> {
    v.get(key)?.str()
}

fn list<'a>(v: &'a Value, key: &str) -> &'a [Value] {
    v.get(key).and_then(Value::arr).unwrap_or(&[])
}

fn joined(v: &Value, key: &str) -> String {
    let parts: Vec<&str> = list(v, key).iter().filter_map(Value::str).collect();
    parts.join(" ")
}

/// A vCard value: text, or an array of components (addresses).
fn vcard_text(v: &Value) -> String {
    match v {
        Value::Str(s) => s.trim().to_string(),
        Value::Arr(parts) => {
            let parts: Vec<String> = parts.iter().map(vcard_text).collect();
            let used: Vec<&str> = parts
                .iter()
                .map(String::as_str)
                .filter(|p| !p.is_empty())
                .collect();
            used.join(", ")
        }
        _ => String::new(),
    }
}

/// (property, value) pairs of an entity's vCard.
fn vcard<'a>(entity: &'a Value, t: &'static RecordTexts) -> Vec<(&'a str, &'static str, String)> {
    let fields = entity
        .get("vcardArray")
        .and_then(Value::arr)
        .and_then(|a| a.get(1))
        .and_then(Value::arr)
        .unwrap_or(&[]);
    fields
        .iter()
        .filter_map(Value::arr)
        .filter_map(|f| {
            let property = f.first()?.str()?;
            let label = match property {
                "fn" => t.name,
                "org" => t.organization,
                "adr" => t.address,
                "tel" => t.phone,
                "email" => t.email,
                "url" | "contact-uri" => t.url,
                _ => return None,
            };
            let mut value = vcard_text(f.get(3)?);
            // Some servers put the whole address in the "label" parameter.
            if value.is_empty()
                && let Some(full) = f.get(1).and_then(|p| text(p, "label"))
            {
                value = full.replace('\n', ", ");
            }
            let value = value.strip_prefix("tel:").unwrap_or(&value).to_string();
            Some((property, label, value))
        })
        .collect()
}

fn rdap_entity(view: &mut View, entity: &Value, depth: usize) {
    if depth > 3 {
        return;
    }
    let t = view.t;
    let handle = text(entity, "handle").unwrap_or("");
    for role in list(entity, "roles").iter().filter_map(Value::str) {
        let fields = vcard(entity, t);
        if role == "registrar" {
            for (property, label, value) in &fields {
                let label = if *property == "fn" {
                    t.registrar
                } else {
                    label
                };
                add(&mut view.registrar, label, value);
            }
            for id in list(entity, "publicIds") {
                if text(id, "type").is_some_and(|k| k.contains("IANA")) {
                    let value = text(id, "identifier").unwrap_or("");
                    add(&mut view.registrar, t.iana_id, value);
                }
            }
            for link in list(entity, "links") {
                if text(link, "rel") == Some("about") {
                    add(&mut view.registrar, t.url, text(link, "href").unwrap_or(""));
                }
            }
            continue;
        }
        // The registrar's abuse contact is nested inside the registrar entity.
        if role == "abuse" && depth > 0 {
            for (property, _, value) in &fields {
                match *property {
                    "email" => add(&mut view.registrar, t.abuse_email, value),
                    "tel" => add(&mut view.registrar, t.abuse_phone, value),
                    _ => {}
                }
            }
            continue;
        }
        let title = match role {
            "registrant" => t.registrant,
            "administrative" => t.admin_contact,
            "technical" => t.technical_contact,
            "billing" => t.billing_contact,
            "abuse" => t.abuse_contact,
            "reseller" => t.reseller,
            other => other,
        };
        let rows = view.contact(title);
        for (_, label, value) in &fields {
            add(rows, label, value);
        }
        add(rows, t.id, handle);
    }
    for inner in list(entity, "entities") {
        rdap_entity(view, inner, depth + 1);
    }
}

// ---- WHOIS ----

/// Block of the plain-text formats (.tr, .im, .eu) the following lines belong to.
#[derive(Clone, Copy)]
enum Block<'a> {
    Fields,
    Contact(&'a str),
    Registrar,
    NameServers,
}

fn heading<'a>(line: &'a str, t: &'static RecordTexts) -> Option<Block<'a>> {
    let title = line.trim_end_matches(':').trim();
    Some(match title.to_ascii_lowercase().as_str() {
        "registrant" | "domain owners / registrant" => Block::Contact(t.registrant),
        "administrative contact" => Block::Contact(t.admin_contact),
        "technical contact" => Block::Contact(t.technical_contact),
        "billing contact" => Block::Contact(t.billing_contact),
        "domain managers" | "on-site(s)" => Block::Contact(title),
        "registrar" => Block::Registrar,
        "domain servers" | "name servers" => Block::NameServers,
        "additional info" | "whois server" | "domain details" => Block::Fields,
        _ => return None,
    })
}

/// Label of a field inside a contact or registrar block.
fn block_label<'a>(key: &'a str, t: &'static RecordTexts) -> &'a str {
    match key.to_ascii_lowercase().as_str() {
        "name" => t.name,
        "organization" | "organization name" => t.organization,
        "address" => t.address,
        "phone" => t.phone,
        "fax" => t.fax,
        "email" => t.email,
        "website" => t.url,
        "nic handle" => t.id,
        _ => key,
    }
}

pub fn whois(name: &str, raw: &str, locale: Locale) -> Vec<RecordSection> {
    // A thick registry's reply is followed by the registrar's, under a "---------- host" line.
    let (registry, registrar) = match raw.split_once("\n---------- ") {
        Some((registry, rest)) => (
            registry,
            rest.split_once('\n').map_or("", |(_, reply)| reply),
        ),
        None => (raw, ""),
    };
    // The registry's own part decides the state.
    let Ok(parsed) = whois::parse(name, registry) else {
        return Vec::new();
    };
    let mut view = View::new(locale);
    view.identity(name, parsed.registration);
    let identity_rows = view.domain.len();
    if parsed.registration != Registration::Available {
        view.lock(parsed.lock);
    }
    let mut recognized = whois_part(&mut view, name, registry);
    let mut second = View::new(locale);
    recognized += whois_part(&mut second, name, registrar);
    view.merge(second);

    let unreadable = parsed.registration == Registration::Unknown;
    if recognized == 0 && unreadable && view.domain.len() == identity_rows {
        return Vec::new();
    }
    view.finish()
}

/// Files the lines of one reply; returns how many fields were understood.
fn whois_part(view: &mut View, name: &str, reply: &str) -> usize {
    let t = view.t;
    let mut block = Block::Fields;
    // Set after the database stamp or a terms heading: the rest is prose.
    let mut prose = false;
    let mut paragraph = String::new();
    let mut recognized = 0;
    // A label alone on its line (.im "Address"), waiting for its value.
    let mut pending: Option<&str> = None;

    for line in reply.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            add(&mut view.notices, t.notice, &std::mem::take(&mut paragraph));
            (block, pending) = (Block::Fields, None);
            continue;
        }
        if let Some(stamp) = trimmed.strip_prefix(">>>") {
            if let Some((_, when)) = stamp.split_once(':') {
                view.date(t.database_updated, when.trim_end_matches(['<', ' ']).trim());
            }
            prose = true;
            continue;
        }
        let comment = trimmed.starts_with(['%', '#']);
        if prose || comment {
            let words = trimmed.trim_start_matches(['%', '#', ' ']);
            if words.is_empty() {
                add(&mut view.notices, t.notice, &std::mem::take(&mut paragraph));
            } else {
                paragraph.push_str(words);
                paragraph.push(' ');
            }
            continue;
        }
        let content = trimmed.trim_start_matches(['*', ' ']);
        if let Some(found) = heading(content, t) {
            (block, pending) = (found, None);
            continue;
        }
        // "Key: value"; long keys and "https://..." are sentences, not fields.
        let pair = content
            .split_once(':')
            .map(|(k, v)| (k.trim().trim_end_matches(['.', ' ', '\t']), v.trim()))
            .filter(|(k, v)| !k.is_empty() && k.len() <= 50 && !v.starts_with("//"));
        let Some((key, value)) = pair else {
            match block {
                Block::NameServers => {
                    add(
                        &mut view.name_servers,
                        t.name_server,
                        content.trim_end_matches('.'),
                    );
                    recognized += 1;
                }
                Block::Contact(role) if content.eq_ignore_ascii_case("address") => {
                    pending = Some(role);
                }
                Block::Contact(role) => {
                    let label = if pending.take().is_some() {
                        t.address
                    } else {
                        t.details
                    };
                    add(view.contact(role), label, content);
                }
                // Continuation of an indented address.
                Block::Registrar if line.starts_with('\t') => {
                    add(&mut view.registrar, t.address, content);
                }
                _ => {
                    paragraph.push_str(content);
                    paragraph.push(' ');
                }
            }
            continue;
        };
        let lower = key.to_ascii_lowercase();
        if lower == "notice" || lower == "terms of use" {
            prose = true;
            paragraph = format!("{content} ");
            continue;
        }
        if value.is_empty() || value == "-" && lower != "frozen status" {
            continue;
        }
        recognized += 1;
        match block {
            Block::Contact(role) => add(view.contact(role), block_label(key, t), value),
            Block::Registrar => {
                let label = match block_label(key, t) {
                    l if l == t.name || l == t.organization => t.registrar,
                    l => l,
                };
                add(&mut view.registrar, label, value);
            }
            _ => {
                if !whois_field(view, name, key, &lower, value) {
                    recognized -= 1;
                    add(&mut view.other, key, value);
                }
            }
        }
    }
    add(&mut view.notices, t.notice, &paragraph);
    recognized
}

/// Files a top-level "Key: value" field under its section; false if the key is unknown.
fn whois_field(view: &mut View, name: &str, key: &str, lower: &str, value: &str) -> bool {
    let t = view.t;
    match lower {
        "domain name" | "domain" => {
            let sent = value.trim_end_matches('.');
            if !sent.eq_ignore_ascii_case(name) && sent.to_lowercase() != name::display(name) {
                add(&mut view.other, key, value);
            }
        }
        "registry domain id" => add(&mut view.domain, t.registry_id, value),
        "domain status" | "status" => {
            // "clientHold https://icann.org/epp#clientHold"
            let code = value.split_whitespace().next().unwrap_or(value);
            let epp =
                code.to_ascii_lowercase().contains("prohibited") || value.contains("icann.org/epp");
            view.status_code(if epp { code } else { value });
        }
        "transfer status" | "frozen status" => add(&mut view.status, key, value),
        "creation date" | "created on" | "created" | "registered on" | "registration time" => {
            view.date(t.registered, value)
        }
        "updated date" | "last updated" | "last modified" | "changed" | "modified" => {
            view.date(t.updated, value)
        }
        "registry expiry date"
        | "expiry date"
        | "expiration date"
        | "expires on"
        | "expiration time"
        | "paid-till" => view.date(t.expires, value),
        "registrar registration expiration date" => view.date(t.registrar_expires, value),
        "last update time" => view.date(t.database_updated, value),
        "registrar" => add(&mut view.registrar, t.registrar, value),
        "registrar iana id" => add(&mut view.registrar, t.iana_id, value),
        "registrar url" => add(&mut view.registrar, t.url, value),
        "registrar whois server" => add(&mut view.registrar, t.whois_server, value),
        "registrar abuse contact email" => add(&mut view.registrar, t.abuse_email, value),
        "registrar abuse contact phone" => add(&mut view.registrar, t.abuse_phone, value),
        "name server" | "nserver" | "nameserver" => add(
            &mut view.name_servers,
            t.name_server,
            value.trim_end_matches('.'),
        ),
        "dnssec" => {
            let state = match value.to_ascii_lowercase().as_str() {
                "unsigned" => t.unsigned,
                "signed" | "signeddelegation" => t.signed,
                _ => value,
            };
            add(&mut view.dnssec, t.dnssec, state);
        }
        "dnssec ds data" => add(&mut view.dnssec, t.ds_record, value),
        // Further registrar and name server details keep the wording of the reply.
        _ if lower.starts_with("registrar ") => add(&mut view.registrar, key, value),
        _ if lower.starts_with("name server ") => add(&mut view.name_servers, key, value),
        _ => return contact_field(view, key, lower, value),
    }
    true
}

/// ICANN style "Registrant Organization", "Admin Email", "Registry Tech ID".
fn contact_field(view: &mut View, key: &str, lower: &str, value: &str) -> bool {
    let t = view.t;
    let (lower_rest, registry_id) = match lower.strip_prefix("registry ") {
        Some(rest) => (rest, true),
        None => (lower, false),
    };
    let Some((role, field)) = lower_rest.split_once(' ') else {
        return false;
    };
    let role = match role {
        "registrant" => t.registrant,
        "admin" => t.admin_contact,
        "tech" => t.technical_contact,
        "billing" => t.billing_contact,
        _ => return false,
    };
    let label = match field {
        "id" if registry_id => t.id,
        "name" => t.name,
        "organization" => t.organization,
        "phone" => t.phone,
        "fax" => t.fax,
        "email" => t.email,
        // Street, city, country and the like keep the wording of the reply.
        _ => key,
    };
    add(view.contact(role), label, value);
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rows<'a>(sections: &'a [RecordSection], title: &str) -> Vec<(&'a str, &'a str)> {
        sections
            .iter()
            .filter(|s| s.title == title)
            .flat_map(|s| &s.rows)
            .map(|(l, v)| (l.as_str(), v.as_str()))
            .collect()
    }

    fn titles(sections: &[RecordSection]) -> Vec<&str> {
        sections.iter().map(|s| s.title.as_str()).collect()
    }

    #[test]
    fn rdap_record() {
        let body = include_str!("../tests/fixtures/rdap_google_com.json");
        let s = rdap("google.com", false, body, Locale::En);
        assert_eq!(
            titles(&s)[..4],
            ["Domain", "Dates", "Status", "Registrar"],
            "{s:#?}"
        );
        assert!(rows(&s, "Domain").contains(&("State", "Registered")));
        let dates = rows(&s, "Dates");
        assert!(
            dates
                .iter()
                .any(|(l, v)| *l == "Expires" && v.starts_with("14 September 2028 "))
        );
        assert!(dates.iter().any(|(l, _)| *l == "Registered"));
        assert!(rows(&s, "Status").contains(&(
            "client transfer prohibited",
            "The registrar blocks transfers."
        )));
        assert!(rows(&s, "Registrar").contains(&("Registrar", "MarkMonitor Inc.")));
    }

    #[test]
    fn transfer_lock_is_a_plain_status_row() {
        let lock = |sections: &[RecordSection]| {
            let found = sections.iter().flat_map(|s| &s.rows);
            found
                .filter(|(label, _)| label == "Transfer lock")
                .map(|(_, value)| value.clone())
                .collect::<Vec<_>>()
        };
        let reply =
            |status: &str| format!(r#"{{"objectClassName":"domain","ldhName":"a.com"{status}}}"#);
        for (status, value) in [
            (r#","status":["client transfer prohibited"]"#, "Locked"),
            (r#","status":["active"]"#, "Not locked"),
            ("", "Unknown"),
        ] {
            assert_eq!(
                lock(&rdap("a.com", false, &reply(status), Locale::En)),
                [value]
            );
        }
        assert!(lock(&rdap("a.com", true, "", Locale::En)).is_empty());
        let tr = "** Domain Name: a.com.tr\nTransfer Status: The domain is LOCKED to transfer.\n";
        assert_eq!(lock(&whois("a.com.tr", tr, Locale::En)), ["Locked"]);
    }

    #[test]
    fn rdap_contacts_and_extras() {
        let body = r#"{"objectClassName":"domain","events":[{"eventAction":"locked","eventDate":"soon"}],
            "entities":[{"roles":["registrar"],"publicIds":[{"type":"IANA Registrar ID","identifier":"9"}],
              "entities":[{"roles":["abuse"],"vcardArray":["vcard",[["tel",{},"uri","tel:+1.555"],["email",{},"text","a@b.example"]]]}]},
              {"roles":["registrant"],"handle":"H1","vcardArray":["vcard",[["fn",{},"text","Org"],["adr",{},"text",["","","1 St","City","","",""]]]]}],
            "nameservers":[{"ldhName":"ns1.a.com"}],
            "secureDNS":{"delegationSigned":true,"dsData":[{"keyTag":1,"algorithm":8,"digestType":2,"digest":"AB"}]},
            "notices":[{"title":"Terms","description":["one","two\u0007"]}]}"#;
        let s = rdap("a.com", false, body, Locale::En);
        assert_eq!(rows(&s, "Dates"), [("locked", "soon")]);
        assert_eq!(
            rows(&s, "Registrar"),
            [
                ("IANA ID", "9"),
                ("Abuse phone", "+1.555"),
                ("Abuse e-mail", "a@b.example")
            ]
        );
        assert_eq!(
            rows(&s, "Registrant"),
            [("Name", "Org"), ("Address", "1 St, City"), ("ID", "H1")]
        );
        assert_eq!(rows(&s, "Name servers"), [("Name server", "ns1.a.com")]);
        assert_eq!(
            rows(&s, "DNSSEC"),
            [("DNSSEC", "Signed"), ("DS record", "1 8 2 AB")]
        );
        assert_eq!(rows(&s, "Notices"), [("Terms", "one two")]);
        assert_eq!(s.last().unwrap().title, "Notices");
    }

    #[test]
    fn rdap_not_found_and_unreadable() {
        let s = rdap("a.com", true, "", Locale::En);
        assert_eq!(
            rows(&s, "Domain"),
            [("Name", "a.com"), ("State", "Not registered")]
        );
        for body in ["", "<html>", "[]", "{}"] {
            assert!(rdap("a.com", false, body, Locale::En).is_empty(), "{body}");
        }
    }

    #[test]
    fn whois_com() {
        let s = whois(
            "google.com",
            include_str!("../tests/fixtures/whois_com.txt"),
            Locale::En,
        );
        assert!(rows(&s, "Domain").contains(&("Registry ID", "2138514_DOMAIN_COM-VRSN")));
        let labels: Vec<_> = rows(&s, "Dates").iter().map(|r| r.0).collect();
        for label in [
            "Registered",
            "Updated",
            "Expires",
            "Expires (registrar)",
            "Database updated",
        ] {
            assert!(labels.contains(&label), "{label} {labels:?}");
        }
        // Registry and registrar repeat themselves; each value appears once.
        assert_eq!(labels.iter().filter(|l| **l == "Registered").count(), 1);
        assert_eq!(rows(&s, "Status").len(), 7);
        assert_eq!(rows(&s, "Status")[0].0, "Transfer lock");
        assert_eq!(rows(&s, "Name servers").len(), 4);
        let registrar = rows(&s, "Registrar");
        assert!(registrar.contains(&("IANA ID", "292")));
        let more = whois(
            "a.com",
            "Domain Name: a.com\nRegistrar City: Town\nName Server Status: ok",
            Locale::En,
        );
        assert_eq!(rows(&more, "Registrar"), [("Registrar City", "Town")]);
        assert_eq!(rows(&more, "Name servers"), [("Name Server Status", "ok")]);
        assert!(registrar.contains(&("Registrar", "MarkMonitor Inc.")));
        assert!(registrar.contains(&("Registrar (own reply)", "Example Registrar Ltd.")));
        assert_eq!(
            rows(&s, "Registrant"),
            [
                ("Organization", "Example Organization"),
                ("Registrant Country", "US")
            ]
        );
        assert!(rows(&s, "Other").contains(&("Reseller Hint", "kept as sent")));
        assert!(
            rows(&s, "Notices")
                .iter()
                .any(|r| r.1.starts_with("NOTICE:"))
        );
    }

    #[test]
    fn thick_com_marks_what_the_registrar_repeats() {
        let raw = "\
   Domain Name: A.COM
   Updated Date: 2026-02-23T22:59:00Z
   Creation Date: 1997-09-15T04:00:00Z
   Registry Expiry Date: 2028-09-14T04:00:00Z
   Registrar: Example Inc.
   Registrar IANA ID: 292
   Name Server: NS1.A.COM
   DNSSEC: unsigned
>>> Last update of whois database: 2026-12-30T10:00:00Z <<<

---------- whois.example.com ----------

Domain Name: a.com
Updated Date: 2026-03-13T02:44:00+0000
Creation Date: 1997-09-15T04:00:00+0000
Registrar Registration Expiration Date: 2028-09-13T07:00:00+0000
Registrar: Example, Inc.
Registrar IANA ID: 292
Name Server: ns1.a.com
Name Server: ns2.a.com
DNSSEC: unsigned
>>> Last update of WHOIS database: 2026-12-30T11:00:00Z <<<
";
        let s = whois("a.com", raw, Locale::En);
        let labels = |title| rows(&s, title).iter().map(|r| r.0).collect::<Vec<_>>();
        assert_eq!(
            labels("Dates"),
            [
                "Registered",
                "Updated",
                "Expires",
                "Updated (registrar)",
                "Expires (registrar)",
                "Database updated",
                "Database updated (registrar)",
            ]
        );
        assert_eq!(labels("Registrar"), ["Registrar", "IANA ID"]);
        assert_eq!(
            labels("Name servers"),
            ["Name server", "Name server (registrar)"]
        );
        assert_eq!(labels("DNSSEC"), ["DNSSEC"]);
        assert!(!rows(&s, "Domain").iter().any(|r| r.1.contains("whois.")));

        // A registrar that also copies the registry's date, with yet another value.
        let both = raw.replace(
            "Registrar: Example, Inc.",
            "Registry Expiry Date: 2028-09-13T07:00:00+0000\nRegistrar: Example, Inc.",
        );
        let both = both.replace(
            "Expiration Date: 2028-09-13T07",
            "Expiration Date: 2028-09-14T07",
        );
        let s = whois("a.com", &both, Locale::En);
        let dates: Vec<_> = rows(&s, "Dates").iter().map(|r| r.0).collect();
        assert_eq!(
            dates[3..6],
            [
                "Updated (registrar)",
                "Expires (registrar)",
                "Registry expiry (registrar)",
            ]
        );

        // The same expiry date from both is shown once.
        let same = raw.replace("2028-09-13T07:00:00+0000", "2028-09-14T04:00:00+0000");
        let s = whois("a.com", &same, Locale::En);
        assert!(
            !rows(&s, "Dates")
                .iter()
                .any(|r| r.0 == "Expires (registrar)")
        );
    }

    #[test]
    fn whois_tr() {
        let s = whois(
            "google.com.tr",
            include_str!("../tests/fixtures/whois_tr.txt"),
            Locale::En,
        );
        assert!(rows(&s, "Domain").contains(&("State", "Registered")));
        let dates = rows(&s, "Dates");
        assert!(dates.contains(&("Registered", "23 August 2001")));
        assert!(dates.contains(&("Expires", "22 August 2027")));
        assert!(
            rows(&s, "Status").contains(&("Transfer Status", "The domain is LOCKED to transfer."))
        );
        assert!(rows(&s, "Registrar").contains(&("Registrar", "Example Registrar Ltd.")));
        assert_eq!(rows(&s, "Name servers").len(), 4);
        assert_eq!(rows(&s, "Registrant"), [("Details", "REDACTED")]);
    }

    #[test]
    fn whois_im() {
        let s = whois(
            "google.im",
            include_str!("../tests/fixtures/whois_im.txt"),
            Locale::En,
        );
        assert!(rows(&s, "Dates").iter().any(|r| r.0 == "Expires"));
        assert_eq!(
            rows(&s, "Name servers")[0],
            ("Name server", "ns1.google.com")
        );
        for role in [
            "Domain Managers",
            "Registrant",
            "Administrative contact",
            "Billing contact",
        ] {
            assert_eq!(
                rows(&s, role),
                [("Name", "Redacted"), ("Address", "Redacted")],
                "{role}"
            );
        }
        assert!(rows(&s, "Notices")[0].1.contains("GDPR"));
        assert!(rows(&s, "Other").is_empty(), "{:?}", rows(&s, "Other"));
    }

    #[test]
    fn whois_eu_not_found_and_unreadable() {
        let eu = whois(
            "google.eu",
            include_str!("../tests/fixtures/whois_eu.txt"),
            Locale::En,
        );
        assert!(rows(&eu, "Registrar").contains(&("URL", "https://www.markmonitor.com/")));
        assert_eq!(rows(&eu, "Name servers").len(), 4);
        let free = whois("a.com", "No match for \"A.COM\".\n", Locale::En);
        assert!(rows(&free, "Domain").contains(&("State", "Not registered")));
        for reply in ["Welcome to the server.", "Query limit exceeded."] {
            assert!(whois("a.com", reply, Locale::En).is_empty(), "{reply}");
        }
    }
}

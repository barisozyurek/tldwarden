//! The full WHOIS / RDAP record page. The text lives only in memory while the page is open.

use crate::locales::t;
use tldwarden_core::{self as core, FullRecord, RecordSource};

pub struct RecordPage {
    pub name: String,
    pub source: RecordSource,
    /// The reply carrying this number is the only one accepted.
    pub request: u64,
    /// `None` while loading.
    pub result: Option<Result<FullRecord, String>>,
    pub raw_chosen: bool,
    pub copied: Option<bool>,
}

impl RecordPage {
    pub fn record(&self) -> Option<&FullRecord> {
        self.result.as_ref().and_then(|r| r.as_ref().ok())
    }

    /// Raw is forced when there is nothing to format.
    pub fn shows_raw(&self) -> bool {
        self.raw_chosen || self.record().is_some_and(|r| r.sections.is_empty())
    }

    /// The text that "Copy" puts on the clipboard: what is on screen.
    pub fn shown_text(&self) -> Option<String> {
        let record = self.record()?;
        Some(if self.shows_raw() {
            windows_lines(&record.raw)
        } else {
            formatted_text(record)
        })
    }

    pub fn title(&self) -> String {
        (t().record_title)(&core::display_domain(&self.name))
    }
}

/// CRLF breaks, so that the clipboard pastes correctly everywhere.
fn windows_lines(text: &str) -> String {
    text.replace("\r\n", "\n").replace('\n', "\r\n")
}

fn formatted_text(record: &FullRecord) -> String {
    let mut text = String::new();
    for section in &record.sections {
        if !text.is_empty() {
            text.push_str("\r\n");
        }
        text.push_str(&section.title);
        text.push_str("\r\n");
        for (label, value) in &section.rows {
            text.push_str(&format!("{label}: {value}\r\n"));
        }
    }
    text
}

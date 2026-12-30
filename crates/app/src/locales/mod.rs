//! Every user-facing text of the app crate, one file per language. A new field in `Texts` is a
//! compile error until each language provides it.

mod en;
mod tr;

use tldwarden_core::Locale;

pub const APP_NAME: &str = "Tldwarden";
/// Language names are always shown in their own language.
pub const ENGLISH_NAME: &str = "English";
pub const TURKISH_NAME: &str = "T\u{fc}rk\u{e7}e";

pub fn t() -> &'static Texts {
    match tldwarden_core::locale() {
        Locale::En => &en::TEXTS,
        Locale::Tr => &tr::TEXTS,
    }
}

type Plain = &'static str;
type With = fn(&str) -> String;
type WithTwo = fn(&str, &str) -> String;

pub struct Texts {
    // Main window.
    pub refresh_all: Plain,
    pub refresh_all_tooltip: Plain,
    pub settings: Plain,
    pub back_to_list: Plain,
    pub no_match: Plain,
    pub box_name: Plain,
    pub clear: Plain,
    pub add_name: With,
    pub record_failed: Plain,
    pub close: Plain,
    pub uninstall_button: Plain,
    pub install_failed_heading: Plain,
    pub open_folder: Plain,
    pub details: Plain,
    pub files_left_heading: Plain,
    pub file_in_use: Plain,
    pub folder_left: Plain,
    pub data_left_heading: Plain,
    pub data_left: Plain,
    pub entries_left_heading: Plain,
    pub entries_left: Plain,
    pub uninstall_start_heading: Plain,
    pub nothing_removed: Plain,
    pub install_failed: Plain,
    pub runtime_missing: Plain,
    pub add: Plain,
    pub error_title: Plain,
    pub loading: Plain,
    pub list_unreadable: Plain,
    pub sort_order: Plain,
    pub sort_registered_oldest: Plain,
    pub sort_registered_newest: Plain,
    pub sort_expiry_earliest: Plain,
    pub sort_expiry_latest: Plain,

    // Full record page.
    pub record_title: With,
    pub record_server: With,
    pub selected: With,
    pub formatted: Plain,
    pub raw: Plain,
    pub copy: Plain,
    pub copied: Plain,
    pub copy_failed_clipboard: Plain,
    pub empty_hint: Plain,
    pub checking: Plain,
    pub never_checked: Plain,
    pub registered: Plain,
    pub available: Plain,
    pub unknown: Plain,
    pub confirm_remove: Plain,
    pub remove: Plain,
    pub cancel: Plain,
    pub last_checked: With,
    pub registered_label: Plain,
    pub updated_label: Plain,
    pub updated_tooltip: Plain,
    pub days_left: fn(i64) -> String,
    pub expired_ago: fn(i64) -> String,
    pub expires_today: Plain,
    pub no_expiry: Plain,
    /// Time, error.
    pub last_attempt_failed: WithTwo,
    pub refresh_label: With,
    pub confirm_remove_label: With,

    // Settings page.
    pub theme: Plain,
    pub theme_description: Plain,
    pub theme_dark: Plain,
    pub theme_light: Plain,
    pub language_description: Plain,
    pub group_general: Plain,
    pub group_appearance: Plain,
    pub group_checks: Plain,
    pub group_about: Plain,
    pub start_description: Plain,
    pub tray_description: Plain,
    pub background_description: Plain,
    pub frequency_description: Plain,
    pub version: With,
    pub up_to_date: Plain,
    pub update_available: With,
    /// Installed version.
    pub update_keeps: With,
    pub download: Plain,
    pub check_failed: Plain,
    pub settings_new: Plain,
    pub about_new: Plain,
    pub third_party_notices: Plain,
    pub developer: With,
    pub uninstall_title: Plain,
    pub refresh: Plain,
    pub full_record: Plain,
    pub more: Plain,
    pub more_label: With,
    pub settings_unreadable: Plain,
    pub language: Plain,
    pub language_system: Plain,
    pub on: Plain,
    pub off: Plain,
    pub background_checks: Plain,
    pub reminders: Plain,
    /// All steps but the smallest, and the smallest.
    pub reminders_description: WithTwo,
    pub check_frequency: Plain,
    pub every_hours: fn(u32) -> String,
    pub start_with_windows: Plain,
    pub close_to_tray: Plain,
    pub checks_stop_on_close: Plain,
    pub uninstall: Plain,
    pub uninstall_warning: Plain,

    // Tray menu and notifications.
    pub tray_open: Plain,
    pub tray_check_now: Plain,
    pub tray_exit: Plain,
    /// Domain, date.
    pub alert_expired: WithTwo,
    pub alert_today: With,
    /// Domain, days left, date.
    pub alert_in: fn(&str, i64, &str) -> String,
    /// Count, names.
    pub alert_summary: fn(usize, &str) -> String,

    // Errors.
    pub window_failed: With,
    pub open_failed: With,
    pub background_start_failed: With,
    pub autostart_failed: With,
    pub action_start_failed: With,

    // The downloaded exe: install and update.
    pub offer_heading: Plain,
    pub offer_text: Plain,
    pub offer_install: Plain,
    pub update_heading: Plain,
    /// Installed version, this version.
    pub update_text: WithTwo,
    pub update_button: Plain,
    pub newer_heading: Plain,
    /// This version, installed version.
    pub newer_text: WithTwo,
    pub newer_open: Plain,

    // Install and uninstall.
    pub shortcut_description: Plain,
    pub setup_busy: Plain,
    pub still_running: Plain,
    pub uninstall_prompt: Plain,
    pub uninstall_key_write_failed: Plain,
    pub notify_entry_failed: Plain,
    pub notification_register_failed: Plain,
    pub notification_delete_failed: Plain,
    pub startup_entry_failed: Plain,
    pub startup_approval_failed: Plain,
    pub uninstall_key_delete_failed: Plain,
    pub folder_missing: With,
    pub folder_invalid: With,
    pub link_refused: With,
    /// Path, error.
    pub file_delete_failed: WithTwo,
    pub shortcut_failed: fn(i32) -> String,
    pub shortcut_folder_failed: With,
    pub install_folder_failed: With,
    pub copy_failed: With,
    pub launch_installed_failed: With,
    pub temp_folder_failed: With,
    pub temp_copy_failed: With,
    pub install_folder_unexpected: With,
    /// Path, error.
    pub install_folder_delete_failed: WithTwo,
}

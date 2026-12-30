#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod card;
mod dialog;
mod launch;
mod locales;
mod menu;
mod notices;
mod record;
mod search;
mod setup;
mod toast;
mod tray;
mod ui;
mod win;

use locales::t;
use windows_sys::Win32::UI::Shell::SetCurrentProcessExplicitAppUserModelID;

fn main() {
    // Every mode picks the language first; unreadable data means the system language.
    let settings = tldwarden_core::load().map_or_else(|_| Default::default(), |d| d.settings);
    tldwarden_core::set_language(settings.language);
    win::set_theme(settings.theme);
    let args: Vec<String> = std::env::args().skip(1).collect();
    let has = |flag: &str| args.iter().any(|a| a == flag);
    // The same identity as the Start menu shortcut's, so that the taskbar groups them.
    let app_id = win::wide(&win::app_id());
    unsafe { SetCurrentProcessExplicitAppUserModelID(app_id.as_ptr()) };
    let quiet = has("--quiet");
    let code = match args.first().map(String::as_str) {
        // A clicked notification. What follows comes from a URL that anyone can write, so none
        // of it is looked at.
        Some("--activate") => return start(false, false),
        Some("--install") => setup::run_install(quiet),
        Some("--uninstall") => setup::run_uninstall(quiet, has("--confirmed")),
        Some("--uninstall-run") => match args.get(1).and_then(|a| a.parse().ok()) {
            Some(parent) => setup::run_uninstall_stage(parent, quiet),
            None => 2,
        },
        Some("--notice") => {
            if let [_, heading, text, details, folder, theme] = args.as_slice() {
                win::set_theme_name(theme);
                dialog::tell(heading, text, details, folder);
            }
            0
        }
        _ => return start(has("--background"), args.is_empty()),
    };
    std::process::exit(code);
}

fn start(background: bool, plain: bool) {
    // No new process while installing or uninstalling.
    if win::mutex_exists(&win::setup_mutex()) {
        return;
    }
    // Anywhere but the install folder, this exe is the installer.
    if !launch::handle(plain) {
        return;
    }
    // Tray mode never touches windows-reactor, so WinUI is not loaded.
    if background {
        tray::run();
        return;
    }
    let Some(instance) = win::Instance::acquire(&win::window_mutex()) else {
        win::focus_window_wait();
        return;
    };
    if !win::runtime_available() {
        win::offer_runtime_download();
        std::process::exit(1);
    }
    let result = ui::run();
    drop(instance);
    if let Err(error) = result {
        win::message_box(&(t().window_failed)(&error));
        std::process::exit(1);
    }
    // If the uninstaller closed the window, do not restart the tray process.
    if win::mutex_exists(&win::setup_mutex()) {
        return;
    }
    // Leave the tray process alone if the settings cannot be read.
    if let Ok(data) = tldwarden_core::load() {
        if data.settings.close_to_tray {
            win::ensure_tray();
        } else {
            win::quit_tray();
        }
    }
}

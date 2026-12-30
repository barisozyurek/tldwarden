//! `--background` mode: Win32 only. Hidden window, notification area icon and hourly check.

use crate::locales::{APP_NAME, t};
use crate::menu;
use crate::toast;
use crate::win::{self, wide};
use std::ptr::{null, null_mut};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;
use tldwarden_core::{self as core, Theme};
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::Shell::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

const WM_TRAY: u32 = WM_APP + 3;
const WM_CHECKED: u32 = WM_APP + 4;
// Not provided by windows-sys: NIN_SELECT | NINF_KEY.
const NIN_KEYSELECT: u32 = NIN_SELECT | 1;
const TIMER_HOURLY: usize = 1;
const ICON_ID: u32 = 1;
const CMD_OPEN: i32 = 1;
const CMD_CHECK: i32 = 2;
const CMD_EXIT: i32 = 3;

static CHECKING: AtomicBool = AtomicBool::new(false);
static TIMER_ON: AtomicBool = AtomicBool::new(false);
static TASKBAR_CREATED: OnceLock<u32> = OnceLock::new();
static ICON: OnceLock<usize> = OnceLock::new();

pub fn run() {
    let Some(_instance) = win::Instance::acquire(&win::tray_mutex()) else {
        return;
    };
    let class = wide(&win::tray_class());
    unsafe {
        TASKBAR_CREATED.get_or_init(|| RegisterWindowMessageW(wide("TaskbarCreated").as_ptr()));
        let instance = GetModuleHandleW(null());
        let mut window_class: WNDCLASSW = std::mem::zeroed();
        window_class.lpfnWndProc = Some(window_proc);
        window_class.hInstance = instance;
        window_class.lpszClassName = class.as_ptr();
        RegisterClassW(&window_class);
        // Not a message-only window: the TaskbarCreated broadcast goes to top-level windows.
        let window = CreateWindowExW(
            0,
            class.as_ptr(),
            class.as_ptr(),
            WS_OVERLAPPED,
            0,
            0,
            0,
            0,
            null_mut(),
            null_mut(),
            instance,
            null(),
        );
        if window.is_null() {
            return;
        }
        add_icon(window);
        apply_settings(window);
        let mut message: MSG = std::mem::zeroed();
        while GetMessageW(&mut message, null_mut(), 0, 0) > 0 {
            TranslateMessage(&message);
            DispatchMessageW(&message);
        }
    }
}

fn icon_data(window: HWND) -> NOTIFYICONDATAW {
    let mut data: NOTIFYICONDATAW = unsafe { std::mem::zeroed() };
    data.cbSize = size_of::<NOTIFYICONDATAW>() as u32;
    data.hWnd = window;
    data.uID = ICON_ID;
    data
}

/// Copies text into a fixed size, zero terminated buffer, truncating.
fn copy_text(to: &mut [u16], text: &str) {
    let room = to.len() - 1;
    let mut len = 0;
    for c in text.chars() {
        if len + c.len_utf16() > room {
            break;
        }
        len += c.encode_utf16(&mut to[len..]).len();
    }
    to[len] = 0;
}

fn add_icon(window: HWND) {
    let icon =
        *ICON.get_or_init(|| win::load_icon(unsafe { GetSystemMetrics(SM_CXSMICON) }) as usize);
    let mut data = icon_data(window);
    data.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP | NIF_SHOWTIP;
    data.uCallbackMessage = WM_TRAY;
    data.hIcon = icon as HICON;
    copy_text(&mut data.szTip, APP_NAME);
    data.Anonymous.uVersion = NOTIFYICON_VERSION_4;
    unsafe {
        if Shell_NotifyIconW(NIM_ADD, &data) != 0 {
            Shell_NotifyIconW(NIM_SETVERSION, &data);
        }
    }
}

/// Applies the language, and with background checks on sets the hourly timer and checks once;
/// with them off, neither. A change while they are on, such as turning reminders on, can make an
/// alert due: that is looked at right away, without a lookup.
fn apply_settings(window: HWND) {
    let data = core::load().ok();
    if let Some(data) = &data {
        core::set_language(data.settings.language);
    }
    menu::set_theme(data.as_ref().map_or(Theme::System, |d| d.settings.theme));
    let on = data.is_some_and(|data| data.settings.background_checks);
    let was_on = TIMER_ON.swap(on, Ordering::Relaxed);
    unsafe {
        if on && !was_on {
            // A 5 minute tolerance lets Windows coalesce wakeups.
            SetCoalescableTimer(window, TIMER_HOURLY, 3_600_000, None, 300_000);
            start_check(window, false);
        } else if on {
            show_alerts();
        } else if was_on {
            KillTimer(window, TIMER_HOURLY);
        }
    }
}

/// Looks names up one by one on a worker thread, which notifies the window and exits.
fn start_check(window: HWND, all: bool) {
    if CHECKING.swap(true, Ordering::AcqRel) {
        return;
    }
    let window = window as usize;
    let spawned = std::thread::Builder::new().spawn(move || {
        if let Ok(data) = core::load() {
            let names = if all {
                data.domains.into_iter().map(|d| d.name).collect()
            } else {
                core::due_domains(&data, core::now())
            };
            for (i, name) in names.iter().enumerate() {
                if i > 0 {
                    std::thread::sleep(Duration::from_secs(1));
                }
                // The error is stored with the record and shown in the window.
                let _ = core::refresh(name);
            }
        }
        CHECKING.store(false, Ordering::Release);
        unsafe { PostMessageW(window as HWND, WM_CHECKED, 0, 0) };
    });
    if spawned.is_err() {
        CHECKING.store(false, Ordering::Release);
    }
}

fn alert_text(alerts: &[core::Alert]) -> String {
    match alerts {
        [a] => {
            let name = core::display_domain(&a.name);
            let date = core::format_date(a.expires);
            match a.days_left {
                d if d < 0 => (t().alert_expired)(&name, &date),
                0 => (t().alert_today)(&name),
                d => (t().alert_in)(&name, d, &date),
            }
        }
        _ => {
            let names: Vec<_> = alerts
                .iter()
                .map(|a| core::display_domain(&a.name))
                .collect();
            (t().alert_summary)(alerts.len(), &names.join(", "))
        }
    }
}

fn show_alerts() {
    let Ok(data) = core::load() else {
        return;
    };
    let alerts = core::pending_alerts(&data, core::now());
    if alerts.is_empty() {
        return;
    }
    // One name per notification, or one per set of names.
    let about: Vec<_> = alerts.iter().map(|a| a.name.as_str()).collect();
    if toast::show(&alert_text(&alerts), &about.join(" ")) {
        let _ = core::update(|data| core::mark_announced(data, &alerts));
    }
}

fn open_window() {
    if !win::focus_window()
        && let Err(error) = win::spawn_self(&[])
    {
        win::message_box(&(t().open_failed)(&error));
    }
}

fn show_menu(window: HWND, anchor: POINT) {
    unsafe {
        let menu = CreatePopupMenu();
        if menu.is_null() {
            return;
        }
        let entry = |id: i32, text: &str| {
            AppendMenuW(menu, MF_STRING, id as usize, wide(text).as_ptr());
        };
        entry(CMD_OPEN, t().tray_open);
        entry(CMD_CHECK, t().tray_check_now);
        AppendMenuW(menu, MF_SEPARATOR, 0, null());
        entry(CMD_EXIT, t().tray_exit);
        SetMenuDefaultItem(menu, CMD_OPEN as u32, 0);
        let command = menu::track(window, ICON_ID, menu, anchor);
        DestroyMenu(menu);
        match command {
            CMD_OPEN => open_window(),
            CMD_CHECK => start_check(window, true),
            CMD_EXIT => {
                DestroyWindow(window);
            }
            _ => {}
        }
    }
}

/// Is this the WM_SETTINGCHANGE sent when Windows switches between light and dark?
fn colors_changed(lparam: LPARAM) -> bool {
    let name = "ImmersiveColorSet\0";
    let sent = lparam as *const u16;
    // A mismatch, including a shorter string's end, stops before reading further.
    !sent.is_null()
        && name
            .encode_utf16()
            .enumerate()
            .all(|(i, unit)| unsafe { *sent.add(i) } == unit)
}

unsafe extern "system" fn window_proc(
    window: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match message {
        WM_TRAY => match (lparam & 0xFFFF) as u32 {
            NIN_SELECT | NIN_KEYSELECT => open_window(),
            WM_CONTEXTMENU => {
                let x = i32::from((wparam & 0xFFFF) as u16 as i16);
                let y = i32::from((wparam >> 16 & 0xFFFF) as u16 as i16);
                show_menu(window, POINT { x, y });
            }
            _ => {}
        },
        WM_TIMER => start_check(window, false),
        WM_SETTINGCHANGE if colors_changed(lparam) => {
            menu::set_theme(core::load().map_or(Theme::System, |data| data.settings.theme));
        }
        WM_CHECKED => show_alerts(),
        win::WM_RELOAD => apply_settings(window),
        win::WM_QUIT_TRAY => unsafe {
            DestroyWindow(window);
        },
        WM_DESTROY => unsafe {
            Shell_NotifyIconW(NIM_DELETE, &icon_data(window));
            PostQuitMessage(0);
        },
        _ if TASKBAR_CREATED.get() == Some(&message) => add_icon(window),
        _ => return unsafe { DefWindowProcW(window, message, wparam, lparam) },
    }
    0
}

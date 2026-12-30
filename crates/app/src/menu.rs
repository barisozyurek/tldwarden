//! The tray menu: where it opens and whether it is dark.

use crate::win::wide;
use std::ptr::{null, null_mut};
use std::sync::OnceLock;
use tldwarden_core::Theme;
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::System::LibraryLoader::*;
use windows_sys::Win32::System::Registry::*;
use windows_sys::Win32::UI::Shell::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

/// The screen edge the taskbar sits on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Edge {
    Left,
    Top,
    Right,
    Bottom,
}

/// Where `TrackPopupMenuEx` puts the menu; the icon's rectangle is excluded besides.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Placement {
    pub x: i32,
    pub y: i32,
    pub flags: TRACK_POPUP_MENU_FLAGS,
}

/// Opens the menu away from the taskbar, next to the icon and inside the work area. The icon may
/// be on the taskbar (outside the work area) or in the overflow flyout (inside it).
pub fn place(icon: RECT, edge: Edge, work: RECT) -> Placement {
    let across = ((icon.left + icon.right) / 2).clamp(work.left, work.right);
    let down = ((icon.top + icon.bottom) / 2).clamp(work.top, work.bottom);
    let (x, y, flags) = match edge {
        Edge::Bottom => (
            across,
            icon.top.clamp(work.top, work.bottom),
            TPM_CENTERALIGN | TPM_BOTTOMALIGN | TPM_VERTICAL,
        ),
        Edge::Top => (
            across,
            icon.bottom.clamp(work.top, work.bottom),
            TPM_CENTERALIGN | TPM_TOPALIGN | TPM_VERTICAL,
        ),
        Edge::Left => (
            icon.right.clamp(work.left, work.right),
            down,
            TPM_LEFTALIGN | TPM_VCENTERALIGN | TPM_HORIZONTAL,
        ),
        Edge::Right => (
            icon.left.clamp(work.left, work.right),
            down,
            TPM_RIGHTALIGN | TPM_VCENTERALIGN | TPM_HORIZONTAL,
        ),
    };
    Placement { x, y, flags }
}

/// The taskbar edge of one monitor. `taskbar` is what the shell says about the primary taskbar;
/// other monitors are read from the space their work area leaves free.
pub fn edge_of(monitor: RECT, work: RECT, taskbar: Option<(Edge, RECT)>) -> Edge {
    if let Some((edge, bar)) = taskbar {
        let (x, y) = ((bar.left + bar.right) / 2, (bar.top + bar.bottom) / 2);
        if (monitor.left..monitor.right).contains(&x) && (monitor.top..monitor.bottom).contains(&y)
        {
            return edge;
        }
    }
    let free = [
        (work.left - monitor.left, Edge::Left),
        (work.top - monitor.top, Edge::Top),
        (monitor.right - work.right, Edge::Right),
        (monitor.bottom - work.bottom, Edge::Bottom),
    ];
    let widest = free.into_iter().max_by_key(|&(space, _)| space);
    match widest {
        Some((space, edge)) if space > 0 => edge,
        // Nothing reserved, as with a hidden taskbar: the other monitors usually match it.
        _ => taskbar.map_or(Edge::Bottom, |(edge, _)| edge),
    }
}

fn point_rect(x: i32, y: i32) -> RECT {
    RECT {
        left: x,
        top: y,
        right: x + 1,
        bottom: y + 1,
    }
}

/// The icon's rectangle; else the anchor the shell sent; else the cursor.
fn icon_rect(window: HWND, id: u32, anchor: POINT) -> RECT {
    let mut identifier: NOTIFYICONIDENTIFIER = unsafe { std::mem::zeroed() };
    identifier.cbSize = size_of::<NOTIFYICONIDENTIFIER>() as u32;
    identifier.hWnd = window;
    identifier.uID = id;
    let mut rect: RECT = unsafe { std::mem::zeroed() };
    if unsafe { Shell_NotifyIconGetRect(&identifier, &mut rect) } == 0 {
        return rect;
    }
    let mut point = anchor;
    if unsafe { MonitorFromPoint(point, MONITOR_DEFAULTTONULL) }.is_null() {
        unsafe { GetCursorPos(&mut point) };
    }
    point_rect(point.x, point.y)
}

fn taskbar() -> Option<(Edge, RECT)> {
    let mut data: APPBARDATA = unsafe { std::mem::zeroed() };
    data.cbSize = size_of::<APPBARDATA>() as u32;
    if unsafe { SHAppBarMessage(ABM_GETTASKBARPOS, &mut data) } == 0 {
        return None;
    }
    let edge = match data.uEdge {
        ABE_LEFT => Edge::Left,
        ABE_TOP => Edge::Top,
        ABE_RIGHT => Edge::Right,
        _ => Edge::Bottom,
    };
    Some((edge, data.rc))
}

/// Shows `menu` next to the notification icon and returns the chosen command, 0 for none.
pub fn track(window: HWND, id: u32, menu: HMENU, anchor: POINT) -> i32 {
    unsafe {
        let icon = icon_rect(window, id, anchor);
        let monitor = MonitorFromRect(&icon, MONITOR_DEFAULTTONEAREST);
        let mut info: MONITORINFO = std::mem::zeroed();
        info.cbSize = size_of::<MONITORINFO>() as u32;
        if GetMonitorInfoW(monitor, &mut info) == 0 {
            return 0;
        }
        let edge = edge_of(info.rcMonitor, info.rcWork, taskbar());
        let at = place(icon, edge, info.rcWork);
        // The owner goes to the same monitor, so that the menu gets that monitor's scaling.
        SetWindowPos(
            window,
            null_mut(),
            at.x,
            at.y,
            0,
            0,
            SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
        );
        let mut exclude: TPMPARAMS = std::mem::zeroed();
        exclude.cbSize = size_of::<TPMPARAMS>() as u32;
        exclude.rcExclude = icon;
        SetForegroundWindow(window);
        let flags = at.flags | TPM_RETURNCMD | TPM_NONOTIFY | TPM_RIGHTBUTTON;
        let command = TrackPopupMenuEx(menu, flags, at.x, at.y, window, &exclude);
        PostMessageW(window, WM_NULL, 0, 0);
        command
    }
}

// Win32 menus have no documented dark mode. Windows' own `uxtheme.dll` has two unnamed exports,
// SetPreferredAppMode (ordinal 135) and FlushMenuThemes (136), that many programs use for it.
// They are looked up at run time and only from Windows 10 1903 (build 18362) on, where ordinal 135
// has this meaning. If the build is older or an export is missing, the normal menu stays.
const FIRST_BUILD: u32 = 18362;
type SetPreferredAppMode = unsafe extern "system" fn(i32) -> i32;
type FlushMenuThemes = unsafe extern "system" fn();
type RefreshColorPolicy = unsafe extern "system" fn();

#[derive(Clone, Copy)]
struct DarkMode {
    set: SetPreferredAppMode,
    flush: FlushMenuThemes,
    refresh: Option<RefreshColorPolicy>,
}

fn windows_build() -> u32 {
    let mut text = [0u16; 16];
    let mut size = size_of_val(&text) as u32;
    let code = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            wide("SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion").as_ptr(),
            wide("CurrentBuildNumber").as_ptr(),
            RRF_RT_REG_SZ,
            null_mut(),
            text.as_mut_ptr().cast(),
            &mut size,
        )
    };
    if code != ERROR_SUCCESS {
        return 0;
    }
    let len = text.iter().position(|&c| c == 0).unwrap_or(text.len());
    String::from_utf16_lossy(&text[..len]).parse().unwrap_or(0)
}

fn dark_mode() -> Option<DarkMode> {
    static FOUND: OnceLock<Option<DarkMode>> = OnceLock::new();
    *FOUND.get_or_init(|| {
        if windows_build() < FIRST_BUILD {
            return None;
        }
        unsafe {
            let library = LoadLibraryExW(
                wide("uxtheme.dll").as_ptr(),
                null_mut(),
                LOAD_LIBRARY_SEARCH_SYSTEM32,
            );
            if library.is_null() {
                return None;
            }
            // An ordinal is passed where the name would be.
            let export =
                |ordinal: usize| GetProcAddress(library, null::<u8>().wrapping_add(ordinal));
            use std::mem::transmute;
            Some(DarkMode {
                set: transmute::<unsafe extern "system" fn() -> isize, SetPreferredAppMode>(
                    export(135)?,
                ),
                flush: transmute::<unsafe extern "system" fn() -> isize, FlushMenuThemes>(export(
                    136,
                )?),
                refresh: export(104).map(|f| {
                    transmute::<unsafe extern "system" fn() -> isize, RefreshColorPolicy>(f)
                }),
            })
        }
    })
}

/// Makes this process's menus follow the chosen theme; call again when either side changes.
pub fn set_theme(theme: Theme) {
    let Some(mode) = dark_mode() else {
        return;
    };
    // PreferredAppMode: 1 follows Windows, 2 forces dark, 3 forces light.
    let value = match theme {
        Theme::System => 1,
        Theme::Dark => 2,
        Theme::Light => 3,
    };
    unsafe {
        (mode.set)(value);
        if let Some(refresh) = mode.refresh {
            refresh();
        }
        (mode.flush)();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect(left: i32, top: i32, right: i32, bottom: i32) -> RECT {
        RECT {
            left,
            top,
            right,
            bottom,
        }
    }

    const BOTTOM: u32 = TPM_CENTERALIGN | TPM_BOTTOMALIGN | TPM_VERTICAL;

    fn check(icon: RECT, edge: Edge, work: RECT, x: i32, y: i32, flags: u32) {
        assert_eq!(place(icon, edge, work), Placement { x, y, flags });
    }

    #[test]
    fn opens_away_from_each_edge() {
        let icon = rect(1700, 1044, 1724, 1076);
        check(
            icon,
            Edge::Bottom,
            rect(0, 0, 1920, 1032),
            1712,
            1032,
            BOTTOM,
        );
        check(
            rect(1700, 8, 1724, 40),
            Edge::Top,
            rect(0, 48, 1920, 1080),
            1712,
            48,
            TPM_CENTERALIGN | TPM_TOPALIGN | TPM_VERTICAL,
        );
        check(
            rect(8, 1000, 40, 1024),
            Edge::Left,
            rect(48, 0, 1920, 1080),
            48,
            1012,
            TPM_LEFTALIGN | TPM_VCENTERALIGN | TPM_HORIZONTAL,
        );
        check(
            rect(1880, 1000, 1912, 1024),
            Edge::Right,
            rect(0, 0, 1872, 1080),
            1872,
            1012,
            TPM_RIGHTALIGN | TPM_VCENTERALIGN | TPM_HORIZONTAL,
        );
    }

    #[test]
    fn opens_above_an_icon_in_the_overflow_flyout() {
        let icon = rect(1600, 900, 1640, 940);
        check(
            icon,
            Edge::Bottom,
            rect(0, 0, 1920, 1032),
            1620,
            900,
            BOTTOM,
        );
    }

    #[test]
    fn works_left_of_and_above_the_primary_monitor() {
        let work = rect(-2560, -400, 0, 992);
        let icon = rect(-300, 1000, -260, 1040);
        check(icon, Edge::Bottom, work, -280, 992, BOTTOM);
        let monitor = rect(-2560, -400, 0, 1040);
        let primary = Some((Edge::Top, rect(0, 0, 1920, 48)));
        assert_eq!(edge_of(monitor, work, primary), Edge::Bottom);
    }

    #[test]
    fn taskbar_edge_of_a_monitor() {
        let screen = rect(0, 0, 1920, 1080);
        let bar = Some((Edge::Left, rect(0, 0, 48, 1080)));
        assert_eq!(edge_of(screen, rect(48, 0, 1920, 1080), bar), Edge::Left);
        // Hidden taskbar: nothing is reserved.
        assert_eq!(edge_of(screen, screen, bar), Edge::Left);
        assert_eq!(edge_of(screen, screen, None), Edge::Bottom);
        assert_eq!(edge_of(screen, rect(0, 0, 1872, 1080), None), Edge::Right);
        assert_eq!(edge_of(screen, rect(0, 48, 1920, 1080), None), Edge::Top);
    }
}

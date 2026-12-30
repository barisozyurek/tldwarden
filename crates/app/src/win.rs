//! Small Win32 helpers shared by both modes.

use crate::locales::{APP_NAME, t};
use std::ptr::{null, null_mut};
use std::sync::atomic::{AtomicU8, Ordering};
use std::time::Duration;
use tldwarden_core::Theme;
use windows_reactor::WindowTheme;
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Storage::Packaging::Appx::*;
use windows_sys::Win32::System::DataExchange::*;
use windows_sys::Win32::System::Memory::*;
use windows_sys::Win32::System::Registry::*;
use windows_sys::Win32::System::Threading::{CreateMutexW, OpenMutexW};
use windows_sys::Win32::UI::HiDpi::GetDpiForSystem;
use windows_sys::Win32::UI::Shell::ShellExecuteW;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

const WINDOW_CLASS: &str = "WinUIDesktopWin32WindowClass";
pub const WM_RELOAD: u32 = WM_APP + 1;
pub const WM_QUIT_TRAY: u32 = WM_APP + 2;
static ICON: &[u8] = include_bytes!("../assets/tldwarden.ico");
/// The theme chosen at start; it outlives the data, for the windows of an uninstall.
static THEME: AtomicU8 = AtomicU8::new(0);
const THEMES: [(Theme, &str); 3] = [
    (Theme::System, "system"),
    (Theme::Dark, "dark"),
    (Theme::Light, "light"),
];

pub fn set_theme(theme: Theme) {
    let index = THEMES.iter().position(|&(t, _)| t == theme).unwrap_or(0);
    THEME.store(index as u8, Ordering::Relaxed);
}

pub fn theme() -> Theme {
    THEMES[usize::from(THEME.load(Ordering::Relaxed))].0
}

/// The theme as a command line argument, and back.
pub fn theme_name() -> &'static str {
    THEMES[usize::from(THEME.load(Ordering::Relaxed))].1
}

pub fn set_theme_name(name: &str) {
    let found = THEMES.iter().find(|&&(_, n)| n == name);
    set_theme(found.map_or(Theme::System, |&(t, _)| t));
}

pub fn window_theme(theme: Theme) -> WindowTheme {
    match theme {
        Theme::System => WindowTheme::System,
        Theme::Dark => WindowTheme::Dark,
        Theme::Light => WindowTheme::Light,
    }
}

/// The largest image in the embedded icon, which is stored as PNG.
pub fn icon_png() -> &'static [u8] {
    let count = usize::from(u16::from_le_bytes([ICON[4], ICON[5]]));
    let le = |at: usize| u32::from_le_bytes([ICON[at], ICON[at + 1], ICON[at + 2], ICON[at + 3]]);
    let entry = 6 + 16 * (count - 1);
    let (len, offset) = (le(entry + 8) as usize, le(entry + 12) as usize);
    &ICON[offset..offset + len]
}

pub fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}

/// Empty normally. With `TLDWARDEN_DATA_DIR` set it is derived from that path, so that a test run
/// never finds, signals or closes the user's own instance.
fn suffix_for(data_dir: Option<&str>) -> String {
    let Some(dir) = data_dir.filter(|d| !d.is_empty()) else {
        return String::new();
    };
    // FNV-1a; paths are compared case-insensitively, as Windows does.
    let hash = dir
        .to_lowercase()
        .bytes()
        .fold(0xcbf2_9ce4_8422_2325u64, |hash, byte| {
            (hash ^ u64::from(byte)).wrapping_mul(0x100_0000_01b3)
        });
    format!(".{hash:016x}")
}

/// Every name another process could find the app by goes through here.
fn named(base: &str) -> String {
    let dir = std::env::var_os("TLDWARDEN_DATA_DIR");
    let suffix = suffix_for(dir.as_ref().map(|d| d.to_string_lossy()).as_deref());
    format!("{base}{suffix}")
}

/// Held by the window process.
pub fn window_mutex() -> String {
    named("Local\\Tldwarden.Window")
}

pub fn tray_mutex() -> String {
    named("Local\\Tldwarden.Tray")
}

/// Held while installing or uninstalling.
pub fn setup_mutex() -> String {
    named("Local\\Tldwarden.Setup")
}

/// Held while the uninstall question is open.
pub fn prompt_mutex() -> String {
    named("Local\\Tldwarden.Prompt")
}

/// The identity Windows files our notifications and taskbar button under.
pub fn app_id() -> String {
    named("BarisOzyurek.Tldwarden")
}

/// The URL scheme a clicked notification opens.
pub fn url_scheme() -> String {
    named("tldwarden")
}

/// An owned COM or WinRT object, for the interfaces windows-sys does not declare.
pub struct Com(pub *mut core::ffi::c_void);

impl Com {
    /// Takes what `make` wrote to its out pointer, if it succeeded.
    pub fn create(make: impl FnOnce(*mut *mut core::ffi::c_void) -> i32) -> Option<Self> {
        let mut object = null_mut();
        let code = make(&mut object);
        (code >= 0 && !object.is_null()).then(|| Self(object))
    }

    /// # Safety
    /// `F` must be the signature of the method in that slot of this object's interface.
    pub unsafe fn method<F: Copy>(&self, slot: usize) -> F {
        unsafe {
            let table = *(self.0 as *const *const *const core::ffi::c_void);
            std::mem::transmute_copy(&*table.add(slot))
        }
    }

    pub fn query(&self, iid: &windows_sys::core::GUID) -> Option<Self> {
        type QueryInterface = unsafe extern "system" fn(
            *mut core::ffi::c_void,
            *const windows_sys::core::GUID,
            *mut *mut core::ffi::c_void,
        ) -> i32;
        // SAFETY: slot 0 of every interface.
        Self::create(|out| unsafe { self.method::<QueryInterface>(0)(self.0, iid, out) })
    }
}

impl Drop for Com {
    fn drop(&mut self) {
        type Release = unsafe extern "system" fn(*mut core::ffi::c_void) -> u32;
        // SAFETY: slot 2 of every interface; the reference is ours.
        unsafe { self.method::<Release>(2)(self.0) };
    }
}

pub fn tray_class() -> String {
    named("TldwardenTray")
}

/// The title of the windows; the main window is found by it.
pub fn window_title() -> String {
    named(APP_NAME)
}

/// Single instance through a named mutex, released on drop.
pub struct Instance(HANDLE);

impl Instance {
    pub fn acquire(name: &str) -> Option<Self> {
        let name = wide(name);
        unsafe {
            let handle = CreateMutexW(null(), 0, name.as_ptr());
            if handle.is_null() {
                return None;
            }
            let instance = Self(handle);
            (GetLastError() != ERROR_ALREADY_EXISTS).then_some(instance)
        }
    }
}

impl Drop for Instance {
    fn drop(&mut self) {
        unsafe { CloseHandle(self.0) };
    }
}

pub fn main_window() -> HWND {
    unsafe { FindWindowW(wide(WINDOW_CLASS).as_ptr(), wide(&window_title()).as_ptr()) }
}

pub fn mutex_exists(name: &str) -> bool {
    // 0x0010_0000 = SYNCHRONIZE.
    let handle = unsafe { OpenMutexW(0x0010_0000, 0, wide(name).as_ptr()) };
    if handle.is_null() {
        return false;
    }
    unsafe { CloseHandle(handle) };
    true
}

/// Restores the open window and brings it to the front.
pub fn focus_window() -> bool {
    unsafe {
        let window = main_window();
        if window.is_null() {
            return false;
        }
        if IsIconic(window) != 0 {
            ShowWindow(window, SW_RESTORE);
        }
        SetForegroundWindow(window);
        true
    }
}

/// The first instance may not have its window yet, so wait briefly.
pub fn focus_window_wait() {
    for _ in 0..50 {
        if focus_window() {
            return;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

pub fn tray_window() -> HWND {
    unsafe { FindWindowW(wide(&tray_class()).as_ptr(), null()) }
}

fn post_tray(message: u32) -> bool {
    let window = tray_window();
    !window.is_null() && unsafe { PostMessageW(window, message, 0, 0) } != 0
}

pub fn spawn_self(args: &[&str]) -> Result<(), String> {
    use std::process::{Command, Stdio};
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    Command::new(exe)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map(drop)
        .map_err(|e| e.to_string())
}

/// Tells a running tray process to reload settings, or starts one.
pub fn ensure_tray() -> Option<String> {
    if post_tray(WM_RELOAD) {
        return None;
    }
    spawn_self(&["--background"])
        .err()
        .map(|e| (t().background_start_failed)(&e))
}

pub fn reload_tray() {
    post_tray(WM_RELOAD);
}

pub fn quit_tray() {
    // Wait briefly for a just started tray process to create its window.
    for _ in 0..20 {
        if post_tray(WM_QUIT_TRAY) {
            return;
        }
        if !mutex_exists(&tray_mutex()) {
            return;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

pub fn autostart_command() -> Result<String, String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    Ok(format!("\"{}\" --background", exe.display()))
}

/// Writes (`Some`) or deletes (`None`) a value under HKCU.
pub fn set_run_value(key: &str, name: &str, command: Option<&str>) -> Result<(), String> {
    let (key, name) = (wide(key), wide(name));
    let code = unsafe {
        match command {
            Some(command) => {
                let value = wide(command);
                RegSetKeyValueW(
                    HKEY_CURRENT_USER,
                    key.as_ptr(),
                    name.as_ptr(),
                    REG_SZ,
                    value.as_ptr().cast(),
                    (value.len() * 2) as u32,
                )
            }
            None => match RegDeleteKeyValueW(HKEY_CURRENT_USER, key.as_ptr(), name.as_ptr()) {
                ERROR_FILE_NOT_FOUND => ERROR_SUCCESS,
                code => code,
            },
        }
    };
    if code == ERROR_SUCCESS {
        Ok(())
    } else {
        let error = std::io::Error::from_raw_os_error(code as i32);
        Err((t().autostart_failed)(&error.to_string()))
    }
}

/// Creates the icon closest to the requested size from the embedded `.ico`.
pub fn load_icon(size: i32) -> HICON {
    let le = |at: usize| u32::from_le_bytes([ICON[at], ICON[at + 1], ICON[at + 2], ICON[at + 3]]);
    let count = usize::from(u16::from_le_bytes([ICON[4], ICON[5]]));
    let width = |i: usize| match ICON[6 + 16 * i] {
        0 => 256,
        w => i32::from(w),
    };
    let best = (0..count)
        .filter(|&i| width(i) >= size)
        .min_by_key(|&i| width(i))
        .unwrap_or(count - 1);
    let (len, offset) = (le(6 + 16 * best + 8), le(6 + 16 * best + 12) as usize);
    unsafe { CreateIconFromResourceEx(ICON[offset..].as_ptr(), len, 1, 0x0003_0000, size, size, 0) }
}

/// Sets the title bar and taskbar icon of the window.
pub fn set_window_icon(window: *mut core::ffi::c_void) {
    unsafe {
        for (kind, metric) in [(ICON_SMALL, SM_CXSMICON), (ICON_BIG, SM_CXICON)] {
            let icon = load_icon(GetSystemMetrics(metric));
            SendMessageW(window, WM_SETICON, kind as usize, icon as isize);
        }
    }
}

/// The Windows "text size" accessibility setting as a factor (1.0 to 2.25).
pub fn text_scale() -> f64 {
    let mut percent = 100u32;
    let mut size = 4;
    unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            wide("Software\\Microsoft\\Accessibility").as_ptr(),
            wide("TextScaleFactor").as_ptr(),
            RRF_RT_REG_DWORD,
            null_mut(),
            (&raw mut percent).cast(),
            &mut size,
        )
    };
    f64::from(percent.clamp(100, 225)) / 100.0
}

/// Puts Unicode text on the clipboard; `window` becomes its owner.
pub fn set_clipboard(window: *mut core::ffi::c_void, text: &str) -> bool {
    const CF_UNICODETEXT: u32 = 13;
    let text = wide(text);
    unsafe {
        if OpenClipboard(window) == 0 {
            return false;
        }
        let mut done = false;
        let memory = GlobalAlloc(GMEM_MOVEABLE, text.len() * 2);
        if !memory.is_null() {
            let target = GlobalLock(memory).cast::<u16>();
            if !target.is_null() {
                std::ptr::copy_nonoverlapping(text.as_ptr(), target, text.len());
                GlobalUnlock(memory);
                // On success the system owns the memory.
                done = EmptyClipboard() != 0 && !SetClipboardData(CF_UNICODETEXT, memory).is_null();
            }
            if !done {
                GlobalFree(memory);
            }
        }
        CloseClipboard();
        done
    }
}

fn show_box(text: &str, style: MESSAGEBOX_STYLE) -> MESSAGEBOX_RESULT {
    let style = style | MB_SETFOREGROUND;
    unsafe {
        MessageBoxW(
            null_mut(),
            wide(text).as_ptr(),
            wide(APP_NAME).as_ptr(),
            style,
        )
    }
}

pub fn message_box(text: &str) {
    show_box(text, MB_ICONERROR);
}

/// Cancel is the default button.
pub fn confirm(text: &str) -> bool {
    show_box(text, MB_OKCANCEL | MB_DEFBUTTON2 | MB_ICONWARNING) == IDOK
}

/// The oldest Windows App Runtime that windows-reactor 0.101 accepts.
const RUNTIME_MINIMUM: [u16; 4] = [2, 6, 4, 0];
const RUNTIME_PAGE: &str = "https://learn.microsoft.com/windows/apps/windows-app-sdk/downloads";

/// Can WinUI be loaded? Asked up front, because windows-reactor shows its own English dialog.
/// `TLDWARDEN_NO_WINUI=1` pretends it cannot, for testing the fallback.
pub fn runtime_available() -> bool {
    if std::env::var_os("TLDWARDEN_NO_WINUI").is_some() {
        return false;
    }
    let version = RUNTIME_MINIMUM
        .iter()
        .fold(0u64, |packed, &part| (packed << 16) | u64::from(part));
    let mut id = null_mut();
    let result = unsafe {
        TryCreatePackageDependency(
            null_mut(),
            wide("Microsoft.WindowsAppRuntime.2_8wekyb3d8bbwe").as_ptr(),
            PACKAGE_VERSION {
                Anonymous: PACKAGE_VERSION_0 { Version: version },
            },
            PackageDependencyProcessorArchitectures_X64,
            PackageDependencyLifetimeKind_Process,
            null(),
            0,
            &mut id,
        )
    };
    if !id.is_null() {
        unsafe { HeapFree(GetProcessHeap(), 0, id.cast()) };
    }
    result >= 0
}

pub fn offer_runtime_download() {
    if show_box(t().runtime_missing, MB_YESNO | MB_ICONWARNING) == IDYES {
        open(RUNTIME_PAGE);
    }
}

/// Opens a folder or a web page with whatever Windows uses for it.
pub fn open(target: &str) {
    unsafe {
        ShellExecuteW(
            null_mut(),
            wide("open").as_ptr(),
            wide(target).as_ptr(),
            null(),
            null(),
            SW_SHOWNORMAL,
        )
    };
}

pub fn close_window(window: *mut core::ffi::c_void) {
    unsafe { PostMessageW(window.cast(), WM_CLOSE, 0, 0) };
}

/// The physical top-left position that centres a window of this client size.
pub fn centred(width: f64, height: f64) -> Option<(i32, i32)> {
    let mut area: RECT = unsafe { std::mem::zeroed() };
    let found =
        unsafe { SystemParametersInfoW(SPI_GETWORKAREA, 0, (&raw mut area).cast(), 0) } != 0;
    if !found {
        return None;
    }
    let scale = f64::from(unsafe { GetDpiForSystem() }) / 96.0;
    // Room for the title bar.
    let (width, height) = ((width * scale) as i32, ((height + 32.0) * scale) as i32);
    Some((
        area.left + (area.right - area.left - width) / 2,
        area.top + (area.bottom - area.top - height) / 2,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn run_value_roundtrip_on_test_key() {
        let key = format!("Software\\TldwardenTest-{}", std::process::id());
        let read = || unsafe {
            let mut size = 0;
            RegGetValueW(
                HKEY_CURRENT_USER,
                wide(&key).as_ptr(),
                wide(APP_NAME).as_ptr(),
                RRF_RT_REG_SZ,
                null_mut(),
                null_mut(),
                &mut size,
            )
        };
        let command = autostart_command().unwrap();
        assert!(command.starts_with('"') && command.ends_with("\" --background"));
        set_run_value(&key, APP_NAME, Some(&command)).unwrap();
        assert_eq!(read(), ERROR_SUCCESS);
        set_run_value(&key, APP_NAME, None).unwrap();
        assert_eq!(read(), ERROR_FILE_NOT_FOUND);
        set_run_value(&key, APP_NAME, None).unwrap();
        unsafe { RegDeleteKeyW(HKEY_CURRENT_USER, wide(&key).as_ptr()) };
    }

    #[test]
    fn test_data_folders_get_their_own_names() {
        assert_eq!(suffix_for(None), "");
        assert_eq!(suffix_for(Some("")), "");
        let one = suffix_for(Some("C:\\Test\\One"));
        assert_eq!(one, suffix_for(Some("c:\\test\\one")));
        assert_ne!(one, suffix_for(Some("C:\\Test\\Two")));
        assert_eq!(one.len(), 17);
    }

    #[test]
    fn embedded_icon_loads() {
        assert!(icon_png().starts_with(b"\x89PNG"));
        for size in [16, 32, 256] {
            let icon = load_icon(size);
            assert!(!icon.is_null());
            unsafe { DestroyIcon(icon) };
        }
    }
}

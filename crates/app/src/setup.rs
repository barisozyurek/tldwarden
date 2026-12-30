//! Per-user install, and an uninstall that leaves nothing behind.
//!
//! For tests, `TLDWARDEN_INSTALL_DIR`, `TLDWARDEN_START_MENU_DIR` and `TLDWARDEN_REGISTRY_ROOT`
//! (a prefix under HKCU) override the locations. Only the install and data folders are ever
//! deleted recursively. `TLDWARDEN_NO_WINUI=1` forces the native dialogs, and `--quiet` shows
//! nothing and starts nothing.

use crate::dialog;
use crate::locales::{APP_NAME, t};
use crate::toast;
use crate::win::{self, Com, wide};
use std::fs;
use std::io::ErrorKind;
use std::os::windows::fs::MetadataExt;
use std::os::windows::process::CommandExt;
use std::path::{Component, Path, PathBuf};
use std::process::Command;
use std::ptr::{null, null_mut};
use std::time::{Duration, Instant};
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::System::Com::*;
use windows_sys::Win32::System::Diagnostics::ToolHelp::*;
use windows_sys::Win32::System::Registry::*;
use windows_sys::Win32::System::Threading::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;
use windows_sys::core::{BOOL, GUID, HRESULT, PCWSTR};

const EXE: &str = "tldwarden.exe";
const STAGED: &str = "tldwarden.exe.new";
const SHORTCUT: &str = "Tldwarden.lnk";
const RUN_KEY: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Run";
const APPROVED_KEY: &str =
    "Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\StartupApproved\\Run";
const UNINSTALL_KEY: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\Tldwarden";
const NOTIFY_KEY: &str = "Control Panel\\NotifyIconSettings";
const CLASSES_KEY: &str = "Software\\Classes";
/// Where Windows itself records an app that has shown a notification.
const NOTIFICATION_KEYS: [&str; 2] = [
    "Software\\Microsoft\\Windows\\CurrentVersion\\Notifications\\Settings",
    "Software\\Microsoft\\Windows\\CurrentVersion\\PushNotifications\\Backup",
];
const ICON_IMAGE: &str = "tldwarden.png";
const CREATE_NO_WINDOW: u32 = 0x0800_0000;
/// How long a file that is still in use is retried before it is reported.
const RETRY_FOR: Duration = Duration::from_secs(12);
/// How long another copy of the installed exe gets before it is ended.
const EXIT_FOR: Duration = Duration::from_secs(5);

/// Why something could not be deleted.
struct Failure {
    /// Windows refused because the file is open somewhere.
    in_use: bool,
    text: String,
}

/// Repeats an operation with growing pauses until it works or the time is up.
fn retry(mut operation: impl FnMut() -> std::io::Result<()>) -> std::io::Result<()> {
    let start = Instant::now();
    let mut pause = Duration::from_millis(100);
    loop {
        match operation() {
            Err(e) if e.kind() != ErrorKind::NotFound && start.elapsed() < RETRY_FOR => {
                std::thread::sleep(pause);
                pause = (pause * 2).min(Duration::from_secs(1));
            }
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(()),
            result => return result,
        }
    }
}

fn in_use(error: &std::io::Error) -> bool {
    matches!(error.raw_os_error(), Some(5 | 32))
}

/// Other processes running the installed exe, such as a second uninstall window: they are given
/// a moment to exit and then ended, because they keep the file from being deleted.
fn stop_stragglers(exe: &Path) {
    let mut handles: Vec<HANDLE> = Vec::new();
    unsafe {
        let snapshot = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snapshot == INVALID_HANDLE_VALUE {
            return;
        }
        let mut entry: PROCESSENTRY32W = std::mem::zeroed();
        entry.dwSize = size_of::<PROCESSENTRY32W>() as u32;
        let mut more = Process32FirstW(snapshot, &mut entry);
        while more != 0 {
            if entry.th32ProcessID != GetCurrentProcessId() {
                let access =
                    PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE | PROCESS_TERMINATE;
                let handle = OpenProcess(access, 0, entry.th32ProcessID);
                if !handle.is_null() {
                    let mut path = [0u16; 1024];
                    let mut len = path.len() as u32;
                    let ours = QueryFullProcessImageNameW(handle, 0, path.as_mut_ptr(), &mut len)
                        != 0
                        && same_path(
                            Path::new(&String::from_utf16_lossy(&path[..len as usize])),
                            exe,
                        );
                    if ours {
                        handles.push(handle);
                    } else {
                        CloseHandle(handle);
                    }
                }
            }
            more = Process32NextW(snapshot, &mut entry);
        }
        CloseHandle(snapshot);
        let deadline = Instant::now() + EXIT_FOR;
        for handle in handles {
            let left = deadline.saturating_duration_since(Instant::now());
            if WaitForSingleObject(handle, left.as_millis() as u32) != WAIT_OBJECT_0 {
                TerminateProcess(handle, 1);
                WaitForSingleObject(handle, 5_000);
            }
            CloseHandle(handle);
        }
    }
}

fn registry_path(key: &str) -> String {
    match std::env::var("TLDWARDEN_REGISTRY_ROOT") {
        Ok(root) if !root.is_empty() => format!("{root}\\{key}"),
        _ => key.to_string(),
    }
}

fn folder(override_name: &str, base: &str, rest: &str) -> Result<PathBuf, String> {
    let path = match std::env::var_os(override_name) {
        Some(path) => PathBuf::from(path),
        None => match std::env::var_os(base) {
            Some(base) => PathBuf::from(base).join(rest),
            None => return Err((t().folder_missing)(base)),
        },
    };
    if path.is_absolute() {
        Ok(path)
    } else {
        Err((t().folder_invalid)(&path.display().to_string()))
    }
}

fn install_dir() -> Result<PathBuf, String> {
    folder(
        "TLDWARDEN_INSTALL_DIR",
        "LOCALAPPDATA",
        "Programs\\Tldwarden",
    )
}

fn shortcut_path() -> Result<PathBuf, String> {
    folder(
        "TLDWARDEN_START_MENU_DIR",
        "APPDATA",
        "Microsoft\\Windows\\Start Menu\\Programs",
    )
    .map(|dir| dir.join(SHORTCUT))
}

fn same_path(a: &Path, b: &Path) -> bool {
    a.as_os_str().eq_ignore_ascii_case(b.as_os_str())
}

/// Is the running exe in the install folder?
pub fn installed_here() -> bool {
    let (Ok(exe), Ok(dir)) = (std::env::current_exe(), install_dir()) else {
        return false;
    };
    exe.parent().is_some_and(|parent| same_path(parent, &dir))
}

/// The installed version as the uninstall entry states it, and the installed exe if it is there.
pub fn installed() -> (Option<String>, Option<PathBuf>) {
    let key = wide(&registry_path(UNINSTALL_KEY));
    let mut value = [0u16; 64];
    let mut size = size_of_val(&value) as u32;
    let code = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            key.as_ptr(),
            wide("DisplayVersion").as_ptr(),
            RRF_RT_REG_SZ,
            null_mut(),
            value.as_mut_ptr().cast(),
            &mut size,
        )
    };
    let version = (code == ERROR_SUCCESS).then(|| {
        let end = value.iter().position(|&c| c == 0).unwrap_or(value.len());
        String::from_utf16_lossy(&value[..end])
    });
    let exe = install_dir()
        .ok()
        .map(|dir| dir.join(EXE))
        .filter(|exe| exe.is_file());
    (version, exe)
}

/// Starts the installed exe.
pub fn open_installed() {
    if let (_, Some(exe)) = installed()
        && let Err(e) = Command::new(exe).spawn()
    {
        let text = (t().launch_installed_failed)(&e.to_string());
        dialog::tell(t().error_title, &text, "", "");
    }
}

pub fn set_autostart(on: bool) -> Result<(), String> {
    let command = if on {
        Some(win::autostart_command()?)
    } else {
        None
    };
    win::set_run_value(&registry_path(RUN_KEY), APP_NAME, command.as_deref())
}

/// Never delete or write through a symbolic link or junction.
fn refuse_link(path: &Path) -> Result<(), String> {
    match fs::symlink_metadata(path) {
        Ok(m) if m.file_attributes() & 0x400 != 0 => {
            Err((t().link_refused)(&path.display().to_string()))
        }
        _ => Ok(()),
    }
}

fn remove_file(path: &Path) -> Result<(), Failure> {
    let fail = |in_use: bool, text: String| Failure { in_use, text };
    refuse_link(path).map_err(|e| fail(false, e))?;
    // The exe of a process that just exited may stay locked for a moment, or be scanned.
    retry(|| fs::remove_file(path)).map_err(|e| {
        fail(
            in_use(&e),
            (t().file_delete_failed)(&path.display().to_string(), &e.to_string()),
        )
    })
}

/// Asks the window and tray processes to quit and verifies that they are gone.
fn stop_processes() -> Result<(), String> {
    let deadline = Instant::now() + Duration::from_secs(20);
    let mut processes: Vec<(u32, HANDLE)> = Vec::new();
    loop {
        for (window, message) in [
            (win::tray_window(), win::WM_QUIT_TRAY),
            (win::main_window(), WM_CLOSE),
        ] {
            if window.is_null() {
                continue;
            }
            let mut pid = 0;
            unsafe { GetWindowThreadProcessId(window, &mut pid) };
            if processes.iter().all(|(p, _)| *p != pid) {
                let handle = unsafe { OpenProcess(PROCESS_SYNCHRONIZE, 0, pid) };
                processes.push((pid, handle));
                unsafe { PostMessageW(window, message, 0, 0) };
            }
        }
        let exited = processes
            .iter()
            .all(|(_, h)| h.is_null() || unsafe { WaitForSingleObject(*h, 0) } == WAIT_OBJECT_0);
        if exited
            && !win::mutex_exists(&win::tray_mutex())
            && !win::mutex_exists(&win::window_mutex())
        {
            break;
        }
        if Instant::now() > deadline {
            return Err(t().still_running.into());
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    for (_, handle) in processes {
        if !handle.is_null() {
            unsafe { CloseHandle(handle) };
        }
    }
    if let Ok(dir) = install_dir() {
        stop_stragglers(&dir.join(EXE));
    }
    Ok(())
}

fn check(code: WIN32_ERROR, what: &str) -> Result<(), String> {
    match code {
        ERROR_SUCCESS | ERROR_FILE_NOT_FOUND => Ok(()),
        code => Err(format!(
            "{what}: {}",
            std::io::Error::from_raw_os_error(code as i32)
        )),
    }
}

fn set_value(
    key: &str,
    name: &str,
    kind: REG_VALUE_TYPE,
    data: *const u8,
    len: usize,
    what: &str,
) -> Result<(), String> {
    let code = unsafe {
        RegSetKeyValueW(
            HKEY_CURRENT_USER,
            wide(key).as_ptr(),
            wide(name).as_ptr(),
            kind,
            data.cast(),
            len as u32,
        )
    };
    check(code, what)
}

fn set_text(key: &str, name: &str, value: &str, what: &str) -> Result<(), String> {
    let value = wide(value);
    set_value(
        key,
        name,
        REG_SZ,
        value.as_ptr().cast(),
        value.len() * 2,
        what,
    )
}

fn write_uninstall_key(dir: &Path, exe: &Path) -> Result<(), String> {
    let key = registry_path(UNINSTALL_KEY);
    let exe_text = exe.display().to_string();
    for (name, value) in [
        ("DisplayName", APP_NAME.to_string()),
        ("DisplayVersion", env!("CARGO_PKG_VERSION").to_string()),
        ("Publisher", APP_NAME.to_string()),
        ("DisplayIcon", exe_text.clone()),
        ("InstallLocation", dir.display().to_string()),
        ("UninstallString", format!("\"{exe_text}\" --uninstall")),
    ] {
        set_text(&key, name, &value, t().uninstall_key_write_failed)?;
    }
    let size = fs::metadata(exe).map_or(0, |m| m.len().div_ceil(1024) as u32);
    for (name, value) in [("NoModify", 1u32), ("NoRepair", 1), ("EstimatedSize", size)] {
        set_value(
            &key,
            name,
            REG_DWORD,
            value.to_le_bytes().as_ptr(),
            4,
            t().uninstall_key_write_failed,
        )?;
    }
    Ok(())
}

fn app_key() -> String {
    format!("{CLASSES_KEY}\\AppUserModelId\\{}", win::app_id())
}

fn scheme_key() -> String {
    format!("{CLASSES_KEY}\\{}", win::url_scheme())
}

/// What a notification needs: the app's name and icon, and the URL a click opens.
fn register_notifications(dir: &Path, exe: &Path) -> Result<(), String> {
    let what = t().notification_register_failed;
    let image = dir.join(ICON_IMAGE);
    refuse_link(&image)?;
    toast::write_icon(&image).map_err(|e| format!("{what}: {e}"))?;
    let key = registry_path(&app_key());
    set_text(&key, "DisplayName", APP_NAME, what)?;
    set_text(&key, "IconUri", &image.display().to_string(), what)?;
    let key = registry_path(&scheme_key());
    set_text(&key, "", &format!("URL:{APP_NAME}"), what)?;
    set_text(&key, "URL Protocol", "", what)?;
    let command = format!("\"{}\" --activate \"%1\"", exe.display());
    set_text(&format!("{key}\\shell\\open\\command"), "", &command, what)
}

/// Removes a key with everything below it.
fn delete_key(key: &str) -> Result<(), String> {
    let key = wide(&registry_path(key));
    let what = t().notification_delete_failed;
    check(
        unsafe { RegDeleteTreeW(HKEY_CURRENT_USER, key.as_ptr()) },
        what,
    )?;
    check(
        unsafe { RegDeleteKeyW(HKEY_CURRENT_USER, key.as_ptr()) },
        what,
    )
}

/// Deletes only the notification area subkeys whose `ExecutablePath` is one of our exes.
fn remove_notify_settings(exes: &[PathBuf]) -> Result<(), String> {
    let what = t().notify_entry_failed;
    let mut root: HKEY = null_mut();
    let path = wide(&registry_path(NOTIFY_KEY));
    let code = unsafe { RegOpenKeyExW(HKEY_CURRENT_USER, path.as_ptr(), 0, KEY_READ, &mut root) };
    if code != ERROR_SUCCESS {
        return check(code, what);
    }
    let mut ours = Vec::new();
    for index in 0.. {
        let mut name = [0u16; 256];
        let mut len = name.len() as u32;
        let code = unsafe {
            RegEnumKeyExW(
                root,
                index,
                name.as_mut_ptr(),
                &mut len,
                null(),
                null_mut(),
                null_mut(),
                null_mut(),
            )
        };
        if code != ERROR_SUCCESS {
            break;
        }
        let mut value = [0u16; 1024];
        let mut size = size_of_val(&value) as u32;
        let code = unsafe {
            RegGetValueW(
                root,
                name.as_ptr(),
                wide("ExecutablePath").as_ptr(),
                RRF_RT_REG_SZ,
                null_mut(),
                value.as_mut_ptr().cast(),
                &mut size,
            )
        };
        if code == ERROR_SUCCESS {
            let end = value.iter().position(|&c| c == 0).unwrap_or(value.len());
            let value = PathBuf::from(String::from_utf16_lossy(&value[..end]));
            if exes.iter().any(|exe| same_path(exe, &value)) {
                ours.push(name);
            }
        }
    }
    let mut result = Ok(());
    for name in ours {
        let code = unsafe { RegDeleteKeyW(root, name.as_ptr()) };
        result = result.and(check(code, what));
    }
    unsafe { RegCloseKey(root) };
    result
}

// IShellLinkW and IPersistFile: windows-sys has no interfaces, so call by vtable slot.
const CLSID_SHELL_LINK: GUID = GUID::from_u128(0x00021401_0000_0000_c000_000000000046);
const IID_SHELL_LINK: GUID = GUID::from_u128(0x000214f9_0000_0000_c000_000000000046);
const IID_PERSIST_FILE: GUID = GUID::from_u128(0x0000010b_0000_0000_c000_000000000046);
type This = *mut core::ffi::c_void;
type SetString = unsafe extern "system" fn(This, PCWSTR) -> HRESULT;
type Save = unsafe extern "system" fn(This, PCWSTR, BOOL) -> HRESULT;

/// Sets `System.AppUserModel.ID` on a shell link, which Windows wants for a desktop app's
/// notifications. `IPropertyStore` and the key are as in the `windows` crate 0.101.
fn set_app_id(link: &Com) -> bool {
    #[repr(C)]
    struct Value {
        kind: u16,
        reserved: [u16; 3],
        text: *const u16,
        padding: usize,
    }
    const IID_PROPERTY_STORE: GUID = GUID::from_u128(0x886d8eeb_8cf2_4446_8d02_cdba1dbdcf99);
    const APP_ID: PROPERTYKEY = PROPERTYKEY {
        fmtid: GUID::from_u128(0x9f4c2855_9f79_4b39_a8d0_e1d42de1d5f3),
        pid: 5,
    };
    const VT_LPWSTR: u16 = 31;
    type SetValue = unsafe extern "system" fn(This, *const PROPERTYKEY, *const Value) -> HRESULT;
    type Commit = unsafe extern "system" fn(This) -> HRESULT;
    let Some(store) = link.query(&IID_PROPERTY_STORE) else {
        return false;
    };
    let id = wide(&win::app_id());
    let value = Value {
        kind: VT_LPWSTR,
        reserved: [0; 3],
        text: id.as_ptr(),
        padding: 0,
    };
    // SAFETY: SetValue = 6 and Commit = 7 of `IPropertyStore`; the store copies the value.
    unsafe {
        store.method::<SetValue>(6)(store.0, &APP_ID, &value) >= 0
            && store.method::<Commit>(7)(store.0) >= 0
    }
}

fn create_shortcut(link_path: &Path, exe: &Path, dir: &Path) -> Result<(), String> {
    let ok = |hr: HRESULT| {
        if hr >= 0 {
            Ok(())
        } else {
            Err((t().shortcut_failed)(hr))
        }
    };
    if let Some(parent) = link_path.parent() {
        fs::create_dir_all(parent).map_err(|e| (t().shortcut_folder_failed)(&e.to_string()))?;
    }
    let path = |p: &Path| wide(&p.display().to_string());
    unsafe {
        let initialized = CoInitializeEx(null(), COINIT_APARTMENTTHREADED as u32) >= 0;
        let result = (|| {
            let mut link: This = null_mut();
            ok(CoCreateInstance(
                &CLSID_SHELL_LINK,
                null_mut(),
                CLSCTX_INPROC_SERVER,
                &IID_SHELL_LINK,
                &mut link,
            ))?;
            let link = Com(link);
            // SetDescription = 7, SetWorkingDirectory = 9, SetPath = 20.
            ok(link.method::<SetString>(20)(link.0, path(exe).as_ptr()))?;
            ok(link.method::<SetString>(9)(link.0, path(dir).as_ptr()))?;
            ok(link.method::<SetString>(7)(
                link.0,
                wide(t().shortcut_description).as_ptr(),
            ))?;
            if !set_app_id(&link) {
                return Err(t().notification_register_failed.into());
            }
            let file = link
                .query(&IID_PERSIST_FILE)
                .ok_or_else(|| (t().shortcut_failed)(0))?;
            // IPersistFile::Save = 6.
            ok(file.method::<Save>(6)(file.0, path(link_path).as_ptr(), 1))
        })();
        if initialized {
            CoUninitialize();
        }
        result
    }
}

fn install() -> Result<PathBuf, String> {
    let _setup = win::Instance::acquire(&win::setup_mutex()).ok_or(t().setup_busy)?;
    let source = std::env::current_exe().map_err(|e| e.to_string())?;
    let dir = install_dir()?;
    let target = dir.join(EXE);
    let settings = tldwarden_core::load().map(|d| d.settings)?;
    stop_processes()?;
    refuse_link(&dir)?;
    fs::create_dir_all(&dir).map_err(|e| (t().install_folder_failed)(&e.to_string()))?;
    if !same_path(&source, &target) {
        let staged = dir.join(STAGED);
        refuse_link(&staged)?;
        refuse_link(&target)?;
        fs::copy(&source, &staged)
            // The old exe may stay locked for a moment after its process has gone.
            .and_then(|_| {
                retry(|| {
                    fs::rename(&staged, &target).map_err(|e| match e.kind() {
                        // `retry` takes "not found" for success, which a rename is not.
                        ErrorKind::NotFound => std::io::Error::other(e),
                        _ => e,
                    })
                })
            })
            .map_err(|e| {
                let _ = fs::remove_file(&staged);
                (t().copy_failed)(&e.to_string())
            })?;
    }
    create_shortcut(&shortcut_path()?, &target, &dir)?;
    register_notifications(&dir, &target)?;
    write_uninstall_key(&dir, &target)?;
    if settings.start_with_windows {
        let command = format!("\"{}\" --background", target.display());
        win::set_run_value(&registry_path(RUN_KEY), APP_NAME, Some(&command))?;
    }
    Ok(target)
}

pub fn run_install(quiet: bool) -> i32 {
    let tray_ran = win::mutex_exists(&win::tray_mutex());
    match install() {
        Ok(target) => {
            // The app opening is the confirmation.
            if !quiet && let Err(e) = Command::new(target).spawn() {
                let text = (t().launch_installed_failed)(&e.to_string());
                dialog::tell(t().install_failed_heading, t().install_failed, &text, "");
            }
            0
        }
        Err(error) => {
            // A failed update leaves the old version; its background checks go on.
            if !quiet
                && tray_ran
                && !win::mutex_exists(&win::tray_mutex())
                && let (_, Some(old)) = installed()
            {
                let _ = Command::new(old).arg("--background").spawn();
            }
            report_failure(
                quiet,
                t().install_failed_heading,
                t().install_failed,
                &error,
                "",
            )
        }
    }
}

fn report_failure(quiet: bool, heading: &str, text: &str, details: &str, folder: &str) -> i32 {
    if quiet {
        eprintln!("{heading}\n{text}\n{details}");
    } else {
        dialog::tell(heading, text, details, folder);
    }
    1
}

/// `--uninstall`: confirms, then hands over to a temporary copy. Any other copy leaves it to the
/// installed exe, if there is one, and does nothing otherwise.
pub fn run_uninstall(quiet: bool, confirmed: bool) -> i32 {
    if !installed_here() {
        if let (_, Some(exe)) = installed() {
            let mut command = Command::new(exe);
            command.arg("--uninstall");
            if quiet {
                command.arg("--quiet");
            }
            if confirmed {
                command.arg("--confirmed");
            }
            if let Err(e) = command.spawn() {
                let text = (t().launch_installed_failed)(&e.to_string());
                return report_failure(
                    quiet,
                    t().uninstall_start_heading,
                    t().nothing_removed,
                    &text,
                    "",
                );
            }
        }
        return 0;
    }
    if !quiet && !confirmed {
        // One question at a time.
        let Some(_prompt) = win::Instance::acquire(&win::prompt_mutex()) else {
            return 0;
        };
        let accepted = dialog::ask(
            t().uninstall_prompt,
            t().uninstall_warning,
            t().uninstall_button,
        );
        if !accepted {
            return 0;
        }
    }
    match hand_over(quiet) {
        Ok(()) => 0,
        Err(error) => report_failure(
            quiet,
            t().uninstall_start_heading,
            t().nothing_removed,
            &error,
            "",
        ),
    }
}

fn hand_over(quiet: bool) -> Result<(), String> {
    let source = std::env::current_exe().map_err(|e| e.to_string())?;
    let stamp = std::time::UNIX_EPOCH.elapsed().map_or(0, |d| d.as_nanos());
    let dir = std::env::temp_dir().join(format!(
        "Tldwarden-uninstall-{}-{stamp}",
        std::process::id()
    ));
    fs::create_dir(&dir).map_err(|e| (t().temp_folder_failed)(&e.to_string()))?;
    let copy = dir.join(EXE);
    let spawned = fs::copy(&source, &copy).and_then(|_| {
        let mut command = Command::new(&copy);
        command.current_dir(std::env::temp_dir());
        command.args(["--uninstall-run", &std::process::id().to_string()]);
        if quiet {
            command.arg("--quiet");
        }
        command.spawn()
    });
    spawned.map(drop).map_err(|e| {
        let _ = fs::remove_file(&copy);
        let _ = fs::remove_dir(&dir);
        (t().temp_copy_failed)(&e.to_string())
    })
}

/// Temporary copy: waits for the parent, uninstalls, then removes itself.
pub fn run_uninstall_stage(parent: u32, quiet: bool) -> i32 {
    unsafe {
        let handle = OpenProcess(PROCESS_SYNCHRONIZE, 0, parent);
        if !handle.is_null() {
            WaitForSingleObject(handle, 20_000);
            CloseHandle(handle);
        }
    }
    let code = remove_everything(quiet);
    delete_self_later();
    code
}

/// A running exe cannot delete itself: a hidden `cmd` deletes this copy and its empty folder
/// after the process exits.
fn delete_self_later() {
    let Ok(exe) = std::env::current_exe() else {
        return;
    };
    let Some(dir) = exe.parent() else {
        return;
    };
    // Only delete from a temporary folder we created ourselves.
    let ours = dir
        .parent()
        .is_some_and(|p| same_path(p, &std::env::temp_dir().components().collect::<PathBuf>()))
        && dir
            .file_name()
            .is_some_and(|n| n.to_string_lossy().starts_with("Tldwarden-uninstall-"));
    if !ours {
        return;
    }
    let system =
        std::env::var("SystemRoot").unwrap_or_else(|_| "C:\\Windows".into()) + "\\System32";
    let (exe, dir) = (exe.display(), dir.display());
    let script = format!(
        "/d /q /c \"for /l %i in (1,1,30) do (ping -n 2 127.0.0.1 >nul & del /f /q \"{exe}\" 2>nul & if not exist \"{exe}\" (rmdir \"{dir}\" & exit))\""
    );
    let _ = Command::new(format!("{system}\\cmd.exe"))
        .raw_arg(script)
        .current_dir(&system)
        .creation_flags(CREATE_NO_WINDOW)
        .spawn();
}

/// Every step is attempted; each failure is listed.
fn remove_everything(quiet: bool) -> i32 {
    let Some(setup) = win::Instance::acquire(&win::setup_mutex()) else {
        return report_failure(quiet, t().uninstall_start_heading, t().setup_busy, "", "");
    };
    let mut left: Vec<String> = Vec::new();
    let mut note = |result: Result<(), String>| left.extend(result.err());
    note(stop_processes());

    let dir = install_dir();
    let exes: Vec<PathBuf> = dir.iter().map(|d| d.join(EXE)).collect();

    for (key, what) in [
        (RUN_KEY, t().startup_entry_failed),
        (APPROVED_KEY, t().startup_approval_failed),
    ] {
        let code = unsafe {
            RegDeleteKeyValueW(
                HKEY_CURRENT_USER,
                wide(&registry_path(key)).as_ptr(),
                wide(APP_NAME).as_ptr(),
            )
        };
        note(check(code, what));
    }
    note(shortcut_path().and_then(|p| remove_file(&p).map_err(|f| f.text)));
    let code = unsafe {
        RegDeleteKeyW(
            HKEY_CURRENT_USER,
            wide(&registry_path(UNINSTALL_KEY)).as_ptr(),
        )
    };
    note(check(code, t().uninstall_key_delete_failed));
    note(remove_notify_settings(&exes));
    // The notifications go while Windows still knows the app, then every record of it.
    toast::clear();
    note(delete_key(&app_key()));
    note(delete_key(&scheme_key()));
    for key in NOTIFICATION_KEYS {
        note(delete_key(&format!("{key}\\{}", win::app_id())));
    }
    let data = tldwarden_core::delete_all_data();
    let folder = match dir {
        Ok(dir) => remove_install_dir(&dir).map_err(|failure| {
            // Only a folder that is really still there is offered for opening.
            let shown = dir.exists().then(|| dir.display().to_string());
            (failure, shown)
        }),
        Err(text) => Err((
            Failure {
                in_use: false,
                text,
            },
            None,
        )),
    };
    // The report window stays open for as long as the user likes: do not stay "busy" behind it.
    drop(setup);

    // Success is silent. Otherwise one plain sentence, with paths and errors behind "Details".
    let data_failed = data.is_err();
    left.extend(data.err());
    let (heading, text, shown) = match folder {
        Err((failure, shown)) => {
            left.push(failure.text);
            let text = if failure.in_use {
                t().file_in_use
            } else {
                t().folder_left
            };
            (t().files_left_heading, text, shown)
        }
        Ok(()) if data_failed => (t().data_left_heading, t().data_left, None),
        Ok(()) if !left.is_empty() => (t().entries_left_heading, t().entries_left, None),
        Ok(()) => return 0,
    };
    report_failure(
        quiet,
        heading,
        text,
        &left.join("\n"),
        shown.as_deref().unwrap_or_default(),
    )
}

/// Deletes the install folder with everything in it. Only the expected folder is deleted, never
/// another folder the exe happens to run from. `remove_dir_all` does not follow junctions.
fn remove_install_dir(dir: &Path) -> Result<(), Failure> {
    let refused = |text: String| Failure {
        in_use: false,
        text,
    };
    let expected = dir.is_absolute()
        && !dir.components().any(|c| c == Component::ParentDir)
        && dir.parent().is_some_and(|p| p.parent().is_some())
        && dir
            .file_name()
            .is_some_and(|n| n.eq_ignore_ascii_case(APP_NAME));
    if !expected {
        return Err(refused((t().install_folder_unexpected)(
            &dir.display().to_string(),
        )));
    }
    if fs::symlink_metadata(dir).is_err_and(|e| e.kind() == ErrorKind::NotFound) {
        return Ok(());
    }
    refuse_link(dir).map_err(refused)?;
    // The exe may still be locked by an exiting process, so delete it first with retries.
    remove_file(&dir.join(EXE))?;
    retry(|| fs::remove_dir_all(dir)).map_err(|e| Failure {
        in_use: in_use(&e),
        text: (t().install_folder_delete_failed)(&dir.display().to_string(), &e.to_string()),
    })
}

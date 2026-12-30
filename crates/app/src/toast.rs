//! Windows toast notifications through raw WinRT vtables, so that no further package is needed.
//! IIDs and slot numbers are those of Microsoft's metadata, as in the `windows` crate 0.101
//! (`UI/Notifications` and `Data/Xml/Dom`). Slots 0 to 5 are `IInspectable`.
//!
//! Each call runs on its own short-lived thread, so the tray process only loads what WinRT needs
//! when there is something to show.

use crate::locales::APP_NAME;
use crate::win::{self, Com};
use std::ptr::null_mut;
use windows_sys::core::{GUID, HRESULT};

const MANAGER: &str = "Windows.UI.Notifications.ToastNotificationManager";
const NOTIFICATION: &str = "Windows.UI.Notifications.ToastNotification";
const DOCUMENT: &str = "Windows.Data.Xml.Dom.XmlDocument";
const IID_STATICS: GUID = GUID::from_u128(0x50ac103f_d235_4598_bbef_98fe4d1a3ad4);
const IID_STATICS2: GUID = GUID::from_u128(0x7ab93c52_0e48_4750_ba9d_1a4113981847);
const IID_FACTORY: GUID = GUID::from_u128(0x04124b20_82c6_4229_b109_fd9ed4662b53);
const IID_NOTIFICATION2: GUID = GUID::from_u128(0x9dfb9fd1_143a_490e_90bf_b9fba7132de7);
const IID_DOCUMENT: GUID = GUID::from_u128(0xf7f3a506_1e87_42d6_bcfb_b8c809fa5494);
const IID_DOCUMENT_IO: GUID = GUID::from_u128(0x6cd0e74e_ee65_4489_9ebf_ca43e87ba637);
/// `NotificationSetting::Enabled`.
const ENABLED: i32 = 0;
const MULTITHREADED: i32 = 1;

type Object = *mut core::ffi::c_void;
type HString = *mut core::ffi::c_void;

// windows-sys 0.101 has no WinRT module.
#[link(name = "combase.dll", kind = "raw-dylib", modifiers = "+verbatim")]
unsafe extern "system" {
    fn RoInitialize(kind: i32) -> HRESULT;
    fn RoUninitialize();
    fn RoActivateInstance(class: HString, instance: *mut Object) -> HRESULT;
    fn RoGetActivationFactory(class: HString, iid: *const GUID, factory: *mut Object) -> HRESULT;
    fn WindowsCreateString(source: *const u16, length: u32, string: *mut HString) -> HRESULT;
    fn WindowsDeleteString(string: HString) -> HRESULT;
}

/// An owned `HSTRING`.
struct Text(HString);

impl Text {
    fn new(text: &str) -> Option<Self> {
        let units: Vec<u16> = text.encode_utf16().collect();
        let mut string = null_mut();
        let code = unsafe { WindowsCreateString(units.as_ptr(), units.len() as u32, &mut string) };
        (code >= 0).then_some(Self(string))
    }
}

impl Drop for Text {
    fn drop(&mut self) {
        unsafe { WindowsDeleteString(self.0) };
    }
}

fn factory(class: &str, iid: &GUID) -> Option<Com> {
    let class = Text::new(class)?;
    Com::create(|out| unsafe { RoGetActivationFactory(class.0, iid, out) })
}

/// Runs WinRT work on a thread of its own.
fn winrt<T: Send + 'static>(work: impl FnOnce() -> Option<T> + Send + 'static) -> Option<T> {
    std::thread::Builder::new()
        .spawn(move || {
            if unsafe { RoInitialize(MULTITHREADED) } < 0 {
                return None;
            }
            let result = work();
            unsafe { RoUninitialize() };
            result
        })
        .ok()?
        .join()
        .ok()?
}

fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            // Not allowed in XML at all.
            c if c < ' ' && !matches!(c, '\n' | '\t') => {}
            c => out.push(c),
        }
    }
    out
}

/// A click opens `scheme:open`, which the installer registers for the app.
fn document(title: &str, body: &str, scheme: &str) -> String {
    format!(
        "<toast activationType=\"protocol\" launch=\"{}:open\"><visual>\
         <binding template=\"ToastGeneric\"><text>{}</text><text>{}</text></binding>\
         </visual></toast>",
        escape(scheme),
        escape(title),
        escape(body)
    )
}

/// An alert counts as given only if Windows took it and notifications are on for the app.
fn delivered(shown: bool, setting: Option<i32>) -> bool {
    shown && setting == Some(ENABLED)
}

/// A short name under which a newer notification replaces an older one. Windows takes at most
/// 64 characters, so it is a hash of what the notification is about.
fn tag(about: &str) -> String {
    let hash = about.bytes().fold(0xcbf2_9ce4_8422_2325u64, |hash, byte| {
        (hash ^ u64::from(byte)).wrapping_mul(0x100_0000_01b3)
    });
    format!("{hash:016x}")
}

/// Shows a notification that stays in the notification center, replacing an earlier one about the
/// same thing. False if it should be tried again.
pub fn show(body: &str, about: &str) -> bool {
    let about = tag(about);
    let xml = document(APP_NAME, body, &win::url_scheme());
    // A test run must not put a banner on the screen.
    let quiet = std::env::var_os("TLDWARDEN_DATA_DIR").is_some();
    winrt(move || send(&xml, &about, &win::app_id(), quiet)).unwrap_or(false)
}

fn send(xml: &str, tag: &str, app: &str, quiet: bool) -> Option<bool> {
    let (xml, tag, app) = (Text::new(xml)?, Text::new(tag)?, Text::new(app)?);
    let class = Text::new(DOCUMENT)?;
    let instance = Com::create(|out| unsafe { RoActivateInstance(class.0, out) })?;
    let loader = instance.query(&IID_DOCUMENT_IO)?;
    let document = instance.query(&IID_DOCUMENT)?;

    type LoadXml = unsafe extern "system" fn(Object, HString) -> HRESULT;
    type CreateToast = unsafe extern "system" fn(Object, Object, *mut Object) -> HRESULT;
    type SetTag = unsafe extern "system" fn(Object, HString) -> HRESULT;
    type SetSuppressPopup = unsafe extern "system" fn(Object, bool) -> HRESULT;
    type CreateNotifier = unsafe extern "system" fn(Object, HString, *mut Object) -> HRESULT;
    type Show = unsafe extern "system" fn(Object, Object) -> HRESULT;
    type Setting = unsafe extern "system" fn(Object, *mut i32) -> HRESULT;

    // SAFETY: each slot and signature is that of the interface the object was asked for.
    unsafe {
        if loader.method::<LoadXml>(6)(loader.0, xml.0) < 0 {
            return None;
        }
        let toasts = factory(NOTIFICATION, &IID_FACTORY)?;
        let toast = Com::create(|out| toasts.method::<CreateToast>(6)(toasts.0, document.0, out))?;
        let extras = toast.query(&IID_NOTIFICATION2)?;
        if extras.method::<SetTag>(6)(extras.0, tag.0) < 0
            || (quiet && extras.method::<SetSuppressPopup>(10)(extras.0, true) < 0)
        {
            return None;
        }
        let manager = factory(MANAGER, &IID_STATICS)?;
        let notifier =
            Com::create(|out| manager.method::<CreateNotifier>(7)(manager.0, app.0, out))?;
        let shown = notifier.method::<Show>(6)(notifier.0, toast.0) >= 0;
        // Asked afterwards: for an app that never showed one, Windows may not know it before.
        let mut setting = -1;
        let known = notifier.method::<Setting>(8)(notifier.0, &mut setting) >= 0;
        Some(delivered(shown, known.then_some(setting)))
    }
}

/// Removes everything of ours from the notification center.
pub fn clear() {
    winrt(|| {
        let app = Text::new(&win::app_id())?;
        let manager = factory(MANAGER, &IID_STATICS2)?;
        type History = unsafe extern "system" fn(Object, *mut Object) -> HRESULT;
        type ClearWithId = unsafe extern "system" fn(Object, HString) -> HRESULT;
        // SAFETY: `IToastNotificationManagerStatics2` and `IToastNotificationHistory`.
        unsafe {
            let history = Com::create(|out| manager.method::<History>(6)(manager.0, out))?;
            history.method::<ClearWithId>(12)(history.0, app.0);
        }
        Some(())
    });
}

/// The image Windows shows for the app's notifications.
pub fn write_icon(path: &std::path::Path) -> std::io::Result<()> {
    std::fs::write(path, win::icon_png())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_is_escaped() {
        assert_eq!(
            escape("a & b < c > \"d\" 'e'\u{1}\n"),
            "a &amp; b &lt; c &gt; &quot;d&quot; &apos;e&apos;\n"
        );
    }

    #[test]
    fn a_click_opens_the_app_through_its_scheme() {
        let xml = document("Tldwarden", "x<y", "tldwarden");
        assert!(xml.starts_with("<toast activationType=\"protocol\" launch=\"tldwarden:open\">"));
        assert!(xml.contains("<text>Tldwarden</text><text>x&lt;y</text>"));
    }

    #[test]
    fn tags_are_short_and_differ_by_subject() {
        let long = "a".repeat(250) + ".com";
        assert_eq!(tag(&long).len(), 16);
        assert_eq!(tag("a.com"), tag("a.com"));
        assert_ne!(tag("a.com"), tag("b.com"));
    }

    #[test]
    fn an_alert_is_given_only_with_notifications_on() {
        assert!(delivered(true, Some(ENABLED)));
        for setting in [1, 2, 3, 4] {
            assert!(!delivered(true, Some(setting)));
        }
        assert!(!delivered(true, None));
        assert!(!delivered(false, Some(ENABLED)));
    }

    /// Calls the real interfaces up to, but without, showing anything.
    #[test]
    fn windows_accepts_the_document() {
        let xml = document("Tldwarden", "a & <b>", "tldwarden");
        let loaded = winrt(move || {
            let class = Text::new(DOCUMENT)?;
            let instance = Com::create(|out| unsafe { RoActivateInstance(class.0, out) })?;
            let loader = instance.query(&IID_DOCUMENT_IO)?;
            let xml = Text::new(&xml)?;
            type LoadXml = unsafe extern "system" fn(Object, HString) -> HRESULT;
            Some(unsafe { loader.method::<LoadXml>(6)(loader.0, xml.0) })
        });
        assert_eq!(loaded, Some(0));
    }
}

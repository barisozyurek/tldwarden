//! The downloaded exe only installs or updates: the app itself runs from the install folder. This
//! decides what a start from anywhere else does, before the single instance check, because the
//! installed window that may be open is not this file's version.

use crate::locales::t;
use crate::{dialog, setup, win};

/// The version of this file.
const CURRENT: &str = env!("CARGO_PKG_VERSION");

#[derive(Debug, PartialEq)]
pub enum Launch {
    /// This is the installed exe: start the app.
    Run,
    /// Nothing to show: a background or unknown start of a copy that is not installed.
    Exit,
    /// Nothing is installed.
    Install,
    /// An older or unreadable version is installed.
    Update(String),
    /// This version is installed already: start that one.
    OpenInstalled,
    /// A newer version is installed; there is no downgrade.
    Newer(String),
}

/// `plain`: started without arguments. `here`: this is the installed exe. `version`: the
/// uninstall entry's `DisplayVersion`. `exe_exists`: the installed exe is there.
pub fn decide(
    plain: bool,
    here: bool,
    version: Option<&str>,
    exe_exists: bool,
    current: &str,
) -> Launch {
    if here {
        return Launch::Run;
    }
    if !plain {
        return Launch::Exit;
    }
    let Some(installed) = version.filter(|_| exe_exists) else {
        return Launch::Install;
    };
    match (parse(installed), parse(current)) {
        (Some(old), Some(new)) if old == new => Launch::OpenInstalled,
        (Some(old), Some(new)) if old > new => Launch::Newer(installed.into()),
        _ => Launch::Update(installed.into()),
    }
}

/// Up to four dot separated numbers; missing ones count as zero.
fn parse(version: &str) -> Option<[u64; 4]> {
    let mut parts = [0; 4];
    for (i, part) in version.split('.').enumerate() {
        *parts.get_mut(i)? = part.parse().ok()?;
    }
    Some(parts)
}

/// Returns true if the app should start here; otherwise everything has been done.
pub fn handle(plain: bool) -> bool {
    let (version, exe) = setup::installed();
    let launch = decide(
        plain,
        setup::installed_here(),
        version.as_deref(),
        exe.is_some(),
        CURRENT,
    );
    let (heading, text, action, other) = match &launch {
        Launch::Run => return true,
        Launch::Exit => return false,
        Launch::OpenInstalled => {
            setup::open_installed();
            return false;
        }
        Launch::Install => (
            t().offer_heading,
            t().offer_text.to_string(),
            t().offer_install,
            t().cancel,
        ),
        Launch::Update(installed) => (
            t().update_heading,
            (t().update_text)(installed, CURRENT),
            t().update_button,
            t().cancel,
        ),
        Launch::Newer(installed) => (
            t().newer_heading,
            (t().newer_text)(CURRENT, installed),
            t().newer_open,
            t().close,
        ),
    };
    if !win::runtime_available() {
        win::offer_runtime_download();
        return false;
    }
    // One question at a time.
    let Some(prompt) = win::Instance::acquire(&win::prompt_mutex()) else {
        win::focus_window();
        return false;
    };
    let accepted = dialog::ask_with(heading, &text, action, other);
    drop(prompt);
    if accepted {
        if matches!(launch, Launch::Newer(_)) {
            setup::open_installed();
        } else {
            setup::run_install(false);
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    fn installed(version: &str, current: &str) -> Launch {
        decide(true, false, Some(version), true, current)
    }

    #[test]
    fn nothing_installed() {
        assert_eq!(decide(true, false, None, false, "0.1.0"), Launch::Install);
        // A leftover entry without the exe, or an exe without the entry.
        assert_eq!(
            decide(true, false, Some("0.1.0"), false, "0.1.0"),
            Launch::Install
        );
        assert_eq!(decide(true, false, None, true, "0.1.0"), Launch::Install);
    }

    #[test]
    fn older_installed() {
        assert_eq!(installed("0.1.0", "0.2.0"), Launch::Update("0.1.0".into()));
        assert_eq!(installed("0.9.0", "0.10.0"), Launch::Update("0.9.0".into()));
    }

    #[test]
    fn same_installed() {
        assert_eq!(installed("0.1.0", "0.1.0"), Launch::OpenInstalled);
        assert_eq!(installed("1.2", "1.2.0"), Launch::OpenInstalled);
    }

    #[test]
    fn newer_installed() {
        assert_eq!(installed("0.10.0", "0.9.0"), Launch::Newer("0.10.0".into()));
        assert_eq!(installed("1.0.0", "0.9.9"), Launch::Newer("1.0.0".into()));
    }

    #[test]
    fn unreadable_version_counts_as_older() {
        for text in ["", "beta", "1..0", "1.0.0.0.0"] {
            assert_eq!(installed(text, "0.1.0"), Launch::Update(text.into()));
        }
    }

    #[test]
    fn a_copy_that_is_not_installed_does_nothing_in_the_background() {
        assert_eq!(decide(false, false, None, false, "0.1.0"), Launch::Exit);
        assert_eq!(
            decide(false, false, Some("0.1.0"), true, "0.2.0"),
            Launch::Exit
        );
    }

    #[test]
    fn the_installed_exe_always_runs() {
        for plain in [true, false] {
            assert_eq!(
                decide(plain, true, Some("0.1.0"), true, "0.2.0"),
                Launch::Run
            );
        }
    }
}

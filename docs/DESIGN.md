# Tldwarden design

Rust + WinUI 3 (`windows-reactor`). Only Microsoft's `windows-reactor` and `windows-sys` packages are used. The `windows` package is not used because it pulls in third-party build packages such as `syn` and `quote`.

## Processes
One exe. From the install folder it runs in two modes (from anywhere else it is the installer, see below):
- `tldwarden.exe`: the WinUI window. Single instance; a second launch brings the existing window to the front.
- `tldwarden.exe --background`: a Win32 tray process that never loads WinUI. Single instance.

Closing the window ends its process, which releases all WinUI memory.
- `close_to_tray` on: the tray process is left running. Off: it is told to exit as well.
- `background_checks` on: the tray process also runs while the window is open. It wakes once an hour, looks up the domains that are due one by one (`check_hours`: 6, 12, 24, 72 or 168; default 24; 1 hour after an error), and gives reminders. Reminders are evaluated on every wake-up, even if no lookup is due, and right after a settings change. Off: it sets no timer and uses no network.
- `start_with_windows`: an HKCU Run entry, `"<exe>" --background`, deleted when turned off.
- Tray: left click or Open shows the window; the menu has Open (default), Check now and, after a separator, Exit. The icon returns if Explorer restarts (TaskbarCreated).
- Icon: a blue shield with a white dot; `tools/make-icon.ps1` draws every size of the `.ico` and `assets/tldwarden.svg` from one geometry.

## Reminders
The steps are 90, 60, 30, 14, 7, 3, 1 and 0 days (`REMINDER_STEPS` in core). A domain's current step is the smallest one that the days left have reached; past the date it is 0. A reminder is due if none was given for this expiry date, or only one for a larger step. So each step is given once, steps missed while nothing ran give one reminder, and a renewal starts over. Several domains due together give one summary. Available names and unknown dates are never reminded.

The data file stores the switch `reminders` (default on) and, per domain, `announced_expiry` and `announced_step`. A step is stored only if Windows took the notification and notifications are on for the app; otherwise it is tried again at the next hourly wake-up.

## Notifications
Toasts through WinRT `Windows.UI.Notifications`, called by vtable slot (`toast.rs`); no WinRT is loaded until there is one to show. A toast stays in the notification center until dismissed, at most the three days Windows keeps it. Its tag is a hash of the name (or names), so a newer one replaces the older one about the same thing.

The installer registers what Windows needs, per user:
- `Software\Classes\AppUserModelId\BarisOzyurek.Tldwarden` with `DisplayName` and `IconUri` (`tldwarden.png` in the install folder), and the same ID on the Start menu shortcut and on the app's processes.
- The `tldwarden:` URL scheme as `"<exe>" --activate "%1"`. A click opens the toast's `tldwarden:open`, which starts the exe: it brings the open window to the front or opens one, whether or not the tray process runs. Anyone can write such a URL, so nothing after `--activate` is read.

Uninstalling removes the toasts, both keys and the records Windows keeps for the app (`Notifications\Settings` and `PushNotifications\Backup`). With `TLDWARDEN_DATA_DIR` set the ID and scheme get the same suffix as the mutex names and no banner is shown.

## Tray menu
It opens away from the taskbar, next to the icon without covering it, also from the overflow flyout. The icon's rectangle comes from `Shell_NotifyIconGetRect` (else the anchor the shell sends, else the cursor), the taskbar edge from the monitor's work area and `SHAppBarMessage`; `TrackPopupMenuEx` gets the alignment and excludes the icon. The decision is a pure function in `menu.rs` with tests for every edge.

The menu follows the theme setting. Win32 has no documented dark menus, so two unnamed exports of Windows' `uxtheme.dll` are used: SetPreferredAppMode (ordinal 135) and FlushMenuThemes (136). They are loaded at run time, only from Windows 10 1903 (build 18362) on. This is undocumented and may change: if the build is older or an export is missing, the normal light menu appears.

## Settings
Groups on the left, the chosen group's cards on the right, opening on General:
- General: start with Windows, keep running in the notification area.
- Appearance: theme (system default, dark, light; applies to the window, title bar, menus and the install, update and uninstall windows) and language.
- Checks and notifications: background checks, frequency, expiry reminders (disabled while background checks are off).
- About: version (a newer release gets a card of its own, with a Download button), developer, a link to the repository, the license and third-party notices, uninstall. The last two open in the app, on a page like the full record: the texts are `LICENSE` and `THIRD-PARTY-NOTICES.md`, embedded at build time (`notices.rs` reads the few Markdown constructs they use).

`api.github.com` is asked for the latest release, on a worker thread: when a window opens and the last answer is more than a day old (or dated ahead of the clock), and when About is opened and this window has no answer yet. The tray process never asks. The version and the time of the answer are kept in `data.json` (`latest_version`, `latest_checked`), so the next start knows them without a request; the version is compared with the running one each time. While a newer one exists, a dot marks the Settings button and the About entry. A failed check shows only on the About page. Only `tag_name` (`v` and up to four numbers) of a release that is neither draft nor prerelease is used, and the page the Download button opens is built from the repository address and that version. Nothing is downloaded or installed, as the exe is not signed.

The list is built from ordinary controls: the `NavigationView` of `windows-reactor` 0.101 reports no back button click.

The list's sort order is chosen in a flyout under its button. A `windows-reactor` menu cannot be placed, and a flyout cannot be closed from code, so each choice replaces the button.

## Domain cards
One row, 68 epx high in every state (times the Windows text size): the name over status and registrar, the registration and update dates, the time left over the expiry date, then Refresh and a "More" flyout with Full record and Remove. Dates use short month names; the full date is in the tooltip. The last check is in the Refresh tooltip; a failed lookup adds a warning mark beside it. A double click outside the buttons opens the full record.

## Full record page
WHOIS / RDAP and Copy share a row. The Formatted / Raw switch, icons only, floats over the top right of the content card on an opaque track; the content fills the card, scrolls beneath it, and the scroll bars sit at the card's edges. A thick registry's WHOIS reply is followed by the registrar's: a registrar row that repeats a registry label with another value is marked "(registrar)", equal values appear once, and dates are listed registry first, then registrar, then database time stamps.

## Data
`%APPDATA%\Tldwarden\data.json`. Both processes write to it: named mutex, temporary file, atomic replace.

## Lookups
IANA RDAP list (cached on disk), then the registry's RDAP server; if there is none, WHOIS (port 43) through the `whois.iana.org` referral.
An unclear reply is never treated as "available": it becomes `Unknown` or an error. Estimated drop dates are not shown.

## Install and uninstall
The downloaded exe (`tldwarden-setup-<version>.exe`) is the app itself and only installs or updates; the app runs from `%LOCALAPPDATA%\Programs\Tldwarden\tldwarden.exe`. No administrator rights are needed (`asInvoker` in the manifest).

A start from anywhere but the install folder is decided before the single instance check (`launch.rs`). "Installed" means the uninstall entry has a `DisplayVersion` and the installed exe exists. A `--background` start there does nothing.

| Installed | What a plain start does |
| --- | --- |
| nothing | "Install" or "Cancel" |
| older or unreadable version | "Update" or "Cancel" |
| same version | starts the installed exe, no window |
| newer version | "Open installed version" or "Close"; there is no downgrade |

Install and update are the same steps (also `--install`, silent with `--quiet`): stop the running copies, copy beside the old exe, rename over it (retried while it is locked), rewrite the entries and start the installed exe. A failed update leaves the old exe, shows the error and restarts its background checks if they were running.

`--uninstall` (from Windows Settings or the app's settings) confirms, then runs from a temporary copy so that the installed exe can be deleted. Started from any other copy, it hands over to the installed exe, or does nothing if there is none. Uninstalling leaves nothing behind: data and caches, autostart entry, Start menu shortcut, uninstall entry, tray icon entry, the exe and its folder. The install and data folders are deleted with everything in them, without checking the contents; the confirmation says so. A downloaded exe elsewhere is never deleted. Anything that could not be deleted is listed for the user.

## Test isolation
`TLDWARDEN_DATA_DIR` moves the data folder. It also adds a suffix derived from that path to the mutex names, the tray window class and the window titles, so a test run never finds, signals or closes the user's own instance. Always set it when testing, together with `TLDWARDEN_INSTALL_DIR`, `TLDWARDEN_START_MENU_DIR` and `TLDWARDEN_REGISTRY_ROOT`. To test the app's windows, install into that folder first and run it from there. Test windows can run on a separate Win32 desktop so that they never take the focus.

## Languages
English and Turkish. The default follows the Windows display language (English if it is neither); the user can pick one in Settings.
Texts live only in `crates/*/src/locales/<language>.rs`. A missing translation is a compile error. To add a language, add a file there and extend `Language` and `Locale` in core.

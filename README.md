<p align="center">
  <img src="assets/tldwarden.svg" width="96" height="96" alt="Tldwarden icon: a blue shield with a white dot">
</p>

<h1 align="center">Tldwarden</h1>

<p align="center">
  <a href="https://github.com/barisozyurek/tldwarden/releases/latest"><img src="https://img.shields.io/github/v/release/barisozyurek/tldwarden?label=release" alt="Latest release"></a>
  <a href="https://github.com/barisozyurek/tldwarden/stargazers"><img src="https://img.shields.io/github/stars/barisozyurek/tldwarden?style=flat&amp;label=stars" alt="GitHub stars"></a>
  <img src="https://img.shields.io/badge/platform-Windows%2010%20%7C%2011-0078D4" alt="Platform: Windows 10 and 11">
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-MIT-green" alt="License: MIT"></a>
</p>

<p align="center">English | <a href="README.tr.md">Türkçe</a></p>

A light Windows app that keeps an eye on your domain names: when they expire and whether they are registered; the full record also shows the transfer lock. Works for domains you own and for ones you are waiting for.

<p align="center">
  <img src="assets/screenshot.png" alt="The Tldwarden window with a list of domains, their dates and the days left">
</p>

<p align="center">
  <img src="assets/screenshot-record.png" width="49%" alt="Full RDAP record of a domain">
  <img src="assets/screenshot-settings.png" width="49%" alt="Settings for background checks and expiry reminders">
</p>

## Features

- One list with registration, update and expiry dates, days left, status and registrar
- Search, and sorting by registration or expiry date
- Full WHOIS and RDAP records, formatted or raw
- Optional background checks (off by default) with expiry reminders 90, 60, 30, 14, 7, 3 and 1 days ahead and on the last day
- Optional start with Windows (off by default)
- Keeps running in the notification area when closed (on by default, can be turned off)
- English and Turkish; system, light or dark theme
- Installs without administrator rights and uninstalls without leaving its data behind

## Requirements

- Windows 10 or 11, 64-bit
- [Windows App Runtime 2.x](https://learn.microsoft.com/windows/apps/windows-app-sdk/downloads), version 2.6.4 or later

## Install

1. Download `tldwarden-setup-<version>.exe` from the [latest release](https://github.com/barisozyurek/tldwarden/releases/latest).
2. Open it and choose **Install**. No administrator rights are needed. Start Tldwarden from the Start menu; the downloaded file can be deleted.

To update, open the newer setup file and choose **Update**; your list and settings are kept. A dot on the Settings button and Settings > About show when there is a new version.

The file is not signed and still new, so your browser and Windows may warn about it:

- Microsoft Edge: open the arrow next to **Delete** and choose **Keep anyway**.
- Windows SmartScreen: choose **More info**, then **Run anyway**.

Download it only from the Releases page of this repository. Each release lists the SHA-256 of its file, which you can compare with the output of `Get-FileHash` in PowerShell.

To uninstall, use Windows Settings > Apps > Installed apps. This also deletes your list and settings.

## Privacy

There is no account, telemetry or server of ours. Lookups go directly to the domain registries (RDAP or WHOIS), to IANA to find the right registry, and, for full WHOIS records, to the registrar. WHOIS is an unencrypted protocol. GitHub is asked for the latest version when the window opens, if it has not answered in the last day, and when Settings > About is opened; no domain names are sent. Your list stays in `%APPDATA%\Tldwarden`.

## What registries do not tell

Not every registry publishes everything. For example, `.de` and `.eu` give no expiry date, so there can be no expiry notification for them, and `.im` gives no transfer lock or registration date. Missing details are shown as unknown, never guessed.

## Fair use

Tldwarden is meant for keeping an eye on your own list, not for bulk lookups or collecting registration data. Registries limit how often they answer and have their own terms of use, which apply to the lookups you make. If one says there were too many requests, wait a while or choose a lower check frequency.

## Build

Needs only [Rust](https://rustup.rs) with the `x86_64-pc-windows-gnullvm` toolchain; no Visual Studio.

```powershell
rustup toolchain install stable-x86_64-pc-windows-gnullvm
cargo +stable-x86_64-pc-windows-gnullvm build --release
```

The built `target\release\tldwarden.exe` is the installer; a release publishes it as `tldwarden-setup-<version>.exe`. The only dependencies are Microsoft's own `windows-reactor` and `windows-sys` packages. See [docs/DESIGN.md](docs/DESIGN.md) for how it works.

## Contributing

Report bugs and suggest ideas in [Issues](https://github.com/barisozyurek/tldwarden/issues). To send a change, fork the repository, work on a branch of your fork and open a pull request against `main`.

- Open an issue first for anything larger than a small fix.
- No packages from outside Microsoft's own, please.
- Run `cargo fmt`, `cargo clippy` and `cargo test` before you open the pull request.
- To add a language, see [Languages](docs/DESIGN.md#languages).

## License

[MIT](LICENSE). Notices for the components inside the exe are in [THIRD-PARTY-NOTICES.md](THIRD-PARTY-NOTICES.md).

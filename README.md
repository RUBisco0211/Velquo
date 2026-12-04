# Velquo

A native macOS client for [KDE Connect](https://kdeconnect.kde.org/), built with
Rust and [GPUI Kit](https://crates.io/crates/gpui-kit). This fork keeps the KDE
Connect protocol services and the native Metal-rendered interface in one Cargo
package. There is no Tauri shell, web frontend, or JavaScript runtime.

Forked from [vsnthdev/Velquo](https://github.com/vsnthdev/Velquo) and maintained
independently on its own `2.x` release line.

## Features

- Automatic device discovery, pairing, tray navigation, and per-device settings.
- File transfer, clipboard and link sharing, plus an SFTP phone-file browser.
- Media playback and seek controls, album-cover backgrounds, and call media pausing.
- Phone notifications with a card timeline, dismissal, and verification-code copying.
- Remote keyboard input, presenter controls, ring phone, and configurable commands.
- Native sidebar vibrancy, light/dark/automatic themes, and six UI languages.

## Requirements

- Apple Silicon Mac running macOS 12 or newer.
- Rust 1.100+ and Xcode with macOS/Metal tools for source builds.

## Install

Download the latest `Velquo_<version>_aarch64.dmg` from
[GitHub Releases](https://github.com/RUBisco0211/Velquo/releases), open it, and
move **Velquo** to Applications. Builds are ad-hoc signed, so macOS may ask you
to approve the app in System Settings on first launch.

The app checks this fork's releases for updates but does not replace itself.
Download and install new versions explicitly. Move the app to its permanent
location before enabling launch on startup; native notifications require the app
bundle.

## Build from source

Use Apple Silicon macOS with Xcode command-line tools:

```sh
cargo run --locked -- --show
cargo build --locked --release
cargo xtask package
```

The last command assembles, signs and packages `Velquo.app`, the ZIP and the DMG
under `target/release/bundle`; see [release packaging](docs/releasing.md).

Omit `--show` for a tray-only launch. Closing windows keeps the tray and device
services running; quit from the tray to stop the process.

## Development

```sh
cargo fmt --all -- --check
cargo clippy --locked --workspace --all-targets -- -D warnings
cargo test --locked
cargo run --locked -- --check-assets
```

Translations live in `assets/locales/`; the Rust tests check all six catalogs for
missing keys, extra keys, and interpolation mismatches. Application and tray icons
live in `assets/icons/`.

## Release

Packaging runs in GitHub Actions. Bump the version and lockfile together:

```sh
python3 scripts/update-version.py 2.0.1
```

Commit the change, then push a matching tag such as `v2.0.1`. The package workflow
builds an ad-hoc-signed `.app`, DMG, ZIP, and SHA-256 checksum, uploads them as
workflow artifacts, and publishes the GitHub release. A manual workflow run
produces artifacts without publishing.

## Compatibility

The bundle identifier `dev.vsnth.velquo` and existing configuration location are
kept so certificates, pairings, download locations, language, and theme
preferences survive upgrades. Quit older installed copies before launching this
one so two processes do not advertise the same device identity.

See [architecture](docs/architecture.md), [contributing](CONTRIBUTING.md),
[release packaging](docs/releasing.md), and
[Android sensitive-notification setup](docs/sensitive-notifications.md).

## License

[Zlib/libpng](LICENSE.md). Original project attribution and notices are retained.

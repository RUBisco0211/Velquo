<p align="center">
    <img src="media/github-cover.png" alt="Velquo banner">
</p>

# Velquo — native GPUI edition

A native macOS KDE Connect client built with **Rust and GPUI Kit**. This fork of
[vsnthdev/Velquo](https://github.com/vsnthdev/Velquo) uses a native Metal-rendered
interface and AppKit integration throughout. The application has no web frontend
or JavaScript runtime.

## Features

- Device discovery, pairing, tray navigation and persistent per-device settings.
- File transfer, clipboard/link sharing and an SFTP phone-file browser.
- Media playback/seek controls, album-cover backgrounds and call media pausing.
- Phone notifications with a card timeline, dismissal and verification-code copying.
- Remote keyboard input, presenter support, ring phone and configurable commands.
- Native sidebar vibrancy, light/dark/automatic themes and six UI languages.

## Build and run

Use Apple Silicon macOS, Xcode with its macOS/Metal tools, and Rust **1.100+**.
The application and its resources build with Cargo alone:

```sh
cargo run --locked -- --show
cargo build --locked --release
```

Omit `--show` for a tray-only launch. Closing windows keeps the tray and device
services running; quit from the tray to stop the process.

Packaging runs in GitHub Actions. Bump the version with
`python3 scripts/update-version.py 2.0.0`, commit the manifest and lockfile, then
push a matching `v2.0.0` tag. The workflow builds an ad-hoc-signed `.app`, DMG,
ZIP and checksum, uploads them as workflow artifacts, and publishes the GitHub
release. A manual workflow run produces the artifacts without publishing.

Move the app to its permanent location before enabling launch on startup. Native
notifications require the app bundle. Release downloads and update checks use
[this fork](https://github.com/RUBisco0211/Velquo/releases). Updates are downloaded
and installed explicitly; the app does not replace itself.

Existing device identity, pairing records, download locations, language and theme
preferences are retained. Quit older installed copies before launching this one
so two processes do not advertise the same device identity.

## Development

```sh
cargo fmt --all -- --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
cargo run --locked -- --check-assets
```

Translations live in `assets/locales/`. The Rust test suite checks all six
catalogs for missing or extra keys and mismatched interpolation placeholders.

See [architecture and native UI checks](docs/architecture.md),
[contribution guidelines](CONTRIBUTING.md), [release packaging](docs/releasing.md),
and [Android sensitive-notification setup](docs/sensitive-notifications.md).

## License

[Zlib/libpng](LICENSE.md). Original project attribution and notices are retained.

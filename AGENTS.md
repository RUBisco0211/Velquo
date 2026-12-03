# AGENTS.md

## Project

Velquo is a native macOS KDE Connect client written in Rust with GPUI Kit. This
fork is independent of the upstream repository and ships only the native
application: there is no Tauri shell, web frontend, WebView, or JavaScript
runtime.

The current fork version is **2.0.0**. The upstream `1.4.1` code is the starting
point, not the version line to continue.

## Non-negotiable constraints

- Keep one root Cargo package. Application code lives in `src/`; do not restore
  `src-tauri`, `src-gpui`, or cross-directory `#[path]` imports.
- Do not add Tauri, Wry, WebKit/WebView, React, Vite, Bun, npm, or other web
  application dependencies. The app must build with Cargo alone.
- `scripts/` contains only `update-version.py`. Packaging and release automation
  belong in `.github/workflows/`.
- Preserve the existing bundle identifier `dev.vsnth.velquo` and configuration
  location so certificates, pairings, settings, language, and logs survive
  upgrades.
- Do not add application-specific notification filtering. KDE Connect
  notifications are delivered generically.
- Do not run native window, vibrancy, screenshot, or graphical smoke checks
  unless the user explicitly asks. The user has already verified the native
  window effects.
- Do not commit, push, tag, or publish unless the user explicitly asks.

## Layout

- `src/main.rs`, `src/lib.rs`: application entry point and module ownership.
- `src/desktop.rs`: windows, tray, menus, and foreground event dispatch.
- `src/ui/`: GPUI pages, forms, file browser, notifications, and design tokens.
- `src/kdeconnect/`: discovery, TLS, pairing, file transfer, SFTP, clipboard,
  media, presenter input, and notification services.
- `src/runtime.rs`: desktop-host interface and the dedicated Tokio runtime.
- `src/appearance.rs`, `src/window_effect.rs`: persisted themes and native
  AppKit sidebar material.
- `src/macos_notify.rs`: UserNotifications integration.
- `src/i18n.rs`, `assets/locales/`: embedded translations for every surface.
- `assets/icons/`: embedded application and tray icons.
- `build.rs`: compiles the MediaRemote bridge for the Rust target.
- `packaging/macos/Info.plist`: application bundle metadata.
- `.github/workflows/`: native checks and release packaging.

## Build and test

Use Apple Silicon macOS, Xcode with macOS/Metal tools, and Rust 1.100+.

```sh
cargo run --locked -- --show
cargo fmt --all -- --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
cargo run --locked -- --check-assets
plutil -lint packaging/macos/Info.plist
```

Run the relevant checks before finishing a change. Keep tests deterministic and
offline. Add translation strings to all six catalogs in `assets/locales/`; the
Rust catalog parity test catches missing keys and placeholder mismatches.

## Versioning

Use an independent SemVer line for this fork:

- `2.0.0`: first native GPUI fork release.
- `2.0.x`: bug fixes and compatibility fixes.
- `2.x.0`: new features or upstream feature syncs.
- `3.0.0`: protocol, configuration, identity, or architecture breakage.

Keep `Cargo.toml`, `Cargo.lock`, the Git tag, and `CFBundleShortVersionString`
aligned, for example `2.0.0` and `v2.0.0`. Do not append `gpui`, `fork`, or build
metadata to the version. Record the upstream baseline in release notes instead.

Bump the version with:

```sh
python3 scripts/update-version.py 2.0.1
```

Then commit `Cargo.toml` and `Cargo.lock` before tagging.

## Packaging

GitHub Actions owns packaging. A manual `Package native macOS app` run uploads
artifacts; a `v*` tag also publishes a GitHub Release. The workflow builds
`aarch64-apple-darwin`, creates the `.app`, DMG, ZIP, and SHA-256 checksum, and
verifies the ad-hoc signature. Do not add local packaging scripts.

## Commits

Use [Conventional Commits](https://www.conventionalcommits.org/), without emoji.
The old emoji-prefixed convention in the upstream project is not used here.

```text
<type>(<optional scope>): <lowercase imperative summary>

<optional body>

<optional footer>
```

Common types: `feat`, `fix`, `refactor`, `perf`, `test`, `docs`, `build`, `ci`,
`chore`, `style`, and `revert`.

Mark breaking changes with `!` and explain them in a `BREAKING CHANGE:` footer:

```text
refactor!: replace Tauri with a native GPUI application

BREAKING CHANGE: the web frontend, Tauri configuration, and Bun tooling are
removed. The application now builds as one root Cargo package.
```

Keep commits focused. Do not mix unrelated refactors, formatting, and behavior
changes in one commit.

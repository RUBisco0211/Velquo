# Contributing to Velquo

**Velquo** is a native macOS client for [KDE Connect](https://kdeconnect.kde.org/), built with Rust and GPUI Kit. This fork maintains the protocol services and the native interface in one Cargo package, with repository tasks in the `xtask` crate.

Thanks for taking the time to contribute! This document covers the conventions this project enforces on every commit and pull request. Please read it before opening a PR.

---

## 🛠️ Getting Started

Use Apple Silicon macOS, Xcode with its macOS/Metal tools, and Rust 1.100+. Cargo
builds the complete application; `cargo xtask package` assembles, signs and
packages the app, ZIP and DMG locally (CI runs the same task).

```bash
cargo run --locked -- --show
cargo build --locked --release
cargo xtask package
```

Before opening a pull request, make sure these pass locally:

```bash
cargo fmt --all -- --check
cargo clippy --locked --workspace --all-targets -- -D warnings
cargo test --locked
cargo run --locked -- --check-assets
```

---

## Commit Messages

Use [Conventional Commits](https://www.conventionalcommits.org/), without emoji:

```text
<type>(<optional scope>): <lowercase imperative summary>

<optional body>

<optional footer>
```

Common types: `feat`, `fix`, `refactor`, `perf`, `test`, `docs`, `build`, `ci`,
`chore`, `style`, and `revert`.

Rules:

- Use a lowercase imperative summary, for example `add`, `fix`, `remove`.
- Mark breaking changes with `!` and explain them in a `BREAKING CHANGE:` footer.
- Keep each commit focused on one logical change.
- Do not use the upstream emoji prefix convention.

Examples:

```text
feat: add native sidebar theme selection
fix: preserve artwork when playback updates arrive
refactor!: replace Tauri with a native GPUI application
docs: document the fork release workflow
```

---

## Pull Request Titles

Use a short, descriptive title in title case. Do not add a commit type or emoji
prefix to the PR title.

```text
Add Simplified and Traditional Chinese localization
Fix file browser window not opening
Improve notification delivery on macOS
```

---

## Pull Request Checklist

- [ ] Commit messages follow [Conventional Commits](https://www.conventionalcommits.org/) without emoji.
- [ ] PR title is descriptive and does not repeat the commit prefix.
- [ ] The native Cargo build and embedded-asset check pass.
- [ ] `cargo fmt` and strict `cargo clippy` pass.
- [ ] Rust tests pass.
- [ ] New UI strings are added to every catalog in `assets/locales/`; the catalog parity test passes.
- [ ] Native (Rust-side) strings live in the same catalogs under the `native` namespace.

---

## 📰 License
> The **Velquo** project is released under the [zlib/libpng license](https://github.com/vsnthdev/Velquo/blob/main/LICENSE.md).

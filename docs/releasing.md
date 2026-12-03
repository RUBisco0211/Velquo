# Releasing the native macOS application

The package version is defined in the root `Cargo.toml`. Update it and the root
lockfile together:

```sh
python3 scripts/update-version.py 1.5.0
```

The helper does not build, sign, tag, push or publish anything. Review its
`Cargo.toml` and `Cargo.lock` changes before committing.

## Validate

```sh
cargo fmt --all -- --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
cargo run --locked -- --check-assets
plutil -lint packaging/macos/Info.plist
```

The Rust test suite includes catalog parity checks for all six translations. Use
the native smoke example described in [architecture.md](architecture.md) for
appearance/vibrancy changes. Check device workflows and launch-on-startup from
the packaged application before a release.

## Package with GitHub Actions

Commit the version change, then push a matching tag:

```sh
git tag v1.5.0
git push origin v1.5.0
```

`.github/workflows/package.yml` builds `aarch64-apple-darwin`, verifies that the
tag matches `Cargo.toml`, and produces:

- `Velquo.app` (ad-hoc signed and verified)
- `Velquo.app.zip`
- `Velquo_<VERSION>_aarch64.dmg`
- The adjacent `.dmg.sha256` checksum file

The workflow uploads these as build artifacts and, for a `v*` tag, publishes a
GitHub release with generated notes. A manual `workflow_dispatch` run performs
the same build and uploads artifacts without creating a release. Tags containing
a hyphen, such as `v1.5.0-beta.1`, are marked as prereleases.

The app's update check reads this fork's latest stable GitHub release. Keep tags
aligned with the package version, for example `v1.5.0` for version `1.5.0`.
There is no separate updater manifest or automatic binary installer.

## Signing

CI uses ad-hoc signing because no Developer ID identity is configured. Downloaded
builds may therefore require explicit approval in System Settings. For a public
release, add Developer ID signing and notarization to the packaging workflow
before distributing the artifacts.

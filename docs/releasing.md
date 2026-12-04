# Releasing the native macOS application

The package version is defined in the root `Cargo.toml`. Update it and the root
lockfile together:

```sh
python3 scripts/update-version.py 2.0.1
```

The helper does not build, sign, tag, push or publish anything. Review its
`Cargo.toml` and `Cargo.lock` changes before committing.

## Validate

```sh
cargo fmt --all -- --check
cargo clippy --locked --workspace --all-targets -- -D warnings
cargo test --locked
cargo run --locked -- --check-assets
plutil -lint packaging/macos/Info.plist
```

The Rust test suite includes catalog parity checks for all six translations. Use
the native smoke example described in [architecture.md](architecture.md) for
appearance/vibrancy changes. Check device workflows and launch-on-startup from
the packaged application before a release.

## Package locally

`cargo xtask package` performs the same steps as the CI workflow and writes the
same layout under `target/release/bundle` (or `target/<triple>/release/bundle`
when `CARGO_BUILD_TARGET` is set):

```sh
cargo xtask package                      # build, bundle, sign, zip, dmg, sha256
cargo xtask package --skip-build         # package the existing release binary
cargo xtask package --build-number 42    # default: git commit count
cargo xtask package --target aarch64-apple-darwin
```

It produces `Velquo.app` (ad-hoc signed and verified), `Velquo.app.zip`,
`Velquo_<VERSION>_<ARCH>.dmg`, and the adjacent `.dmg.sha256` checksum file. The
version comes from the root `Cargo.toml` and must be numeric; the packaging task
does not tag, push or publish. Publish the artifacts yourself with `gh release
create`, or let the workflow below do it.

The packaging steps live in `xtask/src/main.rs` and the `cargo xtask` alias in
`.cargo/config.toml`; the workflow calls the same task so both paths cannot
drift.

## Package with GitHub Actions

Commit the version change, then push a matching tag:

```sh
git tag v2.0.1
git push origin v2.0.1
```

`.github/workflows/package.yml` calls `cargo xtask package` on
`aarch64-apple-darwin`, verifies that the tag matches `Cargo.toml`, and produces:

- `Velquo.app` (ad-hoc signed and verified)
- `Velquo.app.zip`
- `Velquo_<VERSION>_aarch64.dmg`
- The adjacent `.dmg.sha256` checksum file

The workflow uploads the ZIP, DMG, and checksum as build artifacts and, for a
`v*` tag, publishes a GitHub release with generated notes. A manual
`workflow_dispatch` run performs the same build and uploads artifacts without
creating a release. Tags containing a hyphen, such as `v2.0.1-beta.1`, are marked
as prereleases; their bundle metadata uses the numeric `2.0.1` version while the
release tag retains the prerelease suffix.

The app's update check reads this fork's latest stable GitHub release. Keep tags
aligned with the package version, for example `v2.0.1` for version `2.0.1`.
There is no separate updater manifest or automatic binary installer.

## Signing

CI uses ad-hoc signing because no Developer ID identity is configured. Downloaded
builds may therefore require explicit approval in System Settings. For a public
release, add Developer ID signing and notarization to the packaging workflow
before distributing the artifacts.

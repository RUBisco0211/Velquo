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
does not tag, push or publish. Publish them with `gh release create`, then push
the matching tag:

```sh
git tag v2.0.1
git push origin v2.0.1
gh release create v2.0.1 --verify-tag --generate-notes \
  target/release/bundle/Velquo.app.zip \
  target/release/bundle/dmg/Velquo_2.0.1_aarch64.dmg \
  target/release/bundle/dmg/Velquo_2.0.1_aarch64.dmg.sha256
```

The packaging steps live in `xtask/src/main.rs` and the `cargo xtask` alias in
`.cargo/config.toml`; the workflow calls the same task so both paths cannot
drift.

## Package with GitHub Actions

`.github/workflows/package.yml` is manual (`workflow_dispatch`) only: tag-triggered
runs wait on the runner queue instead of starting, so releases are packaged
locally. A manual run calls `cargo xtask package` on `aarch64-apple-darwin`,
verifies that the tag matches `Cargo.toml`, and produces:

- `Velquo.app` (ad-hoc signed and verified)
- `Velquo.app.zip`
- `Velquo_<VERSION>_aarch64.dmg`
- The adjacent `.dmg.sha256` checksum file

A manual run uploads the ZIP, DMG, and checksum as build artifacts; pick a tag
as the ref to also publish a GitHub release from the run. Tags containing a
hyphen, such as `v2.0.1-beta.1`, are marked as prereleases when released from a
tag; their bundle metadata uses the numeric `2.0.1` version while the release
tag retains the prerelease suffix.

The app's update check reads this fork's latest stable GitHub release. Keep tags
aligned with the package version, for example `v2.0.1` for version `2.0.1`.
There is no separate updater manifest or automatic binary installer.

## Signing

CI uses ad-hoc signing because no Developer ID identity is configured. Downloaded
builds may therefore require explicit approval in System Settings. For a public
release, add Developer ID signing and notarization to the packaging workflow
before distributing the artifacts.

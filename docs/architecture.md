# Native architecture

Velquo is one Rust package at the repository root. `src/main.rs` runs the GPUI
application; `src/lib.rs` owns its modules. There are no alternate application
shells, cross-directory source imports or web assets involved in startup.
GPUI Kit is pinned to 0.12.0 with its default `gpui-pre` backend; use the committed
root Cargo lockfile for builds.

## Code and resources

- `src/desktop.rs`: window/tray/menu ownership and foreground event dispatch.
- `src/ui/`: GPUI pages, forms, file browser, notifications and shared geometry.
- `src/kdeconnect/`: discovery, TLS, pairing, file transfer, SFTP, clipboard,
  media, presenter input and notification services.
- `src/runtime.rs`: desktop-host interface and independently owned Tokio runtime.
- `src/appearance.rs`: persisted theme selection and native appearance override.
- `src/window_effect.rs`: AppKit sidebar material and hierarchy checks.
- `src/macos_notify.rs`: UserNotifications integration, actions and routing.
- `src/i18n.rs` and `assets/locales/`: embedded translations used by every surface.
- `assets/icons/`: embedded app/tray marks and bundle icons.
- `build.rs`: compiles `src/kdeconnect/velquo_mr_bridge.m` for the Rust target.
- `packaging/macos/Info.plist` and `.github/workflows/package.yml`: application packaging.

All runtime icons, translations and the MediaRemote bridge are embedded; an
installed app does not need Cargo sources, repository files or npm packages.
`ui/assets.rs` includes the application and Kit-control SVG catalog explicitly,
since Kit's default asset bundle contains only its base controls. Asset tests
load and rasterize every icon referenced by the UI.

## State and lifetime

The protocol runtime publishes invalidations through the desktop-host interface.
The GPUI bridge coalesces high-frequency state updates rather than queueing full
snapshots. Device actions reuse the same backend methods for pairing, settings,
files and media; network tasks run on a dedicated Tokio runtime.

The desktop owns weak references to views. Closing the last window releases view
state, input entities, subscriptions and artwork images, hides the Dock icon and
leaves the tray/services running. Reopening reads a fresh daemon snapshot.
Long-running memory and device-to-device acceptance still require real use.

The existing `dev.vsnth.velquo` identifier and configuration location are kept
for continuity of certificates, pairings, per-device settings, language, download
locations and logs. Theme preference remains in `gpui-appearance.json`; the
existing native LaunchAgent label/file is also retained for upgrade compatibility.
Do not run two installed copies of the app with the same device identity.

## UI conventions

The main window is 860 × 560, with a fixed sidebar and scrollable right pane.
The sidebar contains paired devices and bottom navigation; state belongs in the
device detail area. `ui/design.rs` centralizes shared components:

- Medium controls are 32 high with 16-sized icons; sidebar labels are left aligned.
- Spacing uses Tight 4, Related 8, Group 12, Section 16 and Page 24, in Kit's
  rem-based scale. Containers own gaps; list rows do not repeat page spacing.
- Settings use continuous rows and separators. Device status has a shared
  divider; the unpair button is full width. Save location offers Change/Open.
- Blue is the common accent; selected navigation uses a 22% tint and medium text.
- Media, file-drop, sharing and remote-input surfaces use 50% background tint in
  both appearances, with a 60% theme border. Text opacity is independent.
- Header actions are icon-only with localized tooltips and accessibility labels.
- Errors use one deduplicated, auto-hiding bottom-right toast, at most three
  lines; full details go to logs. Transfer row errors are limited to two lines.

Dark, Light and Automatic settings apply immediately to both Kit and the native
application appearance. Automatic removes the override and resumes system
changes. Opening utility windows must not reset a forced theme. Locale changes
also refresh selector labels, menus and notification action titles.

The sidebar uses `NSVisualEffectMaterial::Sidebar`, BehindWindow blending and
FollowsWindowActiveState. The effect's alpha stays at 1 to preserve native blur.
It is a sibling **behind** the Metal render view, not a child of that view.
Kit's Root and the sidebar are clear; the right pane remains opaque below the
artwork. The native hierarchy owns the effect's size/lifetime. If installation
fails, the Root retains an opaque fallback.

## Media, files and notifications

Media artwork has a bounded cover thumbnail plus a cached 256 × 160 blur/fade
derivative. The 480-high backdrop is shared by device controls, settings and
commands; its top 35% retains color, then fades down. Maximum light/dark opacity
is 42%/35%. Derivatives change only with artwork and both GPU images are evicted
on replacement/release. There is no per-frame blur. Missing subtitle fields are
omitted. A track change without an explicit cover address must not inherit the
previous track's cached cover; playback-only packets keep existing artwork.

The four quick actions share one row. Link sharing and keyboard capture are
inline panels. Remote input supports special keys/modifiers and paste.

The file browser defaults to 760 × 520 (minimum 560 × 360). It has a 32-high
icon toolbar, single-line breadcrumbs with intermediate ancestors in a menu,
and 40-high rows. Size and local modification time have aligned columns; time
hides below 640 width. Path and listing commit together on the latest successful
response. Errors keep the previous directory/scroll position; retry remembers
the failed target. New directories reset scroll. Download/delete states are
separate; destructive actions require confirmation. Unpairing closes that
device's browser and clears its cached SFTP session.

Notifications use translucent timeline cards, newest first, grouped by local
Today/Yesterday/date. Time labels use millisecond timestamps, with an unknown
group for invalid values. Dismissal is an icon; verification-code copying is
inside the card. Application-specific messenger filtering has been removed;
obsolete preference keys are ignored without losing other settings. The list
represents active notifications, not a persistent history archive.

## Releases

The application checks this fork's GitHub Releases API after startup and every
eight hours, displays notes and persists skipped versions. Downloads/installing
remain explicit actions. It does not read an old updater manifest or run an
upstream package-manager upgrade. See [releasing.md](releasing.md).

## Native regression check

```sh
cargo run --locked --example sidebar-vibrancy-smoke -- /absolute/path/check.png
```

The diagnostic opens its own window over a deterministic striped backdrop,
switches Dark → Light → Automatic and verifies native/Kit appearance agreement.
It checks layer ordering and effect alpha, captures the window's composited
screen rectangle and asserts that the UI is visible and backdrop edges are
blurred. A single-window capture may omit native vibrancy, so it is insufficient.
The diagnostic closes itself and never starts the daemon/tray or uses user
preferences. Omit the output filename to run only native hierarchy/theme checks.

General validation is documented in [CONTRIBUTING.md](../CONTRIBUTING.md). The
Rust test suite checks translation key and interpolation parity across catalogs.

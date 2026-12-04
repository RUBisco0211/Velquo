# Velquo Bug Fixes & Hardening

Historical review of the predecessor application. Web-UI, updater and old
source-location references below are archival, not the current GPUI work list.
Current architecture and validation live in [architecture.md](architecture.md).

Source: full codebase review (Nov 2026).  
The predecessor's static checks passed (`cargo check`, TypeScript, ESLint); items below are runtime, security, logic, and state issues.

## Architecture review — current fork

Source: read-only architecture review of the native fork at `main@4bd70c8`
(61 files, 17,559 lines), then the fixes below. Unlike the rest of this file,
these entries are current, not archival. Review text and the per-item reasoning
are kept in [hardening-plan.md](hardening-plan.md).

- [x] **Bound device-triggered run commands (R6)** — `spawn_blocking` plus `Command::output()` became `tokio::process` with piped stdio: stdout and stderr are drained concurrently under a 64 KiB per-stream cap, a 30 s timeout kills and reaps the child, `kill_on_drop` covers shutdown, and a per device/key gate rejects a re-triggered command. The wire format is unchanged.  
      Was: no timeout, no output cap, no process reclamation and no de-duplication, so one paired device could permanently occupy the blocking pool and grow memory without bound.  
      `src/kdeconnect/daemon/run_commands.rs:14–16`, `:23`, `:79`, `:114`; tests at `:539–566`.

- [x] **Stop carrying cover bytes in device state (R1)** — `NowPlayingInfo.album_art_data` became `album_art_key`, the first 16 bytes of the payload SHA-256. Payloads live in `AlbumArtStore`, keyed by content under a 48 MiB byte budget, resolved through `queries::get_album_art` behind their own mutex and returned as `Arc<str>`. `DeviceEntry.album_art_cache` is URL → key and is taken with `mem::take` when a link is rebuilt. The UI resolves a cover only when the key changes and only on the device/commands pages.  
      Was: every state event cloned the full base64 data URL out of `get_devices_list`, every frame hashed it again, and every reconnect cloned the whole per-device cache under the device lock.  
      `src/kdeconnect/daemon/model.rs:230–281`, `queries.rs:59`, `mpris/mod.rs:65–90`, `session/link_init.rs:186`, `src/ui/main_view.rs:195`, `:428`.

- [x] **Make a failed UI event pipeline observable (R2)** — `Bridge::send` logs the message kind it could not deliver, the pump logs its own exit and switches the tray tooltip to a localized warning, and a daemon construction failure is logged, reported in a native alert with the log path, and exits non-zero instead of panicking before any window exists.  
      Was: `let _ = try_send(...)`, no exit path, and `.expect("Initialize KDE Connect")`, which a LaunchAgent run turned into a silent no-start.  
      `src/desktop.rs:54`, `:259`, `:462`, `:576`; `native.startup.*` and `native.tray.stoppedTooltip` in all six catalogs.

- [x] **Make protocol-core locks poison tolerant (R2)** — All 80 bare `lock().unwrap()` sites under `src/kdeconnect/` now use `.lock().unwrap_or_else(|e| e.into_inner())`, matching the idiom already used in `share/mod.rs` and `clipboard.rs`. One panic inside a critical section can no longer become a second panic in the pump. Locks outside the protocol core still read `.ok()` / `if let Ok(..)`.

- [ ] **Panic boundary around the UI event pump (R2)** — Deliberately not added. Catching a panic that interrupts a handler halfway through a UI update leaves a half-applied state, and the realistic trigger (a poisoned `devices` mutex) is gone with the lock policy above. Revisit only with evidence of a handler panic that the process survives.

- [x] **Cancel window-scoped protocol work on close (R3)** — `runtime::Task` aborts its task on drop and is used by the file browser (browse, download, delete), `MainView::run`, the send-files picker and the update check; jobs that must outlive their caller call `Task::detach()`. `runtime::spawn` remains the fire-and-forget handle for protocol work.  
      Was: dropping a GPUI task dropped a `JoinHandle`, which does not cancel the tokio task, so closing the window left a download writing to disk with nobody to receive the result.  
      `src/runtime.rs:77–121`; call sites at `src/ui/files.rs:99`, `:133`, `:201`, `src/ui/main_view.rs:461`, `:699`, `src/ui/update.rs:57`, `src/desktop.rs:580`.

- [x] **One paired flag per device (R5)** — Reconnecting reuses the existing `Arc<AtomicBool>` and resets it, so unpairing reaches the link that is still closing; the heartbeat reads that flag instead of taking the device map lock every 2 s. `set_pair_state` asserts in debug builds that the flag still mirrors `view.pair_state`, and a unit test pins the invariant.  
      Was: each connection built a fresh flag, leaving the superseded link holding a copy that `set_pair_state` could not reach.  
      `src/kdeconnect/daemon/session/link_init.rs:145`, `session/link_loop.rs:67`, `model.rs` (`set_pair_state` + test).

- [ ] **Shrink the Tokio runtime or move repeated blocking calls off it (R4)** — Not actioned. The cited blocking calls are a few-KB key read, a few-KB JSON write and one `getifaddrs` per datagram, all in the microsecond-to-millisecond range, which cannot exhaust four workers. Raising `worker_threads` without a measurement would hide that. The one cheap follow-up is caching `get_local_ipv4s()` instead of calling `if_addrs` per UDP datagram (`network/udp.rs`), which is a syscall-count detail rather than an architecture problem.

- [x] **Verified, not defects** — The review's lock-order audit found no inversion across `devices`, `trusted_devices`, `call_media_state` and `call_paused_media_store`; the OTP byte-slice in `notifications/otp.rs` is length-checked and stays on character boundaries; and every media/Control Center FFI wait (`macos_media.rs`) is called from `spawn_blocking`, so none of them blocks the GPUI main thread.

## Critical — Security

- [x] **Gate all non-pair packets on pairing** — Implemented with a lock-free `AtomicBool` fast-path plus defense-in-depth checks in share, MPRIS, and SFTP.  
      `src-tauri/src/kdeconnect/daemon.rs`, `handle_incoming_packet` (~1992–2222).  
      Unpaired TLS peers can trigger `share.request` (URL auto-open, file/text write), `ping`, `findmyphone.request`, `mpris`/`mpris.request`, and `sftp`. The TLS verifier accepts any self-signed cert (`tls.rs:39–52`, `102–111`).  
      Fix: reject every packet except `kdeconnect.pair` unless `view.pair_state == PairState::Paired`; add the same check inside `handle_share_request`, `handle_mpris_packet`, `handle_incoming_mpris_request`, and SFTP commands.

- [x] **Pin payload TLS peers to the paired certificate** — Implemented for outgoing files, incoming files, outgoing album art, and incoming album art using peer IP checks plus pinned certificate verification.
      Outgoing file/art listeners bind `0.0.0.0` and accept any TLS client: `daemon.rs:4804–4822`, `4955–4978`, `3741–3793`.  
      Incoming payload clients accept any server cert: `daemon.rs:4641–4647`, `4358–4364`; verifier at `tls.rs:39–52`.  
      Fix: after every payload handshake, compare `peer_certificates()` against `DeviceEntry.peer_cert_der`; bind outgoing listeners to the peer IP instead of `Ipv4Addr::UNSPECIFIED`.

- [x] **Enforce packet line size limits** — Implemented a 1.5 MiB limit for all control-packet reads, with oversized lines rejected before allocation.
      Unbounded `read_line` in `session/connect.rs` and `session/link_loop.rs`.
      Fix: cap TCP packet lines at 1.5 MiB and reject oversized packets before allocation.

- [x] **Cap discovery/connection flood handling** — Implemented a token bucket (burst 8, refill 2/sec), a maximum of 8 concurrent outbound connection attempts, and 60-second pruning of the per-device attempt map.
      `network/udp.rs` now admits discovery work before spawning; `last_discovery_attempt_ms` is pruned on every admission and inbound dedup check.
      Fix: prune the attempt map, rate-limit globally, and cap concurrent outbound connection tasks.

- [x] **Redact sensitive packet data from logs** — Release builds now log only packet type/IDs, sizes, ports, and boolean/count metadata; debug builds retain the full packet body for development. Sensitive targeted logs (OTP, telephony, SFTP, share, MPRIS, run commands) are redacted, and the log rotates at 5 MiB with one backup.
      Generic packet logging now uses `#[cfg(debug_assertions)]`; release builds exclude body serialization entirely.
      OTP codes, contact names, URLs, filenames, SFTP credentials, and media metadata are no longer written to release logs.
      Fix: log packet type/ID only and explicitly redact sensitive fields. Add log rotation for `~/Library/Logs/Velquo/app.log` (`logger.rs:15–25`).

- [x] **Pin SFTP SSH host key** — Implemented TOFU pinning: the first verified connection stores the `SHA256:` fingerprint in `trusted_devices.json`, later connections require an exact match, and mismatches abort before authentication.
      Removed SHA-1 key exchange, MAC, and RSA-signature fallbacks; raised DH-GEX minimum to 2048 bits.
      Fix: pin the phone’s SSH host key or implement TOFU with a visible fingerprint. Remove weak `DH_G1_SHA1` / `HMAC_SHA1` fallbacks if compatible (`sftp.rs:555–604`).

## High — Logic & State

- [x] **Fix call-media pause/resume race** — Removed the Spotify/Music AppleScript fallback so call pause/resume only uses the MediaRemote/Control Center path. The post-call resume delay is now 1 second, giving an in-flight MediaRemote pause time to finish before resume runs.
      Pause task is async (`daemon.rs:2274–2292`); if the call is canceled first, resume drains empty `paused_sources` (`2309–2311`, `2337–2350`), then the pause task inserts sources (`2281–2289`) and media stays paused.  
      Fix: keep the pause/resume path on MediaRemote only and delay the resume check to 1 second, so a rejected call cannot resume before the pause has committed.

- [x] ~~**Resume media when disabling “Pause media on calls”**~~ — **Cancelled**: intentional behavior. Disabling the toggle means the user no longer wants Velquo to control playback, so previously paused media is not auto-resumed.
      `daemon.rs:2868–2881` clears `paused_sources` and disowns without resuming.  
      Fix: resume the drained sources, or explicitly leave them owned and inform the user.

- [x] **Tear down SFTP and file browser on unpair** — Implemented a shared `sftp_window_label` helper and `teardown_sftp`, which clears the cached session and closes the `sftp-*` window from both unpair paths. `open_file_browser_window` now refuses unpaired devices, and the existing pairing guards in `sftp_browse/download/delete` remain in place.
      `unpair_or_reject` (`daemon.rs:4398–4433`) and the `pair:false` branch (`2440–2460`) do not call `sftp_manager.clear_device`; `sftp-*` windows stay open.  
      `sftp_browse/download/delete` (`lib.rs:411–481`, `daemon.rs:5121–5168`) do not check pair state.  
      Fix: clear the SFTP manager, close the matching window, and enforce pairing in SFTP commands.

- [x] **Handle pair requests from already-paired devices correctly** — Implemented a dedicated `PairState::Paired` arm: redundant `pair: true` requests are re-acknowledged, the device stays paired and reachable, no verification prompt is shown, and telemetry is refreshed.
      `handle_pair_packet` treats `PairState::Paired` like `NotPaired` and sets `RequestedByPeer` (`daemon.rs:2419–2431`), removing the device from `pairedDevices` in `App.tsx:273`.  
      Fix: separate the `Paired` arm and re-acknowledge/ignore redundant pair requests without changing state.

- [x] **Make notification IDs consistent across click, highlight, and dismiss** — `NSUserNotification.userInfo` now stores the raw notification ID, while `NSUserNotification.identifier` and internal removal matching normalize it. Click, highlight, and dismiss now all use the same raw `PhoneNotification.id`, and `notification_cancel` sends the raw ID back to the phone.

- [x] **Fix SFTP “unconfigured” response delivery** — `clear_device_and_take_waiters` now removes and returns pending handshake waiters before clearing the cached session, so the `errorMessage` path can deliver `SftpHandshakeOutcome::Unconfigured` and the dedicated UI appears. Added a regression test for waiter delivery.

- [x] **Fix updater resource leaks** — `check_for_update` now returns metadata without registering an updater resource in the main webview. `get_pending_update` is the only path that registers a handle, and `UpdateWindow` closes duplicate, superseded, replaced, skipped, closed, and post-install handles with `update.close()`. In-flight loads are sequence-guarded so stale responses release their own handles.

- [x] **Show update-check failures as errors, not “up to date”** — Added a dedicated `loadError` state. Failed checks now show a “Could not check for updates” screen with the error and a retry button, while a successful check with no update still shows “You have the latest version.”

- [x] ~~**Add `NSAppleEventsUsageDescription`**~~ — **Cancelled**: all Spotify/Music AppleScript fallbacks and the System Events prompt were removed. Remaining `osascript` calls use only Standard Additions for system volume and do not send Apple Events to another application. Accessibility prompting now uses `AXIsProcessTrustedWithOptions` directly.

## Medium

- [x] **Prevent run-command data loss** — Both add and remove now only persist to the trusted record after successfully mutating a live `DeviceEntry`. Missing entries or failed device locks return without overwriting the saved command list and log a warning.

- [x] **Make the add-command modal one-shot** — The signal is now nullable and consumed by `DeviceSettingsView` immediately after it opens the modal. Remounting the settings view no longer reopens the add-command modal; only a new `velquo://open-runcommand-setup` event can trigger it again.

- [x] **Fix update error label** — The Settings “Check for updates” control now shows “Check failed” with red error styling when a check fails, and its tooltip makes the retry action explicit. A successful check with no update still shows “Up to date”.

- [x] **Handle text-share write failures** — Text shares no longer write `.txt` files. A single safe URL is opened immediately; any other text is copied to the clipboard with a macOS banner, and clipboard/open failures are recorded as `Failed` with no `saved_path`. Regular file shares still save to the configured folder.

- [ ] **Surface failed transfers in the UI**  
      `DeviceControlView.tsx:802–817` filters only `InProgress` and `Completed`; `Failed` transfers disappear immediately. Dropped-file errors only go to `console.error` (`App.tsx:348–355`).  
      Fix: render failed items with their `error` text and optionally a retry action.

- [x] **Fix album-art request retry blocking** — `album_art_in_flight` now stores the request time, expires after 5 seconds, and is cleared immediately if sending the request fails. Expired entries are pruned on metadata updates so stale URLs cannot block retries or grow the map. Added expiry tests.

- [x] **Abort release when fresh updater signature is missing** — The release script now deletes any stale `.sig` before building, refuses to write `latest.json` if the fresh signature is missing or empty, and never falls back to the previous release’s signature.

- [x] ~~**Fix remote-input dialog controlled state**~~ — **Cancelled**: omitting `onOpenChange` is intentional. The dialog must capture Escape and outside interactions for the Android device, and only the explicit X button should close it. The observed auto-dismiss is a separate issue caused by `open` depending on `device.reachable`, which closes the dialog when the device briefly disconnects.

- [x] **Remove or wire up the dead in-device pairing banner** — Removed the unreachable pairing banner from the device control page. Unpaired devices remain handled exclusively by the Pair Device page; all other screens continue to operate on paired devices only.

- [x] **Remove dead notification-dismiss branch or implement actions** — Implemented a native **Dismiss** action on every dismissable phone notification banner. The action button uses the private `_showsButtons` flag so banners remain auto-dismissing instead of switching to persistent alert mode, and clicking it cancels the corresponding notification on the phone.

## Low / Cleanup

- [ ] Catch unhandled `invoke()` rejections in pairing buttons, toggles, and run-command removal (`App.tsx:484–616`, `DeviceControlView.tsx:141–201`, `DeviceSettingsView.tsx:490`).
- [x] Guard `handleSeekClick` against `rect.width == 0` — The seek handler now ignores clicks when the seek bar has no measurable width, preventing NaN/Infinity seek targets and invalid progress animation.
- [x] URL-encode `device_id` in the file-browser query — The file-browser window URL now percent-encodes the device ID; the frontend `URLSearchParams` decodes it automatically.
- [ ] Reject/ignore IPv6 in `probe_device_ip` or use a matching socket (`daemon.rs:1195–1209`).
- [x] Remove unused helpers — Removed `is_macos_audio_output_running`, the unused `share_text` / `share_request_update` constructors, `has_online_paired_device` / `broadcast_to_paired_devices`, and `velquo_mr_get` / `velquo_mr_control`.
- [x] Remove or handle advertised-but-unhandled `PACKET_TYPE_MOUSEPAD_ECHO` — Removed the unused echo constant and stopped advertising it in both capability lists. Velquo never requests mousepad acknowledgements, so no compliant peer should send it.
- [x] Remove unread fields — Removed `CachedAlbumArt.itunes_checked` and `PausedMediaTarget.observed_paused`.
- [x] Populate or remove `DeviceView.storage_free_gb` — Removed the always-`None` field from the Rust device model, initialization/reconnect logic, and the TypeScript device type.
- [x] ~~**Set a real CSP** instead of `"csp": null` (`tauri.conf.json:34–36`), allowing Tauri, Google Fonts, iTunes, and GitHub as needed.~~ — **Cancelled**
- [ ] **Remove the fragile AppKit ivar mirror** in `mark_menu_icons_as_template` (`lib.rs:824–882`) or add version/layout guards; it is undefined behavior if AppKit changes.
- [x] **Replace deprecated `NSUserNotification`** — Migrated to `UserNotifications`: authorization request, category-based Dismiss action, banner/sound/list foreground presentation, click and dismiss routing, identifier-based removal, and active-device suppression when the matching device control page is focused. Removed the deprecated API, private `_showsButtons`, and the old alert-style Info.plist key.
- [x] Retry media bridge startup if dylib setup fails — The bridge supervisor now retries dylib preparation every 10 seconds in the background instead of exiting. Thread-spawn failures reset `MR_STREAM_STARTED` so a future startup attempt can run.
- [x] ~~Consider removing the project-wide “no strict equality” ESLint rule (`eslint.config.js:20–60`, `165`)~~ — **Cancelled**: the rule is intentional project style.
- [x] ~~Update README/docs stale versions (`README.md:44` says `0.1.0`; `docs/releasing.md` examples use `0.3.0`).~~ — **Cancelled**

## Verification

- [ ] Reproduce unpaired-peer issue on a real LAN: connect with a self-signed client cert, send `share.request`, `ping`, and `mpris.request`; confirm they are rejected after the fix.
- [ ] Reproduce file/art MITM and unpaired payload injection; verify pinned-cert rejection.
- [ ] Test call ringing → immediate cancel; verify media resumes after the 1-second resume delay.
- [ ] Test unpair while file browser is open; verify window closes and SFTP is inaccessible.
- [ ] Test macOS notification click/highlight/dismiss with an ID containing `org.kde.kdeconnect_tp::`.
- [ ] Test SFTP “not configured” path; verify the dedicated UI appears.
- [ ] Test update check with the network disabled; verify an error state, not “latest version”.
- [ ] Run `cargo clippy -- -D warnings`, `cargo fmt --check`, and the predecessor's frontend checks after fixes.

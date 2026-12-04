use crate::kdeconnect::daemon::*;
use crate::kdeconnect::packet::*;
use anyhow::{anyhow, Result};
use std::collections::HashSet;
use std::process::{ExitStatus, Stdio};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::io::{AsyncRead, AsyncReadExt};
use tokio::process::Command;
use uuid::Uuid;

/// A paired device may request a configured command at any time, so the
/// runtime and the memory a single request can consume are both bounded.
const RUN_COMMAND_TIMEOUT: Duration = Duration::from_secs(30);
/// Per-stream cap. Output beyond this is drained but not retained.
const MAX_OUTPUT_BYTES: usize = 64 * 1024;
/// Conventional exit code for a timed-out process.
const TIMEOUT_EXIT_CODE: i32 = 124;

/// Rejects a second request for the same device/key while the first is still
/// running, so a paired device cannot occupy the blocking pool by re-triggering
/// one command in a loop.
pub(crate) struct RunCommandGate {
    in_flight: Mutex<HashSet<(String, String)>>,
}

impl RunCommandGate {
    pub(crate) fn new() -> Self {
        Self {
            in_flight: Mutex::new(HashSet::new()),
        }
    }

    /// Claims the device/key pair, returning false when it is already running.
    fn try_begin(&self, device_id: &str, key: &str) -> bool {
        let mut guard = self.in_flight.lock().unwrap_or_else(|e| e.into_inner());
        guard.insert((device_id.to_string(), key.to_string()))
    }

    fn finish(&self, device_id: &str, key: &str) {
        let mut guard = self.in_flight.lock().unwrap_or_else(|e| e.into_inner());
        guard.remove(&(device_id.to_string(), key.to_string()));
    }
}

/// Releases the gate slot when the spawned run finishes, including on a panic.
struct RunCommandLease {
    daemon: Arc<KdeConnectDaemon>,
    device_id: String,
    key: String,
}

impl Drop for RunCommandLease {
    fn drop(&mut self) {
        self.daemon
            .run_command_gate
            .finish(&self.device_id, &self.key);
    }
}

struct CapturedOutput {
    stdout: Vec<u8>,
    stderr: Vec<u8>,
    stdout_truncated: bool,
    stderr_truncated: bool,
}

enum CommandOutcome {
    /// The process exited within the timeout.
    Exited(CapturedOutput, ExitStatus),
    /// The process was killed for exceeding `RUN_COMMAND_TIMEOUT`.
    TimedOut,
    /// The process could not be started or reaped.
    Failed(String),
}

/// Reads until EOF, retaining at most `limit` bytes. The rest is drained so the
/// child never blocks on a full pipe.
async fn read_capped<R>(reader: Option<R>, limit: usize) -> (Vec<u8>, bool)
where
    R: AsyncRead + Unpin,
{
    let Some(mut reader) = reader else {
        return (Vec::new(), false);
    };
    let mut collected: Vec<u8> = Vec::new();
    let mut buf = [0u8; 8192];
    let mut truncated = false;
    loop {
        match reader.read(&mut buf).await {
            Ok(0) => break,
            Ok(n) => {
                let room = limit.saturating_sub(collected.len());
                if room == 0 {
                    truncated = true;
                    continue;
                }
                let take = room.min(n);
                collected.extend_from_slice(&buf[..take]);
                if take < n {
                    truncated = true;
                }
            }
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(_) => {
                truncated = true;
                break;
            }
        }
    }
    (collected, truncated)
}

async fn run_command(command: &str, timeout: Duration, max_bytes: usize) -> CommandOutcome {
    let mut child = match Command::new("/bin/sh")
        .arg("-c")
        .arg(command)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
    {
        Ok(child) => child,
        Err(error) => return CommandOutcome::Failed(format!("failed to start command: {error}")),
    };

    let stdout = child.stdout.take();
    let stderr = child.stderr.take();
    let capture = async {
        let (out, err) = tokio::join!(
            read_capped(stdout, max_bytes),
            read_capped(stderr, max_bytes)
        );
        let status = child.wait().await;
        (out, err, status)
    };

    // The future is dropped here, so the child is borrowable again below.
    let outcome = tokio::time::timeout(timeout, capture).await;
    match outcome {
        Ok((out, err, Ok(status))) => CommandOutcome::Exited(
            CapturedOutput {
                stdout: out.0,
                stderr: err.0,
                stdout_truncated: out.1,
                stderr_truncated: err.1,
            },
            status,
        ),
        Ok((_, _, Err(error))) => {
            CommandOutcome::Failed(format!("failed to wait for command: {error}"))
        }
        Err(_) => {
            log::warn!("[runcommand] Command exceeded {timeout:?}, killing it");
            let _ = child.start_kill();
            let _ = child.wait().await;
            CommandOutcome::TimedOut
        }
    }
}

fn output_lines(bytes: &[u8], truncated: bool) -> Vec<String> {
    let text = String::from_utf8_lossy(bytes);
    let mut lines: Vec<String> = text.lines().map(|line| line.to_string()).collect();
    if truncated {
        lines.push(format!("[output truncated at {MAX_OUTPUT_BYTES} bytes]"));
    }
    lines
}

impl KdeConnectDaemon {
    pub(super) fn serialize_command_list_json(commands: &[RunCommandItem]) -> String {
        let mut map = serde_json::Map::new();
        for item in commands {
            let mut obj = serde_json::Map::new();
            obj.insert("name".into(), serde_json::json!(item.name));
            obj.insert("command".into(), serde_json::json!(item.command));
            map.insert(item.key.clone(), serde_json::Value::Object(obj));
        }
        serde_json::to_string(&map).unwrap_or_else(|_| "{}".to_string())
    }

    pub fn send_host_runcommands_to_device(&self, device_id: &str) {
        let cmds_json = {
            let devices = self.devices.lock().unwrap_or_else(|e| e.into_inner());
            let Some(entry) = devices.get(device_id) else {
                return;
            };
            if entry.view.pair_state != PairState::Paired {
                return;
            }
            Self::serialize_command_list_json(&entry.view.run_commands)
        };
        let pkt = NetworkPacket::runcommand_list(&cmds_json);
        let _ = self.send_packet_to_device(device_id, &pkt);
    }

    fn next_run_id() -> u32 {
        (current_millis() & 0x7FFF_FFFF) as u32
    }

    fn send_runcommand_started(daemon: &Arc<Self>, device_id: &str, command: &str, run_id: u32) {
        let mut body = serde_json::Map::new();
        body.insert("commandStarted".into(), serde_json::json!(true));
        body.insert("command".into(), serde_json::json!(command));
        body.insert("id".into(), serde_json::json!(run_id));
        let _ = daemon.send_packet_to_device(
            device_id,
            &NetworkPacket::new(PACKET_TYPE_RUNCOMMAND_OUTPUT, body),
        );
    }

    fn send_runcommand_output(
        daemon: &Arc<Self>,
        device_id: &str,
        run_id: u32,
        stdout: Vec<String>,
        stderr: Vec<String>,
    ) {
        if stdout.is_empty() && stderr.is_empty() {
            return;
        }
        let mut body = serde_json::Map::new();
        body.insert("commandOutput".into(), serde_json::json!(true));
        body.insert("stdout".into(), serde_json::json!(stdout));
        body.insert("stderr".into(), serde_json::json!(stderr));
        body.insert("id".into(), serde_json::json!(run_id));
        let _ = daemon.send_packet_to_device(
            device_id,
            &NetworkPacket::new(PACKET_TYPE_RUNCOMMAND_OUTPUT, body),
        );
    }

    fn send_runcommand_finished(
        daemon: &Arc<Self>,
        device_id: &str,
        run_id: u32,
        success: bool,
        exit_code: i32,
    ) {
        let mut body = serde_json::Map::new();
        body.insert("commandFinished".into(), serde_json::json!(true));
        body.insert("success".into(), serde_json::json!(success));
        body.insert("exitCode".into(), serde_json::json!(exit_code));
        body.insert("id".into(), serde_json::json!(run_id));
        let _ = daemon.send_packet_to_device(
            device_id,
            &NetworkPacket::new(PACKET_TYPE_RUNCOMMAND_OUTPUT, body),
        );
    }

    pub fn add_device_run_command(&self, device_id: &str, name: &str, command: &str) -> Result<()> {
        let clean_name = name.trim();
        let clean_cmd = command.trim();
        if clean_name.is_empty() || clean_cmd.is_empty() {
            return Err(anyhow!("Command name and command string cannot be empty"));
        }

        let item = RunCommandItem {
            key: Uuid::new_v4().to_string(),
            name: clean_name.to_string(),
            command: clean_cmd.to_string(),
        };

        let mut is_online_and_paired = false;
        let mut updated_list = None;
        match self.devices.lock() {
            Ok(mut devices) => {
                if let Some(entry) = devices.get_mut(device_id) {
                    entry.view.run_commands.push(item);
                    is_online_and_paired =
                        entry.view.reachable && entry.view.pair_state == PairState::Paired;
                    log::info!(
                        "[runcommand] Added command for '{}' ({}); total={}",
                        entry.view.device_name,
                        device_id,
                        entry.view.run_commands.len()
                    );
                    updated_list = Some(entry.view.run_commands.clone());
                } else {
                    log::warn!(
                        "[runcommand] Device '{}' is not present; command was not added",
                        device_id
                    );
                }
            }
            Err(_) => {
                log::warn!(
                    "[runcommand] Failed to lock devices while adding command for '{}'",
                    device_id
                );
            }
        }

        let Some(updated_list) = updated_list else {
            return Ok(());
        };

        {
            let mut trusted = self
                .trusted_devices
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            if let Some(rec) = trusted.get_mut(device_id) {
                rec.run_commands = updated_list;
            }
        }
        self.save_trusted_devices();
        self.notify_ui();

        if is_online_and_paired {
            self.send_host_runcommands_to_device(device_id);
        }

        Ok(())
    }

    pub fn remove_device_run_command(&self, device_id: &str, key: &str) -> Result<()> {
        let mut is_online_and_paired = false;
        let mut updated_list = None;
        match self.devices.lock() {
            Ok(mut devices) => {
                if let Some(entry) = devices.get_mut(device_id) {
                    entry.view.run_commands.retain(|c| c.key != key);
                    is_online_and_paired =
                        entry.view.reachable && entry.view.pair_state == PairState::Paired;
                    log::info!(
                        "[runcommand] Removed command key='{}' for '{}' ({})",
                        key,
                        entry.view.device_name,
                        device_id
                    );
                    updated_list = Some(entry.view.run_commands.clone());
                } else {
                    log::warn!(
                        "[runcommand] Device '{}' is not present; command '{}' was not removed",
                        device_id,
                        key
                    );
                }
            }
            Err(_) => {
                log::warn!(
                    "[runcommand] Failed to lock devices while removing command '{}' for '{}'",
                    key,
                    device_id
                );
            }
        }

        let Some(updated_list) = updated_list else {
            return Ok(());
        };

        {
            let mut trusted = self
                .trusted_devices
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            if let Some(rec) = trusted.get_mut(device_id) {
                rec.run_commands = updated_list;
            }
        }
        self.save_trusted_devices();
        self.notify_ui();

        if is_online_and_paired {
            self.send_host_runcommands_to_device(device_id);
        }

        Ok(())
    }

    pub(super) fn handle_runcommand_request(
        self: &Arc<Self>,
        device_id: &str,
        device_name: &str,
        packet: &NetworkPacket,
    ) {
        let is_paired = {
            let devices = self.devices.lock().unwrap_or_else(|e| e.into_inner());
            devices
                .get(device_id)
                .map(|d| d.view.pair_state == PairState::Paired)
                .unwrap_or(false)
        };
        if !is_paired {
            return;
        }

        if packet.get_bool("requestCommandList").unwrap_or(false) {
            self.send_host_runcommands_to_device(device_id);
            return;
        }

        if packet.body.contains_key("setup") {
            log::info!(
                "[runcommand] Device '{}' ({}) requested Run Command setup window",
                device_name,
                device_id
            );
            if let Ok(guard) = self.app_handle.lock() {
                if let Some(app) = guard.as_ref() {
                    app.open_main();
                    let _ = app.emit(
                        "velquo://open-runcommand-setup",
                        serde_json::json!({ "deviceId": device_id }),
                    );
                }
            }
            return;
        }

        let Some(key) = packet.get_str("key") else {
            return;
        };

        let maybe_cmd = {
            let devices = self.devices.lock().unwrap_or_else(|e| e.into_inner());
            devices
                .get(device_id)
                .and_then(|d| d.view.run_commands.iter().find(|c| c.key == key).cloned())
        };

        let Some(cmd_item) = maybe_cmd else {
            log::warn!(
                "[runcommand] Device '{}' requested unknown command key '{}'",
                device_name,
                key
            );
            return;
        };

        log::info!(
            "[runcommand] Executing command key='{}' triggered by '{}'",
            key,
            device_name
        );

        let daemon = Arc::clone(self);
        let dev_id = device_id.to_string();
        let key_owned = key.to_string();
        if !daemon.run_command_gate.try_begin(&dev_id, &key_owned) {
            log::warn!(
                "[runcommand] Ignoring duplicate request for key='{}' from '{}'; it is still running",
                key,
                device_name
            );
            let run_id = Self::next_run_id();
            Self::send_runcommand_started(&daemon, &dev_id, &cmd_item.command, run_id);
            Self::send_runcommand_finished(&daemon, &dev_id, run_id, false, 1);
            return;
        }

        let lease = RunCommandLease {
            daemon: Arc::clone(&daemon),
            device_id: dev_id.clone(),
            key: key_owned.clone(),
        };
        let cmd_str = cmd_item.command.clone();
        crate::runtime::spawn(async move {
            let _lease = lease;
            let run_id = Self::next_run_id();
            Self::send_runcommand_started(&daemon, &dev_id, &cmd_str, run_id);

            match run_command(&cmd_str, RUN_COMMAND_TIMEOUT, MAX_OUTPUT_BYTES).await {
                CommandOutcome::Exited(capture, status) => {
                    Self::send_runcommand_output(
                        &daemon,
                        &dev_id,
                        run_id,
                        output_lines(&capture.stdout, capture.stdout_truncated),
                        output_lines(&capture.stderr, capture.stderr_truncated),
                    );
                    Self::send_runcommand_finished(
                        &daemon,
                        &dev_id,
                        run_id,
                        status.success(),
                        status.code().unwrap_or(0),
                    );
                }
                CommandOutcome::TimedOut => {
                    Self::send_runcommand_output(
                        &daemon,
                        &dev_id,
                        run_id,
                        Vec::new(),
                        vec![format!(
                            "[command timed out after {}s and was killed]",
                            RUN_COMMAND_TIMEOUT.as_secs()
                        )],
                    );
                    Self::send_runcommand_finished(
                        &daemon,
                        &dev_id,
                        run_id,
                        false,
                        TIMEOUT_EXIT_CODE,
                    );
                }
                CommandOutcome::Failed(message) => {
                    log::error!(
                        "[runcommand] Command key='{}' failed: {}",
                        key_owned,
                        message
                    );
                    Self::send_runcommand_output(
                        &daemon,
                        &dev_id,
                        run_id,
                        Vec::new(),
                        vec![message],
                    );
                    Self::send_runcommand_finished(&daemon, &dev_id, run_id, false, 1);
                }
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gate_rejects_a_second_request_until_released() {
        let gate = RunCommandGate::new();
        assert!(gate.try_begin("device", "key"));
        assert!(!gate.try_begin("device", "key"));
        assert!(gate.try_begin("device", "other-key"));
        assert!(gate.try_begin("other-device", "key"));
        gate.finish("device", "key");
        assert!(gate.try_begin("device", "key"));
    }

    #[tokio::test]
    async fn read_capped_truncates_and_keeps_draining() {
        let data = vec![b'a'; 10_000];
        let (collected, truncated) = read_capped(Some(&data[..]), 1024).await;
        assert_eq!(collected.len(), 1024);
        assert!(truncated);
    }

    #[tokio::test]
    async fn read_capped_keeps_small_output_whole() {
        let (collected, truncated) = read_capped(Some(&b"hello"[..]), 1024).await;
        assert_eq!(collected.as_slice(), b"hello");
        assert!(!truncated);
    }

    #[tokio::test]
    async fn run_command_times_out_and_reaps_the_child() {
        let started = std::time::Instant::now();
        let outcome = run_command("sleep 30", Duration::from_millis(150), MAX_OUTPUT_BYTES).await;
        assert!(matches!(outcome, CommandOutcome::TimedOut));
        assert!(started.elapsed() < Duration::from_secs(10));
    }

    #[tokio::test]
    async fn run_command_caps_output_and_reports_success() {
        let outcome = run_command(
            "head -c 200000 /dev/zero",
            RUN_COMMAND_TIMEOUT,
            MAX_OUTPUT_BYTES,
        )
        .await;
        let CommandOutcome::Exited(capture, status) = outcome else {
            panic!("command should have exited");
        };
        assert!(status.success());
        assert_eq!(capture.stdout.len(), MAX_OUTPUT_BYTES);
        assert!(capture.stdout_truncated);
        assert!(!capture.stderr_truncated);
    }

    #[test]
    fn output_lines_appends_a_truncation_marker() {
        let lines = output_lines(b"one\ntwo\n", true);
        assert_eq!(lines.len(), 3);
        assert_eq!(lines[0], "one");
        assert!(lines[2].contains("truncated"));

        let plain = output_lines(b"one\ntwo\n", false);
        assert_eq!(plain, vec!["one".to_string(), "two".to_string()]);
    }
}

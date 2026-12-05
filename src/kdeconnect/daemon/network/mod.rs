use crate::kdeconnect::daemon::*;
use anyhow::Result;
use std::sync::Arc;

mod mdns;
mod monitor;
mod tcp;
mod udp;

impl KdeConnectDaemon {
    /// Starts TCP server, UDP discovery listener + periodic broadcaster, and mDNS service
    pub fn start(self: &Arc<Self>) {
        let daemon = Arc::clone(self);
        crate::runtime::spawn(async move {
            if let Err(e) = daemon.run_network_services().await {
                log::error!("[daemon] Fatal error starting network services: {:?}", e);
            }
        });
    }

    async fn run_network_services(self: Arc<Self>) -> Result<()> {
        let (tcp_listener, chosen_port) = tcp::bind_tcp_listener().await?;
        *self.tcp_port.lock().unwrap_or_else(|e| e.into_inner()) = chosen_port;
        self.notify_ui();

        let udp_sock = udp::bind_udp_discovery_socket()?;
        let udp_arc = Arc::new(udp_sock);
        *self.udp_socket.lock().unwrap_or_else(|e| e.into_inner()) = Some(Arc::clone(&udp_arc));
        log::info!(
            "[udp] Bound UDP socket on 0.0.0.0:{} (broadcast=true, reuse_addr=true, reuse_port=true)",
            UDP_PORT
        );

        tcp::spawn_tcp_accept_loop(Arc::clone(&self), tcp_listener);
        udp::spawn_udp_receive_loop(Arc::clone(&self), udp_arc);
        mdns::spawn_mdns(Arc::clone(&self), chosen_port);

        self.broadcast_udp_discovery().await;
        monitor::spawn_network_monitor(Arc::clone(&self));
        super::clipboard::spawn_clipboard_monitor(Arc::clone(&self));
        super::mpris::control::spawn_media_broadcaster(Arc::clone(&self));

        Ok(())
    }

    /// Returns true when at least one paired device has opted into being looked
    /// for while offline.
    ///
    /// Peers treat every discovery broadcast as an invitation to open a new link
    /// and drop the one they hold, so broadcasting is only ever done for a device
    /// whose owner asked for it. A device that is gone for good must not make the
    /// whole network churn, and finding new unpaired devices stays a manual
    /// action (the "Pair new device" page or the scan button).
    pub(super) fn should_auto_broadcast(&self) -> bool {
        let devices = self.devices.lock().unwrap_or_else(|e| e.into_inner());
        devices.values().any(should_broadcast_for)
    }
}

/// One device's vote on automatic discovery broadcasts.
fn should_broadcast_for(entry: &DeviceEntry) -> bool {
    entry.view.pair_state == PairState::Paired && !entry.view.reachable && entry.view.auto_reconnect
}

#[cfg(test)]
mod tests {
    use super::should_broadcast_for;
    use crate::kdeconnect::daemon::{DeviceEntry, DeviceView, PairState};

    fn view(pair_state: PairState, reachable: bool, auto_reconnect: bool) -> DeviceView {
        DeviceView {
            device_id: "device".into(),
            device_name: "Device".into(),
            device_type: "phone".into(),
            protocol_version: 8,
            address: "10.0.0.2".into(),
            tcp_port: 1716,
            reachable,
            pair_state,
            verification_key: None,
            cert_fingerprint: None,
            incoming_capabilities: Vec::new(),
            outgoing_capabilities: Vec::new(),
            last_seen_secs: 0,
            battery_charge: None,
            battery_charging: None,
            cellular_network_type: None,
            cellular_signal_strength: None,
            sim_signals: Vec::new(),
            now_playing: None,
            sync_clipboard: true,
            allow_presenter: true,
            sync_notifications: true,
            auto_copy_otp: true,
            pause_media_on_calls: true,
            auto_reconnect,
            save_location: String::new(),
            notifications: Vec::new(),
            run_commands: Vec::new(),
        }
    }

    fn entry(view: DeviceView) -> DeviceEntry {
        DeviceEntry {
            paired: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(true)),
            view,
            peer_cert_der: None,
            sender: None,
            abort_tx: None,
            connection_generation: 0,
            mpris_players: Default::default(),
            mpris_player_order: Vec::new(),
            active_mpris_player: None,
            album_art_cache: Default::default(),
            album_art_in_flight: Default::default(),
        }
    }

    #[test]
    fn an_offline_device_is_searched_for_only_when_it_opted_in() {
        assert!(should_broadcast_for(&entry(view(
            PairState::Paired,
            false,
            true
        ))));
        assert!(!should_broadcast_for(&entry(view(
            PairState::Paired,
            false,
            false
        ))));
    }

    #[test]
    fn a_connected_or_unpaired_device_never_triggers_a_broadcast() {
        assert!(!should_broadcast_for(&entry(view(
            PairState::Paired,
            true,
            true
        ))));
        assert!(!should_broadcast_for(&entry(view(
            PairState::NotPaired,
            false,
            true
        ))));
    }
}

use crate::kdeconnect::daemon::*;
use crate::kdeconnect::packet::*;
use std::net::IpAddr;
use std::sync::Arc;

/// Phone notification icons are ~96x96 PNGs. The cap is generous for a large
/// source icon while staying far below what a payload socket could stream.
pub(crate) const MAX_NOTIFICATION_ICON_BYTES: usize = 512 * 1024;

impl KdeConnectDaemon {
    /// Fetches the app icon attached to a notification packet.
    ///
    /// The phone sends the bytes only when the icon changed, and always sends
    /// `payloadHash`. A packet without a payload therefore means "use the icon
    /// you already have for this hash"; if the bounded cache dropped it, the
    /// notification simply renders without an icon.
    pub(super) fn fetch_notification_icon(
        self: &Arc<Self>,
        device_id: &str,
        device_name: &str,
        peer_ip: IpAddr,
        icon_key: Option<&str>,
        packet: &NetworkPacket,
    ) {
        let Some(icon_key) = icon_key else {
            return;
        };
        let Some(port) = packet.payload_port() else {
            return;
        };
        let expected_bytes = packet.payload_size.unwrap_or(0).max(0) as usize;
        if expected_bytes == 0 {
            return;
        }
        if expected_bytes > MAX_NOTIFICATION_ICON_BYTES {
            log::warn!(
                "[notification-icon] Icon payload from '{}' too large ({} bytes), ignoring",
                device_name,
                expected_bytes
            );
            return;
        }
        if self.get_notification_icon(device_id, icon_key).is_some() {
            return;
        }

        #[cfg(target_os = "macos")]
        {
            let daemon = Arc::clone(self);
            let device_id = device_id.to_string();
            let device_name = device_name.to_string();
            let icon_key = icon_key.to_string();
            tokio::spawn(async move {
                match daemon
                    .download_payload_data_url(
                        &device_id,
                        peer_ip,
                        port,
                        expected_bytes,
                        MAX_NOTIFICATION_ICON_BYTES,
                        "Notification icon",
                    )
                    .await
                {
                    Ok(data_url) => {
                        daemon
                            .notification_icon_store
                            .lock()
                            .unwrap_or_else(|e| e.into_inner())
                            .insert(&device_id, &icon_key, data_url);
                        log::info!(
                            "[notification-icon] Cached app icon '{}' from '{}' ({} bytes)",
                            icon_key,
                            device_name,
                            expected_bytes
                        );
                        daemon.notify_ui();
                    }
                    Err(error) => log::warn!(
                        "[notification-icon] Failed to fetch icon from '{}': {error:#}",
                        device_name
                    ),
                }
            });
        }
        #[cfg(not(target_os = "macos"))]
        {
            let _ = (device_id, device_name, peer_ip, port);
        }
    }
}

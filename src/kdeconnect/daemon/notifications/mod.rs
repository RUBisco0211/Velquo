mod cancel;
mod format;
mod icons;
mod otp;
use crate::kdeconnect::daemon::*;
use crate::kdeconnect::packet::*;
use anyhow::Result;
use std::net::IpAddr;
use std::sync::Arc;

impl KdeConnectDaemon {
    /// Dismiss a notification using the raw ID exposed to the UI. Internal list and macOS
    /// notification-center matching always compares normalized IDs.
    pub fn dismiss_device_notification(
        &self,
        device_id: &str,
        notification_id: &str,
    ) -> Result<()> {
        let _ = self.send_packet_to_device(
            device_id,
            &NetworkPacket::notification_cancel(notification_id),
        );
        let norm_target = Self::normalize_notif_id(notification_id);
        if let Ok(mut devices) = self.devices.lock() {
            if let Some(entry) = devices.get_mut(device_id) {
                entry
                    .view
                    .notifications
                    .retain(|n| Self::normalize_notif_id(&n.id) != norm_target);
            }
        }
        Self::remove_macos_notifications(device_id, &[norm_target]);
        self.notify_ui();
        Ok(())
    }

    pub(super) fn handle_notification_packet(
        self: &Arc<Self>,
        device_id: &str,
        device_name: &str,
        peer_ip: IpAddr,
        packet: &NetworkPacket,
    ) {
        let is_cancel = packet.get_bool("isCancel").unwrap_or(false);
        let raw_id_original = packet.get_str("id").unwrap_or("").to_string();
        let norm_id = Self::normalize_notif_id(&raw_id_original);

        if !self.is_device_notifications_allowed(device_id) {
            return;
        }

        if packet.get_bool("request").unwrap_or(false) {
            return;
        }

        if norm_id.is_empty() {
            return;
        }

        if is_cancel {
            cancel::handle_notification_cancel(self, device_id, &norm_id);
            return;
        }

        let app_name = packet.get_str("appName").unwrap_or("").trim().to_string();
        if app_name.eq_ignore_ascii_case("KDE Connect") {
            return;
        }

        let title = packet.get_str("title").unwrap_or("").trim().to_string();
        let text = packet.get_str("text").unwrap_or("").trim().to_string();
        let ticker = packet.get_str("ticker").unwrap_or("").trim().to_string();

        if title.is_empty() && text.is_empty() && ticker.is_empty() {
            return;
        }

        let is_clearable = packet.get_bool("isClearable").unwrap_or(true);
        let is_request_answer = packet.get_bool("requestAnswer").unwrap_or(false);
        let is_silent = packet.get_bool("silent").unwrap_or(false);
        let timestamp_ms = packet
            .get_i64("time")
            .filter(|&t| t > 0)
            .unwrap_or_else(current_millis);

        let actions = format::sanitize_actions(&packet.get_string_list("actions"));
        // The phone only sends this for notifications that accept a remote reply.
        let request_reply_id = packet
            .get_str("requestReplyId")
            .map(str::trim)
            .filter(|id| !id.is_empty())
            .map(str::to_string);
        let group_name = packet
            .get_str("groupName")
            .map(str::trim)
            .filter(|name| !name.is_empty())
            .map(str::to_string);
        let conversation = format::parse_conversation(packet.body.get("conversation"));
        // `payloadHash` is always present when the phone has an icon for this
        // notification; the bytes themselves are only re-sent when they changed.
        let icon_key = packet
            .get_str("payloadHash")
            .map(str::trim)
            .filter(|hash| !hash.is_empty())
            .map(str::to_string);

        self.fetch_notification_icon(device_id, device_name, peer_ip, icon_key.as_deref(), packet);

        let combined = format!("{} {} {}", title, text, ticker);
        let otp_code = Self::extract_otp_code(&combined);

        let notif_item = PhoneNotification {
            id: raw_id_original.clone(),
            app_name: if app_name.is_empty() {
                device_name.to_string()
            } else {
                app_name.clone()
            },
            title: title.clone(),
            text: text.clone(),
            ticker: ticker.clone(),
            is_clearable,
            timestamp_ms,
            otp_code: otp_code.clone(),
            actions: actions.clone(),
            request_reply_id: request_reply_id.clone(),
            group_name,
            conversation,
            icon_key,
        };

        let incoming_pkg = Self::extract_notif_package(&norm_id).map(|s| s.to_string());
        let incoming_is_generic_summary = Self::is_generic_summary_placeholder(&notif_item);

        let mut is_new_or_changed = false;
        let mut is_new_otp = false;
        if let Ok(mut devices) = self.devices.lock() {
            if let Some(entry) = devices.get_mut(device_id) {
                // If this incoming notification is a generic group-summary placeholder (`|null|`)
                // and we already have a specific notification for the same package, ignore the redundant summary card!
                if incoming_is_generic_summary {
                    if let Some(ref pkg) = incoming_pkg {
                        let has_specific = entry.view.notifications.iter().any(|n| {
                            let n_norm = Self::normalize_notif_id(&n.id);
                            Self::extract_notif_package(&n_norm) == Some(pkg.as_str())
                                && !Self::is_generic_summary_placeholder(n)
                        });
                        if has_specific {
                            return;
                        }
                    }
                } else if let Some(ref pkg) = incoming_pkg {
                    // Conversely, when a specific notification arrives for a package, remove any generic summary placeholder for that package
                    entry.view.notifications.retain(|n| {
                        let n_norm = Self::normalize_notif_id(&n.id);
                        let same_pkg = Self::extract_notif_package(&n_norm) == Some(pkg.as_str());
                        !(same_pkg && Self::is_generic_summary_placeholder(n))
                    });
                }

                if let Some(existing) = entry
                    .view
                    .notifications
                    .iter_mut()
                    .find(|n| Self::normalize_notif_id(&n.id) == norm_id)
                {
                    if existing.title != notif_item.title
                        || existing.text != notif_item.text
                        || existing.ticker != notif_item.ticker
                    {
                        is_new_or_changed = true;
                    }
                    if notif_item.otp_code.is_some() && existing.otp_code != notif_item.otp_code {
                        is_new_otp = true;
                    }
                    *existing = notif_item;
                } else {
                    is_new_or_changed = true;
                    if notif_item.otp_code.is_some() {
                        is_new_otp = true;
                    }
                    entry.view.notifications.insert(0, notif_item);
                }

                entry
                    .view
                    .notifications
                    .sort_by_key(|b| std::cmp::Reverse(b.timestamp_ms));
                if entry.view.notifications.len() > 25 {
                    entry.view.notifications.truncate(25);
                }
            }
        }

        self.notify_ui();

        let notif_heading = if !app_name.is_empty() {
            format!("{} • {}", app_name, device_name)
        } else {
            device_name.to_string()
        };
        let notif_body = if !title.is_empty() && !text.is_empty() && title != app_name {
            format!("{}: {}", title, text)
        } else if !text.is_empty() {
            text.clone()
        } else if !ticker.is_empty() {
            ticker.clone()
        } else {
            title.clone()
        };

        // If an OTP is detected, auto-copy it when enabled and fresh.
        if otp::maybe_auto_copy_otp(
            self,
            device_id,
            device_name,
            &app_name,
            &raw_id_original,
            &notif_body,
            otp_code.as_deref(),
            is_new_otp,
            is_silent,
            timestamp_ms,
        ) {
            return;
        }

        // For non-OTP live, non-silent notifications, show the standard native macOS notification
        if is_new_or_changed && !is_request_answer && !is_silent {
            Self::show_macos_phone_notification(
                &notif_heading,
                &notif_body,
                device_id,
                &raw_id_original,
                &actions,
                request_reply_id.as_deref(),
            );
        }
    }

    /// Activates one of the action buttons the phone offered for a notification.
    pub fn send_notification_action(
        &self,
        device_id: &str,
        notification_id: &str,
        action: &str,
    ) -> Result<()> {
        log::info!(
            "[notification-out] Activating action '{}' on a notification from '{}'",
            action,
            device_id
        );
        self.send_packet_to_device(
            device_id,
            &NetworkPacket::notification_action(notification_id, action),
        )
    }

    /// Sends reply text into the phone's RemoteInput for a chat notification.
    pub fn send_notification_reply(
        &self,
        device_id: &str,
        request_reply_id: &str,
        message: &str,
    ) -> Result<()> {
        let message = message.trim();
        if message.is_empty() {
            return Ok(());
        }
        log::info!(
            "[notification-out] Sending a {} char reply to '{}'",
            message.len(),
            device_id
        );
        self.send_packet_to_device(
            device_id,
            &NetworkPacket::notification_reply(request_reply_id, message),
        )
    }

    /// Decoded PNG data URL for a phone app icon, or `None` while it has not
    /// been fetched yet or after it fell out of the bounded cache.
    pub fn get_notification_icon(&self, device_id: &str, icon_key: &str) -> Option<Arc<str>> {
        self.notification_icon_store
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(device_id, icon_key)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ordinary_notifications_are_not_filtered_by_messenger_brand() {
        let config = std::env::temp_dir().join(format!(
            "velquo-notification-policy-{}",
            uuid::Uuid::new_v4()
        ));
        std::fs::create_dir(&config).unwrap();
        let records = serde_json::json!({"phone": {
            "device_id":"phone", "device_name":"Phone", "device_type":"phone",
            "protocol_version":8, "cert_der":[]
        }});
        std::fs::write(
            config.join("trusted_devices.json"),
            serde_json::to_vec(&records).unwrap(),
        )
        .unwrap();
        // Older installations must no longer suppress these messages either.
        std::fs::write(
            config.join("app_settings.json"),
            br#"{"ignore_whatsapp_conversations":true,"language":"en"}"#,
        )
        .unwrap();
        let daemon = KdeConnectDaemon::new(
            config.clone(),
            config.join("downloads"),
            config.join("app.log"),
        )
        .unwrap();
        for (index, (name, package)) in [
            ("WhatsApp", "com.whatsapp"),
            ("WhatsApp Business", "com.whatsapp.w4b"),
            ("Example Messenger", "org.example.chat"),
        ]
        .into_iter()
        .enumerate()
        {
            let body = serde_json::json!({
                "id": format!("0|{package}|{index}|message|1000"),
                "appName":name,"title":"A message","text":"Hello from a friend","silent":true
            });
            daemon.handle_notification_packet(
                "phone",
                "Phone",
                std::net::IpAddr::V4(std::net::Ipv4Addr::LOCALHOST),
                &NetworkPacket::new(PACKET_TYPE_NOTIFICATION, body.as_object().unwrap().clone()),
            );
        }
        let snapshot = daemon.get_devices_list();
        let names: std::collections::HashSet<_> = snapshot[0]
            .notifications
            .iter()
            .map(|n| n.app_name.as_str())
            .collect();
        std::fs::remove_dir_all(&config).unwrap();
        assert_eq!(
            names,
            std::collections::HashSet::from(["WhatsApp", "WhatsApp Business", "Example Messenger"])
        );
    }
}

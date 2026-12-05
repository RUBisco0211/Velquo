use crate::kdeconnect::daemon::*;
use serde_json::Value;

/// Maximum number of action buttons offered on one macOS notification. macOS
/// banners get crowded beyond three, and `Dismiss` needs one of the slots.
pub(crate) const MAX_REMOTE_NOTIFICATION_ACTIONS: usize = 3;

/// Titles the phone offered as remote actions, trimmed, de-duplicated and
/// capped. The phone matches a reply by exact title, so the order and spelling
/// of what survives here matter.
pub(crate) fn sanitize_actions(raw: &[String]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for action in raw {
        let title = action.trim();
        if title.is_empty() || title.len() > 60 {
            continue;
        }
        if out.iter().any(|existing| existing == title) {
            continue;
        }
        out.push(title.to_string());
        if out.len() == MAX_REMOTE_NOTIFICATION_ACTIONS {
            break;
        }
    }
    out
}

/// Parses the phone's `conversation` array (Android MessagingStyle history).
/// Empty senders fall back to the empty string so the UI can render the content
/// on its own line.
pub(crate) fn parse_conversation(raw: Option<&Value>) -> Vec<ConversationMessage> {
    let Some(items) = raw.and_then(Value::as_array) else {
        return Vec::new();
    };
    items
        .iter()
        .filter_map(|item| {
            let content = item.get("content").and_then(Value::as_str)?.trim();
            if content.is_empty() {
                return None;
            }
            Some(ConversationMessage {
                sender: item
                    .get("sender")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .trim()
                    .to_string(),
                content: content.to_string(),
            })
        })
        .collect()
}

impl KdeConnectDaemon {
    pub(crate) fn normalize_notif_id(raw: &str) -> String {
        let mut s = raw.replace(['\r', '\n'], "").trim().to_string();
        if let Some(idx) = s.find("org.kde.kdeconnect_tp::") {
            s = s[idx + "org.kde.kdeconnect_tp::".len()..].to_string();
        }
        s
    }

    pub(super) fn extract_notif_package(norm_id: &str) -> Option<&str> {
        // Android StatusBarNotification key format: `userId|packageName|id|tag|uid`
        let mut parts = norm_id.split('|');
        let _user = parts.next()?;
        let pkg = parts.next()?;
        if pkg.contains('.') {
            Some(pkg)
        } else {
            None
        }
    }

    pub(super) fn is_group_summary_notif_id(norm_id: &str) -> bool {
        // Group summary notifications typically have `null` as the 4th pipe-separated segment (`tag`)
        let parts: Vec<&str> = norm_id.split('|').collect();
        parts.len() >= 4 && parts[3] == "null"
    }

    pub(super) fn is_generic_summary_placeholder(n: &PhoneNotification) -> bool {
        let norm = Self::normalize_notif_id(&n.id);
        let title_generic = n.title.is_empty() || n.title.eq_ignore_ascii_case(&n.app_name);
        let body_redacted = n
            .text
            .to_ascii_lowercase()
            .contains("sensitive notification content hidden");
        Self::is_group_summary_notif_id(&norm) && (title_generic || body_redacted)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn actions_keep_order_and_drop_duplicates() {
        let raw = vec![
            "Mute".to_string(),
            " Mute ".to_string(),
            " Mark as read".to_string(),
            "".to_string(),
        ];
        assert_eq!(
            sanitize_actions(&raw),
            vec!["Mute".to_string(), "Mark as read".to_string()]
        );
    }

    #[test]
    fn actions_are_capped_at_the_banner_limit() {
        let raw: Vec<String> = (0..6).map(|i| format!("Action {i}")).collect();
        assert_eq!(
            sanitize_actions(&raw).len(),
            MAX_REMOTE_NOTIFICATION_ACTIONS
        );
    }

    #[test]
    fn conversation_skips_entries_without_content() {
        let raw = json!([
            {"sender": "Ana", "content": "hi"},
            {"sender": "Ana", "content": "   "},
            {"content": "no sender"},
        ]);
        let parsed = parse_conversation(Some(&raw));
        assert_eq!(parsed.len(), 2);
        assert_eq!(parsed[0].sender, "Ana");
        assert_eq!(parsed[1].sender, "");
        assert_eq!(parsed[1].content, "no sender");
    }

    #[test]
    fn conversation_tolerates_a_missing_field() {
        assert!(parse_conversation(None).is_empty());
        assert!(parse_conversation(Some(&json!("nope"))).is_empty());
    }
}

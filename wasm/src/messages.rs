use serde::Serialize;
use wechat_protocol::wire;

#[derive(Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TextMessage {
    pub id: String,
    /// Who wrote the message; in a group, the member who posted it.
    pub talker: String,
    /// The account that received a direct message.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub listener: Option<String>,
    /// The group the message was posted in.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub room: Option<String>,
    pub text: String,
    pub timestamp: u32,
}

pub fn text_messages(commands: Vec<wire::SyncCommand>, username: &str) -> Vec<TextMessage> {
    commands
        .into_iter()
        .filter(|command| command.id == 5)
        .filter_map(|command| wire::decode_add_message(&command.payload, username).ok())
        .filter_map(incoming_text)
        .collect()
}

/// Incoming text with a server message ID. A group message names its member
/// sender in the content; one without a valid sender is skipped, never credited
/// to the group.
fn incoming_text(message: wire::AddMessage) -> Option<TextMessage> {
    if message.message_type != 1 || message.outgoing {
        return None;
    }
    let (id, text) = (message.server_message_id?, message.content_text?);
    let timestamp = message.created_at;
    if message.from.ends_with("@chatroom") {
        let (sender, body) = group_sender(&text)?;
        Some(TextMessage {
            id,
            talker: sender.into(),
            listener: None,
            room: Some(message.from),
            text: body.into(),
            timestamp,
        })
    } else {
        Some(TextMessage {
            id,
            talker: message.from,
            listener: Some(message.to),
            room: None,
            text,
            timestamp,
        })
    }
}

/// Split group content into its sender and text. As in agent-wechat's daemon,
/// the sender is a plain identity of at most 512 bytes before the first `:\n`,
/// and never a group.
fn group_sender(text: &str) -> Option<(&str, &str)> {
    let (sender, body) = text.split_once(":\n")?;
    let valid = !sender.is_empty()
        && sender.len() <= 512
        && !sender.chars().any(char::is_control)
        && !sender.ends_with("@chatroom");
    valid.then_some((sender, body))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn add_message(from: &str, to: &str, text: &str) -> wire::AddMessage {
        wire::AddMessage {
            from: from.into(),
            to: to.into(),
            peer: if to == "fixture-self" { from } else { to }.into(),
            sender_id: (!from.ends_with("@chatroom")).then(|| from.into()),
            outgoing: from == "fixture-self",
            server_message_id: Some("fixture-message".into()),
            numbered1: 0,
            message_type: 1,
            content: text.as_bytes().to_vec(),
            content_text: Some(text.into()),
            numbered6: 0,
            numbered7: 0,
            inline_data: vec![],
            created_at: 1700000000,
            msgsource: None,
            opaque11: None,
            numbered13: None,
            server_sequence: None,
            raw: vec![],
        }
    }

    #[test]
    fn direct_and_group_text_name_the_talker() {
        assert_eq!(
            incoming_text(add_message("fixture-peer", "fixture-self", "ding")),
            Some(TextMessage {
                id: "fixture-message".into(),
                talker: "fixture-peer".into(),
                listener: Some("fixture-self".into()),
                room: None,
                text: "ding".into(),
                timestamp: 1700000000,
            })
        );
        assert_eq!(
            incoming_text(add_message(
                "fixture-room@chatroom",
                "fixture-self",
                "fixture-member:\nding"
            )),
            Some(TextMessage {
                id: "fixture-message".into(),
                talker: "fixture-member".into(),
                listener: None,
                room: Some("fixture-room@chatroom".into()),
                text: "ding".into(),
                timestamp: 1700000000,
            })
        );
        let json = serde_json::to_value(
            incoming_text(add_message(
                "fixture-room@chatroom",
                "fixture-self",
                "fixture-member:\nline one\nline two",
            ))
            .unwrap(),
        )
        .unwrap();
        assert_eq!(json["text"], "line one\nline two");
        assert!(json.get("listener").is_none());
    }

    #[test]
    fn group_text_without_a_valid_sender_and_outgoing_text_are_skipped() {
        let long = format!("{}:\nding", "a".repeat(513));
        for text in [
            "ding",
            ":\nding",
            "other-room@chatroom:\nding",
            "bad\tsender:\nding",
            long.as_str(),
        ] {
            assert_eq!(
                incoming_text(add_message("fixture-room@chatroom", "fixture-self", text)),
                None,
                "{text:?}"
            );
        }
        assert_eq!(
            incoming_text(add_message("fixture-self", "fixture-room@chatroom", "dong")),
            None
        );
        let mut image = add_message("fixture-peer", "fixture-self", "<msg/>");
        image.message_type = 3;
        assert_eq!(incoming_text(image), None);
    }

    #[test]
    fn unhandled_sync_commands_are_skipped() {
        let messages = text_messages(
            vec![wire::SyncCommand {
                id: 9999,
                payload: vec![42],
            }],
            "fixture-self",
        );
        assert!(messages.is_empty());
    }
}

//! WebSocket message contract (`v1`). Every message is `{ "type", "payload" }`.

use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Debug, Clone, Deserialize)]
#[serde(tag = "type", content = "payload")]
pub enum ClientMessage {
    #[serde(rename = "session.hello", rename_all = "camelCase")]
    Hello {
        protocol_version: u32,
        content_version: String,
    },
    #[serde(rename = "session.ping")]
    Ping { t: f64 },
    #[serde(rename = "lobby.selectCharacter", rename_all = "camelCase")]
    SelectCharacter { character_id: String },
    #[serde(rename = "lobby.setReady")]
    SetReady { ready: bool },
    #[serde(rename = "run.start")]
    Start {},
    #[serde(rename = "run.replay")]
    Replay {},
    #[serde(rename = "player.input", rename_all = "camelCase")]
    Input {
        stage_id: String,
        seq: u64,
        #[serde(rename = "move")]
        move_dir: i8,
    },
    #[serde(rename = "player.action", rename_all = "camelCase")]
    Action {
        stage_id: String,
        seq: u64,
        action: String,
    },
    #[serde(rename = "shop.buy", rename_all = "camelCase")]
    Buy {
        stage_id: String,
        request_id: String,
        shop_instance_id: String,
        item_id: String,
    },
}

pub fn encode(kind: &str, payload: impl Serialize) -> String {
    #[derive(Serialize)]
    struct Envelope<'a, T> {
        #[serde(rename = "type")]
        kind: &'a str,
        payload: T,
    }
    serde_json::to_string(&Envelope { kind, payload }).expect("serializable message")
}

pub fn error(code: &str, detail: impl Into<String>) -> String {
    encode(
        "command.error",
        serde_json::json!({ "code": code, "detail": detail.into() }),
    )
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PlayerInfo {
    pub id: u32,
    pub name: String,
    pub character_id: Option<String>,
    pub ready: bool,
    pub connected: bool,
    pub is_host: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RoomState {
    pub room_code: String,
    pub phase: &'static str,
    pub host_id: u32,
    pub players: Vec<PlayerInfo>,
    pub max_players: usize,
    pub paused: bool,
    /// Milliseconds until a disconnected player's slot expires.
    pub reconnect_remaining_ms: Option<u64>,
    pub can_start: bool,
    pub start_blockers: Vec<&'static str>,
    pub cleared_stages: u32,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RunEnded {
    pub cleared_stages: u32,
    pub total_stages: u32,
    pub reason: &'static str,
}

pub fn parse(text: &str) -> Result<ClientMessage, String> {
    serde_json::from_str::<ClientMessage>(text).map_err(|e| {
        let kind = serde_json::from_str::<Value>(text)
            .ok()
            .and_then(|v| v.get("type").and_then(Value::as_str).map(str::to_string))
            .unwrap_or_default();
        format!("invalid message `{kind}`: {e}")
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_client_messages() {
        let m = parse(r#"{"type":"player.input","payload":{"stageId":"a-1","seq":3,"move":-1}}"#)
            .unwrap();
        assert!(matches!(
            m,
            ClientMessage::Input {
                seq: 3,
                move_dir: -1,
                ..
            }
        ));
        let m = parse(r#"{"type":"run.start","payload":{}}"#).unwrap();
        assert!(matches!(m, ClientMessage::Start {}));
        assert!(parse(r#"{"type":"nope","payload":{}}"#).is_err());
        let text = encode("room.state", serde_json::json!({"a": 1}));
        assert_eq!(text, r#"{"type":"room.state","payload":{"a":1}}"#);
    }
}

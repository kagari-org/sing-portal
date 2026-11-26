use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum ServerMessage {
    Sync {
        id: String,
        revision: String,
        selection_revision: String,
        selection: String,
        outbounds: Vec<Value>,
    },
    Test {
        id: String,
        kind: String,
        tag: String,
    },
    Select {
        id: String,
        outbound: String,
    },
    /// Asks the agent what the selector runs right now. Older agents do not
    /// understand this, so the server only sends it after the agent said it
    /// supports the query.
    CurrentSelection {
        id: String,
    },
}

impl ServerMessage {
    pub fn id(&self) -> &str {
        match self {
            ServerMessage::Sync { id, .. }
            | ServerMessage::Test { id, .. }
            | ServerMessage::Select { id, .. }
            | ServerMessage::CurrentSelection { id } => id,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum AgentMessage {
    Hello {
        name: String,
        version: String,
        /// Whether the portal may run scheduled measurements on this machine.
        /// An older agent does not say, and is measured like before.
        #[serde(default = "default_true")]
        auto_measure: bool,
        /// Whether the agent answers `CurrentSelection`. Missing on older
        /// agents, which the server then leaves alone.
        #[serde(default)]
        supports_selection_query: bool,
    },
    Status {
        revision: String,
        selection: String,
        health: String,
        error: String,
    },
    SyncResult {
        id: String,
        revision: String,
        selection: String,
        health: String,
        error: String,
        applied: bool,
    },
    TestResult {
        id: String,
        kind: String,
        latency_ms: Option<f64>,
        down_mbps: Option<f64>,
        up_mbps: Option<f64>,
        responsiveness: Option<f64>,
    },
    SelectResult {
        id: String,
        applied: bool,
    },
    SelectionResult {
        id: String,
        selection: String,
    },
    Error {
        id: Option<String>,
        message: String,
    },
}

fn default_true() -> bool {
    true
}

impl AgentMessage {
    pub fn id(&self) -> Option<&str> {
        match self {
            AgentMessage::Hello { .. } | AgentMessage::Status { .. } => None,
            AgentMessage::SyncResult { id, .. }
            | AgentMessage::TestResult { id, .. }
            | AgentMessage::SelectResult { id, .. }
            | AgentMessage::SelectionResult { id, .. } => Some(id),
            AgentMessage::Error { id, .. } => id.as_deref(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn sync_round_trip() {
        let message = ServerMessage::Sync {
            id: "1".into(),
            revision: "sha256:abc".into(),
            selection_revision: "sha256:def".into(),
            selection: "sub · node".into(),
            outbounds: vec![json!({"type": "direct", "tag": "sub · node"})],
        };
        let encoded = serde_json::to_string(&message).unwrap();
        assert!(encoded.contains("\"type\":\"sync\""));
        let decoded: ServerMessage = serde_json::from_str(&encoded).unwrap();
        assert_eq!(message, decoded);
    }

    #[test]
    fn an_older_hello_does_not_claim_the_selection_query() {
        let encoded = r#"{"type":"hello","name":"home","version":"0.1.0","auto_measure":true}"#;
        match serde_json::from_str::<AgentMessage>(encoded).unwrap() {
            AgentMessage::Hello {
                supports_selection_query,
                ..
            } => assert!(!supports_selection_query),
            other => panic!("unexpected message {other:?}"),
        }
    }

    #[test]
    fn current_selection_round_trip() {
        let query = ServerMessage::CurrentSelection { id: "q1".into() };
        assert_eq!(query.id(), "q1");
        let encoded = serde_json::to_string(&query).unwrap();
        assert!(encoded.contains("\"type\":\"currentSelection\""));
        assert_eq!(
            query,
            serde_json::from_str::<ServerMessage>(&encoded).unwrap()
        );

        let reply = AgentMessage::SelectionResult {
            id: "q1".into(),
            selection: "sub · node".into(),
        };
        assert_eq!(reply.id(), Some("q1"));
        let encoded = serde_json::to_string(&reply).unwrap();
        assert!(encoded.contains("\"type\":\"selectionResult\""));
        assert_eq!(
            reply,
            serde_json::from_str::<AgentMessage>(&encoded).unwrap()
        );
    }

    #[test]
    fn agent_messages_are_tagged() {
        let status = AgentMessage::Status {
            revision: "none".into(),
            selection: "s_auto".into(),
            health: "ok".into(),
            error: String::new(),
        };
        assert_eq!(status.id(), None);

        let result = AgentMessage::TestResult {
            id: "42".into(),
            kind: "both".into(),
            latency_ms: Some(12.5),
            down_mbps: Some(16.0),
            up_mbps: None,
            responsiveness: None,
        };
        assert_eq!(result.id(), Some("42"));

        let encoded = serde_json::to_string(&result).unwrap();
        assert!(encoded.contains("\"type\":\"testResult\""));
    }
}

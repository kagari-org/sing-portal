use std::time::Duration;

use axum::Json;
use axum::extract::State;
use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use futures_util::{SinkExt, StreamExt};
use serde_json::json;
use sha2::{Digest, Sha256};
use sing_portal_core::protocol::{AgentMessage, ServerMessage};
use sing_portal_core::render::AUTO_TAG;
use sing_portal_store::NodeReport;
use tokio::sync::mpsc;

use crate::service;
use crate::state::AppState;

pub async fn upgrade(
    State(state): State<AppState>,
    headers: HeaderMap,
    upgrade: WebSocketUpgrade,
) -> Response {
    if !authorized(&state, &headers) {
        return (
            StatusCode::UNAUTHORIZED,
            [(header::WWW_AUTHENTICATE, "Bearer")],
            Json(json!({ "error": "missing or invalid agent token" })),
        )
            .into_response();
    }

    upgrade.on_upgrade(move |socket| supervise(state, socket))
}

/// An unset token leaves the endpoint open, matching the single-port default.
fn authorized(state: &AppState, headers: &HeaderMap) -> bool {
    let Some(expected) = state.config().agent_token.as_deref() else {
        return true;
    };
    headers
        .get(header::AUTHORIZATION)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.strip_prefix("Bearer "))
        .is_some_and(|token| token_matches(token, expected))
}

fn token_matches(presented: &str, expected: &str) -> bool {
    Sha256::digest(presented.as_bytes()) == Sha256::digest(expected.as_bytes())
}

async fn supervise(state: AppState, socket: WebSocket) {
    let (mut sink, mut stream) = socket.split();

    let hello = match tokio::time::timeout(Duration::from_secs(10), stream.next()).await {
        Ok(Some(Ok(Message::Text(text)))) => match serde_json::from_str::<AgentMessage>(&text) {
            Ok(AgentMessage::Hello {
                name,
                version,
                auto_measure,
                supports_selection_query,
            }) => (name, version, auto_measure, supports_selection_query),
            _ => return,
        },
        _ => return,
    };
    let (name, version, auto_measure, supports_selection_query) = hello;
    if name.trim().is_empty() {
        return;
    }

    let (outbound, mut outbound_rx) = mpsc::channel::<ServerMessage>(32);
    let connection = state
        .registry()
        .register(
            &name,
            &version,
            auto_measure,
            supports_selection_query,
            outbound.clone(),
        )
        .await;
    if let Err(error) = state.store().seed_selection(&name, AUTO_TAG).await {
        tracing::warn!(%name, %error, "cannot seed machine selection");
    }
    tracing::info!(%name, %version, %connection, "agent connected");
    state.notify_changed(&["nodes"]);

    let mut writer = tokio::spawn(async move {
        while let Some(message) = outbound_rx.recv().await {
            let Ok(text) = serde_json::to_string(&message) else {
                break;
            };
            if sink.send(Message::Text(text.into())).await.is_err() {
                break;
            }
        }
    });

    if let Err(error) = service::push_state(&state, &name).await {
        tracing::warn!(%name, %error, "cannot push initial state");
    }

    loop {
        tokio::select! {
            frame = stream.next() => {
                match frame {
                    Some(Ok(Message::Text(text))) => {
                        match serde_json::from_str::<AgentMessage>(&text) {
                            Ok(message) => dispatch(&state, &name, message).await,
                            Err(error) => tracing::warn!(%name, %error, "invalid agent message"),
                        }
                    }
                    Some(Ok(Message::Close(_))) | None => break,
                    Some(Err(error)) => {
                        tracing::debug!(%name, %error, "agent socket error");
                        break;
                    }
                    _ => {}
                }
            }
            _ = &mut writer => break,
        }
    }

    writer.abort();
    state.registry().unregister(&name, connection).await;
    tracing::info!(%name, %connection, "agent disconnected");
    state.notify_changed(&["nodes"]);
}

async fn maybe_recover(state: &AppState, name: &str) {
    let Ok(Some(selection)) = state.store().selection_with_mode(name).await else {
        return;
    };
    if selection.mode != sing_portal_store::SelectionMode::Auto {
        return;
    }
    if crate::auto::trigger_recovery(state, name).await {
        tracing::info!(%name, "egress degraded, recovery evaluation started");
    }
}

async fn dispatch(state: &AppState, name: &str, message: AgentMessage) {
    match message {
        AgentMessage::Hello { .. } => {}
        AgentMessage::Status {
            revision: reported_revision,
            selection: reported_selection,
            health,
            error,
        } => {
            let degraded = health == "egress_degraded";
            let report = NodeReport {
                node_name: name.to_string(),
                revision: reported_revision.clone(),
                selection: reported_selection.clone(),
                health,
                error,
                reported_at: sing_portal_store::now(),
            };
            match service::record_report(state, report).await {
                Ok(true) => state.notify_changed(&["nodes", "audit"]),
                Ok(false) => {}
                Err(error) => tracing::warn!(%name, %error, "cannot store agent status"),
            }
            match service::adopt_manual_selection(state, name, &reported_selection).await {
                Ok(true) => tracing::info!(
                    %name,
                    outbound = %reported_selection,
                    "selection made in sing-box, switched to manual mode"
                ),
                Ok(false) => {}
                Err(error) => tracing::warn!(%name, %error, "cannot adopt manual selection"),
            }
            if degraded {
                maybe_recover(state, name).await;
            }

            if let Err(error) =
                service::push_state_if_changed(state, name, &reported_revision, &reported_selection)
                    .await
            {
                tracing::warn!(%name, %error, "cannot push state");
            }
        }
        AgentMessage::SyncResult {
            revision,
            selection,
            health,
            error,
            ..
        } => {
            let degraded = health == "egress_degraded";
            let report = NodeReport {
                node_name: name.to_string(),
                revision,
                selection,
                health,
                error,
                reported_at: sing_portal_store::now(),
            };
            match service::record_report(state, report).await {
                Ok(true) => state.notify_changed(&["nodes", "audit"]),
                Ok(false) => {}
                Err(error) => tracing::warn!(%name, %error, "cannot store sync result"),
            }
            if degraded {
                maybe_recover(state, name).await;
            }
        }
        other => {
            if let Some(id) = other.id().map(ToString::to_string) {
                let resolved = state.registry().resolve(&id, other).await;
                if !resolved {
                    tracing::debug!(%name, %id, "no pending request for agent reply");
                }
            }
        }
    }
}

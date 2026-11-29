use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use sing_portal_core::protocol::{AgentMessage, ServerMessage};
use tokio::sync::{Mutex, mpsc, oneshot};

use crate::error::{ApiError, ApiResult};

#[derive(Clone)]
struct ConnectedAgent {
    /// Identifies this websocket, so an older connection that ends late cannot
    /// unregister the newer one that replaced it.
    connection: u64,
    outbound: mpsc::Sender<ServerMessage>,
    version: String,
    /// What the agent said about scheduled measurements when it connected.
    auto_measure: bool,
    /// Whether this agent answers a current-selection query.
    supports_selection_query: bool,
}

#[derive(Default)]
pub struct Registry {
    agents: Mutex<HashMap<String, ConnectedAgent>>,
    pending: Mutex<HashMap<String, oneshot::Sender<AgentMessage>>>,
    next_connection: AtomicU64,
}

impl Registry {
    pub async fn register(
        &self,
        name: &str,
        version: &str,
        auto_measure: bool,
        supports_selection_query: bool,
        outbound: mpsc::Sender<ServerMessage>,
    ) -> u64 {
        let connection = self.next_connection.fetch_add(1, Ordering::Relaxed) + 1;
        self.agents.lock().await.insert(
            name.to_string(),
            ConnectedAgent {
                connection,
                outbound,
                version: version.to_string(),
                auto_measure,
                supports_selection_query,
            },
        );
        connection
    }

    /// Removes `name` only when `connection` is still the active websocket. A
    /// reconnect can register a new connection before the old socket's read
    /// loop notices it is gone; the old loop must not evict the new one.
    pub async fn unregister(&self, name: &str, connection: u64) {
        let mut agents = self.agents.lock().await;
        if agents
            .get(name)
            .is_some_and(|agent| agent.connection == connection)
        {
            agents.remove(name);
        }
    }

    pub async fn names(&self) -> Vec<String> {
        let mut names: Vec<String> = self.agents.lock().await.keys().cloned().collect();
        names.sort();
        names
    }

    pub async fn is_connected(&self, name: &str) -> bool {
        self.agents.lock().await.contains_key(name)
    }

    pub async fn auto_measure(&self, name: &str) -> Option<bool> {
        self.agents
            .lock()
            .await
            .get(name)
            .map(|agent| agent.auto_measure)
    }

    pub async fn supports_selection_query(&self, name: &str) -> bool {
        self.agents
            .lock()
            .await
            .get(name)
            .is_some_and(|agent| agent.supports_selection_query)
    }

    pub async fn version(&self, name: &str) -> Option<String> {
        self.agents
            .lock()
            .await
            .get(name)
            .map(|agent| agent.version.clone())
    }

    pub async fn send(&self, name: &str, message: ServerMessage) -> ApiResult<()> {
        let outbound = {
            let agents = self.agents.lock().await;
            agents.get(name).map(|agent| agent.outbound.clone())
        };
        let Some(outbound) = outbound else {
            return Err(ApiError::Upstream(format!(
                "agent `{name}` is not connected"
            )));
        };

        outbound
            .send(message)
            .await
            .map_err(|_| ApiError::Upstream(format!("agent `{name}` disconnected")))
    }

    pub async fn request(
        &self,
        name: &str,
        message: ServerMessage,
        timeout: Duration,
    ) -> ApiResult<AgentMessage> {
        let id = message.id().to_string();
        let (sender, receiver) = oneshot::channel();
        self.pending.lock().await.insert(id.clone(), sender);

        if let Err(error) = self.send(name, message).await {
            self.pending.lock().await.remove(&id);
            return Err(error);
        }

        match tokio::time::timeout(timeout, receiver).await {
            Ok(Ok(message)) => Ok(message),
            Ok(Err(_)) => Err(ApiError::Upstream(format!(
                "agent `{name}` dropped the request"
            ))),
            Err(_) => {
                self.pending.lock().await.remove(&id);
                Err(ApiError::Upstream(format!(
                    "agent `{name}` timed out after {}s",
                    timeout.as_secs()
                )))
            }
        }
    }

    pub async fn resolve(&self, id: &str, message: AgentMessage) -> bool {
        let sender = self.pending.lock().await.remove(id);
        match sender {
            Some(sender) => sender.send(message).is_ok(),
            None => false,
        }
    }
}

pub type SharedRegistry = Arc<Registry>;

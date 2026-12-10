//! WebSocket client connection manager.
//!
//! Tracks connected WebSocket clients per subscription. The subscriptions
//! crate uses this to broadcast notifications, while the REST crate uses
//! it to register new connections from the WebSocket upgrade handler.
//!
//! Bounds (upstream #2691, #2838, #2844, ported to this fork's engine; the
//! values come from [`WsLimits`]):
//!
//! - Each client has a bounded queue of [`WsLimits::queue_capacity`]
//!   notifications. A client that stops reading its socket stops draining
//!   the queue; once it is full the client is dropped rather than letting
//!   every further matching write retain another bundle until the socket
//!   closes. The client reconnects and replays through `$events`.
//! - A notification is serialized once per broadcast and every client's queue
//!   holds a reference-counted handle to the same bytes, so the memory a
//!   broadcast retains does not grow with the number of clients.
//! - A subscription has at most [`WsLimits::max_clients_per_subscription`]
//!   bound clients and a tenant at most [`WsLimits::max_connections_per_tenant`].

use bytes::Bytes;
use dashmap::DashMap;
use tokio::sync::mpsc;
use tokio::sync::mpsc::error::TrySendError;
use tracing::{debug, warn};
use uuid::Uuid;

use crate::config::WsLimits;

/// One serialized notification bundle (JSON text). Cloning it shares the
/// bytes.
pub type WsPayload = Bytes;

/// Sender half given to a connected WebSocket client.
pub type WsClientSender = mpsc::Sender<WsPayload>;

/// Why a client could not be registered.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WsRegisterError {
    /// The subscription already has the most clients allowed.
    SubscriptionFull {
        /// The cap.
        limit: usize,
    },
    /// The tenant already has the most WebSocket clients allowed.
    TenantFull {
        /// The cap.
        limit: usize,
    },
}

impl WsRegisterError {
    /// The close reason sent to the refused client.
    pub fn close_reason(&self) -> &'static str {
        match self {
            Self::SubscriptionFull { .. } => "too-many-clients",
            Self::TenantFull { .. } => "too-many-tenant-connections",
        }
    }
}

/// Manages connected WebSocket clients for all active subscriptions.
pub struct WebSocketManager {
    /// Connected clients keyed by (tenant_id, subscription_id).
    /// Each entry is a vec of (client_id, sender).
    clients: DashMap<(String, String), Vec<(String, WsClientSender)>>,
    /// Registered clients per tenant, against `max_connections_per_tenant`.
    per_tenant: DashMap<String, usize>,
    limits: WsLimits,
}

impl WebSocketManager {
    /// Creates a new empty manager with the default [`WsLimits`].
    pub fn new() -> Self {
        Self::with_limits(WsLimits::default())
    }

    /// Creates a new empty manager with the given limits.
    pub fn with_limits(limits: WsLimits) -> Self {
        Self {
            clients: DashMap::new(),
            per_tenant: DashMap::new(),
            limits,
        }
    }

    /// The limits this manager (and the upgrade handler) enforce.
    pub fn limits(&self) -> &WsLimits {
        &self.limits
    }

    fn release_tenant(&self, tenant_id: &str, n: usize) {
        if n == 0 {
            return;
        }
        let remove = match self.per_tenant.get_mut(tenant_id) {
            Some(mut count) => {
                *count = count.saturating_sub(n);
                *count == 0
            }
            None => false,
        };
        if remove {
            self.per_tenant.remove_if(tenant_id, |_, c| *c == 0);
        }
    }

    /// Registers a new WebSocket client for a subscription.
    ///
    /// Returns `(client_id, receiver)`. The caller (WebSocket handler) reads
    /// notifications from the receiver and forwards them over the socket.
    /// The receiver is closed ([`mpsc::Receiver::is_closed`]) as soon as the
    /// subscription is deregistered or the client let its queue fill, while
    /// the queued notifications are still buffered; the handler stops there
    /// instead of draining them.
    ///
    /// Refused when the subscription or the tenant is at its client cap.
    pub fn register_client(
        &self,
        tenant_id: &str,
        subscription_id: &str,
    ) -> Result<(String, mpsc::Receiver<WsPayload>), WsRegisterError> {
        let mut entry = self
            .clients
            .entry((tenant_id.to_string(), subscription_id.to_string()))
            .or_default();
        let before = entry.len();
        entry.retain(|(_, sender)| !sender.is_closed());
        let pruned = before - entry.len();
        self.release_tenant(tenant_id, pruned);
        if entry.len() >= self.limits.max_clients_per_subscription {
            let limit = self.limits.max_clients_per_subscription;
            warn!(
                tenant_id,
                subscription_id,
                limit,
                "WebSocket bind refused: the subscription has the most clients allowed"
            );
            return Err(WsRegisterError::SubscriptionFull { limit });
        }
        {
            let mut count = self.per_tenant.entry(tenant_id.to_string()).or_insert(0);
            if *count >= self.limits.max_connections_per_tenant {
                let limit = self.limits.max_connections_per_tenant;
                warn!(
                    tenant_id,
                    subscription_id,
                    limit,
                    "WebSocket bind refused: the tenant has the most WebSocket clients allowed"
                );
                return Err(WsRegisterError::TenantFull { limit });
            }
            *count += 1;
        }
        let (tx, rx) = mpsc::channel(self.limits.queue_capacity);
        let client_id = Uuid::new_v4().to_string();
        entry.push((client_id.clone(), tx));
        drop(entry);

        debug!(
            tenant_id,
            subscription_id,
            client_id = %client_id,
            "WebSocket client registered"
        );

        Ok((client_id, rx))
    }

    /// Removes a specific client by ID (called on disconnect).
    pub fn remove_client(&self, tenant_id: &str, subscription_id: &str, client_id: &str) {
        let key = (tenant_id.to_string(), subscription_id.to_string());

        if let Some(mut entry) = self.clients.get_mut(&key) {
            let before = entry.len();
            entry.retain(|(id, _)| id != client_id);
            let removed = before - entry.len();
            let is_empty = entry.is_empty();
            drop(entry);
            self.release_tenant(tenant_id, removed);

            // Clean up empty entries.
            if is_empty {
                self.clients.remove_if(&key, |_, v| v.is_empty());
            }
        }

        debug!(
            tenant_id,
            subscription_id, client_id, "WebSocket client removed"
        );
    }

    /// Broadcasts a notification to all connected clients for a subscription.
    ///
    /// Serializes it once; every client's queue shares the bytes. Prunes
    /// disconnected clients (closed channels) and drops a client whose queue
    /// is full, so one client that stopped reading cannot retain a copy of
    /// every later notification. Returns the number of clients that received
    /// the message.
    pub fn send_to_subscription(
        &self,
        tenant_id: &str,
        subscription_id: &str,
        notification: &serde_json::Value,
    ) -> usize {
        let key = (tenant_id.to_string(), subscription_id.to_string());

        let Some(mut entry) = self.clients.get_mut(&key) else {
            return 0;
        };
        let payload = match serde_json::to_vec(notification) {
            Ok(json) => Bytes::from(json),
            Err(e) => {
                warn!(
                    tenant_id,
                    subscription_id,
                    error = %e,
                    "WebSocket notification could not be serialized; not sent"
                );
                return 0;
            }
        };

        let mut delivered = 0;
        let initial_count = entry.len();
        let queue_capacity = self.limits.queue_capacity;

        // Send to all clients, removing those with closed or full channels.
        entry.retain(
            |(client_id, sender)| match sender.try_send(payload.clone()) {
                Ok(()) => {
                    delivered += 1;
                    true
                }
                Err(TrySendError::Full(_)) => {
                    warn!(
                        tenant_id,
                        subscription_id,
                        client_id = %client_id,
                        queued = queue_capacity,
                        "WebSocket client is not draining its notifications; dropping it"
                    );
                    false
                }
                Err(TrySendError::Closed(_)) => {
                    debug!(client_id = %client_id, "Pruning disconnected WebSocket client");
                    false
                }
            },
        );

        let pruned = initial_count - entry.len();
        if pruned > 0 {
            warn!(
                tenant_id,
                subscription_id, pruned, "Pruned disconnected or lagging WebSocket clients"
            );
        }

        // Clean up empty entries.
        let empty = entry.is_empty();
        drop(entry);
        self.release_tenant(tenant_id, pruned);
        if empty {
            self.clients.remove_if(&key, |_, v| v.is_empty());
        }

        delivered
    }

    /// Returns the number of connected clients for a subscription.
    pub fn client_count(&self, tenant_id: &str, subscription_id: &str) -> usize {
        let key = (tenant_id.to_string(), subscription_id.to_string());
        self.clients.get(&key).map(|e| e.len()).unwrap_or(0)
    }

    /// Returns the number of registered clients of a tenant.
    pub fn tenant_client_count(&self, tenant_id: &str) -> usize {
        self.per_tenant.get(tenant_id).map(|c| *c).unwrap_or(0)
    }

    /// Removes all clients for a subscription (called on deregistration).
    ///
    /// Dropping the senders causes receivers to return `None`, which
    /// triggers graceful close in the WebSocket handlers.
    pub fn remove_all_clients(&self, tenant_id: &str, subscription_id: &str) {
        let key = (tenant_id.to_string(), subscription_id.to_string());
        if let Some((_, clients)) = self.clients.remove(&key) {
            self.release_tenant(tenant_id, clients.len());
            debug!(
                tenant_id,
                subscription_id,
                count = clients.len(),
                "Removed all WebSocket clients for subscription"
            );
        }
    }
}

impl Default for WebSocketManager {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use serde_json::json;

    fn json_of(payload: Bytes) -> serde_json::Value {
        serde_json::from_slice(&payload).expect("a notification is JSON")
    }

    fn limits(queue: usize, per_sub: usize, per_tenant: usize) -> WsLimits {
        WsLimits {
            queue_capacity: queue,
            max_clients_per_subscription: per_sub,
            max_connections_per_tenant: per_tenant,
            ..WsLimits::default()
        }
    }

    #[tokio::test]
    async fn test_register_and_receive() {
        let mgr = WebSocketManager::new();
        let (_client_id, mut rx) = mgr.register_client("t1", "sub-1").unwrap();

        let notification = json!({"resourceType": "Bundle", "type": "history"});
        let count = mgr.send_to_subscription("t1", "sub-1", &notification);

        assert_eq!(count, 1);
        assert_eq!(json_of(rx.recv().await.unwrap()), notification);
    }

    /// Every client's queue holds the same serialized bytes: a broadcast is
    /// serialized once and not copied per client (#2844).
    #[tokio::test]
    async fn a_broadcast_shares_one_payload_between_clients() {
        let mgr = WebSocketManager::new();
        let (_a, mut rx_a) = mgr.register_client("t1", "sub-1").unwrap();
        let (_b, mut rx_b) = mgr.register_client("t1", "sub-1").unwrap();

        let notification = json!({"resourceType": "Bundle", "entry": ["x"]});
        assert_eq!(mgr.send_to_subscription("t1", "sub-1", &notification), 2);
        let a = rx_a.recv().await.unwrap();
        let b = rx_b.recv().await.unwrap();
        assert_eq!(a.as_ptr(), b.as_ptr(), "both clients hold one buffer");
        assert_eq!(json_of(a), notification);
    }

    /// A client that stops draining is dropped once its queue is full; the
    /// queue never holds more than the capacity, and the healthy client keeps
    /// receiving (#2691).
    #[tokio::test]
    async fn a_client_that_does_not_drain_is_dropped_at_its_queue_capacity() {
        let mgr = WebSocketManager::with_limits(limits(4, 16, 256));
        let (_slow, mut slow_rx) = mgr.register_client("t1", "sub-1").unwrap();
        let (_fast, mut fast_rx) = mgr.register_client("t1", "sub-1").unwrap();
        for n in 0..4 {
            assert_eq!(mgr.send_to_subscription("t1", "sub-1", &json!({"n": n})), 2);
            fast_rx.recv().await.unwrap();
        }
        // The fifth notification does not fit the slow client's queue.
        assert_eq!(mgr.send_to_subscription("t1", "sub-1", &json!({"n": 4})), 1);
        assert_eq!(mgr.client_count("t1", "sub-1"), 1);
        assert_eq!(mgr.tenant_client_count("t1"), 1);
        // Its receiver is closed with exactly the capacity buffered (bounded),
        // which is how the handler knows not to deliver the backlog (#2838).
        assert!(slow_rx.is_closed());
        assert_eq!(slow_rx.len(), 4);
        for n in 5..100 {
            assert_eq!(mgr.send_to_subscription("t1", "sub-1", &json!({"n": n})), 1);
            fast_rx.recv().await.unwrap();
        }
        assert_eq!(slow_rx.len(), 4, "a dropped client's queue does not grow");
        drop(slow_rx.recv().await);
    }

    /// A subscription takes at most its client cap; a client that
    /// disconnects frees its place (#2844).
    #[tokio::test]
    async fn a_subscription_binds_at_most_the_client_cap() {
        let mgr = WebSocketManager::with_limits(limits(8, 3, 256));
        let mut held: Vec<_> = (0..3)
            .map(|_| mgr.register_client("t1", "sub-1").unwrap())
            .collect();
        assert_eq!(
            mgr.register_client("t1", "sub-1").unwrap_err(),
            WsRegisterError::SubscriptionFull { limit: 3 }
        );
        // Another subscription is unaffected.
        assert!(mgr.register_client("t1", "sub-2").is_ok());
        // A dropped receiver frees its place on the next bind.
        drop(held.pop());
        assert!(mgr.register_client("t1", "sub-1").is_ok());
    }

    /// A tenant takes at most its connection cap over all its subscriptions;
    /// other tenants are unaffected and a removal frees a place.
    #[tokio::test]
    async fn a_tenant_binds_at_most_its_connection_cap() {
        let mgr = WebSocketManager::with_limits(limits(8, 16, 3));
        let (a, _ra) = mgr.register_client("t1", "sub-1").unwrap();
        let _b = mgr.register_client("t1", "sub-2").unwrap();
        let _c = mgr.register_client("t1", "sub-3").unwrap();
        assert_eq!(
            mgr.register_client("t1", "sub-4").unwrap_err(),
            WsRegisterError::TenantFull { limit: 3 }
        );
        assert!(mgr.register_client("t2", "sub-1").is_ok());
        mgr.remove_client("t1", "sub-1", &a);
        // A second removal of the same client must not free a second place.
        mgr.remove_client("t1", "sub-1", &a);
        assert_eq!(mgr.tenant_client_count("t1"), 2);
        let _d = mgr.register_client("t1", "sub-4").unwrap();
        assert!(mgr.register_client("t1", "sub-5").is_err());
        mgr.remove_all_clients("t1", "sub-2");
        assert_eq!(mgr.tenant_client_count("t1"), 2);
    }

    #[tokio::test]
    async fn test_disconnected_client_pruned() {
        let mgr = WebSocketManager::new();
        let (_id1, rx1) = mgr.register_client("t1", "sub-1").unwrap();
        let (_id2, mut rx2) = mgr.register_client("t1", "sub-1").unwrap();

        // Drop rx1 to simulate disconnect.
        drop(rx1);

        let notification = json!({"type": "event-notification"});
        let count = mgr.send_to_subscription("t1", "sub-1", &notification);

        assert_eq!(count, 1);
        assert_eq!(json_of(rx2.recv().await.unwrap()), notification);
        assert_eq!(mgr.client_count("t1", "sub-1"), 1);
        assert_eq!(mgr.tenant_client_count("t1"), 1);
    }

    #[test]
    fn test_remove_client() {
        let mgr = WebSocketManager::new();
        let (id1, _rx1) = mgr.register_client("t1", "sub-1").unwrap();
        let (_id2, _rx2) = mgr.register_client("t1", "sub-1").unwrap();

        assert_eq!(mgr.client_count("t1", "sub-1"), 2);

        mgr.remove_client("t1", "sub-1", &id1);
        assert_eq!(mgr.client_count("t1", "sub-1"), 1);
    }

    #[test]
    fn test_remove_all_clients() {
        let mgr = WebSocketManager::new();
        let (_id1, _rx1) = mgr.register_client("t1", "sub-1").unwrap();
        let (_id2, _rx2) = mgr.register_client("t1", "sub-1").unwrap();

        mgr.remove_all_clients("t1", "sub-1");
        assert_eq!(mgr.client_count("t1", "sub-1"), 0);
        assert_eq!(mgr.tenant_client_count("t1"), 0);
    }

    #[tokio::test]
    async fn test_remove_all_closes_receivers() {
        let mgr = WebSocketManager::new();
        let (_id1, mut rx1) = mgr.register_client("t1", "sub-1").unwrap();

        mgr.remove_all_clients("t1", "sub-1");

        // Receiver should return None (channel closed).
        assert!(rx1.recv().await.is_none());
    }

    #[test]
    fn test_send_to_nonexistent_subscription() {
        let mgr = WebSocketManager::new();
        let notification = json!({"type": "event-notification"});
        let count = mgr.send_to_subscription("t1", "sub-1", &notification);
        assert_eq!(count, 0);
    }

    #[test]
    fn test_client_count_empty() {
        let mgr = WebSocketManager::new();
        assert_eq!(mgr.client_count("t1", "sub-1"), 0);
    }
}

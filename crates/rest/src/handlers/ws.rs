//! WebSocket subscription binding handler.
//!
//! Implements the server-side WebSocket endpoint that clients connect to
//! after obtaining a binding token via `$get-ws-binding-token`.
//!
//! The protocol is unidirectional (server → client): the server streams
//! notification bundles as JSON text frames after the client sends a
//! `bind-with-token <token>` message.
//!
//! Bounds (upstream #2833, #2691, #2838, #2844; values from the engine's
//! [`helios_subscriptions::WsLimits`], `HFS_SUBSCRIPTION_WS_*`): an upgraded
//! socket is outside the HTTP request timeout and body limit, so
//!
//! - the route reads at most `max_message_bytes` per message or frame (the
//!   protocol reads one short `bind-with-token` line); a larger one is closed
//!   with 1009,
//! - a connection that does not bind within `bind_timeout`, or does not accept
//!   a frame within `send_timeout`, is closed — a peer that stops reading
//!   would otherwise park the handler in `send` while its queue fills,
//! - a client the manager dropped for not draining its queue is closed
//!   without its backlog being delivered,
//! - the server pings every `ping_interval` and closes a client from which
//!   nothing (a pong included) was heard for `idle_timeout`.

use std::sync::Arc;
use std::time::Duration;

use axum::{
    extract::ws::{CloseFrame, Message, Utf8Bytes, WebSocket},
    extract::{State, WebSocketUpgrade},
    response::Response,
};
use helios_persistence::core::ResourceStorage;
use tracing::{debug, info, warn};

use crate::error::{RestError, RestResult};
use crate::extractors::TenantExtractor;
use crate::state::AppState;

/// WebSocket binding handler.
///
/// The client connects to `/ws/subscriptions/bind` and then sends
/// `bind-with-token <binding-token>` as the first message.
pub async fn ws_bind_handler<S>(
    State(state): State<AppState<S>>,
    tenant: TenantExtractor,
    ws: WebSocketUpgrade,
) -> RestResult<Response>
where
    S: ResourceStorage + Send + Sync + 'static,
{
    let engine = state
        .subscription_engine()
        .ok_or(RestError::NotImplemented {
            feature: "Subscriptions".to_string(),
        })?;

    let engine = Arc::clone(engine);
    let base_url = state.public_base_url_for_request(&tenant);
    let request_tenant_id = tenant.tenant_id().to_string();
    let max_message = engine.ws_manager().limits().max_message_bytes;

    // Upgrade the HTTP connection to WebSocket. The library's defaults (a
    // 64 MiB message, 16 MiB frame and 128 KiB read buffer) would let a peer
    // make the server buffer that much per connection.
    Ok(ws
        .max_message_size(max_message)
        .max_frame_size(max_message)
        .read_buffer_size(max_message)
        .on_upgrade(move |socket| {
            handle_ws_connection(socket, engine, request_tenant_id, base_url)
        }))
}

#[derive(Debug, PartialEq, Eq)]
enum BindingTokenRejection {
    InvalidOrExpired,
    TenantMismatch { token_tenant_id: String },
}

#[cfg(test)]
fn validate_binding_token_for_request(
    manager: &helios_subscriptions::WsBindingTokenManager,
    token: &str,
    request_tenant_id: &str,
) -> Result<(String, String), BindingTokenRejection> {
    check_binding_tenant(manager.validate_and_consume(token), request_tenant_id)
}

/// Holds a redeemed binding (`(tenant, subscription)`, or `None` when the
/// token was unknown/expired/already used) to the tenant of the upgrade request.
fn check_binding_tenant(
    redeemed: Option<(String, String)>,
    request_tenant_id: &str,
) -> Result<(String, String), BindingTokenRejection> {
    let (token_tenant_id, subscription_id) =
        redeemed.ok_or(BindingTokenRejection::InvalidOrExpired)?;
    if token_tenant_id != request_tenant_id {
        return Err(BindingTokenRejection::TenantMismatch { token_tenant_id });
    }
    Ok((token_tenant_id, subscription_id))
}

/// Handles the WebSocket connection lifecycle after upgrade.
///
/// Waits for a `bind-with-token` message, sends a handshake notification,
/// then streams events from the subscription engine until disconnect.
async fn handle_ws_connection(
    mut socket: WebSocket,
    engine: Arc<helios_subscriptions::SubscriptionEngine>,
    request_tenant_id: String,
    base_url: String,
) {
    let limits = *engine.ws_manager().limits();
    let token = match receive_bind_token(&mut socket, limits.bind_timeout).await {
        Some(token) => token,
        None => return,
    };

    // Validate and consume the binding token (single-use; redeemable on any
    // instance when clustered, upstream B2), then hold it to the request tenant.
    let (tenant_id, subscription_id) =
        match check_binding_tenant(engine.redeem_ws_token(&token).await, &request_tenant_id) {
            Ok(binding) => binding,
            Err(BindingTokenRejection::InvalidOrExpired) => {
                warn!("Invalid or expired WebSocket binding token");
                close_with_policy_violation(&mut socket, "invalid-or-expired-token").await;
                return;
            }
            Err(BindingTokenRejection::TenantMismatch { token_tenant_id }) => {
                warn!(
                    request_tenant_id = %request_tenant_id,
                    token_tenant_id = %token_tenant_id,
                    "WebSocket binding token tenant does not match request tenant"
                );
                close_with_policy_violation(&mut socket, "tenant-mismatch").await;
                return;
            }
        };

    // Verify subscription still exists.
    let sub = match engine
        .subscription_snapshot(&tenant_id, &subscription_id)
        .await
    {
        Some(sub) => sub,
        None => {
            warn!(subscription_id = %subscription_id, "Subscription not found for binding token");
            close_with_policy_violation(&mut socket, "subscription-not-found").await;
            return;
        }
    };

    // Register this client with the WebSocket manager (refused at the
    // subscription's or the tenant's client cap).
    let (client_id, mut rx) = match engine
        .ws_manager()
        .register_client(&tenant_id, &subscription_id)
    {
        Ok(registered) => registered,
        Err(refused) => {
            close_with_policy_violation(&mut socket, refused.close_reason()).await;
            return;
        }
    };
    let ws_manager = Arc::clone(engine.ws_manager());

    info!(
        tenant_id = %tenant_id,
        subscription_id = %subscription_id,
        client_id = %client_id,
        "WebSocket client bound with token"
    );

    // Build handshake notification after successful bind.
    let handshake_bundle = helios_subscriptions::notification::build_handshake(&sub, &base_url);

    // Send handshake notification as the first message.
    if let Ok(bundle) = handshake_bundle {
        match serde_json::to_string(&bundle) {
            Ok(msg) => {
                if send_within_deadline(&mut socket, msg.into(), limits.send_timeout)
                    .await
                    .is_err()
                {
                    warn!(
                        client_id = %client_id,
                        "Failed to send handshake, client disconnected or not reading"
                    );
                    ws_manager.remove_client(&tenant_id, &subscription_id, &client_id);
                    return;
                }
            }
            Err(e) => {
                warn!(
                    client_id = %client_id,
                    error = %e,
                    "Failed to serialize handshake bundle"
                );
            }
        }
    }

    // Stream notifications. WebSocket is unidirectional (server → client),
    // but we monitor the socket for close frames / disconnects, ping it, and
    // close it when nothing has been heard for the idle timeout.
    let ping_every = (!limits.ping_interval.is_zero()).then_some(limits.ping_interval);
    let idle_after = (!limits.idle_timeout.is_zero()).then_some(limits.idle_timeout);
    let mut ping = tokio::time::interval(ping_every.unwrap_or(Duration::from_secs(3600)));
    ping.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    ping.reset();
    let mut last_heard = tokio::time::Instant::now();
    loop {
        let idle_deadline = idle_after.map(|idle| last_heard + idle);
        tokio::select! {
            // Notification from the subscription engine.
            notification = rx.recv() => {
                match notification {
                    // The manager released this client: it let its queue
                    // fill and was dropped, or the subscription went away.
                    // The backlog is not delivered (#2838), so a client that
                    // reads just inside the send deadline cannot keep its
                    // queued bundles in memory long after being dropped.
                    Some(_) if rx.is_closed() => {
                        warn!(
                            client_id = %client_id,
                            "WebSocket client was released by the subscription engine; closing without delivering its backlog"
                        );
                        break;
                    }
                    Some(payload) => match Utf8Bytes::try_from(payload) {
                        Ok(msg) => match send_within_deadline(&mut socket, msg, limits.send_timeout).await {
                            Ok(()) => {}
                            Err(SendFailure::Disconnected) => {
                                debug!(client_id = %client_id, "Client disconnected during send");
                                break;
                            }
                            Err(SendFailure::Stalled) => {
                                warn!(
                                    client_id = %client_id,
                                    deadline_secs = limits.send_timeout.as_secs(),
                                    "Client did not accept a notification within the deadline; closing"
                                );
                                break;
                            }
                        },
                        Err(e) => {
                            warn!(client_id = %client_id, error = %e, "Notification payload is not UTF-8");
                        }
                    },
                    None => {
                        // Channel closed: the subscription was deregistered,
                        // or the manager dropped this client.
                        debug!(client_id = %client_id, "Notification channel closed");
                        break;
                    }
                }
            }
            // Keep-alive: a peer that answers pings stays; one that does not
            // is closed at the idle deadline below.
            _ = ping.tick(), if ping_every.is_some() => {
                if send_within_deadline_msg(&mut socket, Message::Ping(Default::default()), limits.send_timeout)
                    .await
                    .is_err()
                {
                    debug!(client_id = %client_id, "Ping not accepted; closing");
                    break;
                }
            }
            _ = sleep_until_opt(idle_deadline), if idle_deadline.is_some() => {
                warn!(
                    client_id = %client_id,
                    idle_secs = limits.idle_timeout.as_secs(),
                    "Nothing heard from the WebSocket client within the idle timeout; closing"
                );
                close_with(&mut socket, 1001, "idle-timeout", limits.send_timeout).await;
                break;
            }
            // Monitor for client close / disconnect.
            msg = socket.recv() => {
                last_heard = tokio::time::Instant::now();
                match msg {
                    Some(Ok(Message::Close(_))) | None => {
                        debug!(
                            client_id = %client_id,
                            "Client sent close frame or disconnected"
                        );
                        break;
                    }
                    Some(Ok(Message::Text(text))) => {
                        if parse_bind_with_token_message(text.as_ref()).is_some() {
                            warn!(
                                client_id = %client_id,
                                "Received additional bind-with-token message after initial bind"
                            );
                            close_with_policy_violation(&mut socket, "single-bind-only").await;
                            break;
                        }
                        // Ignore non-bind client messages.
                    }
                    Some(Ok(_)) => {
                        // Ignore other client messages (ping/pong/binary);
                        // they count as heard.
                    }
                    Some(Err(e)) => {
                        warn!(
                            client_id = %client_id,
                            error = %e,
                            "WebSocket error"
                        );
                        if is_message_too_big(&e) {
                            close_with(&mut socket, 1009, "message-too-big", CLOSE_TIMEOUT).await;
                        }
                        break;
                    }
                }
            }
        }
    }

    // Cleanup: remove this client from the manager.
    ws_manager.remove_client(&tenant_id, &subscription_id, &client_id);
    info!(
        client_id = %client_id,
        subscription_id = %subscription_id,
        "WebSocket client disconnected"
    );
}

/// How long the close frame for an oversized message may take to send. The
/// peer may not be reading, so the send must not wait on it.
const CLOSE_TIMEOUT: Duration = Duration::from_secs(5);

#[derive(Debug, PartialEq, Eq)]
enum SendFailure {
    Disconnected,
    Stalled,
}

/// Sends one text frame, giving up after `deadline`: a peer that stops
/// reading leaves `send` pending once the socket buffers are full.
async fn send_within_deadline(
    socket: &mut WebSocket,
    msg: Utf8Bytes,
    deadline: Duration,
) -> Result<(), SendFailure> {
    send_within_deadline_msg(socket, Message::Text(msg), deadline).await
}

async fn send_within_deadline_msg(
    socket: &mut WebSocket,
    msg: Message,
    deadline: Duration,
) -> Result<(), SendFailure> {
    match tokio::time::timeout(deadline, socket.send(msg)).await {
        Ok(Ok(())) => Ok(()),
        Ok(Err(_)) => Err(SendFailure::Disconnected),
        Err(_) => Err(SendFailure::Stalled),
    }
}

async fn sleep_until_opt(deadline: Option<tokio::time::Instant>) {
    match deadline {
        Some(at) => tokio::time::sleep_until(at).await,
        None => std::future::pending().await,
    }
}

async fn receive_bind_token(socket: &mut WebSocket, bind_timeout: Duration) -> Option<String> {
    let first = match tokio::time::timeout(bind_timeout, socket.recv()).await {
        Ok(first) => first,
        Err(_) => {
            warn!(
                deadline_secs = bind_timeout.as_secs(),
                "WebSocket connection sent no bind message within the deadline"
            );
            close_with_policy_violation(socket, "bind-timeout").await;
            return None;
        }
    };
    match first {
        Some(Ok(Message::Text(text))) => {
            if let Some(token) = parse_bind_with_token_message(text.as_ref()) {
                Some(token.to_string())
            } else {
                warn!("Invalid websocket bind message");
                close_with_policy_violation(socket, "expected-bind-with-token").await;
                None
            }
        }
        Some(Ok(Message::Close(_))) | None => {
            debug!("WebSocket disconnected before bind");
            None
        }
        Some(Ok(_)) => {
            warn!("WebSocket bind expects first message to be text");
            close_with_policy_violation(socket, "expected-text-bind-message").await;
            None
        }
        Some(Err(e)) => {
            warn!(error = %e, "WebSocket error before bind");
            if is_message_too_big(&e) {
                close_with(socket, 1009, "message-too-big", CLOSE_TIMEOUT).await;
            }
            None
        }
    }
}

/// Whether `error` is the WebSocket layer refusing a message or frame larger
/// than the route's `max_message_bytes`.
fn is_message_too_big(error: &axum::Error) -> bool {
    std::error::Error::source(error)
        .and_then(|source| source.downcast_ref::<tungstenite::Error>())
        .is_some_and(|source| matches!(source, tungstenite::Error::Capacity(_)))
}

/// Sends a close frame with `code`, giving up after `deadline` (the peer may
/// not be reading). For 1009 the oversized payload is left unread, so a peer
/// still sending it may see a reset instead.
async fn close_with(socket: &mut WebSocket, code: u16, reason: &'static str, deadline: Duration) {
    let close = Message::Close(Some(CloseFrame {
        code,
        reason: reason.into(),
    }));
    let _ = tokio::time::timeout(deadline, socket.send(close)).await;
}

fn parse_bind_with_token_message(message: &str) -> Option<&str> {
    let trimmed = message.trim();
    let rest = trimmed.strip_prefix("bind-with-token")?;
    let token = rest.trim_start_matches(':').trim();
    if token.is_empty() { None } else { Some(token) }
}

async fn close_with_policy_violation(socket: &mut WebSocket, reason: &str) {
    let close = Message::Close(Some(CloseFrame {
        code: 1008,
        reason: reason.to_string().into(),
    }));
    let _ = tokio::time::timeout(CLOSE_TIMEOUT, socket.send(close)).await;
}

#[cfg(test)]
mod tests {
    use super::{
        BindingTokenRejection, parse_bind_with_token_message, validate_binding_token_for_request,
    };

    #[test]
    fn test_parse_bind_with_token_message() {
        assert_eq!(
            parse_bind_with_token_message("bind-with-token abc123"),
            Some("abc123")
        );
        assert_eq!(
            parse_bind_with_token_message("bind-with-token: abc123"),
            Some("abc123")
        );
        assert_eq!(
            parse_bind_with_token_message(" bind-with-token   abc123 "),
            Some("abc123")
        );
        assert_eq!(parse_bind_with_token_message("bind-with-token"), None);
        assert_eq!(parse_bind_with_token_message("hello"), None);
    }

    #[test]
    fn binding_token_tenant_must_match_request_tenant() {
        let manager = helios_subscriptions::WsBindingTokenManager::new(30);
        let (token, _) = manager.generate_token("acme", "subscription-1").unwrap();

        assert_eq!(
            validate_binding_token_for_request(&manager, &token, "other"),
            Err(BindingTokenRejection::TenantMismatch {
                token_tenant_id: "acme".to_string(),
            })
        );
        assert!(manager.validate_and_consume(&token).is_none());
    }

    #[test]
    fn binding_token_matching_request_tenant_is_accepted() {
        let manager = helios_subscriptions::WsBindingTokenManager::new(30);
        let (token, _) = manager.generate_token("acme", "subscription-1").unwrap();

        assert_eq!(
            validate_binding_token_for_request(&manager, &token, "acme"),
            Ok(("acme".to_string(), "subscription-1".to_string()))
        );
    }
}

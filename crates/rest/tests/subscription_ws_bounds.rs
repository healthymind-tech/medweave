//! Bounds on the subscription WebSocket (upstream #2833, #2691, #2838, #2844
//! ported to this fork): message size, bind timeout, per-subscription and
//! per-tenant client caps, a slow consumer's queue, and the ping / idle
//! timeout, end to end through the real route over a real socket.
#![cfg(all(feature = "subscriptions", feature = "R4"))]

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use chrono::Utc;
use futures::{SinkExt, StreamExt};
use helios_fhir::FhirVersion;
use helios_persistence::backends::sqlite::{SqliteBackend, SqliteBackendConfig};
use helios_persistence::tenant::TenantId;
use helios_rest::{AppState, ServerConfig};
use helios_subscriptions::{
    ResourceEvent, ResourceEventType, SubscriptionConfig, SubscriptionEngine, WsLimits,
};
use serde_json::{Value, json};
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::protocol::frame::coding::CloseCode;

const TENANT: &str = "default";
const BASE_URL: &str = "http://localhost/fhir";
const TOPIC_URL: &str = "http://example.org/topics/encounter-start";

type Ws =
    tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;

fn event(resource_type: &str, id: &str, resource: Value) -> ResourceEvent {
    ResourceEvent {
        tenant_id: TenantId::new(TENANT),
        fhir_version: FhirVersion::R4,
        resource_type: resource_type.to_string(),
        resource_id: id.to_string(),
        version_id: "1".to_string(),
        event_type: ResourceEventType::Create,
        resource: Some(resource),
        previous_resource: None,
        timestamp: Utc::now(),
    }
}

/// A server on a loopback port whose engine holds websocket subscriptions
/// `ws-1` and `ws-2`, with `limits`.
async fn server(limits: WsLimits) -> (String, Arc<SubscriptionEngine>) {
    let engine = Arc::new(SubscriptionEngine::new(
        SubscriptionConfig {
            supported_channel_types: vec!["rest-hook".into(), "websocket".into()],
            ws: limits,
            ..Default::default()
        },
        BASE_URL.to_string(),
    ));
    engine
        .on_resource_event(event(
            "Basic",
            "topic-1",
            json!({
                "resourceType": "Basic", "id": "topic-1",
                "code": {"coding": [{"system": "http://hl7.org/fhir/fhir-types", "code": "SubscriptionTopic"}]},
                "extension": [{
                    "url": "http://hl7.org/fhir/5.0/StructureDefinition/extension-SubscriptionTopic.url",
                    "valueUri": TOPIC_URL
                }, {
                    "url": "http://hl7.org/fhir/4.3/StructureDefinition/extension-SubscriptionTopic.resourceTrigger",
                    "extension": [
                        {"url": "resource", "valueUri": "http://hl7.org/fhir/StructureDefinition/Encounter"},
                        {"url": "supportedInteraction", "valueCode": "create"}
                    ]
                }]
            }),
        ))
        .await;
    for id in ["ws-1", "ws-2"] {
        engine
            .on_resource_event(event(
                "Subscription",
                id,
                json!({
                    "resourceType": "Subscription", "id": id, "status": "requested",
                    "criteria": TOPIC_URL,
                    "channel": {"type": "websocket", "payload": "application/fhir+json"}
                }),
            ))
            .await;
    }

    let data_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(|p| p.parent())
        .map(|p| p.join("data"));
    let backend = Arc::new(
        SqliteBackend::with_config(
            ":memory:",
            SqliteBackendConfig {
                data_dir,
                ..Default::default()
            },
        )
        .unwrap(),
    );
    backend.init_schema().unwrap();
    let state = AppState::new(
        backend,
        ServerConfig {
            base_url: BASE_URL.to_string(),
            default_tenant: TENANT.to_string(),
            ..ServerConfig::for_testing()
        },
    )
    .with_subscription_engine(Arc::clone(&engine));
    let app = helios_rest::routing::fhir_routes::create_routes(state);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });
    (format!("ws://{addr}/ws/subscriptions/bind"), engine)
}

async fn connect(url: &str) -> Ws {
    tokio_tungstenite::connect_async(url).await.unwrap().0
}

/// Connects and binds to `sub`, returning the socket after the handshake
/// notification.
async fn bind(url: &str, engine: &SubscriptionEngine, sub: &str) -> Ws {
    let (token, _) = engine
        .generate_ws_token(TENANT, sub)
        .await
        .unwrap()
        .unwrap();
    let mut ws = connect(url).await;
    ws.send(Message::text(format!("bind-with-token {token}")))
        .await
        .unwrap();
    ws
}

/// Reads until a close frame (returning its code and reason) or the end of
/// the stream (`None`), within `within`.
async fn close_of(ws: &mut Ws, within: Duration) -> Option<(CloseCode, String)> {
    tokio::time::timeout(within, async {
        while let Some(msg) = ws.next().await {
            match msg {
                Ok(Message::Close(Some(frame))) => {
                    return Some((frame.code, frame.reason.to_string()));
                }
                Ok(Message::Close(None)) | Err(_) => return None,
                Ok(_) => continue,
            }
        }
        None
    })
    .await
    .expect("the server closes the socket in time")
}

/// Reads the handshake (the first text frame after binding).
async fn handshake(ws: &mut Ws) -> Value {
    loop {
        match tokio::time::timeout(Duration::from_secs(5), ws.next())
            .await
            .expect("handshake in time")
        {
            Some(Ok(Message::Text(t))) => return serde_json::from_str(&t).unwrap(),
            Some(Ok(_)) => continue,
            other => panic!("expected the handshake, got {other:?}"),
        }
    }
}

async fn wait_for(mut cond: impl FnMut() -> bool, what: &str) {
    for _ in 0..200 {
        if cond() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("timed out waiting for {what}");
}

/// A message larger than the cap, before or after the bind, is refused with
/// 1009 and the connection is released (#2833).
#[tokio::test]
async fn an_oversized_message_is_closed_with_1009() {
    let (url, engine) = server(WsLimits::default()).await;

    let mut ws = connect(&url).await;
    ws.send(Message::text("x".repeat(64 * 1024))).await.unwrap();
    // The library may reset the connection instead of reading the close.
    if let Some((code, reason)) = close_of(&mut ws, Duration::from_secs(5)).await {
        assert_eq!(code, CloseCode::Size, "{reason}");
        assert_eq!(reason, "message-too-big");
    }

    let mut bound = bind(&url, &engine, "ws-1").await;
    handshake(&mut bound).await;
    assert_eq!(engine.ws_manager().client_count(TENANT, "ws-1"), 1);
    bound
        .send(Message::text("y".repeat(8 * 1024)))
        .await
        .unwrap();
    if let Some((code, _)) = close_of(&mut bound, Duration::from_secs(5)).await {
        assert_eq!(code, CloseCode::Size);
    }
    wait_for(
        || engine.ws_manager().client_count(TENANT, "ws-1") == 0,
        "the oversized client to be released",
    )
    .await;
}

/// A connection that never binds is closed at the bind deadline (#2691).
#[tokio::test]
async fn a_connection_that_does_not_bind_is_closed_at_the_deadline() {
    let (url, _engine) = server(WsLimits {
        bind_timeout: Duration::from_secs(1),
        ..WsLimits::default()
    })
    .await;
    let mut ws = connect(&url).await;
    let started = std::time::Instant::now();
    let (code, reason) = close_of(&mut ws, Duration::from_secs(5))
        .await
        .expect("a close frame");
    assert_eq!(code, CloseCode::Policy);
    assert_eq!(reason, "bind-timeout");
    assert!(started.elapsed() < Duration::from_secs(4));
}

/// A subscription takes at most its client cap (#2844); a tenant at most its
/// connection cap over all its subscriptions.
#[tokio::test]
async fn binds_beyond_the_subscription_and_tenant_caps_are_refused() {
    let (url, engine) = server(WsLimits {
        max_clients_per_subscription: 1,
        max_connections_per_tenant: 2,
        ..WsLimits::default()
    })
    .await;
    let mut first = bind(&url, &engine, "ws-1").await;
    handshake(&mut first).await;
    let mut second = bind(&url, &engine, "ws-1").await;
    let (code, reason) = close_of(&mut second, Duration::from_secs(5))
        .await
        .expect("a close frame");
    assert_eq!(code, CloseCode::Policy);
    assert_eq!(reason, "too-many-clients");

    let mut other = bind(&url, &engine, "ws-2").await;
    handshake(&mut other).await;
    assert_eq!(engine.ws_manager().tenant_client_count(TENANT), 2);
    // Both places of the tenant are taken; ws-1's own cap is not the reason.
    drop(first);
    wait_for(
        || engine.ws_manager().client_count(TENANT, "ws-1") == 0,
        "the first client to disconnect",
    )
    .await;
    let mut again = bind(&url, &engine, "ws-1").await;
    handshake(&mut again).await;
    let mut third = bind(&url, &engine, "ws-1").await;
    let (_, reason) = close_of(&mut third, Duration::from_secs(5))
        .await
        .expect("a close frame");
    assert_eq!(reason, "too-many-clients");
    let mut fourth = bind(&url, &engine, "ws-2").await;
    let (_, reason) = close_of(&mut fourth, Duration::from_secs(5))
        .await
        .expect("a close frame");
    assert_eq!(reason, "too-many-clients");
    drop(other);
    wait_for(
        || engine.ws_manager().tenant_client_count(TENANT) == 1,
        "ws-2's client to disconnect",
    )
    .await;
}

/// The tenant cap applies across subscriptions.
#[tokio::test]
async fn the_tenant_cap_spans_subscriptions() {
    let (url, engine) = server(WsLimits {
        max_connections_per_tenant: 1,
        ..WsLimits::default()
    })
    .await;
    let mut first = bind(&url, &engine, "ws-1").await;
    handshake(&mut first).await;
    let mut second = bind(&url, &engine, "ws-2").await;
    let (code, reason) = close_of(&mut second, Duration::from_secs(5))
        .await
        .expect("a close frame");
    assert_eq!(code, CloseCode::Policy);
    assert_eq!(reason, "too-many-tenant-connections");
}

/// A client that stops reading is dropped once its queue is full, the server
/// stops at the send deadline instead of holding the handler, and its place
/// is freed — memory stays bounded by the queue (#2691, #2838).
#[tokio::test]
async fn a_client_that_stops_reading_is_dropped_and_released() {
    let (url, engine) = server(WsLimits {
        queue_capacity: 4,
        send_timeout: Duration::from_secs(1),
        ping_interval: Duration::ZERO,
        idle_timeout: Duration::ZERO,
        ..WsLimits::default()
    })
    .await;
    let mut slow = bind(&url, &engine, "ws-1").await;
    handshake(&mut slow).await;
    let mut fast = bind(&url, &engine, "ws-1").await;
    handshake(&mut fast).await;
    // The reading client drains continuously on its own task.
    let (seen_tx, mut seen_rx) = tokio::sync::mpsc::unbounded_channel::<Value>();
    tokio::spawn(async move {
        while let Some(Ok(msg)) = fast.next().await {
            if let Message::Text(t) = msg {
                let v: Value = serde_json::from_str(&t).unwrap();
                if v.get("n").is_some() && seen_tx.send(v).is_err() {
                    break;
                }
            }
        }
    });
    // Large bundles, so the socket buffers of the client that does not read
    // fill and its handler blocks in `send`.
    let big = json!({"resourceType": "Bundle", "type": "history", "pad": "z".repeat(256 * 1024)});
    let mut delivered_last = 2;
    for _ in 0..2000 {
        delivered_last = engine
            .ws_manager()
            .send_to_subscription(TENANT, "ws-1", &big);
        if delivered_last == 1 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    assert_eq!(delivered_last, 1, "the slow client was dropped");
    assert_eq!(engine.ws_manager().client_count(TENANT, "ws-1"), 1);
    assert_eq!(engine.ws_manager().tenant_client_count(TENANT), 1);
    // The healthy client still receives.
    engine
        .ws_manager()
        .send_to_subscription(TENANT, "ws-1", &json!({"n": "after"}));
    let got = tokio::time::timeout(Duration::from_secs(10), seen_rx.recv())
        .await
        .expect("the reading client keeps receiving")
        .unwrap();
    assert_eq!(got["n"], "after");
    drop(slow);
}

/// The server pings; a client that answers stays past the idle timeout, one
/// that does not is closed with 1001 (idle-timeout).
#[tokio::test]
async fn an_idle_client_is_closed_and_a_ponging_one_is_kept() {
    let (url, engine) = server(WsLimits {
        ping_interval: Duration::from_secs(1),
        idle_timeout: Duration::from_secs(2),
        ..WsLimits::default()
    })
    .await;
    // Reading drives tungstenite's automatic pong.
    let mut live = bind(&url, &engine, "ws-1").await;
    handshake(&mut live).await;
    let mut pings = 0;
    let deadline = tokio::time::Instant::now() + Duration::from_secs(4);
    while tokio::time::Instant::now() < deadline {
        match tokio::time::timeout_at(deadline, live.next()).await {
            Ok(Some(Ok(Message::Ping(_)))) => pings += 1,
            Ok(Some(Ok(Message::Close(frame)))) => panic!("a ponging client was closed: {frame:?}"),
            Ok(Some(Ok(_))) => {}
            Ok(Some(Err(e))) => panic!("{e}"),
            Ok(None) => panic!("closed"),
            Err(_) => break,
        }
    }
    assert!(pings >= 2, "the server pings ({pings})");
    assert_eq!(engine.ws_manager().client_count(TENANT, "ws-1"), 1);

    // This one does not read (so never pongs): the server releases it at the
    // idle timeout, without the client doing anything.
    let mut idle = bind(&url, &engine, "ws-2").await;
    let bound_at = std::time::Instant::now();
    wait_for(
        || engine.ws_manager().client_count(TENANT, "ws-2") == 1,
        "the idle client to bind",
    )
    .await;
    wait_for(
        || engine.ws_manager().client_count(TENANT, "ws-2") == 0,
        "the idle client to be released",
    )
    .await;
    assert!(
        bound_at.elapsed() >= Duration::from_millis(1500),
        "released by the idle timeout, not at once ({:?})",
        bound_at.elapsed()
    );
    // Reading now yields the pings and, unless writing the queued pong fails
    // first on the closed socket, the 1001 idle-timeout close.
    let mut closed = None;
    while let Ok(Some(Ok(msg))) = tokio::time::timeout(Duration::from_secs(5), idle.next()).await {
        if let Message::Close(frame) = msg {
            closed = frame;
            break;
        }
    }
    if let Some(frame) = closed {
        assert_eq!(frame.code, CloseCode::Away);
        assert_eq!(frame.reason.as_str(), "idle-timeout");
    }
}

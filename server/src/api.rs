//! HTTP API, guest sessions, rate limits and the WebSocket endpoint.

use std::{
    collections::{HashMap, VecDeque},
    net::{IpAddr, SocketAddr},
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};

use axum::{
    Json, Router,
    extract::{
        ConnectInfo, Path, State,
        ws::{Message, WebSocket, WebSocketUpgrade},
    },
    http::{HeaderMap, HeaderValue, StatusCode, header},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use serde::Deserialize;
use serde_json::json;

use crate::{
    content::{Content, PROTOCOL_VERSION},
    protocol::{self, ClientMessage},
    room::{self, Metrics, Outgoing, RoomCommand, RoomHandle},
};

const COOKIE_NAME: &str = "rw_session";
const SESSION_TTL: Duration = Duration::from_secs(24 * 60 * 60);
const CODE_ALPHABET: &[u8] = b"ABCDEFGHJKLMNPQRSTUVWXYZ23456789";
const CODE_LENGTH: usize = 8;
const MAX_MESSAGE_BYTES: usize = 16 * 1024;
const MAX_MESSAGES_PER_SECOND: u32 = 120;
const MAX_SOCKETS_PER_IP: u32 = 8;
const IDLE_TIMEOUT: Duration = Duration::from_secs(30);

#[derive(Clone)]
pub struct Session {
    pub room_code: String,
    pub player_id: u32,
    pub expires: Instant,
}

#[derive(Default)]
struct RateLimiter {
    hits: HashMap<(&'static str, IpAddr), VecDeque<Instant>>,
}

impl RateLimiter {
    fn allow(&mut self, kind: &'static str, ip: IpAddr, limit: usize, window: Duration) -> bool {
        let now = Instant::now();
        let queue = self.hits.entry((kind, ip)).or_default();
        while queue
            .front()
            .is_some_and(|t| now.duration_since(*t) > window)
        {
            queue.pop_front();
        }
        if queue.len() >= limit {
            return false;
        }
        queue.push_back(now);
        true
    }

    fn sweep(&mut self) {
        let now = Instant::now();
        self.hits.retain(|_, q| {
            q.back()
                .is_some_and(|t| now.duration_since(*t) < Duration::from_secs(120))
        });
    }
}

pub struct AppState {
    pub content: Arc<Content>,
    pub metrics: Arc<Metrics>,
    pub static_index: std::path::PathBuf,
    pub secure_cookies: bool,
    pub trust_forwarded_for: bool,
    rooms: Mutex<HashMap<String, RoomHandle>>,
    sessions: Mutex<HashMap<String, Session>>,
    limiter: Mutex<RateLimiter>,
    sockets_per_ip: Mutex<HashMap<IpAddr, u32>>,
    next_conn_id: AtomicU64,
}

impl AppState {
    pub fn new(
        content: Arc<Content>,
        static_index: std::path::PathBuf,
        secure_cookies: bool,
        trust_forwarded_for: bool,
    ) -> Arc<Self> {
        Arc::new(Self {
            content,
            metrics: Arc::new(Metrics::default()),
            static_index,
            secure_cookies,
            trust_forwarded_for,
            rooms: Mutex::new(HashMap::new()),
            sessions: Mutex::new(HashMap::new()),
            limiter: Mutex::new(RateLimiter::default()),
            sockets_per_ip: Mutex::new(HashMap::new()),
            next_conn_id: AtomicU64::new(1),
        })
    }

    /// Removes closed rooms, expired sessions and stale rate-limit entries.
    pub fn sweep(&self) {
        let mut rooms = self.rooms.lock().unwrap();
        rooms.retain(|_, handle| !handle.is_closed());
        let now = Instant::now();
        self.sessions
            .lock()
            .unwrap()
            .retain(|_, s| s.expires > now && rooms.contains_key(&s.room_code));
        drop(rooms);
        self.limiter.lock().unwrap().sweep();
    }

    fn room(&self, code: &str) -> Option<RoomHandle> {
        self.rooms
            .lock()
            .unwrap()
            .get(code)
            .filter(|h| !h.is_closed())
            .cloned()
    }

    fn session(&self, headers: &HeaderMap) -> Option<(String, Session)> {
        let token = cookie(headers, COOKIE_NAME)?;
        let sessions = self.sessions.lock().unwrap();
        let session = sessions.get(&token)?;
        (session.expires > Instant::now()).then(|| (token.clone(), session.clone()))
    }

    fn session_cookie(&self, token: &str, max_age: u64) -> HeaderValue {
        let secure = if self.secure_cookies { "; Secure" } else { "" };
        HeaderValue::from_str(&format!(
            "{COOKIE_NAME}={token}; Path=/; HttpOnly; SameSite=Strict; Max-Age={max_age}{secure}"
        ))
        .expect("valid cookie header")
    }

    fn client_ip(&self, headers: &HeaderMap, peer: SocketAddr) -> IpAddr {
        if self.trust_forwarded_for
            && let Some(ip) = headers
                .get("x-forwarded-for")
                .and_then(|v| v.to_str().ok())
                .and_then(|v| v.split(',').next())
                .and_then(|v| v.trim().parse().ok())
        {
            return ip;
        }
        peer.ip()
    }
}

pub fn router(state: Arc<AppState>) -> Router {
    Router::new()
        .route("/healthz", get(health))
        .route("/api/v1/content", get(content))
        .route("/api/v1/metrics", get(metrics))
        .route("/api/v1/rooms", post(create_room))
        .route("/api/v1/rooms/{code}/join", post(join_room))
        .route("/api/v1/rooms/{code}/ws", get(websocket))
        .route("/api/v1/session", get(get_session))
        .route("/api/v1/session/leave", post(leave_session))
        .with_state(state)
}

fn cookie(headers: &HeaderMap, name: &str) -> Option<String> {
    headers
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split(';'))
        .filter_map(|pair| pair.trim().split_once('='))
        .find(|(k, _)| *k == name)
        .map(|(_, v)| v.to_string())
}

fn api_error(status: StatusCode, code: &str) -> Response {
    (status, Json(json!({ "code": code }))).into_response()
}

/// Requests from browsers must come from this site.
fn origin_ok(headers: &HeaderMap) -> bool {
    let Some(origin) = headers.get(header::ORIGIN).and_then(|v| v.to_str().ok()) else {
        return true;
    };
    let Some(host) = headers.get(header::HOST).and_then(|v| v.to_str().ok()) else {
        return false;
    };
    origin
        .split_once("://")
        .is_some_and(|(_, rest)| rest.trim_end_matches('/') == host)
}

fn random_token() -> String {
    let mut bytes = [0u8; 32];
    getrandom::fill(&mut bytes).expect("system random source");
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn random_code() -> String {
    let mut bytes = [0u8; CODE_LENGTH];
    getrandom::fill(&mut bytes).expect("system random source");
    bytes
        .iter()
        .map(|b| CODE_ALPHABET[usize::from(*b) % CODE_ALPHABET.len()] as char)
        .collect()
}

pub fn normalize_code(code: &str) -> Option<String> {
    let code = code.trim().to_ascii_uppercase();
    (code.len() == CODE_LENGTH && code.bytes().all(|b| CODE_ALPHABET.contains(&b))).then_some(code)
}

pub fn normalize_name(name: &str) -> Option<String> {
    let name = name.trim();
    let count = name.chars().count();
    ((1..=16).contains(&count) && !name.chars().any(char::is_control)).then(|| name.to_string())
}

async fn health(State(state): State<Arc<AppState>>) -> StatusCode {
    let ready = tokio::fs::metadata(&state.static_index)
        .await
        .is_ok_and(|m| m.is_file());
    if ready {
        StatusCode::OK
    } else {
        StatusCode::SERVICE_UNAVAILABLE
    }
}

async fn content(State(state): State<Arc<AppState>>) -> Response {
    let mut response = Json(state.content.client_content()).into_response();
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    response
}

async fn metrics(State(state): State<Arc<AppState>>) -> Json<serde_json::Value> {
    let m = &state.metrics;
    let rooms = state.rooms.lock().unwrap().len();
    let sessions = state.sessions.lock().unwrap().len();
    let load = |a: &AtomicU64| a.load(Ordering::Relaxed);
    Json(json!({
        "rooms": rooms,
        "sessions": sessions,
        "ticks": load(&m.ticks),
        "slowTicks": load(&m.slow_ticks),
        "lateTicks": load(&m.late_ticks),
        "tickMaxMicros": load(&m.tick_nanos_max) / 1000,
        "roomsCreated": load(&m.rooms_created),
        "joins": load(&m.joins),
        "rejectedCreates": load(&m.rejected_creates),
        "rejectedJoins": load(&m.rejected_joins),
        "droppedSnapshots": load(&m.dropped_snapshots),
    }))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct NameBody {
    display_name: String,
}

/// Rejects a new room or join while this browser already holds a live slot.
async fn existing_slot(state: &AppState, headers: &HeaderMap) -> bool {
    let Some((_, session)) = state.session(headers) else {
        return false;
    };
    match state.room(&session.room_code) {
        Some(room) => room.status(session.player_id).await.is_some(),
        None => false,
    }
}

fn issue_session(state: &AppState, room_code: &str, player_id: u32) -> HeaderValue {
    let token = random_token();
    state.sessions.lock().unwrap().insert(
        token.clone(),
        Session {
            room_code: room_code.to_string(),
            player_id,
            expires: Instant::now() + SESSION_TTL,
        },
    );
    state.session_cookie(&token, SESSION_TTL.as_secs())
}

async fn create_room(
    State(state): State<Arc<AppState>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    body: Option<Json<NameBody>>,
) -> Response {
    let reject = |status, code| {
        state
            .metrics
            .rejected_creates
            .fetch_add(1, Ordering::Relaxed);
        api_error(status, code)
    };
    if !origin_ok(&headers) {
        return reject(StatusCode::FORBIDDEN, "BAD_ORIGIN");
    }
    let ip = state.client_ip(&headers, peer);
    if !state
        .limiter
        .lock()
        .unwrap()
        .allow("create", ip, 5, Duration::from_secs(60))
    {
        return reject(StatusCode::TOO_MANY_REQUESTS, "RATE_LIMITED");
    }
    let Some(name) = body.and_then(|Json(b)| normalize_name(&b.display_name)) else {
        return reject(StatusCode::BAD_REQUEST, "INVALID_NAME");
    };
    if existing_slot(&state, &headers).await {
        return reject(StatusCode::CONFLICT, "ALREADY_IN_ROOM");
    }
    let (code, handle) = {
        let mut rooms = state.rooms.lock().unwrap();
        let code = loop {
            let code = random_code();
            if !rooms.contains_key(&code) {
                break code;
            }
        };
        let handle = room::spawn_room(code.clone(), state.content.clone(), state.metrics.clone());
        rooms.insert(code.clone(), handle.clone());
        (code, handle)
    };
    let player_id = match handle.join(name).await {
        Ok(id) => id,
        Err(code) => return reject(StatusCode::CONFLICT, code),
    };
    state.metrics.rooms_created.fetch_add(1, Ordering::Relaxed);
    let cookie = issue_session(&state, &code, player_id);
    let mut response = (
        StatusCode::CREATED,
        Json(json!({ "roomCode": code, "playerId": player_id })),
    )
        .into_response();
    response.headers_mut().insert(header::SET_COOKIE, cookie);
    response
}

async fn join_room(
    State(state): State<Arc<AppState>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    Path(code): Path<String>,
    headers: HeaderMap,
    body: Option<Json<NameBody>>,
) -> Response {
    let reject = |status, code| {
        state.metrics.rejected_joins.fetch_add(1, Ordering::Relaxed);
        api_error(status, code)
    };
    if !origin_ok(&headers) {
        return reject(StatusCode::FORBIDDEN, "BAD_ORIGIN");
    }
    let ip = state.client_ip(&headers, peer);
    if !state
        .limiter
        .lock()
        .unwrap()
        .allow("join", ip, 10, Duration::from_secs(60))
    {
        return reject(StatusCode::TOO_MANY_REQUESTS, "RATE_LIMITED");
    }
    let Some(name) = body.and_then(|Json(b)| normalize_name(&b.display_name)) else {
        return reject(StatusCode::BAD_REQUEST, "INVALID_NAME");
    };
    let Some(code) = normalize_code(&code) else {
        return reject(StatusCode::BAD_REQUEST, "INVALID_CODE");
    };
    if existing_slot(&state, &headers).await {
        return reject(StatusCode::CONFLICT, "ALREADY_IN_ROOM");
    }
    let Some(room) = state.room(&code) else {
        return reject(StatusCode::NOT_FOUND, "ROOM_NOT_FOUND");
    };
    let player_id = match room.join(name).await {
        Ok(id) => id,
        Err("ROOM_NOT_FOUND") => return reject(StatusCode::NOT_FOUND, "ROOM_NOT_FOUND"),
        Err(code) => return reject(StatusCode::CONFLICT, code),
    };
    state.metrics.joins.fetch_add(1, Ordering::Relaxed);
    let cookie = issue_session(&state, &code, player_id);
    let mut response = (
        StatusCode::OK,
        Json(json!({ "roomCode": code, "playerId": player_id })),
    )
        .into_response();
    response.headers_mut().insert(header::SET_COOKIE, cookie);
    response
}

async fn get_session(State(state): State<Arc<AppState>>, headers: HeaderMap) -> Response {
    let Some((token, session)) = state.session(&headers) else {
        return api_error(StatusCode::UNAUTHORIZED, "NO_SESSION");
    };
    let phase = match state.room(&session.room_code) {
        Some(room) => room.status(session.player_id).await,
        None => None,
    };
    let Some(phase) = phase else {
        state.sessions.lock().unwrap().remove(&token);
        return api_error(StatusCode::UNAUTHORIZED, "ROOM_GONE");
    };
    Json(json!({
        "roomCode": session.room_code,
        "playerId": session.player_id,
        "phase": phase,
    }))
    .into_response()
}

async fn leave_session(State(state): State<Arc<AppState>>, headers: HeaderMap) -> Response {
    if !origin_ok(&headers) {
        return api_error(StatusCode::FORBIDDEN, "BAD_ORIGIN");
    }
    let Some((token, session)) = state.session(&headers) else {
        return api_error(StatusCode::UNAUTHORIZED, "NO_SESSION");
    };
    state.sessions.lock().unwrap().remove(&token);
    if let Some(room) = state.room(&session.room_code) {
        room.leave(session.player_id).await;
    }
    let mut response = StatusCode::NO_CONTENT.into_response();
    response
        .headers_mut()
        .insert(header::SET_COOKIE, state.session_cookie("", 0));
    response
}

async fn websocket(
    State(state): State<Arc<AppState>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    Path(code): Path<String>,
    headers: HeaderMap,
    upgrade: WebSocketUpgrade,
) -> Response {
    if !origin_ok(&headers) {
        return api_error(StatusCode::FORBIDDEN, "BAD_ORIGIN");
    }
    let Some((_, session)) = state.session(&headers) else {
        return api_error(StatusCode::UNAUTHORIZED, "NO_SESSION");
    };
    let Some(code) = normalize_code(&code) else {
        return api_error(StatusCode::BAD_REQUEST, "INVALID_CODE");
    };
    if session.room_code != code {
        return api_error(StatusCode::FORBIDDEN, "WRONG_ROOM");
    }
    let Some(room) = state.room(&code) else {
        return api_error(StatusCode::NOT_FOUND, "ROOM_NOT_FOUND");
    };
    let ip = state.client_ip(&headers, peer);
    {
        let mut sockets = state.sockets_per_ip.lock().unwrap();
        let count = sockets.entry(ip).or_default();
        if *count >= MAX_SOCKETS_PER_IP {
            return api_error(StatusCode::TOO_MANY_REQUESTS, "TOO_MANY_CONNECTIONS");
        }
        *count += 1;
    }
    let conn_id = state.next_conn_id.fetch_add(1, Ordering::Relaxed);
    upgrade
        .max_message_size(MAX_MESSAGE_BYTES)
        .on_upgrade(move |socket| async move {
            serve_socket(socket, state.clone(), room, session.player_id, conn_id).await;
            let mut sockets = state.sockets_per_ip.lock().unwrap();
            if let Some(count) = sockets.get_mut(&ip) {
                *count = count.saturating_sub(1);
                if *count == 0 {
                    sockets.remove(&ip);
                }
            }
        })
}

async fn serve_socket(
    mut socket: WebSocket,
    state: Arc<AppState>,
    room: RoomHandle,
    player_id: u32,
    conn_id: u64,
) {
    let (sender, mut outgoing) = room::connection_channel();
    let mut joined = false;
    let mut window_start = Instant::now();
    let mut window_count = 0u32;
    let mut last_seen = Instant::now();
    let mut ping = tokio::time::interval(Duration::from_secs(10));

    loop {
        tokio::select! {
            incoming = socket.recv() => {
                let Some(Ok(message)) = incoming else { break };
                last_seen = Instant::now();
                let text = match message {
                    Message::Text(text) => text,
                    Message::Close(_) => break,
                    Message::Binary(_) => {
                        let _ = socket.send(Message::Text(protocol::error("BINARY_NOT_SUPPORTED", "").into())).await;
                        continue;
                    }
                    _ => continue,
                };
                if window_start.elapsed() >= Duration::from_secs(1) {
                    window_start = Instant::now();
                    window_count = 0;
                }
                window_count += 1;
                if window_count > MAX_MESSAGES_PER_SECOND {
                    if window_count == MAX_MESSAGES_PER_SECOND + 1 {
                        let _ = socket.send(Message::Text(protocol::error("RATE_LIMITED", "").into())).await;
                    }
                    continue;
                }
                let parsed = match protocol::parse(text.as_str()) {
                    Ok(parsed) => parsed,
                    Err(detail) => {
                        let _ = socket.send(Message::Text(protocol::error("BAD_MESSAGE", detail).into())).await;
                        continue;
                    }
                };
                if !joined {
                    let ClientMessage::Hello { protocol_version, content_version } = &parsed else {
                        let _ = socket.send(Message::Text(protocol::error("HELLO_REQUIRED", "").into())).await;
                        continue;
                    };
                    if *protocol_version != PROTOCOL_VERSION || *content_version != state.content.version {
                        let _ = socket.send(Message::Text(protocol::error("VERSION_MISMATCH", "reload").into())).await;
                        break;
                    }
                    joined = true;
                    if room.tx.send(RoomCommand::Connect { player_id, conn_id, sender: sender.clone() }).is_err() {
                        let _ = socket.send(Message::Text(protocol::error("ROOM_NOT_FOUND", "").into())).await;
                        break;
                    }
                    continue;
                }
                if room.tx.send(RoomCommand::Message { player_id, conn_id, message: parsed }).is_err() {
                    break;
                }
            }
            out = outgoing.recv() => {
                match out {
                    Some(Outgoing::Reliable(text) | Outgoing::Snapshot(text)) => {
                        if socket.send(Message::Text(text.as_ref().into())).await.is_err() {
                            break;
                        }
                    }
                    Some(Outgoing::Close(reason)) => {
                        let _ = socket.send(Message::Text(protocol::error("CONNECTION_CLOSED", reason).into())).await;
                        let _ = socket.send(Message::Close(None)).await;
                        break;
                    }
                    None => break,
                }
            }
            _ = ping.tick() => {
                if last_seen.elapsed() > IDLE_TIMEOUT {
                    break;
                }
                if socket.send(Message::Ping(Vec::new().into())).await.is_err() {
                    break;
                }
            }
        }
    }
    if joined {
        let _ = room.tx.send(RoomCommand::Disconnect { player_id, conn_id });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codes_and_names() {
        assert_eq!(normalize_code("abcd2345").as_deref(), Some("ABCD2345"));
        assert!(normalize_code("ABCD1234").is_none(), "1 is excluded");
        assert!(normalize_code("ABCDO234").is_none(), "O is excluded");
        assert!(normalize_code("ABC").is_none());
        let code = random_code();
        assert_eq!(normalize_code(&code), Some(code));
        assert_eq!(normalize_name("  あいう  ").as_deref(), Some("あいう"));
        assert!(normalize_name("   ").is_none());
        assert!(normalize_name("12345678901234567").is_none());
        assert!(normalize_name("1234567890123456").is_some());
    }

    #[test]
    fn origin_check() {
        let mut h = HeaderMap::new();
        h.insert(header::HOST, HeaderValue::from_static("example.com"));
        assert!(origin_ok(&h));
        h.insert(
            header::ORIGIN,
            HeaderValue::from_static("https://example.com"),
        );
        assert!(origin_ok(&h));
        h.insert(header::ORIGIN, HeaderValue::from_static("https://evil.com"));
        assert!(!origin_ok(&h));
    }

    #[test]
    fn rate_limit_window() {
        let mut limiter = RateLimiter::default();
        let ip: IpAddr = "127.0.0.1".parse().unwrap();
        for _ in 0..5 {
            assert!(limiter.allow("create", ip, 5, Duration::from_secs(60)));
        }
        assert!(!limiter.allow("create", ip, 5, Duration::from_secs(60)));
        assert!(limiter.allow("join", ip, 5, Duration::from_secs(60)));
    }

    #[test]
    fn cookie_parsing() {
        let mut h = HeaderMap::new();
        h.insert(
            header::COOKIE,
            HeaderValue::from_static("a=1; rw_session=abc; b=2"),
        );
        assert_eq!(cookie(&h, "rw_session").as_deref(), Some("abc"));
    }
}

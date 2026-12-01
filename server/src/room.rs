//! A room is a single Tokio task that owns its state and processes commands
//! and simulation ticks in order.

use std::{
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
    time::Duration,
};

use tokio::{
    sync::{mpsc, oneshot},
    time::{Instant, MissedTickBehavior},
};

use crate::{
    content::Content,
    game::{Action, Run, TickOutcome},
    protocol::{self, ClientMessage, PlayerInfo, RoomState, RunEnded},
};

pub const RECONNECT_WINDOW: Duration = Duration::from_secs(30);
/// Rooms whose players are all gone are kept this long so results stay visible.
pub const EMPTY_ROOM_TTL: Duration = Duration::from_secs(150);
const OUTGOING_QUEUE: usize = 64;

#[derive(Debug)]
pub enum Outgoing {
    /// A message that must arrive in order.
    Reliable(Arc<str>),
    /// A state snapshot that may be dropped when the client is slow.
    Snapshot(Arc<str>),
    Close(&'static str),
}

pub type ConnSender = mpsc::Sender<Outgoing>;

pub fn connection_channel() -> (ConnSender, mpsc::Receiver<Outgoing>) {
    mpsc::channel(OUTGOING_QUEUE)
}

pub enum RoomCommand {
    Join {
        name: String,
        reply: oneshot::Sender<Result<u32, &'static str>>,
    },
    Leave {
        player_id: u32,
        reply: oneshot::Sender<()>,
    },
    Status {
        player_id: u32,
        reply: oneshot::Sender<Option<&'static str>>,
    },
    Connect {
        player_id: u32,
        conn_id: u64,
        sender: ConnSender,
    },
    Disconnect {
        player_id: u32,
        conn_id: u64,
    },
    Message {
        player_id: u32,
        conn_id: u64,
        message: ClientMessage,
    },
}

#[derive(Clone)]
pub struct RoomHandle {
    pub tx: mpsc::UnboundedSender<RoomCommand>,
}

impl RoomHandle {
    pub fn is_closed(&self) -> bool {
        self.tx.is_closed()
    }

    pub async fn join(&self, name: String) -> Result<u32, &'static str> {
        let (reply, rx) = oneshot::channel();
        self.tx
            .send(RoomCommand::Join { name, reply })
            .map_err(|_| "ROOM_NOT_FOUND")?;
        rx.await.map_err(|_| "ROOM_NOT_FOUND")?
    }

    pub async fn leave(&self, player_id: u32) {
        let (reply, rx) = oneshot::channel();
        if self
            .tx
            .send(RoomCommand::Leave { player_id, reply })
            .is_ok()
        {
            let _ = rx.await;
        }
    }

    pub async fn status(&self, player_id: u32) -> Option<&'static str> {
        let (reply, rx) = oneshot::channel();
        self.tx
            .send(RoomCommand::Status { player_id, reply })
            .ok()?;
        rx.await.ok().flatten()
    }
}

/// Counters for load and limit monitoring.
#[derive(Default)]
pub struct Metrics {
    pub ticks: AtomicU64,
    pub slow_ticks: AtomicU64,
    pub late_ticks: AtomicU64,
    pub tick_nanos_max: AtomicU64,
    pub rooms_created: AtomicU64,
    pub joins: AtomicU64,
    pub rejected_creates: AtomicU64,
    pub rejected_joins: AtomicU64,
    pub dropped_snapshots: AtomicU64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Phase {
    Lobby,
    Playing,
    Transition,
    Result,
}

impl Phase {
    fn as_str(self) -> &'static str {
        match self {
            Phase::Lobby => "lobby",
            Phase::Playing => "playing",
            Phase::Transition => "transition",
            Phase::Result => "result",
        }
    }
}

struct Member {
    id: u32,
    name: String,
    character_id: Option<String>,
    ready: bool,
    conn: Option<(u64, ConnSender)>,
    disconnected_at: Option<Instant>,
}

pub struct Room {
    code: String,
    content: Arc<Content>,
    metrics: Arc<Metrics>,
    members: Vec<Member>,
    host: u32,
    next_player_id: u32,
    phase: Phase,
    run: Option<Run>,
    transition_until: Option<Instant>,
    ended: Option<RunEnded>,
    empty_since: Option<Instant>,
    paused_ticks: u64,
}

pub fn spawn_room(code: String, content: Arc<Content>, metrics: Arc<Metrics>) -> RoomHandle {
    let (tx, rx) = mpsc::unbounded_channel();
    let room = Room {
        code,
        content,
        metrics,
        members: Vec::new(),
        host: 0,
        next_player_id: 1,
        phase: Phase::Lobby,
        run: None,
        transition_until: None,
        ended: None,
        empty_since: Some(Instant::now()),
        paused_ticks: 0,
    };
    tokio::spawn(room.run_loop(rx));
    RoomHandle { tx }
}

impl Room {
    fn max_players(&self) -> usize {
        self.content.game.required_composition.len()
    }

    async fn run_loop(mut self, mut rx: mpsc::UnboundedReceiver<RoomCommand>) {
        let period = Duration::from_secs_f64(1.0 / f64::from(self.content.game.tick_rate));
        let mut interval = tokio::time::interval(period);
        interval.set_missed_tick_behavior(MissedTickBehavior::Skip);
        let snapshot_every =
            (self.content.game.tick_rate / self.content.game.snapshot_rate.max(1)).max(1) as u64;
        let mut tick_count: u64 = 0;
        let mut last_tick = Instant::now();
        loop {
            tokio::select! {
                command = rx.recv() => {
                    let Some(command) = command else { break };
                    self.handle(command);
                }
                now = interval.tick() => {
                    if now.duration_since(last_tick) > period.mul_f64(1.5) && self.phase == Phase::Playing {
                        self.metrics.late_ticks.fetch_add(1, Ordering::Relaxed);
                    }
                    last_tick = now;
                    tick_count += 1;
                    let started = std::time::Instant::now();
                    self.tick(tick_count.is_multiple_of(snapshot_every));
                    if self.phase == Phase::Playing {
                        let nanos = started.elapsed().as_nanos() as u64;
                        self.metrics.ticks.fetch_add(1, Ordering::Relaxed);
                        self.metrics.tick_nanos_max.fetch_max(nanos, Ordering::Relaxed);
                        if nanos > 1_000_000 {
                            self.metrics.slow_ticks.fetch_add(1, Ordering::Relaxed);
                        }
                    }
                    if self.should_close() {
                        break;
                    }
                }
            }
        }
        for member in &self.members {
            if let Some((_, conn)) = &member.conn {
                let _ = conn.try_send(Outgoing::Close("room closed"));
            }
        }
    }

    fn should_close(&self) -> bool {
        self.empty_since
            .is_some_and(|since| since.elapsed() > EMPTY_ROOM_TTL)
    }

    fn update_empty(&mut self) {
        let anyone = self.members.iter().any(|m| m.conn.is_some());
        if anyone {
            self.empty_since = None;
        } else if self.empty_since.is_none() {
            self.empty_since = Some(Instant::now());
        }
    }

    fn handle(&mut self, command: RoomCommand) {
        match command {
            RoomCommand::Join { name, reply } => {
                let result = self.join(name);
                let _ = reply.send(result);
                self.broadcast_state();
            }
            RoomCommand::Leave { player_id, reply } => {
                self.leave(player_id);
                let _ = reply.send(());
            }
            RoomCommand::Status { player_id, reply } => {
                let phase = self
                    .members
                    .iter()
                    .any(|m| m.id == player_id)
                    .then(|| self.phase.as_str());
                let _ = reply.send(phase);
            }
            RoomCommand::Connect {
                player_id,
                conn_id,
                sender,
            } => self.connect(player_id, conn_id, sender),
            RoomCommand::Disconnect { player_id, conn_id } => {
                let Some(member) = self.members.iter_mut().find(|m| m.id == player_id) else {
                    return;
                };
                if member.conn.as_ref().is_some_and(|(id, _)| *id == conn_id) {
                    member.conn = None;
                    member.disconnected_at = Some(Instant::now());
                    if let Some(run) = &mut self.run {
                        run.release_inputs();
                    }
                    self.update_empty();
                    self.broadcast_state();
                }
            }
            RoomCommand::Message {
                player_id,
                conn_id,
                message,
            } => {
                let current = self
                    .members
                    .iter()
                    .find(|m| m.id == player_id)
                    .and_then(|m| m.conn.as_ref())
                    .is_some_and(|(id, _)| *id == conn_id);
                if current {
                    self.message(player_id, message);
                }
            }
        }
    }

    fn join(&mut self, name: String) -> Result<u32, &'static str> {
        if self.phase != Phase::Lobby {
            return Err("ROOM_IN_PROGRESS");
        }
        if self.members.len() >= self.max_players() {
            return Err("ROOM_FULL");
        }
        let id = self.next_player_id;
        self.next_player_id += 1;
        if self.members.is_empty() {
            self.host = id;
        }
        self.members.push(Member {
            id,
            name,
            character_id: None,
            ready: false,
            conn: None,
            // Counts as disconnected until the WebSocket arrives.
            disconnected_at: Some(Instant::now()),
        });
        Ok(id)
    }

    fn leave(&mut self, player_id: u32) {
        let Some(index) = self.members.iter().position(|m| m.id == player_id) else {
            return;
        };
        let member = self.members.remove(index);
        if let Some((_, conn)) = member.conn {
            let _ = conn.try_send(Outgoing::Close("left"));
        }
        if matches!(self.phase, Phase::Playing | Phase::Transition) {
            self.end_run("aborted");
        }
        self.reassign_host();
        self.update_empty();
        self.broadcast_state();
    }

    fn reassign_host(&mut self) {
        if self.members.iter().any(|m| m.id == self.host) {
            return;
        }
        let next = self
            .members
            .iter()
            .find(|m| m.conn.is_some())
            .or_else(|| self.members.first());
        if let Some(member) = next {
            self.host = member.id;
        }
    }

    fn connect(&mut self, player_id: u32, conn_id: u64, sender: ConnSender) {
        let Some(member) = self.members.iter_mut().find(|m| m.id == player_id) else {
            let _ = sender.try_send(Outgoing::Close("not a member"));
            return;
        };
        if let Some((_, old)) = member.conn.replace((conn_id, sender.clone())) {
            let _ = old.try_send(Outgoing::Close("replaced by a new connection"));
        }
        member.disconnected_at = None;
        self.update_empty();
        if let Some(run) = &mut self.run {
            run.reset_sequences(player_id);
        }
        let hello = protocol::encode(
            "session.hello",
            serde_json::json!({
                "playerId": player_id,
                "roomCode": self.code,
                "protocolVersion": crate::content::PROTOCOL_VERSION,
                "contentVersion": self.content.version,
            }),
        );
        let _ = sender.try_send(Outgoing::Reliable(hello.into()));
        self.broadcast_state();
        match self.phase {
            Phase::Playing | Phase::Transition => {
                if let Some(run) = &self.run {
                    let begin = protocol::encode("stage.begin", run.stage_begin(Some(player_id)));
                    let _ = sender.try_send(Outgoing::Reliable(begin.into()));
                }
            }
            Phase::Result => {
                if let Some(ended) = &self.ended {
                    let msg = protocol::encode("run.ended", ended);
                    let _ = sender.try_send(Outgoing::Reliable(msg.into()));
                }
            }
            Phase::Lobby => {}
        }
    }

    fn paused(&self) -> bool {
        matches!(self.phase, Phase::Playing | Phase::Transition)
            && self.members.iter().any(|m| m.conn.is_none())
    }

    fn send_to(&mut self, player_id: u32, outgoing: Outgoing) {
        let Some(member) = self.members.iter_mut().find(|m| m.id == player_id) else {
            return;
        };
        let Some((_, conn)) = &member.conn else {
            return;
        };
        match conn.try_send(outgoing) {
            Ok(()) => {}
            Err(mpsc::error::TrySendError::Full(Outgoing::Snapshot(_))) => {
                self.metrics
                    .dropped_snapshots
                    .fetch_add(1, Ordering::Relaxed);
            }
            Err(_) => {
                // The client cannot keep up with ordered messages: drop it.
                let (_, conn) = member.conn.take().expect("checked above");
                let _ = conn.try_send(Outgoing::Close("too slow"));
                member.disconnected_at = Some(Instant::now());
            }
        }
    }

    fn broadcast(&mut self, text: String) {
        let text: Arc<str> = text.into();
        let ids: Vec<u32> = self.members.iter().map(|m| m.id).collect();
        for id in ids {
            self.send_to(id, Outgoing::Reliable(text.clone()));
        }
    }

    fn reply_error(&mut self, player_id: u32, code: &'static str) {
        self.send_to(
            player_id,
            Outgoing::Reliable(protocol::error(code, "").into()),
        );
    }

    fn room_state(&self) -> RoomState {
        let blockers = self.start_blockers();
        let reconnect_remaining_ms = self
            .members
            .iter()
            .filter_map(|m| m.disconnected_at)
            .map(|at| RECONNECT_WINDOW.saturating_sub(at.elapsed()).as_millis() as u64)
            .min();
        RoomState {
            room_code: self.code.clone(),
            phase: self.phase.as_str(),
            host_id: self.host,
            players: self
                .members
                .iter()
                .map(|m| PlayerInfo {
                    id: m.id,
                    name: m.name.clone(),
                    character_id: m.character_id.clone(),
                    ready: m.ready,
                    connected: m.conn.is_some(),
                    is_host: m.id == self.host,
                })
                .collect(),
            max_players: self.max_players(),
            paused: self.paused(),
            reconnect_remaining_ms,
            can_start: blockers.is_empty(),
            start_blockers: blockers,
            cleared_stages: self.run.as_ref().map_or(0, |r| r.cleared),
        }
    }

    fn broadcast_state(&mut self) {
        let text = protocol::encode("room.state", self.room_state());
        self.broadcast(text);
    }

    fn start_blockers(&self) -> Vec<&'static str> {
        let mut blockers = Vec::new();
        if self.phase != Phase::Lobby {
            return vec!["NOT_IN_LOBBY"];
        }
        if self.members.len() < self.max_players() {
            blockers.push("WAITING_FOR_PLAYERS");
        }
        if self.members.iter().any(|m| m.character_id.is_none()) {
            blockers.push("CHARACTER_NOT_SELECTED");
        }
        let mut chosen: Vec<String> = self
            .members
            .iter()
            .filter_map(|m| m.character_id.clone())
            .collect();
        chosen.sort();
        let mut required = self.content.game.required_composition.clone();
        required.sort();
        if self.members.len() == self.max_players()
            && self.members.iter().all(|m| m.character_id.is_some())
            && chosen != required
        {
            blockers.push("INVALID_COMPOSITION");
        }
        if self.members.iter().any(|m| !m.ready) {
            blockers.push("NOT_READY");
        }
        if self.members.iter().any(|m| m.conn.is_none()) {
            blockers.push("PLAYER_DISCONNECTED");
        }
        blockers
    }

    fn message(&mut self, player_id: u32, message: ClientMessage) {
        match message {
            ClientMessage::Hello { .. } => {}
            ClientMessage::Ping { t } => {
                let pong = protocol::encode("session.pong", serde_json::json!({ "t": t }));
                self.send_to(player_id, Outgoing::Reliable(pong.into()));
            }
            ClientMessage::SelectCharacter { character_id } => {
                if self.phase != Phase::Lobby {
                    return self.reply_error(player_id, "NOT_IN_LOBBY");
                }
                if !self.content.characters.contains(&character_id) {
                    return self.reply_error(player_id, "UNKNOWN_CHARACTER");
                }
                if self
                    .members
                    .iter()
                    .any(|m| m.id != player_id && m.character_id.as_deref() == Some(&character_id))
                {
                    return self.reply_error(player_id, "CHARACTER_TAKEN");
                }
                if let Some(m) = self.members.iter_mut().find(|m| m.id == player_id)
                    && m.character_id.as_deref() != Some(&character_id)
                {
                    m.character_id = Some(character_id);
                    m.ready = false;
                }
                self.broadcast_state();
            }
            ClientMessage::SetReady { ready } => {
                if self.phase != Phase::Lobby {
                    return self.reply_error(player_id, "NOT_IN_LOBBY");
                }
                let Some(m) = self.members.iter_mut().find(|m| m.id == player_id) else {
                    return;
                };
                if ready && m.character_id.is_none() {
                    return self.reply_error(player_id, "CHARACTER_NOT_SELECTED");
                }
                m.ready = ready;
                self.broadcast_state();
            }
            ClientMessage::Start {} => {
                if player_id != self.host {
                    return self.reply_error(player_id, "NOT_HOST");
                }
                if !self.start_blockers().is_empty() {
                    return self.reply_error(player_id, "CANNOT_START");
                }
                self.start_run();
            }
            ClientMessage::Replay {} => {
                if player_id != self.host {
                    return self.reply_error(player_id, "NOT_HOST");
                }
                if self.phase != Phase::Result {
                    return self.reply_error(player_id, "NOT_IN_RESULT");
                }
                self.phase = Phase::Lobby;
                self.run = None;
                self.ended = None;
                for m in &mut self.members {
                    m.ready = false;
                }
                self.broadcast_state();
            }
            ClientMessage::Input {
                stage_id,
                seq,
                move_dir,
            } => {
                if self.phase == Phase::Playing
                    && let Some(run) = &mut self.run
                {
                    run.input_move(player_id, &stage_id, seq, move_dir);
                }
            }
            ClientMessage::Action {
                stage_id,
                seq,
                action,
            } => {
                let action = match action.as_str() {
                    "jump" => Action::Jump,
                    "ability" => Action::Ability,
                    "armItem" => Action::ArmItem,
                    _ => return self.reply_error(player_id, "UNKNOWN_ACTION"),
                };
                if self.phase == Phase::Playing
                    && !self.paused()
                    && let Some(run) = &mut self.run
                {
                    run.input_action(player_id, &stage_id, seq, action);
                }
            }
            ClientMessage::Buy {
                stage_id,
                request_id,
                shop_instance_id,
                item_id,
            } => {
                let result = match (&mut self.run, self.phase) {
                    (Some(run), Phase::Playing) => run.buy(
                        &self.content,
                        player_id,
                        &stage_id,
                        &request_id,
                        &shop_instance_id,
                        &item_id,
                    ),
                    _ => "STAGE_MISMATCH",
                };
                let msg = protocol::encode(
                    "shop.buyResult",
                    serde_json::json!({ "requestId": request_id, "result": result }),
                );
                self.send_to(player_id, Outgoing::Reliable(msg.into()));
                if result == "OK" {
                    self.broadcast_snapshot();
                }
            }
        }
    }

    fn start_run(&mut self) {
        let mut seed_bytes = [0u8; 8];
        getrandom::fill(&mut seed_bytes).expect("system random source");
        let seed = u64::from_le_bytes(seed_bytes);
        let members: Vec<(u32, String)> = self
            .members
            .iter()
            .map(|m| (m.id, m.character_id.clone().unwrap_or_default()))
            .collect();
        let Some(run) = Run::new(&self.content, seed, &members) else {
            let host = self.host;
            return self.reply_error(host, "NO_STAGE_AVAILABLE");
        };
        self.run = Some(run);
        self.ended = None;
        self.phase = Phase::Playing;
        self.broadcast_state();
        self.broadcast_stage_begin();
    }

    fn broadcast_stage_begin(&mut self) {
        let Some(run) = &self.run else { return };
        let messages: Vec<(u32, String)> = self
            .members
            .iter()
            .map(|m| {
                (
                    m.id,
                    protocol::encode("stage.begin", run.stage_begin(Some(m.id))),
                )
            })
            .collect();
        for (id, text) in messages {
            self.send_to(id, Outgoing::Reliable(text.into()));
        }
    }

    fn broadcast_snapshot(&mut self) {
        let Some(run) = &self.run else { return };
        let messages: Vec<(u32, String)> = self
            .members
            .iter()
            .filter(|m| m.conn.is_some())
            .map(|m| {
                (
                    m.id,
                    protocol::encode("game.snapshot", run.snapshot(Some(m.id))),
                )
            })
            .collect();
        for (id, text) in messages {
            self.send_to(id, Outgoing::Snapshot(text.into()));
        }
    }

    fn end_run(&mut self, reason: &'static str) {
        let (cleared, total) = self
            .run
            .as_ref()
            .map_or((0, 0), |r| (r.cleared, r.total_stages()));
        let ended = RunEnded {
            cleared_stages: cleared,
            total_stages: total,
            reason,
        };
        self.phase = Phase::Result;
        self.transition_until = None;
        let msg = protocol::encode("run.ended", &ended);
        self.ended = Some(ended);
        self.broadcast(msg);
        self.broadcast_state();
    }

    fn tick(&mut self, send_snapshot: bool) {
        // Expire disconnected slots.
        let expired: Vec<u32> = self
            .members
            .iter()
            .filter(|m| {
                m.disconnected_at
                    .is_some_and(|at| at.elapsed() > RECONNECT_WINDOW)
            })
            .map(|m| m.id)
            .collect();
        if !expired.is_empty() {
            match self.phase {
                Phase::Playing | Phase::Transition => {
                    for m in &mut self.members {
                        if expired.contains(&m.id) {
                            // Keep the slot so the player can still see the result.
                            m.disconnected_at = None;
                        }
                    }
                    self.end_run("aborted");
                }
                Phase::Lobby => {
                    self.members.retain(|m| !expired.contains(&m.id));
                    self.reassign_host();
                    self.update_empty();
                    self.broadcast_state();
                }
                Phase::Result => {
                    for m in &mut self.members {
                        if expired.contains(&m.id) {
                            m.disconnected_at = None;
                        }
                    }
                    self.reassign_host_if_disconnected();
                    self.broadcast_state();
                }
            }
        }

        if self.paused() {
            // Keep the countdown fresh for the waiting player (every 0.5 s).
            self.paused_ticks += 1;
            if self.paused_ticks % 30 == 1 {
                self.broadcast_state();
            }
            return;
        }

        if self.paused_ticks > 0 {
            self.paused_ticks = 0;
            self.broadcast_state();
        }
        match self.phase {
            Phase::Playing => {
                let Some(run) = &mut self.run else { return };
                match run.tick(&self.content) {
                    TickOutcome::Continue => {
                        if send_snapshot {
                            self.broadcast_snapshot();
                        }
                    }
                    TickOutcome::Cleared => {
                        let cleared = run.cleared;
                        let stage_number = run.stage_index + 1;
                        self.broadcast_snapshot();
                        let msg = protocol::encode(
                            "stage.cleared",
                            serde_json::json!({
                                "clearedStages": cleared,
                                "stageNumber": stage_number,
                            }),
                        );
                        self.broadcast(msg);
                        self.phase = Phase::Transition;
                        self.transition_until = Some(
                            Instant::now()
                                + Duration::from_secs_f64(self.content.game.transition_time),
                        );
                        self.broadcast_state();
                    }
                    TickOutcome::TeamFell => {
                        self.broadcast_snapshot();
                        self.end_run("team_fell");
                    }
                }
            }
            Phase::Transition => {
                if self.transition_until.is_some_and(|t| Instant::now() >= t) {
                    self.transition_until = None;
                    let content = self.content.clone();
                    let advanced = self.run.as_mut().is_some_and(|r| r.advance(&content));
                    if advanced {
                        self.phase = Phase::Playing;
                        self.broadcast_state();
                        self.broadcast_stage_begin();
                    } else {
                        self.end_run("cleared");
                    }
                }
            }
            Phase::Lobby | Phase::Result => {}
        }
    }

    fn reassign_host_if_disconnected(&mut self) {
        let host_connected = self
            .members
            .iter()
            .any(|m| m.id == self.host && m.conn.is_some());
        if !host_connected && let Some(m) = self.members.iter().find(|m| m.conn.is_some()) {
            self.host = m.id;
        }
    }
}

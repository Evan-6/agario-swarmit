//! Embedded HTML dashboard for the single-executable v2 runtime.
//!
//! The dashboard is compiled into `agar-io-bot-swarm.exe` and served by a small
//! loopback-only HTTP server. The HTML page uses a WebSocket at `/ws` which
//! pushes the current snapshot independently of the brain cadence.
//! `/api/state` remains a JSON/debug endpoint.
//! Map data is a read-only projection of each agent's `AposWorld`.

use crate::apos_world::{AposCell, AposWorld};
use crate::autofeed::{self, FeedMode, FeedSettings, SharedFeedSettings};
use crate::runtime::{AgentStatus, Config, MAX_BOT_COUNT};
use futures_util::{SinkExt, StreamExt};
use serde::Serialize;
use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;
use tokio::io::AsyncWriteExt;
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{OwnedSemaphorePermit, Semaphore};
use tokio::task::JoinHandle;
use tokio_tungstenite::tungstenite::Message;

const INDEX_HTML: &str = include_str!("dashboard.html");
const MAX_PLAYERS: usize = 240;
const MAX_VIRUSES: usize = 120;
const MAX_EJECTED: usize = 300;
const MAX_FOOD: usize = 900;
const MAX_DASHBOARD_CONNECTIONS: usize = 32;
const MAX_DASHBOARD_VIEWERS: usize = 8;
const DASHBOARD_HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(5);
const DASHBOARD_SEND_TIMEOUT: Duration = Duration::from_secs(5);
const DASHBOARD_WRITE_TIMEOUT: Duration = Duration::from_secs(5);

pub type SharedDashboard = Arc<Mutex<DashboardSnapshot>>;

pub struct StartRequest {
    pub url: String,
    pub count: usize,
}

#[derive(Clone)]
pub struct RunControls {
    pub start: tokio::sync::mpsc::Sender<StartRequest>,
    pub stop: tokio::sync::watch::Sender<bool>,
}

pub fn telemetry_interval(count: usize) -> Duration {
    // Scale continuously with swarm size. The old 63/64 split made both the
    // publish cadence and the map budget jump at a single bot count.
    let count = count.clamp(1, MAX_BOT_COUNT) as f64;
    let millis = (16.0 * count.powf(0.35)).round().clamp(16.0, 200.0) as u64;
    Duration::from_millis(millis)
}

fn sampled_map(count: usize) -> bool {
    // The HTML uses this only to label the global view as sampled and to
    // prefer the followed agent's detailed projection. Map budgets below
    // scale for every count, including counts under this display threshold.
    count > 8
}

#[derive(Clone, Copy)]
struct MapDetail {
    players: usize,
    viruses: usize,
    ejected: usize,
    food: usize,
}

impl MapDetail {
    fn for_run(count: usize, _index: usize) -> Self {
        let count = count.clamp(1, MAX_BOT_COUNT);
        // A fixed total budget divided by the current count gives a smooth
        // per-agent allowance. Non-followed agents therefore become summary
        // projections gradually, while update_agent still keeps a full
        // projection for a followed agent.
        let limit = |per_agent: usize, budget: usize| budget.div_ceil(count).min(per_agent);
        Self {
            players: limit(MAX_PLAYERS, 1024),
            viruses: limit(MAX_VIRUSES, 512),
            ejected: limit(MAX_EJECTED, 1024),
            food: limit(MAX_FOOD, 2048),
        }
    }
}

fn project_cells(
    mut cells: Vec<&AposCell>,
    limit: usize,
    order: impl Fn(&AposCell, &AposCell) -> std::cmp::Ordering,
) -> Vec<MapCell> {
    if limit == 0 {
        return Vec::new();
    }
    let compare = |a: &&AposCell, b: &&AposCell| order(a, b);
    if cells.len() > limit {
        cells.select_nth_unstable_by(limit, compare);
        cells.truncate(limit);
    }
    cells.sort_unstable_by(compare);
    cells.into_iter().map(MapCell::from_cell).collect()
}

#[derive(Clone, Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MapRect {
    pub min_x: f64,
    pub min_y: f64,
    pub max_x: f64,
    pub max_y: f64,
}

impl From<crate::world::Rect> for MapRect {
    fn from(rect: crate::world::Rect) -> Self {
        Self {
            min_x: rect.minX,
            min_y: rect.minY,
            max_x: rect.maxX,
            max_y: rect.maxY,
        }
    }
}

#[derive(Clone, Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MapView {
    pub x: f64,
    pub y: f64,
    pub ratio: f64,
    pub width: f64,
    pub height: f64,
}

#[derive(Clone, Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MapCell {
    pub id: u32,
    pub x: f64,
    pub y: f64,
    pub size: f64,
    #[serde(skip_serializing_if = "is_zero_u32")]
    pub color: u32,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub name: String,
}

fn is_zero_u32(value: &u32) -> bool {
    *value == 0
}

impl MapCell {
    fn from_cell(cell: &AposCell) -> Self {
        // One decimal is far below one screen pixel at map scale and keeps
        // telemetry JSON short. Full f64 coordinates were the largest part
        // of every frame.
        let round1 = |value: f64| (value * 10.0).round() / 10.0;
        Self {
            id: cell.id,
            x: round1(cell.x),
            y: round1(cell.y),
            size: round1(cell.size),
            color: cell.color,
            name: cell.name.clone(),
        }
    }
}

#[derive(Clone, Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MapCounts {
    pub total: usize,
    pub owned: usize,
    pub players: usize,
    pub viruses: usize,
    pub ejected: usize,
    pub food: usize,
    pub remembered: usize,
}

#[derive(Clone, Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentMap {
    pub id: String,
    pub name: String,
    pub state: String,
    pub connected: bool,
    pub alive: bool,
    pub mass: f64,
    pub score: f64,
    pub cells: usize,
    pub ejects: u64,
    pub delivery_ejects: u64,
    pub splits: u64,
    pub respawns: u64,
    pub errors: u64,
    pub blocked: Option<String>,
    pub last_error: Option<String>,
    pub server_name: String,
    pub role: String,
    pub observed_at: u64,
    pub bounds: Option<MapRect>,
    pub view: Option<MapView>,
    pub counts: MapCounts,
    pub owned: Vec<MapCell>,
    pub players: Vec<MapCell>,
    pub viruses: Vec<MapCell>,
    pub ejected: Vec<MapCell>,
    pub food: Vec<MapCell>,
}

impl AgentMap {
    fn base(status: &AgentStatus) -> Self {
        Self {
            id: status.id.clone(),
            name: status.name.clone(),
            state: status.state.clone(),
            connected: status.connected,
            alive: status.alive,
            mass: status.mass,
            score: status.score,
            cells: status.cells,
            ejects: status.ejects,
            delivery_ejects: status.delivery_ejects,
            splits: status.splits,
            respawns: status.respawns,
            errors: status.errors,
            blocked: status.blocked.clone(),
            last_error: status.last_error.clone(),
            role: status.role.clone(),
            ..Default::default()
        }
    }

    pub fn from_status(status: &AgentStatus) -> Self {
        Self::base(status)
    }

    fn from_world(status: &AgentStatus, world: &AposWorld, detail: MapDetail) -> Self {
        let mut out = Self::base(status);
        out.score = world.score;
        out.server_name = world.server_name.clone();
        if !status.connected {
            out.alive = false;
            out.mass = 0.0;
            out.cells = 0;
            return out;
        }
        out.mass = world.mass();
        out.observed_at = world.last_update as u64;
        out.bounds = world.map_bounds().map(MapRect::from);
        if world.following
            && world.view_x.is_finite()
            && world.view_y.is_finite()
            && world.ratio.is_finite()
            && world.ratio > 0.0
        {
            out.view = Some(MapView {
                x: world.view_x,
                y: world.view_y,
                ratio: world.ratio,
                width: world.view_width,
                height: world.view_height,
            });
        }

        let owned_ids = &world.owned_ids;
        let mut owned = Vec::new();
        let mut players = Vec::new();
        let mut viruses = Vec::new();
        let mut ejected = Vec::new();
        let mut food = Vec::new();
        let mut counts = MapCounts {
            remembered: world.memory_cells.len().saturating_sub(world.cells.len()),
            ..Default::default()
        };

        for cell in world.cells.values() {
            if !cell.x.is_finite()
                || !cell.y.is_finite()
                || !cell.size.is_finite()
                || cell.size < 0.0
            {
                continue;
            }
            counts.total += 1;
            if owned_ids.contains(&cell.id) {
                counts.owned += 1;
                owned.push(cell);
            } else if cell.virus {
                counts.viruses += 1;
                viruses.push(cell);
            } else if cell.ejected {
                counts.ejected += 1;
                ejected.push(cell);
            } else if cell.food {
                counts.food += 1;
                food.push(cell);
            } else {
                counts.players += 1;
                players.push(cell);
            }
        }

        let largest_first =
            |a: &AposCell, b: &AposCell| b.size.total_cmp(&a.size).then_with(|| a.id.cmp(&b.id));
        let by_id = |a: &AposCell, b: &AposCell| a.id.cmp(&b.id);
        out.counts = counts;
        out.cells = owned.len();
        out.owned = project_cells(owned, usize::MAX, largest_first);
        out.players = project_cells(players, detail.players, largest_first);
        out.viruses = project_cells(viruses, detail.viruses, by_id);
        out.ejected = project_cells(ejected, detail.ejected, by_id);
        out.food = project_cells(food, detail.food, by_id);
        out
    }
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DashboardSnapshot {
    pub now: u64,
    pub started_at: u64,
    pub runtime_started_at: u64,
    pub version: &'static str,
    pub goal_mass: f64,
    pub auto_feed: bool,
    pub agent_count: usize,
    pub sampled_map: bool,
    pub feed_settings: FeedSettings,
    pub start_available: bool,
    pub running: bool,
    pub run_error: Option<String>,
    pub endpoint: String,
    pub single_executable: bool,
    pub node_runtime: bool,
    pub chrome_runtime: bool,
    pub aposbot_js_runtime: bool,
    pub agents: Vec<Arc<AgentMap>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detailed_agent: Option<String>,
    #[serde(skip)]
    focus: HashMap<usize, FollowedAgent>,
}

#[derive(Clone, Debug, Default)]
struct FollowedAgent {
    viewers: usize,
    map: Option<Arc<AgentMap>>,
}

impl DashboardSnapshot {
    pub fn new(cfg: &Config, initial: &[AgentStatus], feed_settings: FeedSettings) -> Self {
        let now = crate::world::now_ms();
        Self {
            now,
            started_at: now,
            runtime_started_at: now,
            version: env!("CARGO_PKG_VERSION"),
            goal_mass: cfg.goal_mass,
            auto_feed: feed_settings.enabled,
            agent_count: cfg.count,
            sampled_map: sampled_map(cfg.count),
            feed_settings,
            start_available: cfg.url.is_empty(),
            running: !cfg.url.is_empty(),
            run_error: None,
            endpoint: cfg.url.clone(),
            single_executable: true,
            node_runtime: false,
            chrome_runtime: false,
            aposbot_js_runtime: false,
            agents: initial
                .iter()
                .map(|status| Arc::new(AgentMap::from_status(status)))
                .collect(),
            detailed_agent: None,
            focus: HashMap::new(),
        }
    }
}

pub fn start_run(shared: &SharedDashboard, cfg: &Config, initial: &[AgentStatus]) {
    let mut snapshot = lock_dashboard(shared);
    snapshot.endpoint.clone_from(&cfg.url);
    snapshot.started_at = crate::world::now_ms();
    snapshot.now = snapshot.started_at;
    snapshot.agent_count = cfg.count;
    snapshot.sampled_map = sampled_map(cfg.count);
    for focus in snapshot.focus.values_mut() {
        focus.map = None;
    }
    snapshot.agents = initial
        .iter()
        .map(|status| Arc::new(AgentMap::from_status(status)))
        .collect();
}

pub fn finish_run(shared: &SharedDashboard, error: Option<String>) {
    let mut snapshot = lock_dashboard(shared);
    snapshot.running = false;
    snapshot.run_error = error;
}

pub fn disconnect_agent(shared: &SharedDashboard, index: usize, status: &AgentStatus) {
    let mut snapshot = lock_dashboard(shared);
    if let Some(slot) = snapshot.agents.get_mut(index) {
        *slot = Arc::new(AgentMap::from_status(status));
    }
    if let Some(focus) = snapshot.focus.get_mut(&index) {
        focus.map = None;
    }
}

pub fn new_shared(
    cfg: &Config,
    initial: &[AgentStatus],
    settings: FeedSettings,
) -> SharedDashboard {
    Arc::new(Mutex::new(DashboardSnapshot::new(cfg, initial, settings)))
}

fn lock_dashboard(shared: &SharedDashboard) -> MutexGuard<'_, DashboardSnapshot> {
    shared
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Replace one agent's map projection. Called from the agent's high-frequency
/// status publish path, never from the 60 Hz decision loop.
pub fn update_agent(
    shared: &SharedDashboard,
    index: usize,
    status: &AgentStatus,
    world: &AposWorld,
    count: usize,
) {
    let projected = AgentMap::from_world(status, world, MapDetail::for_run(count, index));
    let followed = status.connected && lock_dashboard(shared).focus.contains_key(&index);
    let detailed = followed.then(|| {
        Arc::new(AgentMap::from_world(
            status,
            world,
            MapDetail::for_run(1, 0),
        ))
    });
    let mut snapshot = lock_dashboard(shared);
    if let Some(slot) = snapshot.agents.get_mut(index) {
        *slot = Arc::new(projected);
    }
    if let Some(focus) = snapshot.focus.get_mut(&index) {
        focus.map = detailed;
    }
    snapshot.now = crate::world::now_ms();
}

pub(crate) fn validate_dashboard_addr(addr: &str) -> Result<SocketAddr, String> {
    let parsed = addr.parse::<SocketAddr>().map_err(|_| {
        format!(
            "dashboard address must be a loopback IP and port, for example 127.0.0.1:8787 (got {addr})"
        )
    })?;
    if !parsed.ip().is_loopback() {
        return Err(format!(
            "dashboard address must use a loopback IP, for example 127.0.0.1:8787 (got {addr})"
        ));
    }
    Ok(parsed)
}

fn validate_bot_count(count: usize) -> Result<usize, String> {
    if (1..=MAX_BOT_COUNT).contains(&count) {
        Ok(count)
    } else {
        Err(format!("Bot count must be between 1 and {MAX_BOT_COUNT}"))
    }
}

fn index_html() -> Vec<u8> {
    INDEX_HTML
        .replace("__MAX_BOT_COUNT__", &MAX_BOT_COUNT.to_string())
        .into_bytes()
}

pub async fn serve(
    addr: &str,
    shared: SharedDashboard,
    feeding: SharedFeedSettings,
    controls: Option<RunControls>,
) -> Result<JoinHandle<()>, String> {
    let addr = validate_dashboard_addr(addr)?;
    let listener = TcpListener::bind(addr)
        .await
        .map_err(|err| format!("dashboard bind {addr}: {err}"))?;
    let local = listener
        .local_addr()
        .map(|value| value.to_string())
        .unwrap_or_else(|_| addr.to_string());
    eprintln!("[dashboard] http://{local}/  (WebSocket ws://{local}/ws, live push)");
    let connections = Arc::new(Semaphore::new(MAX_DASHBOARD_CONNECTIONS));
    let viewers = Arc::new(Semaphore::new(MAX_DASHBOARD_VIEWERS));
    Ok(tokio::spawn(async move {
        loop {
            match listener.accept().await {
                Ok((stream, _peer)) => {
                    let Ok(permit) = connections.clone().try_acquire_owned() else {
                        drop(stream);
                        continue;
                    };
                    let shared = shared.clone();
                    let feeding = feeding.clone();
                    let controls = controls.clone();
                    let viewers = viewers.clone();
                    tokio::spawn(async move {
                        let _permit = permit;
                        let _ = handle_connection(stream, shared, feeding, controls, viewers).await;
                    });
                }
                Err(err) => {
                    eprintln!("[dashboard] accept error: {err}");
                    tokio::time::sleep(Duration::from_millis(100)).await;
                }
            }
        }
    }))
}

async fn peek_headers(stream: &TcpStream, buf: &mut [u8]) -> std::io::Result<usize> {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(2);
    loop {
        let n = stream.peek(buf).await?;
        if n == 0 || n >= buf.len() || buf[..n].windows(4).any(|w| w == b"\r\n\r\n") {
            return Ok(n);
        }
        if tokio::time::Instant::now() >= deadline {
            return Ok(n);
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
}

#[derive(Debug, Default)]
struct ParsedHeaders {
    values: Vec<(String, String)>,
}

impl ParsedHeaders {
    fn get_all<'a>(&'a self, name: &str) -> impl Iterator<Item = &'a str> + 'a {
        let name = name.to_owned();
        self.values
            .iter()
            .filter(move |(key, _)| *key == name)
            .map(|(_, value)| value.as_str())
    }

    fn get_one(&self, name: &str) -> Option<&str> {
        let mut values = self.get_all(name);
        match (values.next(), values.next()) {
            (Some(value), None) => Some(value),
            _ => None,
        }
    }

    fn has_token(&self, name: &str, token: &str) -> bool {
        self.get_all(name).any(|value| {
            value
                .split(',')
                .any(|part| part.trim().eq_ignore_ascii_case(token))
        })
    }
}

/// Parse only the HTTP header block. Bytes after the first CRLFCRLF are the
/// request body and must never be able to impersonate Host, Origin, or the
/// dashboard control header.
fn parse_headers(request: &str) -> Option<ParsedHeaders> {
    let head_end = request.find("\r\n\r\n")?;
    let head = &request[..head_end];
    let mut lines = head.split("\r\n");
    let _request_line = lines.next()?;
    let mut parsed = ParsedHeaders::default();
    for line in lines {
        if line.is_empty() {
            continue;
        }
        // Obsolete line folding is ambiguous and has no legitimate use here.
        if line.starts_with([' ', '\t']) {
            return None;
        }
        let (key, value) = line.split_once(':')?;
        let key = key.trim().to_ascii_lowercase();
        if key.is_empty()
            || !key
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&byte))
        {
            return None;
        }
        if matches!(key.as_str(), "host" | "origin" | "x-swarm-dashboard")
            && parsed.get_all(&key).next().is_some()
        {
            return None;
        }
        parsed.values.push((key, value.trim().to_string()));
    }
    Some(parsed)
}

fn allowed_hosts(local: SocketAddr) -> [String; 2] {
    [local.to_string(), format!("localhost:{}", local.port())]
}

fn origin_allowed(local: SocketAddr, headers: &ParsedHeaders) -> bool {
    let Some(origin) = headers.get_one("origin") else {
        // Non-browser local clients may omit Origin. If a browser sends it,
        // it must be this exact loopback dashboard origin.
        return headers.get_all("origin").next().is_none();
    };
    let Ok(origin) = reqwest::Url::parse(origin) else {
        return false;
    };
    origin.scheme() == "http"
        && origin.username().is_empty()
        && origin.password().is_none()
        && origin.path() == "/"
        && origin.query().is_none()
        && origin.fragment().is_none()
        && origin
            .host_str()
            .zip(origin.port())
            .is_some_and(|(host, port)| {
                let authority = if host.contains(':') && !host.starts_with('[') {
                    format!("[{host}]:{port}")
                } else {
                    format!("{host}:{port}")
                };
                allowed_hosts(local)
                    .iter()
                    .any(|allowed| authority.eq_ignore_ascii_case(allowed))
            })
}

fn local_read_allowed(local: SocketAddr, peer: SocketAddr, headers: &ParsedHeaders) -> bool {
    local.ip().is_loopback()
        && peer.ip().is_loopback()
        && headers.get_one("host").is_some_and(|host| {
            allowed_hosts(local)
                .iter()
                .any(|allowed| host.eq_ignore_ascii_case(allowed))
        })
        && origin_allowed(local, headers)
}

fn local_control_allowed(local: SocketAddr, peer: SocketAddr, headers: &ParsedHeaders) -> bool {
    local_read_allowed(local, peer, headers) && headers.get_one("x-swarm-dashboard") == Some("1")
}

fn stream_addrs(stream: &TcpStream) -> Option<(SocketAddr, SocketAddr)> {
    Some((stream.local_addr().ok()?, stream.peer_addr().ok()?))
}

fn json_error(status: &'static str, error: &str) -> (&'static str, Vec<u8>) {
    (
        status,
        serde_json::json!({ "error": error })
            .to_string()
            .into_bytes(),
    )
}

fn change_feed_mode(
    mode: &str,
    query: &reqwest::Url,
    shared: &SharedDashboard,
    feeding: &SharedFeedSettings,
) -> (&'static str, Vec<u8>) {
    let mode = match mode {
        "encounter-eject" => FeedMode::EncounterEject,
        "encounter-ram" => FeedMode::EncounterRam,
        _ => return json_error("400 Bad Request", "Unknown feeding mode"),
    };
    let mut enabled = None;
    let mut name = None;
    for (key, value) in query.query_pairs() {
        match key.as_ref() {
            "enabled" => match value.parse::<bool>() {
                Ok(value) => enabled = Some(value),
                Err(_) => return json_error("400 Bad Request", "Invalid feeding toggle"),
            },
            "name" => {
                if value.chars().count() > 128 {
                    return json_error("400 Bad Request", "Target nickname is too long");
                }
                name = Some(value.into_owned());
            }
            _ => {}
        }
    }
    let mut snapshot = lock_dashboard(shared);
    let settings = match autofeed::set_feed_mode(feeding, mode, enabled, name) {
        Ok(settings) => settings,
        Err(error) => return json_error("400 Bad Request", error),
    };
    snapshot.feed_settings = settings;
    snapshot.auto_feed = snapshot.feed_settings.enabled;
    (
        "200 OK",
        serde_json::to_vec(&snapshot.feed_settings).expect("serializable feed settings"),
    )
}

fn request_start(
    query: &reqwest::Url,
    shared: &SharedDashboard,
    controls: Option<&RunControls>,
) -> (&'static str, Vec<u8>) {
    let Some(controls) = controls else {
        return json_error("409 Conflict", "This run was started from the command line");
    };
    let url = query
        .query_pairs()
        .find(|(key, _)| key == "url")
        .and_then(|(_, url)| reqwest::Url::parse(url.trim()).ok());
    let Some(url) = url.filter(|url| {
        matches!(url.scheme(), "ws" | "wss")
            && url.has_host()
            && url.username().is_empty()
            && url.password().is_none()
            && url.fragment().is_none()
    }) else {
        return json_error("400 Bad Request", "Enter a full ws:// or wss:// URL");
    };
    let mut snapshot = lock_dashboard(shared);
    if snapshot.running {
        return json_error("409 Conflict", "A swarm is already running");
    }
    let count = match query.query_pairs().find(|(key, _)| key == "count") {
        Some((_, raw)) => match raw
            .parse::<usize>()
            .ok()
            .and_then(|count| validate_bot_count(count).ok())
        {
            Some(count) => count,
            None => {
                return json_error(
                    "400 Bad Request",
                    &format!("Bot count must be between 1 and {MAX_BOT_COUNT}"),
                )
            }
        },
        None => match validate_bot_count(snapshot.agent_count) {
            Ok(count) => count,
            Err(error) => return json_error("400 Bad Request", &error),
        },
    };
    controls.stop.send_replace(false);
    if controls
        .start
        .try_send(StartRequest {
            url: url.into(),
            count,
        })
        .is_err()
    {
        return json_error("503 Service Unavailable", "Could not start the swarm");
    }
    snapshot.running = true;
    snapshot.run_error = None;
    ("202 Accepted", br#"{"running":true}"#.to_vec())
}

fn request_stop(
    shared: &SharedDashboard,
    controls: Option<&RunControls>,
) -> (&'static str, Vec<u8>) {
    let Some(controls) = controls else {
        return json_error("409 Conflict", "This run was started from the command line");
    };
    let snapshot = lock_dashboard(shared);
    if snapshot.running {
        controls.stop.send_replace(true);
    }
    ("202 Accepted", br#"{"stopping":true}"#.to_vec())
}

async fn write_http_response(
    stream: &mut TcpStream,
    status: &str,
    content_type: &str,
    body: &[u8],
    include_body: bool,
) -> std::io::Result<()> {
    let head = format!(
        "HTTP/1.1 {status}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nCache-Control: no-store\r\nX-Content-Type-Options: nosniff\r\nConnection: close\r\n\r\n",
        body.len()
    );
    tokio::time::timeout(DASHBOARD_WRITE_TIMEOUT, async {
        stream.write_all(head.as_bytes()).await?;
        if include_body {
            stream.write_all(body).await?;
        }
        stream.shutdown().await
    })
    .await
    .map_err(|_| std::io::Error::new(std::io::ErrorKind::TimedOut, "dashboard write timed out"))?
}

async fn handle_connection(
    mut stream: TcpStream,
    shared: SharedDashboard,
    feeding: SharedFeedSettings,
    controls: Option<RunControls>,
    viewers: Arc<Semaphore>,
) -> std::io::Result<()> {
    let mut preview = vec![0u8; 8192];
    let n = match tokio::time::timeout(Duration::from_secs(2), peek_headers(&stream, &mut preview))
        .await
    {
        Ok(Ok(n)) => n,
        _ => return Ok(()),
    };
    if n == 0 {
        return Ok(());
    }
    let request = String::from_utf8_lossy(&preview[..n]);
    let mut first = request.lines().next().unwrap_or("").split_whitespace();
    let method = first.next().unwrap_or("").to_string();
    let target = first.next().unwrap_or("/").to_string();
    let path = target.split('?').next().unwrap_or("/").to_string();
    let Some(headers) = parse_headers(&request) else {
        return write_http_response(
            &mut stream,
            "400 Bad Request",
            "application/json; charset=utf-8",
            br#"{"error":"invalid or duplicate dashboard headers"}"#,
            true,
        )
        .await;
    };
    let Some((local, peer)) = stream_addrs(&stream) else {
        return Ok(());
    };
    let read_allowed = local_read_allowed(local, peer, &headers);
    let method = method.as_str();
    let target = target.as_str();
    let path = path.as_str();

    if path == "/ws" {
        if !read_allowed {
            return write_http_response(
                &mut stream,
                "403 Forbidden",
                "application/json; charset=utf-8",
                br#"{"error":"Use the local dashboard for this action"}"#,
                true,
            )
            .await;
        }
        let upgrade =
            headers.has_token("upgrade", "websocket") && headers.has_token("connection", "upgrade");
        if !upgrade || method != "GET" {
            let body = br#"{"error":"websocket upgrade required"}"#;
            let head = format!(
                "HTTP/1.1 426 Upgrade Required\r\nContent-Type: application/json; charset=utf-8\r\nContent-Length: {}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nCache-Control: no-store\r\n\r\n",
                body.len()
            );
            tokio::time::timeout(DASHBOARD_WRITE_TIMEOUT, async {
                stream.write_all(head.as_bytes()).await?;
                stream.write_all(body).await?;
                stream.shutdown().await
            })
            .await
            .map_err(|_| {
                std::io::Error::new(std::io::ErrorKind::TimedOut, "dashboard write timed out")
            })??;
            return Ok(());
        }
        let Ok(viewer_permit) = viewers.try_acquire_owned() else {
            return write_http_response(
                &mut stream,
                "503 Service Unavailable",
                "application/json; charset=utf-8",
                br#"{"error":"too many dashboard viewers"}"#,
                true,
            )
            .await;
        };
        match tokio::time::timeout(
            DASHBOARD_HANDSHAKE_TIMEOUT,
            tokio_tungstenite::accept_async(stream),
        )
        .await
        {
            Ok(Ok(ws)) => serve_ws(ws, shared, viewer_permit).await,
            Ok(Err(err)) => eprintln!("[dashboard] websocket handshake failed: {err}"),
            Err(_) => eprintln!("[dashboard] websocket handshake timed out"),
        }
        return Ok(());
    }

    let (status, content_type, body) = if method == "POST"
        && (matches!(path, "/api/start" | "/api/stop") || path.starts_with("/api/feed-mode/"))
    {
        let (status, body) = if !local_control_allowed(local, peer, &headers) {
            json_error("403 Forbidden", "Use the local dashboard for this action")
        } else if let Ok(query) = reqwest::Url::parse(&format!("http://localhost{target}")) {
            if path == "/api/start" {
                request_start(&query, &shared, controls.as_ref())
            } else if path == "/api/stop" {
                request_stop(&shared, controls.as_ref())
            } else {
                change_feed_mode(&path["/api/feed-mode/".len()..], &query, &shared, &feeding)
            }
        } else {
            json_error("400 Bad Request", "Invalid request")
        };
        (status, "application/json; charset=utf-8", body)
    } else if !read_allowed {
        (
            "403 Forbidden",
            "application/json; charset=utf-8",
            br#"{"error":"Use the local dashboard for this action"}"#.to_vec(),
        )
    } else if method != "GET" && method != "HEAD" {
        (
            "405 Method Not Allowed",
            "application/json; charset=utf-8",
            br#"{"error":"method not allowed"}"#.to_vec(),
        )
    } else {
        match path {
            "/" | "/index.html" => ("200 OK", "text/html; charset=utf-8", index_html()),
            "/api/state" => {
                let snapshot = lock_dashboard(&shared).clone();
                let json = serde_json::to_vec(&snapshot);
                match json {
                    Ok(body) => ("200 OK", "application/json; charset=utf-8", body),
                    Err(err) => (
                        "500 Internal Server Error",
                        "application/json; charset=utf-8",
                        format!(r#"{{"error":"{}"}}"#, err).into_bytes(),
                    ),
                }
            }
            "/health" | "/api/health" => {
                let interval = telemetry_interval(lock_dashboard(&shared).agent_count);
                (
                    "200 OK",
                    "application/json; charset=utf-8",
                    serde_json::json!({
                        "ok": true, "service": "agar-io-bot-swarm-dashboard", "ws": "/ws",
                        "wsIntervalMs": interval.as_millis() as u64
                    })
                    .to_string()
                    .into_bytes(),
                )
            }
            "/favicon.ico" => ("204 No Content", "image/x-icon", Vec::new()),
            _ => (
                "404 Not Found",
                "application/json; charset=utf-8",
                br#"{"error":"not found"}"#.to_vec(),
            ),
        }
    };

    write_http_response(&mut stream, status, content_type, &body, method != "HEAD").await
}

async fn serve_ws(
    mut ws: tokio_tungstenite::WebSocketStream<TcpStream>,
    shared: SharedDashboard,
    _viewer_permit: OwnedSemaphorePermit,
) {
    let mut next_frame = tokio::time::Instant::now();
    let mut following = None;
    loop {
        tokio::select! {
            _ = tokio::time::sleep_until(next_frame) => {
                let mut snapshot = lock_dashboard(&shared).clone();
                {
                    if let Some(index) = following {
                        if let (Some(slot), Some(map)) =
                            (snapshot.agents.get_mut(index), snapshot.focus.get(&index).and_then(|entry| entry.map.clone()))
                        {
                            snapshot.detailed_agent = Some(map.id.clone());
                            *slot = map;
                        }
                    }
                }
                next_frame = tokio::time::Instant::now() + telemetry_interval(snapshot.agent_count);
                let body = serde_json::to_string(&snapshot);
                match body {
                    Ok(text) => {
                        if !matches!(
                            tokio::time::timeout(
                                DASHBOARD_SEND_TIMEOUT,
                                ws.send(Message::Text(text.into())),
                            )
                            .await,
                            Ok(Ok(()))
                        ) {
                            break;
                        }
                    }
                    Err(err) => {
                        eprintln!("[dashboard] websocket serialize error: {err}");
                        break;
                    }
                }
            }
            incoming = ws.next() => {
                match incoming {
                    Some(Ok(Message::Text(text))) => {
                        if let Some(agent_id) = text.strip_prefix("follow:") {
                            let index = agent_id.strip_prefix('A')
                                .and_then(|number| number.parse::<usize>().ok())
                                .and_then(|number| number.checked_sub(1));
                            update_follow(&shared, &mut following, index);
                        }
                    }
                    Some(Ok(Message::Ping(payload))) => {
                        if !matches!(
                            tokio::time::timeout(
                                DASHBOARD_SEND_TIMEOUT,
                                ws.send(Message::Pong(payload)),
                            )
                            .await,
                            Ok(Ok(()))
                        ) {
                            break;
                        }
                    }
                    Some(Ok(Message::Close(_))) | None | Some(Err(_)) => break,
                    _ => {}
                }
            }
        }
    }
    update_follow(&shared, &mut following, None);
    let _ = tokio::time::timeout(DASHBOARD_SEND_TIMEOUT, ws.close(None)).await;
}

fn update_follow(shared: &SharedDashboard, following: &mut Option<usize>, index: Option<usize>) {
    let mut snapshot = lock_dashboard(shared);
    let index = index.filter(|index| *index < snapshot.agents.len());
    if *following == index {
        return;
    }
    if let Some(previous) = *following {
        if let Some(focus) = snapshot.focus.get_mut(&previous) {
            focus.viewers -= 1;
            if focus.viewers == 0 {
                snapshot.focus.remove(&previous);
            }
        }
    }
    if let Some(index) = index {
        snapshot.focus.entry(index).or_default().viewers += 1;
    }
    *following = index;
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::protocol::{Decoded, WireCell};

    fn wire(id: u32, x: f64, y: f64, size: f64) -> WireCell {
        WireCell {
            id,
            x,
            y,
            size,
            ..Default::default()
        }
    }

    #[test]
    fn projection_splits_live_cells_and_keeps_peak_score() {
        let mut world = AposWorld::new();
        world.apply(
            &Decoded::Border {
                min_x: -100.0,
                min_y: -50.0,
                max_x: 100.0,
                max_y: 50.0,
                game_mode: None,
                server_name: "arena-test".into(),
            },
            1.0,
        );
        world.apply(&Decoded::AddOwnedCell(1), 2.0);
        let mut enemy = wire(2, 30.0, 10.0, 40.0);
        enemy.name = "Enemy".into();
        let mut virus = wire(3, -20.0, 0.0, 80.0);
        virus.is_virus = true;
        let mut ejected = wire(4, 10.0, 10.0, 30.0);
        ejected.is_ejected = true;
        let mut food = wire(5, 12.0, -8.0, 10.0);
        food.is_food = true;
        world.apply_update(
            &[],
            &[
                wire(1, 0.0, 0.0, 100.0),
                enemy,
                virus,
                ejected,
                food,
                wire(6, -30.0, 20.0, 45.0),
            ],
            &[],
            1000.0,
        );
        world.apply_update(&[], &[wire(1, 0.0, 0.0, 50.0)], &[], 1100.0);
        world.tick(1300.0);

        let status = AgentStatus {
            id: "A1".into(),
            name: "AposRust1".into(),
            connected: true,
            alive: true,
            state: "hunt".into(),
            ..Default::default()
        };
        let map = AgentMap::from_world(&status, &world, MapDetail::for_run(1, 0));
        assert_eq!(map.mass, 25.0);
        assert_eq!(map.score, 100.0);
        assert_eq!(map.counts.total, 6);
        assert_eq!(map.counts.owned, 1);
        assert_eq!(map.counts.players, 2);
        assert_eq!(map.counts.viruses, 1);
        assert_eq!(map.counts.ejected, 1);
        assert_eq!(map.counts.food, 1);
        assert_eq!(map.owned.len(), 1);
        assert_eq!(map.players[0].id, 6);
        assert_eq!(map.players[1].name, "Enemy");
        assert_eq!(map.server_name, "arena-test");
        let bounds = map.bounds.expect("map bounds");
        assert_eq!((bounds.min_x, bounds.max_y), (-100.0, 50.0));
        let view = map.view.expect("view");
        assert_eq!((view.width, view.height), (1920.0, 1080.0));

        let offline = AgentMap::from_world(
            &AgentStatus {
                connected: false,
                ..status
            },
            &world,
            MapDetail::for_run(1, 0),
        );
        assert!(!offline.alive);
        assert_eq!(offline.mass, 0.0);
        assert_eq!(offline.score, 100.0);
        assert_eq!(offline.cells, 0);
        assert_eq!(offline.counts.total, 0);
        assert!(offline.owned.is_empty());
        assert!(offline.bounds.is_none() && offline.view.is_none());
    }

    #[test]
    fn snapshot_update_replaces_only_the_target_agent() {
        let cfg = Config {
            url: "wss://example.invalid/arena".into(),
            name: "Apos".into(),
            count: 2,
            seconds: 0,
            log_dir: String::new(),
            status_file: String::new(),
            dashboard_addr: String::new(),
            goal_mass: 300.0,
            ua: String::new(),
            origin: String::new(),
            aggressive: true,
            auto_respawn: true,
            view_width: 1920.0,
            view_height: 1080.0,
            profile: "test".into(),
        };
        let initial = vec![
            AgentStatus {
                id: "A1".into(),
                name: "Apos1".into(),
                ..Default::default()
            },
            AgentStatus {
                id: "A2".into(),
                name: "Apos2".into(),
                ..Default::default()
            },
        ];
        let shared = new_shared(&cfg, &initial, FeedSettings::dashboard_default());
        let world = AposWorld::new();
        let status = AgentStatus {
            id: "A2".into(),
            name: "Apos2".into(),
            connected: true,
            mass: 77.0,
            ..Default::default()
        };
        update_agent(&shared, 1, &status, &world, cfg.count);
        let snap = lock_dashboard(&shared);
        assert_eq!(snap.goal_mass, 300.0);
        assert_eq!(snap.agents[0].id, "A1");
        assert_eq!(snap.agents[0].mass, 0.0);
        assert_eq!(snap.agents[1].id, "A2");
        assert!(snap.agents[1].connected);
        assert!(snap.agents[1].view.is_none());
        assert!(snap.single_executable && !snap.node_runtime && !snap.chrome_runtime);
        drop(snap);

        let mut cfg = cfg;
        cfg.count = 256;
        let initial: Vec<_> = (1..=cfg.count)
            .map(|i| AgentStatus {
                id: format!("A{i}"),
                ..Default::default()
            })
            .collect();
        start_run(&shared, &cfg, &initial);
        let mut world = world;
        let food: Vec<_> = (1..=80)
            .map(|id| {
                let mut cell = wire(id, f64::from(id), 0.0, 10.0);
                cell.is_food = true;
                cell
            })
            .collect();
        world.apply_update(&[], &food, &[], 1000.0);
        let (mut first, mut second) = (None, None);
        update_follow(&shared, &mut first, Some(1));
        update_follow(&shared, &mut second, Some(1));
        update_agent(&shared, 1, &status, &world, cfg.count);
        let snap = lock_dashboard(&shared);
        assert_eq!(snap.agents[1].food.len(), 8);
        assert_eq!(snap.focus[&1].map.as_ref().unwrap().food.len(), 80);
        assert_eq!(snap.focus[&1].viewers, 2);
        drop(snap);
        update_follow(&shared, &mut first, None);
        assert!(lock_dashboard(&shared).focus.contains_key(&1));
        update_follow(&shared, &mut second, None);
        assert!(!lock_dashboard(&shared).focus.contains_key(&1));
    }

    #[test]
    fn large_swarm_keeps_owned_cells_and_bounds_map_telemetry() {
        let count = 256;
        let mut world = AposWorld::new();
        world.apply(&Decoded::AddOwnedCell(1), 1.0);
        let mut cells = vec![wire(1, 0.0, 0.0, 100.0)];
        for id in 2..=1600 {
            let mut cell = wire(id, f64::from(id), -12.0, 10.0);
            match id {
                2..=1000 => cell.is_food = true,
                1001..=1200 => cell.is_ejected = true,
                1201..=1320 => cell.is_virus = true,
                _ => cell.name = "Visible player".into(),
            }
            cells.push(cell);
        }
        world.apply_update(&[], &cells, &[], 2.0);
        let status = AgentStatus {
            connected: true,
            alive: true,
            ..Default::default()
        };
        let full = Arc::new(AgentMap::from_world(
            &status,
            &world,
            MapDetail::for_run(1, 0),
        ));
        let sampled = Arc::new(AgentMap::from_world(
            &status,
            &world,
            MapDetail::for_run(count, 0),
        ));
        assert_eq!(sampled.counts.total, full.counts.total);
        assert_eq!(sampled.owned[0].id, full.owned[0].id);
        assert_eq!(sampled.food.len() * count, 2048);
        assert_eq!(sampled.players.len() * count, 1024);
        assert_eq!(sampled.viruses.len() * count, 512);
        assert_eq!(sampled.ejected.len() * count, 1024);
        let full_bytes = serde_json::to_vec(&vec![full; count]).unwrap().len();
        let sampled_bytes = serde_json::to_vec(&vec![sampled; count]).unwrap().len();
        println!("256-agent map JSON: {full_bytes} bytes full, {sampled_bytes} bytes sampled");
        assert!(sampled_bytes < full_bytes / 10);
        assert!(telemetry_interval(count) > telemetry_interval(64));
    }

    #[test]
    fn body_cannot_forge_dashboard_headers() {
        let local: SocketAddr = "127.0.0.1:8787".parse().unwrap();
        let peer: SocketAddr = "127.0.0.1:50000".parse().unwrap();
        let forged = parse_headers(
            "POST /api/start HTTP/1.1\r\nHost: evil.example\r\nContent-Length: 44\r\n\r\nHost: 127.0.0.1:8787\r\nX-Swarm-Dashboard: 1\r\n",
        )
        .unwrap();
        assert!(!local_control_allowed(local, peer, &forged));

        let missing_control = parse_headers(
            "POST /api/start HTTP/1.1\r\nHost: 127.0.0.1:8787\r\n\r\nX-Swarm-Dashboard: 1\r\n",
        )
        .unwrap();
        assert!(local_read_allowed(local, peer, &missing_control));
        assert!(!local_control_allowed(local, peer, &missing_control));
    }

    #[test]
    fn duplicate_control_headers_and_bad_origin_are_rejected() {
        let local: SocketAddr = "127.0.0.1:8787".parse().unwrap();
        let peer: SocketAddr = "127.0.0.1:50000".parse().unwrap();
        assert!(parse_headers(
            "GET / HTTP/1.1\r\nHost: 127.0.0.1:8787\r\nHost: localhost:8787\r\n\r\n"
        )
        .is_none());
        assert!(parse_headers(
            "POST /api/stop HTTP/1.1\r\nHost: 127.0.0.1:8787\r\nX-Swarm-Dashboard: 1\r\nX-Swarm-Dashboard: 1\r\n\r\n"
        )
        .is_none());

        let bad_origin = parse_headers(
            "POST /api/stop HTTP/1.1\r\nHost: 127.0.0.1:8787\r\nOrigin: http://evil.example\r\nX-Swarm-Dashboard: 1\r\n\r\n",
        )
        .unwrap();
        assert!(!local_control_allowed(local, peer, &bad_origin));

        let good_origin = parse_headers(
            "POST /api/stop HTTP/1.1\r\nHost: localhost:8787\r\nOrigin: http://localhost:8787\r\nX-Swarm-Dashboard: 1\r\n\r\n",
        )
        .unwrap();
        assert!(local_control_allowed(local, peer, &good_origin));
    }

    #[test]
    fn dashboard_addr_and_bot_count_are_bounded() {
        assert!(validate_dashboard_addr("127.0.0.1:8787").is_ok());
        assert!(validate_dashboard_addr("[::1]:8787").is_ok());
        assert!(validate_dashboard_addr("0.0.0.0:8787").is_err());
        assert!(validate_dashboard_addr("192.168.1.2:8787").is_err());
        assert!(validate_dashboard_addr("localhost:8787").is_err());
        assert_eq!(validate_bot_count(1), Ok(1));
        assert_eq!(validate_bot_count(MAX_BOT_COUNT), Ok(MAX_BOT_COUNT));
        assert!(validate_bot_count(0).is_err());
        assert!(validate_bot_count(MAX_BOT_COUNT + 1).is_err());
        let html = String::from_utf8(index_html()).unwrap();
        assert!(html.contains(&format!("max=\"{MAX_BOT_COUNT}\"")));
        assert!(!html.contains("__MAX_BOT_COUNT__"));
    }

    #[test]
    fn telemetry_scales_without_a_63_64_cliff() {
        let intervals: Vec<_> = [1, 8, 32, 63, 64, 128, 256]
            .into_iter()
            .map(|count| telemetry_interval(count).as_millis())
            .collect();
        assert!(intervals.windows(2).all(|pair| pair[0] <= pair[1]));
        assert!(telemetry_interval(64) - telemetry_interval(63) <= Duration::from_millis(2));

        let at_63 = MapDetail::for_run(63, 0);
        let at_64 = MapDetail::for_run(64, 0);
        assert!(at_63.food.abs_diff(at_64.food) <= 2);
        assert!(at_63.players.abs_diff(at_64.players) <= 1);
        assert!(at_63.viruses.abs_diff(at_64.viruses) <= 1);
        assert!(at_63.ejected.abs_diff(at_64.ejected) <= 1);
    }
}

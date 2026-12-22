//! Single-executable, in-process runtime.
//!
//! Every agent is a Tokio task in this process. There is no relay HTTP
//! server, no helper executable, no Node.js, no browser and no JavaScript
//! engine. Each agent owns one official v23 WebSocket connection, one
//! AposBot-equivalent world model and one AposBot-equivalent policy.

use crate::apos::AposBot;
use crate::apos_world::AposWorld;
use crate::autofeed::{
    self, EncounterFeeding, FeedCommand, FeedSettings, SharedFeedSettings, VelocitySample,
};
use crate::dashboard::{self, SharedDashboard};
use crate::protocol::{
    decode_inner, derive_rolling_key, pkt_client_key, pkt_establish, pkt_mouse, pkt_pong,
    pkt_spawn, xor_frame, Decoded, OutCipher, EKS, PROTOCOL_VERSION,
};
use crate::world::now_ms;
use chrono::Utc;
use futures_util::{SinkExt, StreamExt};
use serde::Serialize;
use std::collections::{HashMap, HashSet};
use std::fs::{self, File, OpenOptions};
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};
use tokio::time::interval;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::http::HeaderValue;
use tokio_tungstenite::tungstenite::Message;

const DEFAULT_UA: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/159.0.0.0 Safari/537.36";
const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
const SEND_TIMEOUT: Duration = Duration::from_secs(5);
const INBOUND_TIMEOUT: Duration = Duration::from_secs(30);
const MAX_CONSECUTIVE_SEND_FAILURES: usize = 3;

/// Single source of truth for the CLI, dashboard API, and dashboard HTML.
pub const MAX_BOT_COUNT: usize = 256;

#[derive(Clone, Debug)]
pub struct Config {
    pub url: String,
    pub name: String,
    pub count: usize,
    pub seconds: u64,
    pub log_dir: String,
    pub status_file: String,
    pub dashboard_addr: String,
    pub goal_mass: f64,
    pub ua: String,
    pub origin: String,
    pub aggressive: bool,
    pub auto_respawn: bool,
    pub view_width: f64,
    pub view_height: f64,
    pub profile: String,
}

#[derive(Clone, Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentStatus {
    pub id: String,
    pub name: String,
    pub profile: String,
    pub connected: bool,
    pub ever_spawned: bool,
    pub alive: bool,
    pub state: String,
    pub mass: f64,
    pub score: f64,
    pub cells: usize,
    pub frames: u64,
    pub updates: u64,
    pub errors: u64,
    pub ejects: u64,
    pub splits: u64,
    pub respawns: u64,
    pub threats: usize,
    pub prey: usize,
    pub food: usize,
    pub role: String,
    pub delivery_ejects: u64,
    pub map_known: bool,
    pub server_name: String,
    pub aggressive: bool,
    pub blocked: Option<String>,
    pub last_error: Option<String>,
    pub updated_at: u64,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SwarmSnapshot {
    pub now: u64,
    pub single_executable: bool,
    pub node_runtime: bool,
    pub chrome_runtime: bool,
    pub aposbot_js_runtime: bool,
    pub agents: Vec<AgentStatus>,
}

const VALUE_ARGS: &[&str] = &[
    "endpoint",
    "url",
    "name",
    "count",
    "seconds",
    "log-dir",
    "status-file",
    "dashboard-addr",
    "goal-mass",
    "feed-mass",
    "view-width",
    "view-height",
    "profile",
    "rust-profile",
    "origin",
    "ua",
    "aggressive",
    "auto-respawn",
];
const FLAG_ARGS: &[&str] = &["help", "h", "no-dashboard", "no-aggressive", "no-respawn"];

#[derive(Debug, Default)]
struct ParsedArgs {
    values: HashMap<String, String>,
    flags: HashSet<String>,
}

impl ParsedArgs {
    fn get(&self, name: &str) -> Option<&str> {
        self.values.get(name).map(String::as_str)
    }

    fn get_or<'a>(&'a self, name: &str, fallback: &'a str) -> &'a str {
        self.get(name).unwrap_or(fallback)
    }

    fn has_flag(&self, name: &str) -> bool {
        self.flags.contains(name)
    }

    fn reject_alias_pair(&self, first: &str, second: &str) -> Result<(), String> {
        if self.get(first).is_some() && self.get(second).is_some() {
            Err(format!("--{first} and --{second} cannot be used together"))
        } else {
            Ok(())
        }
    }

    fn bool_value(&self, name: &str, fallback: bool) -> Result<bool, String> {
        match self.get(name) {
            None => Ok(fallback),
            Some("true") => Ok(true),
            Some("false") => Ok(false),
            Some(value) => Err(format!(
                "--{name} must be exactly true or false (got {value})"
            )),
        }
    }
}

fn parse_cli_args(args: &[String]) -> Result<ParsedArgs, String> {
    let mut parsed = ParsedArgs::default();
    let mut index = 0;
    while index < args.len() {
        let token = &args[index];
        index += 1;
        if token == "-h" {
            if !parsed.flags.insert("help".to_string()) {
                return Err("duplicate argument --help".into());
            }
            continue;
        }
        let Some(body) = token.strip_prefix("--") else {
            return Err(format!("unexpected argument {token}"));
        };
        if body.is_empty() {
            return Err("unexpected argument --".into());
        }
        let (name, inline_value) = match body.split_once('=') {
            Some((name, value)) => (name, Some(value.to_string())),
            None => (body, None),
        };
        if FLAG_ARGS.contains(&name) {
            if inline_value.is_some() {
                return Err(format!("--{name} does not take a value"));
            }
            let canonical = if name == "h" { "help" } else { name };
            if !parsed.flags.insert(canonical.to_string()) {
                return Err(format!("duplicate argument --{name}"));
            }
            continue;
        }
        if !VALUE_ARGS.contains(&name) {
            return Err(format!("unknown argument --{name}"));
        }
        if parsed.values.contains_key(name) {
            return Err(format!("duplicate argument --{name}"));
        }
        let value = match inline_value {
            Some(value) => value,
            None => {
                let Some(value) = args.get(index) else {
                    return Err(format!("--{name} requires a value"));
                };
                if value.starts_with("--") || value == "-h" {
                    return Err(format!("--{name} requires a value"));
                }
                index += 1;
                value.clone()
            }
        };
        parsed.values.insert(name.to_string(), value);
    }
    Ok(parsed)
}

fn normalize_url(endpoint: &str) -> String {
    if endpoint.starts_with("wss://") || endpoint.starts_with("ws://") {
        endpoint.trim_end_matches('/').to_string()
    } else {
        format!("wss://{}", endpoint.trim_end_matches('/'))
    }
}

pub fn parse_args() -> Result<Config, String> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    parse_args_from(&args)
}

fn parse_args_from(args: &[String]) -> Result<Config, String> {
    let parsed = parse_cli_args(args)?;
    if parsed.has_flag("help") {
        return Err(help_text().to_string());
    }
    parsed.reject_alias_pair("endpoint", "url")?;
    parsed.reject_alias_pair("profile", "rust-profile")?;
    parsed.reject_alias_pair("goal-mass", "feed-mass")?;
    if parsed.has_flag("no-aggressive") && parsed.get("aggressive").is_some() {
        return Err("--aggressive and --no-aggressive cannot be used together".into());
    }
    if parsed.has_flag("no-respawn") && parsed.get("auto-respawn").is_some() {
        return Err("--auto-respawn and --no-respawn cannot be used together".into());
    }
    if parsed.has_flag("no-dashboard") && parsed.get("dashboard-addr").is_some() {
        return Err("--dashboard-addr and --no-dashboard cannot be used together".into());
    }

    let raw_url = parsed
        .get("url")
        .or_else(|| parsed.get("endpoint"))
        .unwrap_or("")
        .to_string();
    let profile = parsed
        .get("profile")
        .or_else(|| parsed.get("rust-profile"))
        .unwrap_or("aposbot")
        .to_ascii_lowercase();
    if profile != "aposbot" && profile != "apos" && profile != "apos6" {
        return Err(format!(
            "this single-executable build runs the equivalent AposBot 6.0.0 policy; use --profile aposbot (got {profile})"
        ));
    }
    let count: usize = parsed
        .get_or("count", "1")
        .parse()
        .map_err(|_| "--count must be an integer".to_string())?;
    if !(1..=MAX_BOT_COUNT).contains(&count) {
        return Err(format!("--count must be between 1 and {MAX_BOT_COUNT}"));
    }
    // Dashboard mode is manually started and stopped, so it does not inherit
    // the CLI run's 180-second default. An explicit --seconds always wins.
    let default_seconds = if raw_url.is_empty() { "0" } else { "180" };
    let seconds: u64 = parsed
        .get_or("seconds", default_seconds)
        .parse()
        .map_err(|_| "--seconds must be an integer".to_string())?;
    let view_width: f64 = parsed
        .get_or("view-width", "1920")
        .parse()
        .map_err(|_| "--view-width must be a number".to_string())?;
    let view_height: f64 = parsed
        .get_or("view-height", "1080")
        .parse()
        .map_err(|_| "--view-height must be a number".to_string())?;
    if !(view_width.is_finite() && view_height.is_finite() && view_width > 0.0 && view_height > 0.0)
    {
        return Err("--view-width and --view-height must be positive finite numbers".into());
    }
    let goal_arg = parsed
        .get("feed-mass")
        .or_else(|| parsed.get("goal-mass"))
        .unwrap_or("300");
    let goal_mass: f64 = goal_arg
        .parse()
        .map_err(|_| "--goal-mass/--feed-mass must be a number".to_string())?;
    if !(goal_mass.is_finite() && goal_mass > 0.0) {
        return Err("--goal-mass/--feed-mass must be a positive finite number".into());
    }
    let dashboard_addr = if parsed.has_flag("no-dashboard") {
        String::new()
    } else {
        let addr = parsed.get_or("dashboard-addr", "127.0.0.1:8787");
        if addr.is_empty() {
            return Err("--dashboard-addr must not be empty".into());
        }
        dashboard::validate_dashboard_addr(addr)?;
        addr.to_string()
    };
    if raw_url.is_empty() && dashboard_addr.is_empty() {
        return Err("--no-dashboard requires --endpoint or --url".into());
    }
    let aggressive = !parsed.has_flag("no-aggressive") && parsed.bool_value("aggressive", true)?;
    let auto_respawn = !parsed.has_flag("no-respawn") && parsed.bool_value("auto-respawn", true)?;
    Ok(Config {
        url: if raw_url.is_empty() {
            raw_url
        } else {
            normalize_url(&raw_url)
        },
        name: parsed.get_or("name", "bot-swarm").to_string(),
        count,
        seconds,
        log_dir: parsed.get_or("log-dir", "artifacts/aposbot").to_string(),
        status_file: parsed
            .get_or("status-file", "artifacts/aposbot/status.json")
            .to_string(),
        dashboard_addr,
        goal_mass,
        ua: parsed.get_or("ua", DEFAULT_UA).to_string(),
        origin: parsed.get_or("origin", "https://agar.io").to_string(),
        aggressive,
        auto_respawn,
        view_width,
        view_height,
        profile: "rust-aposbot-6.0.0-equivalent".into(),
    })
}

pub fn help_text() -> &'static str {
    "agar-io-bot-swarm.exe - pure Rust AposBot 6.0.0-equivalent single executable\n\n\
USAGE:\n  agar-io-bot-swarm.exe [--endpoint HOST/PATH] [--name NAME] [--count N] [--seconds SEC]\n  Omit --endpoint and --url to start from the local dashboard.\n\n\
OPTIONS:\n  --endpoint HOST/PATH   Official wss host and path (wss:// is added)\n  --url WSS_URL          Full WebSocket URL\n  --name NAME            Shared nickname (default bot-swarm)\n  --count N              Number of in-process independent AposBot agents, 1-256 (default 1)\n  --seconds N            Run time in seconds, 0 = until stopped. Default 180 with --url/--endpoint, 0 in dashboard mode. An explicit value always wins\n  --log-dir DIR          Per-agent log directory, empty disables logs (default artifacts/aposbot)\n  --status-file FILE     Atomic JSON status snapshot, empty disables it (default artifacts/aposbot/status.json)\n  --dashboard-addr ADDR  Loopback IP and port for the embedded dashboard (default 127.0.0.1:8787)\n  --no-dashboard         Disable the embedded HTML dashboard\n  --goal-mass N          Mass target shown on the dashboard (default 300)\n  --feed-mass N          Alias for --goal-mass\n  --no-aggressive        Disable split hunting and virus feeding (AposBot E toggle)\n  --no-respawn           Disable automatic respawn\n  --view-width N         Headless viewport width used by camera/stride (default 1920)\n  --view-height N        Headless viewport height (default 1080)\n  --profile aposbot      Policy profile; full AposBot 6.0.0 equivalent\n  --origin URL           WebSocket Origin header (default https://agar.io)\n  --ua STRING            User-Agent header\n\nNo Node.js, Chrome, JavaScript engine, relay process or helper EXE is used at runtime."
}

fn lock_statuses(statuses: &Arc<Mutex<Vec<AgentStatus>>>) -> MutexGuard<'_, Vec<AgentStatus>> {
    statuses
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn agent_log_path(log_dir: &str, agent_id: &str) -> Option<PathBuf> {
    if log_dir.is_empty() {
        return None;
    }
    // The nickname is user input and is never part of a filesystem path.
    let safe_id: String = agent_id
        .chars()
        .map(|ch| {
            if ch.is_ascii_alphanumeric() || ch == '-' || ch == '_' {
                ch
            } else {
                '_'
            }
        })
        .collect();
    let safe_id = if safe_id.is_empty() {
        "agent".to_string()
    } else {
        safe_id
    };
    Some(PathBuf::from(log_dir).join(format!("{safe_id}.log")))
}

fn open_agent_log(log_dir: &str, agent_id: &str) -> Option<BufWriter<File>> {
    let path = agent_log_path(log_dir, agent_id)?;
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).ok()?;
    }
    OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(true)
        .open(path)
        .ok()
        .map(BufWriter::new)
}

fn ensure_parent_dir(path: &str) {
    if let Some(parent) = Path::new(path).parent() {
        if !parent.as_os_str().is_empty() {
            let _ = fs::create_dir_all(parent);
        }
    }
}

fn write_snapshot(path: &str, agents: &Arc<Mutex<Vec<AgentStatus>>>) {
    if path.is_empty() {
        return;
    }
    let list = lock_statuses(agents).clone();
    let snap = SwarmSnapshot {
        now: now_ms(),
        single_executable: true,
        node_runtime: false,
        chrome_runtime: false,
        aposbot_js_runtime: false,
        agents: list,
    };
    if let Ok(text) = serde_json::to_string_pretty(&snap) {
        let tmp = format!("{path}.tmp");
        if fs::write(&tmp, &text).is_ok() {
            let _ = fs::rename(&tmp, path);
        }
    }
}

fn update_status(statuses: &Arc<Mutex<Vec<AgentStatus>>>, index: usize, status: AgentStatus) {
    let mut list = lock_statuses(statuses);
    if let Some(slot) = list.get_mut(index) {
        *slot = status;
    }
}

static CTRL_C_RECEIVED: AtomicBool = AtomicBool::new(false);
static CTRL_C_HANDLER_INSTALLED: OnceLock<bool> = OnceLock::new();

#[cfg(unix)]
extern "C" fn ctrl_c_handler(_signal: i32) {
    if CTRL_C_RECEIVED.swap(true, Ordering::SeqCst) {
        // A second Ctrl-C is the user's escape hatch if graceful shutdown
        // itself is stuck. _exit is async-signal-safe.
        unsafe { libc_exit(130) }
    }
}

#[cfg(unix)]
extern "C" {
    #[link_name = "_exit"]
    fn libc_exit(code: i32) -> !;
    fn signal(signal: i32, handler: extern "C" fn(i32)) -> usize;
}

#[cfg(windows)]
unsafe extern "system" fn ctrl_c_handler(ctrl_type: u32) -> i32 {
    // CTRL_C_EVENT, CTRL_BREAK_EVENT, CTRL_CLOSE_EVENT.
    if ctrl_type > 2 {
        return 0;
    }
    if CTRL_C_RECEIVED.swap(true, Ordering::SeqCst) {
        unsafe { ExitProcess(130) }
    }
    1
}

#[cfg(windows)]
extern "system" {
    fn SetConsoleCtrlHandler(
        handler: Option<unsafe extern "system" fn(u32) -> i32>,
        add: i32,
    ) -> i32;
    fn ExitProcess(exit_code: u32) -> !;
}

fn install_ctrl_c_handler() {
    CTRL_C_RECEIVED.store(false, Ordering::SeqCst);
    CTRL_C_HANDLER_INSTALLED.get_or_init(|| {
        #[cfg(unix)]
        unsafe {
            signal(2, ctrl_c_handler); // SIGINT
            signal(15, ctrl_c_handler); // SIGTERM
        }
        #[cfg(windows)]
        unsafe {
            SetConsoleCtrlHandler(Some(ctrl_c_handler), 1);
        }
        true
    });
}

fn spawn_ctrl_c_watcher() -> (
    tokio::sync::watch::Receiver<bool>,
    tokio::task::JoinHandle<()>,
) {
    install_ctrl_c_handler();
    let (sender, receiver) = tokio::sync::watch::channel(false);
    let task = tokio::spawn(async move {
        loop {
            if CTRL_C_RECEIVED.load(Ordering::SeqCst) {
                let _ = sender.send(true);
                break;
            }
            if sender.is_closed() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    });
    (receiver, task)
}

async fn wait_for_stop(mut receiver: tokio::sync::watch::Receiver<bool>) {
    let _ = receiver.wait_for(|stopped| *stopped).await;
}

pub async fn run_swarm(cfg: Config) -> Result<Vec<AgentStatus>, String> {
    if !cfg.dashboard_addr.is_empty() {
        dashboard::validate_dashboard_addr(&cfg.dashboard_addr)?;
    }
    let (shutdown, shutdown_task) = spawn_ctrl_c_watcher();
    let result = run_swarm_inner(cfg, shutdown).await;
    shutdown_task.abort();
    result
}

async fn run_swarm_inner(
    cfg: Config,
    shutdown: tokio::sync::watch::Receiver<bool>,
) -> Result<Vec<AgentStatus>, String> {
    let mut settings = FeedSettings::dashboard_default();
    settings.enabled = !cfg.dashboard_addr.is_empty();
    let initial = initial_statuses(&cfg)?;
    let feeding = Arc::new(Mutex::new(settings.clone()));
    let dashboard = dashboard::new_shared(&cfg, &initial, settings);
    if cfg.url.is_empty() {
        let (start, mut starts) = tokio::sync::mpsc::channel::<dashboard::StartRequest>(1);
        let (stop, _) = tokio::sync::watch::channel(false);
        let dashboard_task = dashboard::serve(
            &cfg.dashboard_addr,
            dashboard.clone(),
            feeding.clone(),
            Some(dashboard::RunControls {
                start,
                stop: stop.clone(),
            }),
        )
        .await?;
        loop {
            let start = tokio::select! {
                start = starts.recv() => match start {
                    Some(start) => start,
                    None => break,
                },
                _ = wait_for_stop(shutdown.clone()) => break,
            };
            let mut cfg = cfg.clone();
            cfg.url = start.url;
            cfg.count = start.count;
            let initial = match initial_statuses(&cfg) {
                Ok(initial) => initial,
                Err(err) => {
                    dashboard::finish_run(&dashboard, Some(err));
                    continue;
                }
            };
            dashboard::start_run(&dashboard, &cfg, &initial);
            let result = run_agents(
                cfg,
                initial,
                dashboard.clone(),
                feeding.clone(),
                Some(stop.subscribe()),
                shutdown.clone(),
            )
            .await;
            dashboard::finish_run(&dashboard, result.err());
            if *shutdown.borrow() {
                break;
            }
        }
        dashboard_task.abort();
        let _ = dashboard_task.await;
        return Ok(Vec::new());
    }
    let dashboard_task = if cfg.dashboard_addr.is_empty() {
        None
    } else {
        match dashboard::serve(
            &cfg.dashboard_addr,
            dashboard.clone(),
            feeding.clone(),
            None,
        )
        .await
        {
            Ok(handle) => Some(handle),
            Err(err) => {
                eprintln!("[dashboard] disabled: {err}");
                None
            }
        }
    };
    let result = run_agents(cfg, initial, dashboard, feeding, None, shutdown).await;
    if let Some(handle) = dashboard_task {
        handle.abort();
        let _ = handle.await;
    }
    result
}

fn initial_statuses(cfg: &Config) -> Result<Vec<AgentStatus>, String> {
    if !(1..=MAX_BOT_COUNT).contains(&cfg.count) {
        return Err(format!("Bot count must be between 1 and {MAX_BOT_COUNT}"));
    }
    let mut initial = Vec::new();
    initial
        .try_reserve_exact(cfg.count)
        .map_err(|_| format!("Not enough resources to start {} bots", cfg.count))?;
    for i in 0..cfg.count {
        let name = cfg.name.clone();
        initial.push(AgentStatus {
            id: format!("A{}", i + 1),
            name,
            profile: cfg.profile.clone(),
            role: "solo".into(),
            aggressive: cfg.aggressive,
            ..Default::default()
        });
    }
    Ok(initial)
}

fn all_agents_failed(statuses: &[AgentStatus], stopped: bool) -> Option<String> {
    if stopped || statuses.is_empty() || statuses.iter().any(|status| status.ever_spawned) {
        return None;
    }
    let mut reasons: Vec<String> = Vec::new();
    for status in statuses {
        let reason = status
            .blocked
            .as_deref()
            .map(|blocked| format!("blocked: {blocked}"))
            .or_else(|| status.last_error.clone())
            .unwrap_or_else(|| "did not spawn".to_string());
        if !reasons.contains(&reason) {
            reasons.push(reason);
        }
        if reasons.len() >= 3 {
            break;
        }
    }
    Some(format!(
        "all {} bot(s) failed to start: {}",
        statuses.len(),
        reasons.join("; ")
    ))
}

async fn run_agents(
    cfg: Config,
    initial: Vec<AgentStatus>,
    dashboard: SharedDashboard,
    feeding: SharedFeedSettings,
    stop: Option<tokio::sync::watch::Receiver<bool>>,
    shutdown: tokio::sync::watch::Receiver<bool>,
) -> Result<Vec<AgentStatus>, String> {
    if !cfg.log_dir.is_empty() {
        fs::create_dir_all(&cfg.log_dir).map_err(|e| format!("create log dir: {e}"))?;
    }
    let statuses = Arc::new(Mutex::new(initial));
    ensure_parent_dir(&cfg.status_file);
    write_snapshot(&cfg.status_file, &statuses);
    let status_writer = {
        let statuses = statuses.clone();
        let path = cfg.status_file.clone();
        tokio::spawn(async move {
            let mut tick = interval(Duration::from_millis(1000));
            loop {
                tick.tick().await;
                write_snapshot(&path, &statuses);
            }
        })
    };

    let mut handles = Vec::new();
    handles
        .try_reserve_exact(cfg.count)
        .map_err(|_| format!("Not enough resources to start {} bots", cfg.count))?;
    for i in 0..cfg.count {
        let statuses = statuses.clone();
        let cfg_i = cfg.clone();
        let dashboard = dashboard.clone();
        let feeding = feeding.clone();
        let stop = stop.clone();
        let shutdown = shutdown.clone();
        handles.push(tokio::spawn(async move {
            let agent = run_agent(i, cfg_i, statuses.clone(), dashboard.clone(), feeding);
            let dashboard_stop = async {
                match stop {
                    Some(receiver) => wait_for_stop(receiver).await,
                    None => std::future::pending::<()>().await,
                }
            };
            tokio::select! {
                result = agent => result,
                _ = dashboard_stop => {
                    let mut status = lock_statuses(&statuses)[i].clone();
                    status.connected = false;
                    status.alive = false;
                    status.mass = 0.0;
                    status.cells = 0;
                    status.role = "solo".into();
                    status.updated_at = now_ms();
                    dashboard::disconnect_agent(&dashboard, i, &status);
                    update_status(&statuses, i, status.clone());
                    status
                }
                _ = wait_for_stop(shutdown) => {
                    let mut status = lock_statuses(&statuses)[i].clone();
                    status.connected = false;
                    status.alive = false;
                    status.mass = 0.0;
                    status.cells = 0;
                    status.role = "solo".into();
                    status.updated_at = now_ms();
                    dashboard::disconnect_agent(&dashboard, i, &status);
                    update_status(&statuses, i, status.clone());
                    status
                }
            }
        }));
    }
    let mut final_statuses = Vec::new();
    for (i, h) in handles.into_iter().enumerate() {
        match h.await {
            Ok(s) => final_statuses.push(s),
            Err(e) => {
                let message = format!("agent task failed: {e}");
                eprintln!("{message}");
                let failed = AgentStatus {
                    id: format!("A{}", i + 1),
                    connected: false,
                    last_error: Some(message),
                    ..Default::default()
                };
                update_status(&statuses, i, failed.clone());
                final_statuses.push(failed);
            }
        }
    }
    status_writer.abort();
    let _ = status_writer.await;
    write_snapshot(&cfg.status_file, &statuses);
    let stopped = *shutdown.borrow() || stop.as_ref().is_some_and(|receiver| *receiver.borrow());
    if let Some(error) = all_agents_failed(&final_statuses, stopped) {
        return Err(error);
    }
    Ok(final_statuses)
}

struct Agent {
    index: usize,
    id: String,
    name: String,
    cfg: Config,
    log_file: Option<BufWriter<File>>,
    world: AposWorld,
    bot: AposBot,
    cipher: OutCipher,
    xor_key: Option<u32>,
    server_key: Option<u32>,
    session_host: String,
    greeting_at: Option<Instant>,
    last_inbound_at: Option<Instant>,
    consecutive_send_failures: usize,
    ever_spawned: bool,
    pre1: bool,
    pre2: bool,
    spawned: bool,
    first_own_seen: u64,
    last_respawn_at: u64,
    dead_since: Option<u64>,
    frames: u64,
    errors: u64,
    ejects: u64,
    splits: u64,
    respawns: u64,
    logged_state: String,
    socket_open: bool,
    blocked: Option<String>,
    last_error: Option<String>,
    statuses: Arc<Mutex<Vec<AgentStatus>>>,
    dashboard: SharedDashboard,
    feed_settings: SharedFeedSettings,
    velocities: HashMap<u32, VelocitySample>,
    velocity_updates: u64,
    auto_role: &'static str,
    feed_revision: Option<u64>,
    delivery_ejects: u64,
    encounter: EncounterFeeding,
}

fn session_host(parsed: &reqwest::Url) -> String {
    let host = parsed.host_str().unwrap_or("");
    let authority = if host.contains(':') && !host.starts_with('[') {
        format!("[{host}]")
    } else {
        host.to_string()
    };
    // reqwest::Url normalizes away a scheme-default port. Keep an explicit
    // non-default port because it is part of the endpoint identity used for
    // the rolling-key seed, and keep IPv6 literals bracketed.
    match parsed.port() {
        Some(port) => format!("{authority}:{port}{}", parsed.path()),
        None => format!("{authority}{}", parsed.path()),
    }
}

impl Agent {
    fn new(
        index: usize,
        cfg: Config,
        statuses: Arc<Mutex<Vec<AgentStatus>>>,
        dashboard: SharedDashboard,
        feed_settings: SharedFeedSettings,
    ) -> Result<Self, String> {
        let name = cfg.name.clone();
        let id = format!("A{}", index + 1);
        let parsed = reqwest::Url::parse(&cfg.url).map_err(|e| format!("invalid url: {e}"))?;
        let session_host = session_host(&parsed);
        let mut world = AposWorld::default();
        world.view_width = cfg.view_width;
        world.view_height = cfg.view_height;
        let mut bot = AposBot::new();
        bot.aggressive = cfg.aggressive;
        let log_file = open_agent_log(&cfg.log_dir, &id);
        Ok(Self {
            index,
            id,
            name,
            cfg,
            log_file,
            world,
            bot,
            cipher: OutCipher::default(),
            xor_key: None,
            server_key: None,
            session_host,
            greeting_at: None,
            last_inbound_at: None,
            consecutive_send_failures: 0,
            ever_spawned: false,
            pre1: false,
            pre2: false,
            spawned: false,
            first_own_seen: 0,
            last_respawn_at: 0,
            dead_since: None,
            frames: 0,
            errors: 0,
            ejects: 0,
            splits: 0,
            respawns: 0,
            logged_state: String::new(),
            socket_open: false,
            blocked: None,
            last_error: None,
            statuses,
            dashboard,
            feed_settings,
            velocities: HashMap::new(),
            velocity_updates: 0,
            auto_role: "solo",
            feed_revision: None,
            delivery_ejects: 0,
            encounter: EncounterFeeding::default(),
        })
    }

    fn log(&mut self, text: &str) {
        if let Some(file) = self.log_file.as_mut() {
            let _ = writeln!(
                file,
                "[{}] [{}] {}",
                Utc::now().format("%Y-%m-%dT%H:%M:%S%.3fZ"),
                self.id,
                text
            );
            if text.contains("ERROR")
                || text.contains("!!!")
                || text.contains("failed")
                || text.contains("AGENT end")
            {
                let _ = file.flush();
            }
        }
    }

    fn flush_log(&mut self) {
        if let Some(file) = self.log_file.as_mut() {
            let _ = file.flush();
        }
    }

    fn update_velocities(&mut self, now_u: u64) {
        if self.velocity_updates == self.world.updates {
            return;
        }
        self.velocity_updates = self.world.updates;
        let mut next = HashMap::with_capacity(self.world.cells.len());
        for cell in self.world.cells.values() {
            let updated_at = cell.update_time as u64;
            let mut vx = 0.0;
            let mut vy = 0.0;
            if let Some(prev) = self.velocities.get(&cell.id) {
                if prev.at == updated_at && now_u.saturating_sub(updated_at) <= 250 {
                    next.insert(cell.id, *prev);
                    continue;
                }
                let dt = updated_at.saturating_sub(prev.at);
                if dt > 0 && dt <= 250 {
                    let raw_x = (cell.to_x - prev.x) * 1000.0 / dt as f64;
                    let raw_y = (cell.to_y - prev.y) * 1000.0 / dt as f64;
                    if raw_x.is_finite()
                        && raw_y.is_finite()
                        && raw_x.abs() < 4000.0
                        && raw_y.abs() < 4000.0
                    {
                        vx = prev.vx * 0.25 + raw_x * 0.75;
                        vy = prev.vy * 0.25 + raw_y * 0.75;
                    }
                }
            }
            next.insert(
                cell.id,
                VelocitySample {
                    x: cell.to_x,
                    y: cell.to_y,
                    at: updated_at,
                    vx,
                    vy,
                },
            );
        }
        self.velocities = next;
    }

    fn encrypted(&mut self, plain: &[u8]) -> Option<Vec<u8>> {
        match self.cipher.encrypt(plain) {
            Ok(v) => Some(v),
            Err(e) => {
                self.errors += 1;
                self.log(&format!("cipher error {e}"));
                None
            }
        }
    }

    async fn send_message<S>(ws: &mut S, message: Message) -> Result<(), SendErrorKind>
    where
        S: SinkExt<Message> + Unpin,
    {
        match tokio::time::timeout(SEND_TIMEOUT, ws.send(message)).await {
            Ok(Ok(())) => Ok(()),
            Ok(Err(_)) => Err(SendErrorKind::Failed),
            Err(_) => Err(SendErrorKind::TimedOut),
        }
    }

    fn record_send_result(
        &mut self,
        result: Result<(), SendErrorKind>,
        critical: bool,
    ) -> Result<bool, SessionEnd> {
        match result {
            Ok(()) => {
                self.consecutive_send_failures = 0;
                Ok(true)
            }
            Err(kind) => {
                self.errors += 1;
                self.consecutive_send_failures += 1;
                if send_failure_ends_session(
                    self.consecutive_send_failures,
                    critical,
                    kind == SendErrorKind::TimedOut,
                ) {
                    self.socket_open = false;
                    self.last_error = Some(if kind == SendErrorKind::TimedOut {
                        "websocket send timed out".into()
                    } else {
                        "websocket send failed".into()
                    });
                    Err(SessionEnd::Retry)
                } else {
                    Ok(false)
                }
            }
        }
    }

    async fn send_packet<S>(
        &mut self,
        ws: &mut S,
        data: Vec<u8>,
        critical: bool,
    ) -> Result<bool, SessionEnd>
    where
        S: SinkExt<Message> + Unpin,
    {
        let result = Self::send_message(ws, Message::Binary(data.into())).await;
        self.record_send_result(result, critical)
    }

    async fn send_aim<S>(&mut self, ws: &mut S, x: f64, y: f64) -> Result<bool, SessionEnd>
    where
        S: SinkExt<Message> + Unpin,
    {
        if !x.is_finite() || !y.is_finite() {
            return Ok(false);
        }
        let key = self.server_key.unwrap_or(0);
        let Some(packet) = self.encrypted(&pkt_mouse(x as i32, y as i32, key)) else {
            return Ok(false);
        };
        if !self.send_packet(ws, packet, false).await? {
            return Ok(false);
        }
        self.world.set_point(x, y);
        Ok(true)
    }

    fn on_frame(&mut self, raw: &[u8], now: f64) -> Vec<Vec<u8>> {
        self.frames += 1;
        let mut responses = Vec::new();
        if self.xor_key.is_none() {
            if raw.len() >= 5 && raw[0] == 0xf1 {
                let server_key = u32::from_le_bytes(raw[1..5].try_into().unwrap());
                let tail = &raw[5..];
                let end = tail.iter().position(|b| *b == 0).unwrap_or(tail.len());
                let ver = String::from_utf8_lossy(&tail[..end]).to_string();
                let key = server_key ^ EKS;
                self.server_key = Some(server_key);
                self.xor_key = Some(key);
                let seed = derive_rolling_key(&self.session_host, &ver);
                self.cipher.initialize(seed);
                self.greeting_at = Some(Instant::now());
                self.last_inbound_at = self.greeting_at;
                self.world.reset_connection();
                self.log(&format!(
                    "<< 0xF1 GREETING serverKey=0x{server_key:08x} version={ver:?} outgoingSeed=0x{seed:08x}"
                ));
            }
            return responses;
        }
        let dec = xor_frame(raw, self.xor_key.unwrap());
        let inner = if dec.first() == Some(&0xff) {
            if dec.len() < 5 {
                self.errors += 1;
                return responses;
            }
            let expected = u32::from_le_bytes(dec[1..5].try_into().unwrap()) as usize;
            match crate::protocol::decompress_block(&dec[5..], expected) {
                Ok(v) => v,
                Err(e) => {
                    self.errors += 1;
                    self.log(&format!("LZ4 error {e}"));
                    return responses;
                }
            }
        } else {
            dec
        };
        match decode_inner(&inner, PROTOCOL_VERSION) {
            Ok(Decoded::Ping(echo)) => {
                if let Some(reply) = self.encrypted(&pkt_pong(&echo)) {
                    responses.push(reply);
                }
            }
            Ok(Decoded::CaptchaRequest) => {
                self.blocked = Some("captcha".into());
                self.log("!!! SERVER SENT CAPTCHA REQUEST (0x55); native bot cannot solve captcha");
            }
            Ok(Decoded::Outdated) => {
                self.blocked = Some("outdated".into());
                self.log("!!! SERVER SENT OUTDATED (0x80)");
            }
            Ok(msg) => self.world.apply(&msg, now),
            Err(e) => {
                self.errors += 1;
                self.log(&format!("decode error {e}"));
            }
        }
        responses
    }

    fn status(&self) -> AgentStatus {
        AgentStatus {
            id: self.id.clone(),
            name: self.name.clone(),
            profile: self.cfg.profile.clone(),
            connected: self.socket_open && self.xor_key.is_some(),
            ever_spawned: self.ever_spawned,
            alive: self.world.is_alive(),
            state: self
                .logged_state
                .strip_prefix("auto:")
                .map_or_else(|| self.bot.state.to_string(), str::to_owned),
            mass: self.world.mass(),
            score: self.world.score,
            cells: self.world.player_cells().len(),
            frames: self.frames,
            updates: self.world.updates,
            errors: self.errors + self.world.errors,
            ejects: self.ejects,
            splits: self.splits,
            respawns: self.respawns,
            threats: self.bot.threat_count,
            prey: self.bot.prey_count,
            food: self.bot.cluster_count,
            role: self.auto_role.into(),
            delivery_ejects: self.delivery_ejects,
            map_known: self.world.map_bounds().is_some(),
            server_name: self.world.server_name.clone(),
            aggressive: self.bot.aggressive,
            blocked: self.blocked.clone(),
            last_error: self.last_error.clone(),
            updated_at: now_ms(),
        }
    }

    fn publish(&mut self) {
        // Advance drawn positions to now so the dashboard map glides between
        // wire updates instead of lagging one update behind.
        self.world.step_cells(now_ms() as f64);
        let status = self.status();
        if !self.cfg.dashboard_addr.is_empty() {
            dashboard::update_agent(
                &self.dashboard,
                self.index,
                &status,
                &self.world,
                self.cfg.count,
            );
        }
        update_status(&self.statuses, self.index, status);
    }

    fn reset_transport(&mut self) {
        self.socket_open = false;
        self.xor_key = None;
        self.server_key = None;
        self.cipher = OutCipher::default();
        self.greeting_at = None;
        self.last_inbound_at = None;
        self.consecutive_send_failures = 0;
        self.pre1 = false;
        self.pre2 = false;
        self.spawned = false;
        self.first_own_seen = 0;
        self.last_respawn_at = 0;
        self.dead_since = None;
        self.world.reset_connection();
        self.world.following = false;
        self.bot = AposBot::new();
        self.bot.aggressive = self.cfg.aggressive;
        self.velocities.clear();
        self.velocity_updates = self.world.updates;
        self.encounter = EncounterFeeding::default();
        self.feed_revision = None;
        self.auto_role = "solo";
        self.logged_state.clear();
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum SessionEnd {
    Retry,
    Stop,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum SendErrorKind {
    Failed,
    TimedOut,
}

fn send_failure_ends_session(consecutive_failures: usize, critical: bool, timed_out: bool) -> bool {
    critical || timed_out || consecutive_failures >= MAX_CONSECUTIVE_SEND_FAILURES
}

fn inbound_timed_out(last_inbound_at: Option<Instant>, now: Instant) -> bool {
    last_inbound_at.is_some_and(|last| now.duration_since(last) > INBOUND_TIMEOUT)
}

fn connect_status_is_permanent(status: u16) -> bool {
    (400..500).contains(&status) && status != 408 && status != 429
}

async fn run_agent(
    index: usize,
    cfg: Config,
    statuses: Arc<Mutex<Vec<AgentStatus>>>,
    dashboard: SharedDashboard,
    feed_settings: SharedFeedSettings,
) -> AgentStatus {
    let mut agent = match Agent::new(
        index,
        cfg.clone(),
        statuses.clone(),
        dashboard,
        feed_settings,
    ) {
        Ok(a) => a,
        Err(e) => {
            eprintln!("agent {index}: {e}");
            let status = AgentStatus {
                id: format!("A{}", index + 1),
                name: cfg.name.clone(),
                profile: cfg.profile.clone(),
                role: "solo".into(),
                aggressive: cfg.aggressive,
                last_error: Some(e),
                updated_at: now_ms(),
                ..Default::default()
            };
            update_status(&statuses, index, status.clone());
            return status;
        }
    };
    if index > 0 {
        tokio::time::sleep(Duration::from_millis(200_u64.saturating_mul(index as u64))).await;
    }
    agent.log(&format!(
        "SINGLE-EXE AposBot-equivalent agent start id={} name={} url={} seconds={} aggressive={}",
        agent.id, agent.name, agent.cfg.url, agent.cfg.seconds, agent.cfg.aggressive
    ));
    let deadline = (agent.cfg.seconds != 0)
        .then(|| tokio::time::Instant::now().checked_add(Duration::from_secs(agent.cfg.seconds)))
        .flatten();
    let mut failures = 0_u32;
    let mut owned_ever = false;
    while deadline.is_none_or(|end| tokio::time::Instant::now() < end) {
        let session = run_session(&mut agent);
        let result = match deadline {
            Some(end) => tokio::time::timeout_at(end, session)
                .await
                .unwrap_or(SessionEnd::Stop),
            None => session.await,
        };
        owned_ever |= agent.first_own_seen != 0;
        if agent
            .greeting_at
            .is_some_and(|at| at.elapsed() >= Duration::from_secs(5))
        {
            failures = 0;
        }
        agent.reset_transport();
        if result == SessionEnd::Stop || agent.blocked.is_some() {
            break;
        }
        let delay =
            Duration::from_millis(500 * (1_u64 << failures.min(4)) + (index % 23) as u64 * 13);
        failures = failures.saturating_add(1);
        agent.auto_role = "reconnect";
        agent.log(&format!("WS RETRY IN {}ms", delay.as_millis()));
        agent.publish();
        let retry_at = tokio::time::Instant::now() + delay;
        tokio::time::sleep_until(deadline.map_or(retry_at, |end| end.min(retry_at))).await;
    }
    agent.auto_role = "solo";
    agent.publish();
    agent.log(&format!(
        "APOSBOT AGENT end frames={} updates={} errors={} splits={} ejects={} respawns={} ownedEver={owned_ever}",
        agent.frames, agent.world.updates, agent.errors + agent.world.errors,
        agent.splits, agent.ejects, agent.respawns,
    ));
    agent.flush_log();
    agent.status()
}

async fn run_session(agent: &mut Agent) -> SessionEnd {
    let mut request = match agent.cfg.url.as_str().into_client_request() {
        Ok(r) => r,
        Err(e) => {
            agent.last_error = Some(format!("bad ws request: {e}"));
            agent.log(&format!("bad ws request: {e}"));
            return SessionEnd::Stop;
        }
    };
    {
        let h = request.headers_mut();
        let Ok(ua) = HeaderValue::from_str(&agent.cfg.ua) else {
            agent.last_error = Some("invalid --ua header value".into());
            agent.log("invalid --ua header value");
            return SessionEnd::Stop;
        };
        let Ok(origin) = HeaderValue::from_str(&agent.cfg.origin) else {
            agent.last_error = Some("invalid --origin header value".into());
            agent.log("invalid --origin header value");
            return SessionEnd::Stop;
        };
        h.insert("User-Agent", ua);
        h.insert("Origin", origin);
        h.insert("Cache-Control", HeaderValue::from_static("no-cache"));
        h.insert("Pragma", HeaderValue::from_static("no-cache"));
    }
    let (mut ws, _) = match tokio::time::timeout(
        CONNECT_TIMEOUT,
        tokio_tungstenite::connect_async(request),
    )
    .await
    {
        Ok(Ok(x)) => {
            agent.socket_open = true;
            agent.auto_role = "solo";
            agent.last_error = None;
            agent.log("WS OPEN");
            x
        }
        Ok(Err(e)) => {
            agent.errors += 1;
            agent.last_error = Some(format!("WS CONNECT ERROR {e}"));
            agent.log(&format!("WS CONNECT ERROR {e}"));
            if matches!(&e, tokio_tungstenite::tungstenite::Error::Http(response)
                if connect_status_is_permanent(response.status().as_u16()))
            {
                return SessionEnd::Stop;
            }
            return SessionEnd::Retry;
        }
        Err(_) => {
            agent.errors += 1;
            agent.last_error = Some("websocket connection timed out".into());
            agent.log("WS CONNECT TIMEOUT");
            return SessionEnd::Retry;
        }
    };
    if agent
        .send_packet(&mut ws, pkt_establish(PROTOCOL_VERSION), true)
        .await
        .is_err()
        || agent
            .send_packet(&mut ws, pkt_client_key(EKS as i64), true)
            .await
            .is_err()
    {
        agent.socket_open = false;
        if agent.last_error.is_none() {
            agent.last_error = Some("failed to send handshake".into());
        }
        agent.log("failed to send handshake");
        return SessionEnd::Retry;
    }

    let mut handshake = interval(Duration::from_millis(50));
    let opened_at = Instant::now();
    let mut brain = interval(Duration::from_micros(16_667));
    brain.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let mut status = interval(dashboard::telemetry_interval(agent.cfg.count));
    status.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let result = 'session: loop {
        tokio::select! {
            frame = ws.next() => {
                if matches!(frame, Some(Ok(_))) && agent.greeting_at.is_some() {
                    agent.last_inbound_at = Some(Instant::now());
                }
                match frame {
                    Some(Ok(Message::Binary(data))) => {
                        let now = now_ms() as f64;
                        let replies = agent.on_frame(&data, now);
                        for r in replies {
                            if agent.send_packet(&mut ws, r, true).await.is_err() {
                                break 'session SessionEnd::Retry;
                            }
                        }
                        if agent.blocked.is_some() {
                            break SessionEnd::Stop;
                        }
                    }
                    Some(Ok(Message::Ping(p))) => {
                        let result = Agent::send_message(&mut ws, Message::Pong(p)).await;
                        if agent.record_send_result(result, true).is_err() {
                            break SessionEnd::Retry;
                        }
                    }
                    Some(Ok(Message::Close(Some(frame)))) if u16::from(frame.code) == 1008 => {
                        agent.last_error = Some(format!("websocket policy close: {}", frame.reason));
                        agent.blocked = Some("websocket-policy".into());
                        break SessionEnd::Stop;
                    }
                    Some(Ok(Message::Close(_))) | None => {
                        agent.socket_open = false;
                        if agent.last_error.is_none() {
                            agent.last_error = Some("websocket closed".into());
                        }
                        agent.log("WS CLOSED");
                        break SessionEnd::Retry;
                    }
                    Some(Err(e)) => {
                        agent.errors += 1;
                        agent.socket_open = false;
                        agent.last_error = Some(format!("WS ERROR {e}"));
                        agent.log(&format!("WS ERROR {e}"));
                        break SessionEnd::Retry;
                    }
                    _ => {}
                }
            }
            _ = handshake.tick() => {
                if agent.greeting_at.is_none() && opened_at.elapsed() >= CONNECT_TIMEOUT {
                    agent.errors += 1;
                    agent.last_error = Some("websocket did not send a greeting".into());
                    break SessionEnd::Retry;
                }
                if agent.greeting_at.is_some()
                    && inbound_timed_out(agent.last_inbound_at, Instant::now())
                {
                    agent.errors += 1;
                    agent.socket_open = false;
                    agent.last_error = Some("websocket inbound frame timed out".into());
                    agent.log("WS INBOUND TIMEOUT");
                    break SessionEnd::Retry;
                }
                let now_u = now_ms();
                if let (Some(key), Some(greeting)) = (agent.server_key, agent.greeting_at) {
                    let elapsed = greeting.elapsed().as_millis();
                    if elapsed >= 60 && !agent.pre1 {
                        if let Some(p) = agent.encrypted(&pkt_mouse(0, 0, key)) {
                            if agent.send_packet(&mut ws, p, true).await.is_err() {
                                break SessionEnd::Retry;
                            }
                            agent.pre1 = true;
                        }
                    }
                    if elapsed >= 110 && !agent.pre2 {
                        if let Some(p) = agent.encrypted(&pkt_mouse(0, 0, key)) {
                            if agent.send_packet(&mut ws, p, true).await.is_err() {
                                break SessionEnd::Retry;
                            }
                            agent.pre2 = true;
                        }
                    }
                    if elapsed >= 160 && !agent.spawned {
                        if let Some(p) = agent.encrypted(&pkt_spawn(&agent.name)) {
                            if agent.send_packet(&mut ws, p, true).await.is_err() {
                                break SessionEnd::Retry;
                            }
                            agent.spawned = true;
                            agent.ever_spawned = true;
                            agent.last_respawn_at = now_u;
                            agent.log(&format!("SPAWN(encrypted) {}", agent.name));
                        }
                    }
                    if agent.spawned && agent.cfg.auto_respawn {
                        let alive = agent.world.is_alive();
                        if alive {
                            agent.dead_since = None;
                        } else if agent.first_own_seen > 0 {
                            // Browser AposBot waits 1s before pressing Continue/Play,
                            // and spaces two restarts by 1.5s. Native Spawn is the
                            // protocol equivalent of those page actions.
                            let since = *agent.dead_since.get_or_insert(now_u);
                            if now_u.saturating_sub(since) >= 1000
                                && now_u.saturating_sub(agent.last_respawn_at) >= 1500
                            {
                                if let Some(p) = agent.encrypted(&pkt_spawn(&agent.name)) {
                                    match agent.send_packet(&mut ws, p, true).await {
                                        Ok(true) => {
                                            agent.ever_spawned = true;
                                            agent.last_respawn_at = now_u;
                                            agent.dead_since = Some(now_u);
                                            agent.respawns += 1;
                                            agent.log("RESPAWN encrypted Spawn");
                                        }
                                        Ok(false) => {}
                                        Err(end) => break end,
                                    }
                                }
                            }
                        } else if now_u.saturating_sub(agent.last_respawn_at) > 2500
                            && now_u.saturating_sub(agent.last_respawn_at) >= 1500
                        {
                            // Initial spawn was not answered; retry the same raw
                            // Spawn instead of waiting forever.
                            if let Some(p) = agent.encrypted(&pkt_spawn(&agent.name)) {
                                match agent.send_packet(&mut ws, p, true).await {
                                    Ok(true) => {
                                        agent.ever_spawned = true;
                                        agent.last_respawn_at = now_u;
                                        agent.respawns += 1;
                                        agent.log("RESPAWN encrypted Spawn (initial retry)");
                                    }
                                    Ok(false) => {}
                                    Err(end) => break end,
                                }
                            }
                        }
                    }
                }
            }
            _ = brain.tick() => {
                if agent.xor_key.is_none() || agent.greeting_at.is_none() || !agent.spawned {
                    continue;
                }
                let now_u = now_ms();
                let now = now_u as f64;
                agent.world.tick(now);
                if agent.blocked.is_some() {
                    continue;
                }
                let alive = agent.world.is_alive();
                let settings = autofeed::settings(&agent.feed_settings);
                if Some(settings.revision) != agent.feed_revision {
                    agent.feed_revision = Some(settings.revision);
                    agent.encounter.reset_approach();
                    agent.bot.avoid_prey_name = settings.enabled.then(|| settings.target.clone());
                }
                if settings.enabled && settings.mode == autofeed::FeedMode::EncounterEject {
                    agent.update_velocities(now_u);
                }
                let was_encountering = agent.auto_role != "solo";
                if !alive {
                    agent.encounter = EncounterFeeding::default();
                    agent.auto_role = "solo";
                }
                if alive {
                    if agent.first_own_seen == 0 {
                        agent.first_own_seen = now_u;
                    }
                    let encounter = agent.encounter.tick(&settings, &agent.world, &agent.velocities, now_u);
                    if let Some(out) = encounter {
                        agent.auto_role = settings.mode.role();
                        match out.command {
                            FeedCommand::Move(x, y) => {
                                if agent.send_aim(&mut ws, x, y).await.is_err() {
                                    break SessionEnd::Retry;
                                }
                            }
                            FeedCommand::Eject { aim } => {
                                let aimed = match aim {
                                    Some((x, y)) => match agent.send_aim(&mut ws, x, y).await {
                                        Ok(aimed) => aimed,
                                        Err(end) => break end,
                                    },
                                    None => true,
                                };
                                if aimed {
                                    if let Some(packet) = agent.encrypted(&[0x15]) {
                                        match agent.send_packet(&mut ws, packet, false).await {
                                            Ok(true) => {
                                                agent.ejects += 1;
                                                agent.delivery_ejects += 1;
                                                agent.encounter.shot_sent(now_u);
                                            }
                                            Ok(false) => {}
                                            Err(end) => break end,
                                        }
                                    }
                                }
                            }
                            FeedCommand::Hold => {}
                        }
                        let phase = format!("auto:{}", out.phase);
                        if phase != agent.logged_state {
                            agent.log(&format!("AUTO PHASE {} role={} mass={}",
                                out.phase, agent.auto_role, agent.world.mass()));
                            agent.logged_state = phase;
                        }
                    } else {
                        agent.auto_role = "solo";
                        let tick = agent.bot.main_loop(&agent.world, now);
                        if tick.split {
                            if let Some(p) = agent.encrypted(&[0x11]) {
                                match agent.send_packet(&mut ws, p, false).await {
                                    Ok(true) => agent.splits += 1,
                                    Ok(false) => {}
                                    Err(end) => break end,
                                }
                            }
                        }
                        if tick.eject {
                            if let Some(p) = agent.encrypted(&[0x15]) {
                                match agent.send_packet(&mut ws, p, false).await {
                                    Ok(true) => agent.ejects += 1,
                                    Ok(false) => {}
                                    Err(end) => break end,
                                }
                            }
                        }
                        let destination = tick.destination.or_else(|| {
                            if was_encountering {
                                agent.world.player_cells().first().map(|cell| (cell.x, cell.y))
                            } else {
                                None
                            }
                        });
                        if let Some((x, y)) = destination {
                            if agent.send_aim(&mut ws, x, y).await.is_err() {
                                break SessionEnd::Retry;
                            }
                        }
                        let state = agent.bot.state.to_string();
                        if state != agent.logged_state {
                            agent.log(&format!(
                                "STATE {} mass={} cells={} threats={} prey={} food={} aggressive={}",
                                state,
                                agent.world.mass(),
                                agent.world.player_cells().len(),
                                agent.bot.threat_count,
                                agent.bot.prey_count,
                                agent.bot.cluster_count,
                                agent.bot.aggressive
                            ));
                            agent.logged_state = state;
                        }
                    }
                }
            }
            _ = status.tick() => {
                agent.publish();
            }
        }
    };
    let _ = tokio::time::timeout(Duration::from_millis(250), ws.close(None)).await;
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(values: &[&str]) -> Vec<String> {
        values.iter().map(|value| value.to_string()).collect()
    }

    #[test]
    fn cli_supports_equals_and_rejects_ambiguous_input() {
        let cfg = parse_args_from(&args(&[
            "--url=wss://example.invalid/arena",
            "--count=256",
            "--seconds=0",
            "--aggressive=false",
            "--log-dir=",
        ]))
        .unwrap();
        assert_eq!(cfg.count, MAX_BOT_COUNT);
        assert_eq!(cfg.seconds, 0);
        assert!(!cfg.aggressive);
        assert!(cfg.log_dir.is_empty());

        assert!(parse_args_from(&args(&["--unknown"])).is_err());
        assert!(parse_args_from(&args(&["positional"])).is_err());
        assert!(parse_args_from(&args(&["--count"])).is_err());
        assert!(parse_args_from(&args(&["--count", "--seconds", "1"])).is_err());
        assert!(parse_args_from(&args(&["--count=1", "--count=2"])).is_err());
        assert!(parse_args_from(&args(&["--no-dashboard=true"])).is_err());
        assert!(parse_args_from(&args(&["--aggressive=yes"])).is_err());
        assert!(parse_args_from(&args(&["--aggressive=TRUE"])).is_err());
        assert!(parse_args_from(&args(&[
            "--url=wss://example.invalid/arena",
            "--endpoint=example.invalid/arena",
        ]))
        .is_err());
        assert!(parse_args_from(&args(&["--count=257"])).is_err());
        assert!(parse_args_from(&args(&["--count=0"])).is_err());
    }

    #[test]
    fn dashboard_seconds_default_to_unbounded_but_explicit_wins() {
        assert_eq!(parse_args_from(&args(&[])).unwrap().seconds, 0);
        assert_eq!(
            parse_args_from(&args(&["--seconds=60"])).unwrap().seconds,
            60
        );
        assert_eq!(
            parse_args_from(&args(&["--url=wss://example.invalid/arena"]))
                .unwrap()
                .seconds,
            180
        );
        assert!(parse_args_from(&args(&["--dashboard-addr=0.0.0.0:8787"])).is_err());
        assert!(parse_args_from(&args(&["--dashboard-addr=localhost:8787"])).is_err());
    }

    #[test]
    fn agent_log_path_uses_only_safe_agent_id() {
        assert_eq!(agent_log_path("", "A1"), None);
        assert_eq!(
            agent_log_path("logs", "A1"),
            Some(PathBuf::from("logs").join("A1.log"))
        );
        assert_eq!(
            agent_log_path("logs", "../evil/name"),
            Some(PathBuf::from("logs").join("___evil_name.log"))
        );
    }

    #[test]
    fn session_host_keeps_non_default_port_and_ipv6_brackets() {
        let host = |url: &str| session_host(&reqwest::Url::parse(url).unwrap());
        assert_eq!(host("wss://example.invalid/arena"), "example.invalid/arena");
        assert_eq!(
            host("wss://example.invalid:8443/arena"),
            "example.invalid:8443/arena"
        );
        assert_eq!(host("wss://[::1]/arena"), "[::1]/arena");
        assert_eq!(host("wss://[::1]:8443/arena"), "[::1]:8443/arena");
    }

    #[test]
    fn all_failed_agents_are_reported_unless_stopped() {
        let failed = vec![
            AgentStatus {
                last_error: Some("WS CONNECT ERROR 403".into()),
                ..Default::default()
            },
            AgentStatus {
                blocked: Some("captcha".into()),
                ..Default::default()
            },
        ];
        let error = all_agents_failed(&failed, false).unwrap();
        assert!(error.contains("all 2 bot(s) failed to start"));
        assert!(error.contains("captcha"));
        assert!(all_agents_failed(&failed, true).is_none());

        let mut one_spawned = failed;
        one_spawned[0].ever_spawned = true;
        assert!(all_agents_failed(&one_spawned, false).is_none());
    }

    #[test]
    fn retryable_connect_statuses_and_send_failures() {
        assert!(connect_status_is_permanent(403));
        assert!(!connect_status_is_permanent(408));
        assert!(!connect_status_is_permanent(429));
        assert!(!connect_status_is_permanent(500));

        assert!(!send_failure_ends_session(1, false, false));
        assert!(!send_failure_ends_session(2, false, false));
        assert!(send_failure_ends_session(3, false, false));
        assert!(send_failure_ends_session(1, true, false));
        assert!(send_failure_ends_session(1, false, true));

        let now = Instant::now();
        assert!(!inbound_timed_out(None, now));
        assert!(!inbound_timed_out(Some(now), now));
        assert!(inbound_timed_out(
            Some(now),
            now + INBOUND_TIMEOUT + Duration::from_millis(1)
        ));
    }

    #[test]
    fn status_mutex_poison_does_not_panic() {
        let statuses = Arc::new(Mutex::new(vec![AgentStatus::default()]));
        let poisoner = {
            let statuses = statuses.clone();
            std::thread::spawn(move || {
                let _guard = statuses.lock().unwrap();
                panic!("poison status mutex for test");
            })
        };
        assert!(poisoner.join().is_err());
        assert_eq!(lock_statuses(&statuses).len(), 1);
        write_snapshot("", &statuses);
    }
}

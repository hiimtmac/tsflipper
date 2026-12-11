//! A stateful fake of the three tailscaled LocalAPI endpoints the app uses, served
//! as HTTP/1.1 on a Unix socket.
//!
//! * BackendState and WantRunning are independent, as in tailscaled: turning
//!   WantRunning on gives Starting (then Running after `start_delay`) when logged
//!   in, and NeedsLogin when not; turning it off gives Stopped.
//! * PATCH /prefs is validated strictly: the body must be exactly one
//!   `{"<Field>": <bool>, "<Field>Set": true}` pair, for WantRunning, CorpDNS,
//!   RouteAll or ExitNodeAllowLANAccess. Anything else is recorded as a mask violation and answered 400.
//!   (tailscaled itself would apply any other `*Set` field, which is exactly what
//!   the app must never send.) The other settings are plain stored values, and
//!   AdvertiseRoutes is a list: a PATCH must carry only it and its Set flag (an
//!   omitted list means empty, as for tailscaled). The routes count as approved
//!   once [`State::approve_routes`] is called (the tailnet admin) or after
//!   `approve_routes_after`; Self.ExitNodeOption reports it, as tailscaled does.
//!   GET /check-ip-forwarding answers with `forwarding_warning`.
//! * POST /login-interactive starts a sign-in: Status.AuthURL appears shortly
//!   after, as a control server would hand one out, and the device signs in when
//!   [`State::approve_login`] is called (the test playing the phone) or, with
//!   `approve_after`, on a timer (the preview). POST /logout signs it out.
//!   Both answer 204, as tailscaled does.
//! * Faults are [`Rule`]s matched per request: delays, hangs, dropped connections,
//!   a write applied before its connection drops, malformed bodies, error codes.
//! * Every request is recorded.
//!
//! Use [`FakeDaemon::start`] as a test fixture (a temporary directory, cleaned up
//! on drop) or [`serve`] from the `fake-tailscaled` binary.

use std::collections::VecDeque;
use std::io;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use serde_json::{Map, Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{UnixListener, UnixStream};
use tokio::sync::oneshot;

/// The Host header tailscaled requires (`apitype.LocalAPIHost`).
pub const LOCALAPI_HOST: &str = "local-tailscaled.sock";

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Action {
    /// Take the response as of arrival (applying a write), send it after this long.
    Delay(Duration),
    /// Never answer; the connection stays open until the client gives up.
    Hang,
    /// Close the connection without answering or applying anything.
    Drop,
    /// Apply the write, then close the connection without answering.
    ApplyThenDrop,
    /// Answer 200 with a body that is not valid JSON (a write is applied first).
    Malformed,
    /// Answer with this status and plain-text body, applying nothing.
    Status(u16, String),
}

/// A fault for requests matching `method` and `path` (None matches any), used
/// `times` times (None: forever). The first matching rule wins.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Rule {
    pub method: Option<String>,
    pub path: Option<String>,
    pub action: Action,
    pub times: Option<u32>,
}

impl Rule {
    pub fn new(method: &str, path: &str, action: Action) -> Self {
        Self { method: Some(method.into()), path: Some(path.into()), action, times: None }
    }
    pub fn any(action: Action) -> Self {
        Self { method: None, path: None, action, times: None }
    }
    pub fn times(mut self, n: u32) -> Self {
        self.times = Some(n);
        self
    }
    fn matches(&self, method: &str, path: &str) -> bool {
        self.method.as_deref().is_none_or(|m| m == method) && self.path.as_deref().is_none_or(|p| p == path)
            && self.times != Some(0)
    }
}

pub const STATUS: &str = "/localapi/v0/status";
pub const PREFS: &str = "/localapi/v0/prefs";
pub const LOGIN: &str = "/localapi/v0/login-interactive";
pub const LOGOUT: &str = "/localapi/v0/logout";
pub const FORWARDING: &str = "/localapi/v0/check-ip-forwarding";
pub const EXIT_ROUTES: [&str; 2] = ["0.0.0.0/0", "::/0"];
/// How long after a login starts its URL appears.
const AUTH_URL_DELAY: Duration = Duration::from_millis(200);

#[derive(Clone, Debug)]
pub struct Scenario {
    pub backend: String,
    pub want_running: bool,
    pub corp_dns: bool,
    pub route_all: bool,
    pub lan_access: bool,
    /// Prefs.AdvertiseRoutes.
    pub routes: Vec<String>,
    /// Routes the tailnet already approved.
    pub approved_routes: Vec<String>,
    /// Approve advertised routes by itself this long after they change; None waits
    /// for [`State::approve_routes`].
    pub approve_routes_after: Option<Duration>,
    /// What GET /check-ip-forwarding says; empty when forwarding works.
    pub forwarding_warning: String,
    /// Prefs.OperatorUser.
    pub operator: String,
    pub logged_in: bool,
    /// Sign in by itself this long after the sign-in URL appears; None waits for
    /// [`State::approve_login`].
    pub approve_after: Option<Duration>,
    /// How long Starting lasts before Running; None stays Starting.
    pub start_delay: Option<Duration>,
    pub rules: Vec<Rule>,
}

impl Default for Scenario {
    /// Logged in, running, Starting lasts 1s after a toggle on.
    fn default() -> Self {
        Self {
            backend: "Running".into(),
            want_running: true,
            // tailscaled's defaults on Linux.
            corp_dns: true,
            route_all: false,
            lan_access: false,
            routes: Vec::new(),
            approved_routes: Vec::new(),
            approve_routes_after: None,
            forwarding_warning: String::new(),
            // The user the app runs as in this project's containers.
            operator: "flipper".into(),
            logged_in: true,
            approve_after: None,
            start_delay: Some(Duration::from_secs(1)),
            rules: Vec::new(),
        }
    }
}

/// Named scenarios for the preview (`--scenario` / `FAKE_SCENARIO`).
pub const SCENARIOS: &[(&str, &str)] = &[
    ("running", "logged in and running; toggles work, Starting lasts 2s"),
    ("stopped", "logged in, WantRunning off, Stopped"),
    ("needs-login", "signed out; Sign in shows a QR code, approved 15s after it appears"),
    ("not-operator", "this app's user is not tailscaled's operator: setup offered"),
    ("slow-start", "Starting lasts 8s after turning on"),
    ("stuck-starting", "WantRunning on stays Starting"),
    ("deny-writes", "reads work, every PATCH gets 403 (not operator)"),
    ("write-drops", "every PATCH is applied, then its connection drops"),
    ("write-timeout", "every PATCH hangs without an answer (and is not applied)"),
    ("slow-reads", "every read takes 2.5s"),
    ("malformed-status", "GET /status returns invalid JSON"),
    ("unknown-state", "BackendState is NeedsMachineAuth"),
    ("exit-node", "an approved exit node"),
    ("exit-node-pending", "turning on Run as exit node waits 10s for the admin's approval"),
    ("no-forwarding", "IP forwarding is off: Run as exit node offers to turn it on"),
    ("flaky", "every third request is dropped"),
];

impl Scenario {
    pub fn named(name: &str) -> Option<Self> {
        let base = Self { start_delay: Some(Duration::from_secs(2)), ..Self::default() };
        Some(match name {
            "running" => base,
            "stopped" => Self { backend: "Stopped".into(), want_running: false, ..base },
            "needs-login" => Self {
                backend: "NeedsLogin".into(),
                want_running: false,
                logged_in: false,
                approve_after: Some(Duration::from_secs(15)),
                ..base
            },
            "not-operator" => Self { operator: String::new(), ..base },
            "slow-start" => Self { start_delay: Some(Duration::from_secs(8)), ..base },
            "stuck-starting" => Self { backend: "Starting".into(), start_delay: None, ..base },
            "deny-writes" => Self {
                rules: vec![Rule::new("PATCH", PREFS, Action::Status(403, "prefs write access denied".into()))],
                ..base
            },
            "write-drops" => Self { rules: vec![Rule::new("PATCH", PREFS, Action::ApplyThenDrop)], ..base },
            "write-timeout" => Self { rules: vec![Rule::new("PATCH", PREFS, Action::Hang)], ..base },
            "slow-reads" => Self {
                rules: vec![
                    Rule::new("GET", STATUS, Action::Delay(Duration::from_millis(2500))),
                    Rule::new("GET", PREFS, Action::Delay(Duration::from_millis(2500))),
                ],
                ..base
            },
            "malformed-status" => Self { rules: vec![Rule::new("GET", STATUS, Action::Malformed)], ..base },
            "unknown-state" => Self { backend: "NeedsMachineAuth".into(), ..base },
            "exit-node" => Self {
                routes: EXIT_ROUTES.map(String::from).to_vec(),
                approved_routes: EXIT_ROUTES.map(String::from).to_vec(),
                ..base
            },
            "exit-node-pending" => Self { approve_routes_after: Some(Duration::from_secs(10)), ..base },
            "no-forwarding" => Self {
                forwarding_warning: "IP forwarding is disabled, subnet routing/exit nodes will not work.".into(),
                approve_routes_after: Some(Duration::from_secs(5)),
                ..base
            },
            "flaky" => Self { rules: vec![Rule::any(Action::Drop)], ..base }, // thinned in `respond`
            _ => return None,
        })
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Recorded {
    pub method: String,
    pub path: String,
    pub query: String,
    pub host: String,
    pub body: Option<Value>,
}

/// The fake's state, shared with the test that owns it.
pub struct State {
    pub backend: String,
    pub want_running: bool,
    pub corp_dns: bool,
    pub route_all: bool,
    pub lan_access: bool,
    pub routes: Vec<String>,
    pub approved_routes: Vec<String>,
    pub approve_routes_after: Option<Duration>,
    routes_changed: Option<Instant>,
    pub forwarding_warning: String,
    pub operator: String,
    pub logged_in: bool,
    pub approve_after: Option<Duration>,
    /// When the current sign-in started, if one is pending.
    login_started: Option<Instant>,
    /// Sign-ins started, for tests.
    pub logins_started: u32,
    pub start_delay: Option<Duration>,
    starting_since: Option<Instant>,
    /// Every other preference, returned by GET and PATCH and never changed by them.
    pub other_prefs: Map<String, Value>,
    pub rules: VecDeque<Rule>,
    pub requests: Vec<Recorded>,
    pub mask_violations: Vec<String>,
    pub writes_applied: u32,
    flaky: bool,
    served: u64,
}

impl State {
    fn new(s: Scenario) -> Self {
        let flaky = s.rules.iter().any(|r| r.method.is_none() && r.action == Action::Drop && r.times.is_none());
        let starting_since = (s.backend == "Starting").then(Instant::now);
        Self {
            backend: s.backend,
            want_running: s.want_running,
            corp_dns: s.corp_dns,
            route_all: s.route_all,
            lan_access: s.lan_access,
            routes: s.routes,
            approved_routes: s.approved_routes,
            approve_routes_after: s.approve_routes_after,
            routes_changed: None,
            forwarding_warning: s.forwarding_warning,
            operator: s.operator,
            logged_in: s.logged_in,
            approve_after: s.approve_after,
            login_started: None,
            logins_started: 0,
            start_delay: s.start_delay,
            starting_since,
            other_prefs: default_other_prefs(),
            rules: if flaky { VecDeque::new() } else { s.rules.into() },
            requests: Vec::new(),
            mask_violations: Vec::new(),
            writes_applied: 0,
            flaky,
            served: 0,
        }
    }

    /// Change BackendState from outside, as the daemon would on its own.
    pub fn set_backend(&mut self, backend: &str) {
        self.backend = backend.into();
        self.starting_since = (backend == "Starting").then(Instant::now);
    }

    pub fn push_rule(&mut self, rule: Rule) {
        self.rules.push_back(rule);
    }

    /// The tailnet admin approves what this node advertises.
    pub fn approve_routes(&mut self) {
        self.approved_routes = self.routes.clone();
        self.routes_changed = None;
    }

    /// Self.ExitNodeOption: offered and approved, and signed in.
    pub fn exit_node_option(&self) -> bool {
        let has = |list: &[String]| EXIT_ROUTES.iter().all(|e| list.iter().any(|r| r == e));
        self.logged_in && has(&self.routes) && has(&self.approved_routes)
    }

    fn set_routes(&mut self, routes: Vec<String>) {
        self.routes = routes;
        self.approved_routes.retain(|r| self.routes.contains(r));
        self.routes_changed = Some(Instant::now());
        self.writes_applied += 1;
    }

    /// The sign-in URL, once a pending login has had time to get one.
    pub fn auth_url(&self) -> Option<String> {
        let started = self.login_started?;
        (started.elapsed() >= AUTH_URL_DELAY).then(|| format!("https://login.tailscale.com/a/fake{:08x}", self.logins_started))
    }

    /// Someone approved the sign-in URL: the device is now logged in.
    pub fn approve_login(&mut self) {
        self.login_started = None;
        self.logged_in = true;
        if self.want_running {
            self.set_backend("Starting");
        } else {
            self.set_backend("Stopped");
        }
    }

    fn start_login(&mut self) {
        if !self.logged_in && self.login_started.is_none() {
            self.login_started = Some(Instant::now());
            self.logins_started += 1;
        }
    }

    fn logout(&mut self) {
        self.login_started = None;
        self.logged_in = false;
        self.want_running = false;
        self.set_backend("NeedsLogin");
    }

    fn settle(&mut self) {
        if let (Some(changed), Some(after)) = (self.routes_changed, self.approve_routes_after)
            && changed.elapsed() >= after
        {
            self.approve_routes();
        }
        if let (Some(started), Some(after)) = (self.login_started, self.approve_after)
            && started.elapsed() >= AUTH_URL_DELAY + after
        {
            self.approve_login();
        }
        if self.backend == "Starting"
            && let (Some(delay), Some(since)) = (self.start_delay, self.starting_since)
            && since.elapsed() >= delay
        {
            self.set_backend("Running");
        }
    }

    fn apply(&mut self, field: &str, value: bool) {
        match field {
            "WantRunning" => return self.apply_want_running(value),
            "CorpDNS" => self.corp_dns = value,
            "RouteAll" => self.route_all = value,
            "ExitNodeAllowLANAccess" => self.lan_access = value,
            _ => unreachable!("validate_mask admits only known fields"),
        }
        self.writes_applied += 1;
    }

    fn apply_want_running(&mut self, want: bool) {
        self.want_running = want;
        self.writes_applied += 1;
        if !want {
            self.set_backend("Stopped");
        } else if !self.logged_in {
            self.set_backend("NeedsLogin");
        } else if self.backend != "Running" {
            self.set_backend("Starting");
        }
    }

    /// Prefs as the daemon encodes them: every field, WantRunning always present.
    pub fn prefs_json(&self) -> Value {
        let mut prefs = self.other_prefs.clone();
        prefs.insert("WantRunning".into(), json!(self.want_running));
        prefs.insert("CorpDNS".into(), json!(self.corp_dns));
        prefs.insert("RouteAll".into(), json!(self.route_all));
        prefs.insert("OperatorUser".into(), json!(self.operator));
        prefs.insert("ExitNodeAllowLANAccess".into(), json!(self.lan_access));
        prefs.insert("AdvertiseRoutes".into(), if self.routes.is_empty() { Value::Null } else { json!(self.routes) });
        prefs.insert("LoggedOut".into(), json!(!self.logged_in));
        Value::Object(prefs)
    }

    fn status_json(&mut self) -> Value {
        self.settle();
        let running = self.backend == "Running";
        // Go encodes nil slices and pointers as null; tailscaled does that before login.
        let ips = if running { json!(["100.64.0.7", "fd7a:115c:a1e0::7"]) } else { Value::Null };
        json!({
            "Version": "1.104.7-fake",
            "TUN": false,
            "BackendState": self.backend,
            "HaveNodeKey": self.logged_in,
            "AuthURL": self.auth_url().unwrap_or_default(),
            "TailscaleIPs": ips,
            "Self": if self.logged_in {
                json!({ "ID": "nFAKE", "HostName": "flipper-one", "DNSName": "flipper-one.fake.ts.net.",
                        "TailscaleIPs": ips, "Online": running, "ExitNodeOption": self.exit_node_option() })
            } else { Value::Null },
            "Health": null,
            "MagicDNSSuffix": "",
            "CurrentTailnet": null,
            "Peer": null,
            "User": null,
        })
    }

    fn take_rule(&mut self, method: &str, path: &str) -> Option<Action> {
        if self.flaky {
            return (self.served % 3 == 2).then_some(Action::Drop);
        }
        let rule = self.rules.iter_mut().find(|r| r.matches(method, path))?;
        if let Some(n) = rule.times.as_mut() {
            *n -= 1;
        }
        Some(rule.action.clone())
    }
}

fn default_other_prefs() -> Map<String, Value> {
    let Value::Object(m) = json!({
        "ControlURL": "https://controlplane.tailscale.com",
        "ExitNodeID": "",
        "ExitNodeIP": "",
        "RunSSH": false,
        "RunWebClient": false,
        "ShieldsUp": false,
        "AdvertiseTags": null,
        "Hostname": "flipper-one",
        "NotepadURLs": false,
        "AdvertiseRoutes": null,
        "NoSNAT": false,
        "NetfilterMode": 2,
        "AutoUpdate": { "Check": true, "Apply": null },
        "AppConnector": { "Advertise": false },
        "PostureChecking": false,
        "Persist": null
    }) else {
        unreachable!()
    };
    m
}

type Shared = Arc<Mutex<State>>;

/// A running fake on a socket in its own temporary directory, with its own
/// runtime thread. Dropping it stops the server and removes the directory.
pub struct FakeDaemon {
    state: Shared,
    socket: PathBuf,
    _dir: tempfile::TempDir,
    server: Option<Server>,
}

struct Server {
    stop: oneshot::Sender<()>,
    thread: JoinHandle<()>,
}

impl FakeDaemon {
    pub fn start(scenario: Scenario) -> Self {
        let dir = tempfile::Builder::new().prefix("fake-tailscaled").tempdir().expect("temp dir");
        let socket = dir.path().join("tailscaled.sock");
        let mut fake = Self { state: Arc::new(Mutex::new(State::new(scenario))), socket, _dir: dir, server: None };
        fake.restart();
        fake
    }

    pub fn socket(&self) -> &Path {
        &self.socket
    }

    pub fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap()
    }

    pub fn requests(&self) -> Vec<Recorded> {
        self.state().requests.clone()
    }

    /// Bodies of every PATCH /prefs received.
    pub fn patches(&self) -> Vec<Value> {
        self.requests().into_iter().filter(|r| r.method == "PATCH").filter_map(|r| r.body).collect()
    }

    /// Stop listening and remove the socket, as when tailscaled exits. Connections
    /// in progress are cut. State is kept for [`FakeDaemon::restart`].
    pub fn stop(&mut self) {
        if let Some(server) = self.server.take() {
            let _ = server.stop.send(());
            let _ = server.thread.join();
        }
        let _ = std::fs::remove_file(&self.socket);
    }

    /// Listen again on the same socket with the same state.
    pub fn restart(&mut self) {
        self.stop();
        let listener = std::os::unix::net::UnixListener::bind(&self.socket).expect("bind fake socket");
        listener.set_nonblocking(true).unwrap();
        let (stop, stopped) = oneshot::channel();
        let state = self.state.clone();
        let thread = std::thread::spawn(move || {
            let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
            rt.block_on(async move {
                let listener = UnixListener::from_std(listener).unwrap();
                accept_until(listener, state, stopped, false).await;
            });
            // Dropping the runtime cancels every connection still open.
        });
        self.server = Some(Server { stop, thread });
    }
}

impl Drop for FakeDaemon {
    fn drop(&mut self) {
        self.stop();
    }
}

/// Serve `scenario` on `socket` until SIGINT/SIGTERM, logging each request to
/// stderr. Used by the binary. The socket is created with `mode`.
pub async fn serve(socket: &Path, scenario: Scenario, mode: u32) -> io::Result<()> {
    if let Some(dir) = socket.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let _ = std::fs::remove_file(socket);
    let listener = UnixListener::bind(socket)?;
    std::fs::set_permissions(socket, std::fs::Permissions::from_mode(mode))?;
    let state = Arc::new(Mutex::new(State::new(scenario)));
    let (stop, stopped) = oneshot::channel();
    tokio::spawn(async move {
        use tokio::signal::unix::{SignalKind, signal};
        let mut term = signal(SignalKind::terminate()).unwrap();
        tokio::select! { _ = tokio::signal::ctrl_c() => {}, _ = term.recv() => {} }
        let _ = stop.send(());
    });
    accept_until(listener, state, stopped, true).await;
    let _ = std::fs::remove_file(socket);
    Ok(())
}

async fn accept_until(listener: UnixListener, state: Shared, mut stop: oneshot::Receiver<()>, log: bool) {
    loop {
        tokio::select! {
            _ = &mut stop => break,
            conn = listener.accept() => {
                let Ok((stream, _)) = conn else { continue };
                tokio::spawn(connection(stream, state.clone(), log));
            }
        }
    }
}

struct Request {
    method: String,
    path: String,
    query: String,
    host: String,
    body: Vec<u8>,
}

async fn connection(mut stream: UnixStream, state: Shared, log: bool) {
    // One request per connection; the response says Connection: close.
    let Ok(Some(req)) = read_request(&mut stream).await else { return };
    let reply = respond(&state, &req);
    if log {
        let outcome = match &reply {
            Reply::Send { status, .. } => status.to_string(),
            Reply::Delayed { status, .. } => format!("{status} (delayed)"),
            Reply::Drop => "dropped".into(),
            Reply::Hang => "hang".into(),
        };
        eprintln!("fake-tailscaled: {} {} -> {outcome}", req.method, req.path);
    }
    match reply {
        Reply::Send { status, content_type, body } => send(&mut stream, status, content_type, &body).await,
        Reply::Delayed { after, status, content_type, body } => {
            tokio::time::sleep(after).await;
            send(&mut stream, status, content_type, &body).await
        }
        Reply::Drop => {}
        Reply::Hang => std::future::pending::<()>().await,
    }
}

enum Reply {
    Send { status: u16, content_type: &'static str, body: Vec<u8> },
    Delayed { after: Duration, status: u16, content_type: &'static str, body: Vec<u8> },
    Drop,
    Hang,
}

fn respond(state: &Shared, req: &Request) -> Reply {
    let mut st = state.lock().unwrap();
    st.served += 1;
    let body_json = (!req.body.is_empty()).then(|| serde_json::from_slice(&req.body).ok()).flatten();
    st.requests.push(Recorded {
        method: req.method.clone(),
        path: req.path.clone(),
        query: req.query.clone(),
        host: req.host.clone(),
        body: body_json.clone(),
    });

    if req.host != LOCALAPI_HOST {
        return text(403, "invalid localapi request");
    }
    let is_write = req.method == "PATCH" && req.path == PREFS;
    let is_session = req.method == "POST" && (req.path == LOGIN || req.path == LOGOUT);
    let routed =
        matches!((req.method.as_str(), req.path.as_str()), ("GET", STATUS) | ("GET", PREFS) | ("GET", FORWARDING))
            || is_write
            || is_session;
    if !routed {
        return text(404, "404 page not found");
    }
    let action = st.take_rule(&req.method, &req.path);

    // Errors that apply nothing come first.
    match &action {
        Some(Action::Drop) => return Reply::Drop,
        Some(Action::Hang) => return Reply::Hang,
        Some(Action::Status(code, msg)) => return text(*code, msg),
        _ => {}
    }

    if is_session {
        if req.path == LOGIN {
            st.start_login();
        } else {
            st.logout();
        }
        st.writes_applied += 1;
        return match action {
            Some(Action::ApplyThenDrop) => Reply::Drop,
            _ => Reply::Send { status: 204, content_type: "text/plain", body: Vec::new() },
        };
    }

    let body = if is_write {
        match validate_mask(body_json.as_ref()) {
            Ok(Change::Bool(field, value)) => st.apply(field, value),
            Ok(Change::Routes(routes)) => st.set_routes(routes),
            Err(why) => {
                st.mask_violations.push(why.clone());
                return json_reply(400, &json!({ "Error": why }));
            }
        }
        st.prefs_json()
    } else if req.path == FORWARDING {
        st.settle();
        json!({ "Warning": st.forwarding_warning })
    } else if req.path == STATUS {
        st.status_json()
    } else {
        st.prefs_json()
    };

    match action {
        Some(Action::ApplyThenDrop) => Reply::Drop,
        Some(Action::Malformed) => Reply::Send {
            status: 200,
            content_type: "application/json",
            body: b"{\"BackendState\": \"Run".to_vec(),
        },
        Some(Action::Delay(after)) => Reply::Delayed {
            after,
            status: 200,
            content_type: "application/json",
            body: serde_json::to_vec_pretty(&body).unwrap(),
        },
        _ => json_reply(200, &body),
    }
}

/// The settings the app may change, each a bool with a `<Field>Set` flag.
pub const SETTINGS: &[&str] = &["WantRunning", "CorpDNS", "RouteAll", "ExitNodeAllowLANAccess"];

#[derive(Debug, PartialEq)]
enum Change {
    Bool(&'static str, bool),
    Routes(Vec<String>),
}

/// Exactly one {"<Field>": bool, "<Field>Set": true} pair for a field in SETTINGS,
/// or {"AdvertiseRoutes": [..], "AdvertiseRoutesSet": true} (the list may be
/// omitted, meaning empty, as Go's encoder leaves out an empty slice).
fn validate_mask(body: Option<&Value>) -> Result<Change, String> {
    let Some(Value::Object(m)) = body else {
        return Err("PATCH body is not a JSON object".into());
    };
    if m.contains_key("AdvertiseRoutesSet") || m.contains_key("AdvertiseRoutes") {
        let extra: Vec<&String> = m.keys().filter(|k| *k != "AdvertiseRoutes" && *k != "AdvertiseRoutesSet").collect();
        if !extra.is_empty() {
            return Err(format!("unexpected MaskedPrefs fields {extra:?} beside AdvertiseRoutes"));
        }
        if m.get("AdvertiseRoutesSet") != Some(&Value::Bool(true)) {
            return Err("AdvertiseRoutesSet must be true".into());
        }
        return match m.get("AdvertiseRoutes") {
            None | Some(Value::Null) => Ok(Change::Routes(Vec::new())),
            Some(Value::Array(a)) => a
                .iter()
                .map(|r| r.as_str().map(String::from).ok_or_else(|| "AdvertiseRoutes must be strings".to_string()))
                .collect::<Result<_, _>>()
                .map(Change::Routes),
            _ => Err("AdvertiseRoutes must be a list".into()),
        };
    }
    let Some(field) = SETTINGS.iter().copied().find(|f| m.contains_key(*f)) else {
        return Err(format!("no known setting in MaskedPrefs fields {:?}", m.keys().collect::<Vec<_>>()));
    };
    let flag = format!("{field}Set");
    let extra: Vec<&String> = m.keys().filter(|k| *k != field && **k != flag).collect();
    if !extra.is_empty() {
        return Err(format!("unexpected MaskedPrefs fields {extra:?} beside {field}"));
    }
    if m.get(&flag) != Some(&Value::Bool(true)) {
        return Err(format!("{flag} must be true"));
    }
    match m.get(field) {
        Some(Value::Bool(value)) => Ok(Change::Bool(field, *value)),
        _ => Err(format!("{field} must be a boolean")),
    }
}

fn text(status: u16, msg: &str) -> Reply {
    Reply::Send { status, content_type: "text/plain; charset=utf-8", body: format!("{msg}\n").into_bytes() }
}

fn json_reply(status: u16, v: &Value) -> Reply {
    Reply::Send { status, content_type: "application/json", body: serde_json::to_vec_pretty(v).unwrap() }
}

async fn send(stream: &mut UnixStream, status: u16, content_type: &str, body: &[u8]) {
    let reason = match status {
        200 => "OK",
        204 => "No Content",
        400 => "Bad Request",
        403 => "Forbidden",
        404 => "Not Found",
        500 => "Internal Server Error",
        _ => "Status",
    };
    let head = format!(
        "HTTP/1.1 {status} {reason}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    );
    let _ = stream.write_all(head.as_bytes()).await;
    let _ = stream.write_all(body).await;
    let _ = stream.shutdown().await;
}

async fn read_request(stream: &mut UnixStream) -> io::Result<Option<Request>> {
    let mut buf = Vec::new();
    let mut chunk = [0u8; 4096];
    let head_end = loop {
        if let Some(i) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            break i;
        }
        if buf.len() > 64 * 1024 {
            return Ok(None);
        }
        let n = stream.read(&mut chunk).await?;
        if n == 0 {
            return Ok(None);
        }
        buf.extend_from_slice(&chunk[..n]);
    };
    let head = String::from_utf8_lossy(&buf[..head_end]).into_owned();
    let mut lines = head.split("\r\n");
    let mut first = lines.next().unwrap_or("").split(' ');
    let method = first.next().unwrap_or("").to_string();
    let target = first.next().unwrap_or("").to_string();
    let (path, query) = match target.split_once('?') {
        Some((p, q)) => (p.to_string(), q.to_string()),
        None => (target, String::new()),
    };
    let mut host = String::new();
    let mut length = 0usize;
    for line in lines {
        if let Some((name, value)) = line.split_once(':') {
            let value = value.trim();
            match name.trim().to_ascii_lowercase().as_str() {
                "host" => host = value.to_string(),
                "content-length" => length = value.parse().unwrap_or(0),
                _ => {}
            }
        }
    }
    let mut body = buf[head_end + 4..].to_vec();
    while body.len() < length {
        let n = stream.read(&mut chunk).await?;
        if n == 0 {
            break;
        }
        body.extend_from_slice(&chunk[..n]);
    }
    body.truncate(length);
    Ok(Some(Request { method, path, query, host, body }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mask_validation() {
        assert_eq!(validate_mask(Some(&json!({"WantRunning": false, "WantRunningSet": true}))), Ok(Change::Bool("WantRunning", false)));
        assert_eq!(validate_mask(Some(&json!({"CorpDNS": false, "CorpDNSSet": true}))), Ok(Change::Bool("CorpDNS", false)));
        assert_eq!(validate_mask(Some(&json!({"RouteAll": true, "RouteAllSet": true}))), Ok(Change::Bool("RouteAll", true)));
        assert_eq!(
            validate_mask(Some(&json!({"AdvertiseRoutes": ["0.0.0.0/0", "::/0"], "AdvertiseRoutesSet": true}))),
            Ok(Change::Routes(vec!["0.0.0.0/0".into(), "::/0".into()]))
        );
        assert_eq!(validate_mask(Some(&json!({"AdvertiseRoutesSet": true}))), Ok(Change::Routes(vec![])));
        assert!(validate_mask(Some(&json!({"AdvertiseRoutes": ["0.0.0.0/0"]}))).is_err(), "no Set flag");
        assert!(validate_mask(Some(&json!({"AdvertiseRoutesSet": true, "RouteAll": true}))).is_err());
        assert!(validate_mask(Some(&json!({"WantRunning": true}))).is_err());
        assert!(validate_mask(Some(&json!({"RouteAll": true, "RouteAllSet": false}))).is_err());
        // Two settings in one PATCH, or a setting with another's flag.
        assert!(validate_mask(Some(&json!({"WantRunning": true, "WantRunningSet": true, "RouteAll": true}))).is_err());
        assert!(validate_mask(Some(&json!({"CorpDNS": true, "RouteAllSet": true}))).is_err());
        assert!(validate_mask(Some(&json!({"ExitNodeID": "n1", "ExitNodeIDSet": true}))).is_err());
        assert!(validate_mask(Some(&json!({"WantRunningSet": true}))).is_err());
        assert!(validate_mask(None).is_err());
    }

    #[test]
    fn every_named_scenario_exists() {
        for (name, _) in SCENARIOS {
            assert!(Scenario::named(name).is_some(), "{name}");
        }
    }

    #[test]
    fn state_transitions_are_independent_of_want_running() {
        let mut st = State::new(Scenario { start_delay: None, ..Scenario::default() });
        st.apply_want_running(false);
        assert_eq!(st.backend, "Stopped");
        st.apply_want_running(true);
        assert_eq!(st.backend, "Starting");
        st.logged_in = false;
        st.apply_want_running(true);
        assert_eq!(st.backend, "NeedsLogin");
    }
}

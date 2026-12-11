//! The controller between the screen and the LocalAPI.
//!
//! It runs on its own thread with its own Tokio runtime, so no network I/O ever
//! happens on the Slint UI thread. The UI sends commands and reads a snapshot of
//! [`ViewState`]; the controller calls `notify` whenever that snapshot changes.
//!
//! Ordering rules:
//! * Every read gets a sequence number when it starts. A read result is applied
//!   only if it is newer than the last applied read and newer than the start of
//!   the last write, so a slow poll can never overwrite a confirmed write.
//! * One write at a time, across all settings. Polling pauses while a write and
//!   its read-back are in flight, and every switch is disabled.
//! * After every write, prefs and status are read back.
//! * If a write's outcome is unknown (timeout, dropped connection, bad reply), the
//!   switches stay disabled until a prefs read succeeds. Until then the last known
//!   values are kept and shown as unconfirmed.
//! * Sign in and log out are writes too: same lock, same read-back.
//! * Setup (installing tailscaled, making this user its operator) runs commands,
//!   not LocalAPI calls, on a blocking thread; see [`crate::setup`].

use std::path::PathBuf;
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::Duration;

use tailscale_localapi::Client;
use tokio::sync::{mpsc, watch};
use tokio::time::{MissedTickBehavior, timeout};

use crate::backend::BackendState;
use crate::failure::{Failure, FailureKind};
use crate::localapi::{self, PrefsReading, StatusReading};
use crate::settings::{Setting, Values};
use crate::setup::{self, SetupError, Step, System};
use crate::transport;

#[derive(Clone, Debug)]
pub struct Config {
    pub socket: PathBuf,
    pub poll_every: Duration,
    pub read_timeout: Duration,
    pub write_timeout: Duration,
}

impl Config {
    pub fn new(socket: impl Into<PathBuf>) -> Self {
        Self {
            socket: socket.into(),
            poll_every: Duration::from_secs(2),
            read_timeout: Duration::from_secs(3),
            write_timeout: Duration::from_secs(5),
        }
    }
}

/// A one-off LocalAPI action, as opposed to a setting.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    /// Turn WantRunning on if needed, then POST /login-interactive.
    SignIn,
    /// POST /logout.
    LogOut,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Phase {
    #[default]
    Idle,
    /// A PATCH setting this value is in flight.
    Writing(Setting, bool),
    /// An action is in flight.
    Acting(Action),
    /// The write finished; prefs and status are being read back.
    Confirming,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ViewState {
    /// Last BackendState read, if any.
    pub backend: Option<BackendState>,
    /// Last confirmed value of every setting, once prefs have been read.
    pub settings: Option<Values>,
    pub phase: Phase,
    /// A write may or may not have been applied and no read has settled it yet.
    pub unconfirmed: bool,
    /// Why the most recent read failed, while it is the most recent.
    pub read_error: Option<Failure>,
    /// Why the most recent write failed, until the next write.
    pub write_error: Option<Failure>,
    pub daemon_version: Option<String>,
    /// Writes and actions finished (successfully or not), for tests and diagnostics.
    pub writes_done: u64,
    /// The sign-in URL while a login is pending (Status.AuthURL). Never log it.
    pub auth_url: Option<String>,
    /// Prefs.OperatorUser, once read ("" when unset).
    pub operator: Option<String>,
    /// The user this app runs as.
    pub user: String,
    /// A sign-in was started and the device is not signed in yet.
    pub signing_in: bool,
    /// Status.Self.ExitNodeOption: approved as an exit node. None when signed out.
    pub exit_node_approved: Option<bool>,
    /// Why this node could not route for others (IP forwarding), if it could not.
    pub forwarding_warning: Option<String>,
    pub setup: SetupState,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum SetupPhase {
    #[default]
    Idle,
    Checking,
    /// `steps` is what would run (empty: nothing to do).
    Ready,
    Running,
    Done,
    /// sudo needs a password or is missing; `manual` has the commands.
    NeedsTerminal,
    Failed,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SetupState {
    pub phase: SetupPhase,
    pub steps: Vec<Step>,
    /// The commands for a terminal, for the same steps.
    pub manual: Vec<String>,
    /// Output of the run so far.
    pub log: Vec<String>,
    pub error: Option<String>,
}

impl ViewState {
    /// Whether the switches accept a change now: values known, nothing in flight,
    /// nothing unconfirmed.
    pub fn switch_enabled(&self) -> bool {
        self.settings.is_some() && self.phase == Phase::Idle && !self.unconfirmed
    }

    /// Last confirmed value of one setting.
    pub fn value(&self, s: Setting) -> Option<bool> {
        self.settings.as_ref().map(|v| v.get(s))
    }

    /// Advertising as an exit node, but not approved by the tailnet yet.
    pub fn exit_node_pending(&self) -> bool {
        self.value(Setting::AdvertiseExitNode) == Some(true) && self.exit_node_approved != Some(true)
    }

    /// Advertising as an exit node, and IP forwarding is in the way.
    pub fn needs_forwarding(&self) -> bool {
        self.value(Setting::AdvertiseExitNode) == Some(true) && self.forwarding_warning.is_some()
    }

    /// Last confirmed Prefs.WantRunning.
    pub fn want_running(&self) -> Option<bool> {
        self.value(Setting::WantRunning)
    }

    /// Showing last known values because the latest read failed.
    pub fn stale(&self) -> bool {
        self.read_error.is_some() && (self.backend.is_some() || self.settings.is_some())
    }

    /// tailscaled is unreachable (not installed or not running), or this app's
    /// user is not its operator, so the switches cannot work.
    pub fn needs_setup(&self) -> bool {
        let unreachable = self.settings.is_none()
            && matches!(&self.read_error, Some(f) if f.kind == FailureKind::SocketUnavailable);
        let not_operator = self.operator.as_deref().is_some_and(|o| o != self.user);
        unreachable || not_operator
    }

    /// The daemon wants a login (or an admin's approval of one).
    pub fn signed_out(&self) -> bool {
        matches!(&self.backend, Some(BackendState::NeedsLogin))
            || matches!(&self.backend, Some(BackendState::Other(s)) if s == "NeedsMachineAuth")
    }
}

enum Command {
    Toggle(Setting),
    Set(Setting, bool),
    Act(Action),
    PrepareSetup,
    RunSetup,
    Refresh,
    Active(bool),
    Shutdown,
}

enum Event {
    Read(ReadResult),
    Wrote(Result<Values, Failure>),
    Acted(Action, Result<(), Failure>),
    SetupChecked(System),
    SetupLog(String),
    SetupDone(Result<(), SetupError>),
}

struct ReadResult {
    seq: u64,
    poll: bool,
    status: Result<StatusReading, Failure>,
    prefs: Result<PrefsReading, Failure>,
    forwarding: Result<Option<String>, Failure>,
}

/// Handle to the controller thread. Dropping it stops the thread.
pub struct Controller {
    commands: mpsc::UnboundedSender<Command>,
    state: watch::Receiver<ViewState>,
    thread: Option<JoinHandle<()>>,
}

impl Controller {
    pub fn spawn(config: Config, notify: impl Fn() + Send + 'static) -> Self {
        let (commands, command_rx) = mpsc::unbounded_channel();
        let (state_tx, state) = watch::channel(ViewState::default());
        let thread = std::thread::Builder::new()
            .name("tsflipper-controller".into())
            .spawn(move || {
                let rt = tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                    .expect("controller runtime");
                rt.block_on(Worker::new(config, state_tx, Box::new(notify)).run(command_rx));
            })
            .expect("controller thread");
        Self { commands, state, thread: Some(thread) }
    }

    pub fn state(&self) -> ViewState {
        self.state.borrow().clone()
    }

    pub fn subscribe(&self) -> watch::Receiver<ViewState> {
        self.state.clone()
    }

    /// Ask for the opposite of a setting's confirmed value. Ignored while the
    /// switches are disabled.
    pub fn toggle_setting(&self, s: Setting) {
        let _ = self.commands.send(Command::Toggle(s));
    }

    /// Ask for a specific value. Ignored while the switches are disabled.
    pub fn set(&self, s: Setting, value: bool) {
        let _ = self.commands.send(Command::Set(s, value));
    }

    /// [`Controller::toggle_setting`] for WantRunning.
    pub fn toggle(&self) {
        self.toggle_setting(Setting::WantRunning);
    }

    /// [`Controller::set`] for WantRunning.
    pub fn set_want_running(&self, want: bool) {
        self.set(Setting::WantRunning, want);
    }

    /// Start signing in: WantRunning on if it is off, then an interactive login.
    /// The URL to approve appears as `auth_url`. Ignored while the switches are
    /// disabled.
    pub fn sign_in(&self) {
        let _ = self.commands.send(Command::Act(Action::SignIn));
    }

    /// Sign this device out. Ignored while the switches are disabled.
    pub fn log_out(&self) {
        let _ = self.commands.send(Command::Act(Action::LogOut));
    }

    /// Look at the system and plan the setup steps (`setup.steps`).
    pub fn prepare_setup(&self) {
        let _ = self.commands.send(Command::PrepareSetup);
    }

    /// Run the planned setup steps.
    pub fn run_setup(&self) {
        let _ = self.commands.send(Command::RunSetup);
    }

    pub fn refresh(&self) {
        let _ = self.commands.send(Command::Refresh);
    }

    /// Poll only while the screen is active.
    pub fn set_active(&self, active: bool) {
        let _ = self.commands.send(Command::Active(active));
    }

    /// Block until `pred` holds or `within` passes, returning the last state seen.
    pub fn wait_for(
        &self,
        within: Duration,
        pred: impl FnMut(&ViewState) -> bool,
    ) -> Result<ViewState, ViewState> {
        let mut rx = self.state.clone();
        let rt = tokio::runtime::Builder::new_current_thread().enable_time().build().unwrap();
        let found = rt.block_on(async { timeout(within, rx.wait_for(pred)).await.map(|r| r.map(|s| s.clone())) });
        match found {
            Ok(Ok(state)) => Ok(state),
            _ => Err(self.state()),
        }
    }
}

impl Drop for Controller {
    fn drop(&mut self) {
        let _ = self.commands.send(Command::Shutdown);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

struct Worker {
    client: Arc<Client>,
    config: Config,
    state: ViewState,
    publish: watch::Sender<ViewState>,
    notify: Box<dyn Fn() + Send>,
    events: mpsc::UnboundedSender<Event>,
    events_rx: Option<mpsc::UnboundedReceiver<Event>>,
    next_seq: u64,
    applied_seq: u64,
    /// Reads numbered at or below this started before the latest write.
    write_barrier: u64,
    readback_seq: Option<u64>,
    poll_in_flight: bool,
    active: bool,
}

impl Worker {
    fn new(config: Config, publish: watch::Sender<ViewState>, notify: Box<dyn Fn() + Send>) -> Self {
        let (events, events_rx) = mpsc::unbounded_channel();
        Self {
            client: Arc::new(transport::connect(&config.socket)),
            config,
            state: ViewState { user: setup::current_user(), ..ViewState::default() },
            publish,
            notify,
            events,
            events_rx: Some(events_rx),
            next_seq: 0,
            applied_seq: 0,
            write_barrier: 0,
            readback_seq: None,
            poll_in_flight: false,
            active: true,
        }
    }

    async fn run(mut self, mut commands: mpsc::UnboundedReceiver<Command>) {
        let mut events = self.events_rx.take().unwrap();
        let mut ticker = tokio::time::interval(self.config.poll_every);
        ticker.set_missed_tick_behavior(MissedTickBehavior::Delay);
        loop {
            tokio::select! {
                cmd = commands.recv() => match cmd {
                    None | Some(Command::Shutdown) => break,
                    Some(cmd) => self.command(cmd),
                },
                Some(event) = events.recv() => self.event(event),
                // The first tick fires at once: the startup read.
                _ = ticker.tick(), if self.active => self.poll(),
            }
            self.publish();
        }
    }

    fn publish(&self) {
        let changed = self.publish.send_if_modified(|shown| {
            if *shown == self.state {
                false
            } else {
                *shown = self.state.clone();
                true
            }
        });
        if changed {
            (self.notify)();
        }
    }

    fn command(&mut self, cmd: Command) {
        match cmd {
            Command::Toggle(s) => {
                if let Some(now) = self.state.value(s) {
                    self.write(s, !now);
                }
            }
            Command::Set(s, value) => self.write(s, value),
            Command::Act(action) => self.act(action),
            Command::PrepareSetup => self.prepare_setup(),
            Command::RunSetup => self.run_setup(),
            Command::Refresh => self.poll(),
            Command::Active(active) => {
                self.active = active;
                if active {
                    self.poll();
                }
            }
            Command::Shutdown => unreachable!("handled in run"),
        }
    }

    fn poll(&mut self) {
        if self.state.phase != Phase::Idle || self.poll_in_flight {
            return;
        }
        self.poll_in_flight = true;
        self.read(true);
    }

    fn read(&mut self, poll: bool) -> u64 {
        self.next_seq += 1;
        let seq = self.next_seq;
        let (client, events, limit) = (self.client.clone(), self.events.clone(), self.config.read_timeout);
        tokio::spawn(async move {
            let (status, prefs, forwarding) = tokio::join!(
                within(limit, localapi::read_status(&client)),
                within(limit, localapi::read_prefs(&client)),
                within(limit, localapi::check_ip_forwarding(&client)),
            );
            let _ = events.send(Event::Read(ReadResult { seq, poll, status, prefs, forwarding }));
        });
        seq
    }

    fn write(&mut self, setting: Setting, value: bool) {
        if !self.state.switch_enabled() {
            return;
        }
        self.state.phase = Phase::Writing(setting, value);
        self.state.write_error = None;
        self.write_barrier = self.next_seq;
        let (client, events, limit) = (self.client.clone(), self.events.clone(), self.config.write_timeout);
        tokio::spawn(async move {
            let result = within(limit, localapi::write_setting(&client, setting, value)).await;
            let _ = events.send(Event::Wrote(result));
        });
    }

    fn act(&mut self, action: Action) {
        if !self.state.switch_enabled() {
            return;
        }
        let want_running = self.state.want_running() == Some(true);
        self.state.phase = Phase::Acting(action);
        self.state.write_error = None;
        self.write_barrier = self.next_seq;
        let (client, events, limit) = (self.client.clone(), self.events.clone(), self.config.write_timeout);
        tokio::spawn(async move {
            let result = within(limit, async {
                match action {
                    Action::SignIn => {
                        // A login only proceeds while the daemon wants to run.
                        if !want_running {
                            localapi::write_setting(&client, Setting::WantRunning, true).await?;
                        }
                        localapi::start_login(&client).await
                    }
                    Action::LogOut => localapi::logout(&client).await,
                }
            })
            .await;
            let _ = events.send(Event::Acted(action, result));
        });
    }

    fn prepare_setup(&mut self) {
        if matches!(self.state.setup.phase, SetupPhase::Checking | SetupPhase::Running) {
            return;
        }
        self.state.setup = SetupState { phase: SetupPhase::Checking, ..SetupState::default() };
        let (events, socket) = (self.events.clone(), self.config.socket.clone());
        tokio::task::spawn_blocking(move || {
            let _ = events.send(Event::SetupChecked(setup::probe(&socket)));
        });
    }

    fn run_setup(&mut self) {
        if self.state.setup.phase != SetupPhase::Ready || self.state.setup.steps.is_empty() {
            return;
        }
        self.state.setup.phase = SetupPhase::Running;
        self.state.setup.log.clear();
        let (events, socket, steps) = (self.events.clone(), self.config.socket.clone(), self.state.setup.steps.clone());
        tokio::task::spawn_blocking(move || {
            let lines = events.clone();
            let result = setup::run(&steps, &socket, &mut |line| {
                let _ = lines.send(Event::SetupLog(line));
            });
            let _ = events.send(Event::SetupDone(result));
        });
    }

    fn event(&mut self, event: Event) {
        match event {
            Event::Acted(action, result) => {
                match result {
                    Ok(()) => self.state.signing_in = action == Action::SignIn,
                    Err(failure) => {
                        if failure.write_outcome_unknown() {
                            self.state.unconfirmed = true;
                        }
                        self.state.write_error = Some(failure);
                    }
                }
                self.state.writes_done += 1;
                self.state.phase = Phase::Confirming;
                self.readback_seq = Some(self.read(false));
            }
            Event::SetupChecked(system) => {
                let steps = setup::plan(&system, self.state.operator.as_deref(), self.state.needs_forwarding());
                self.state.setup.manual = setup::manual_commands(&steps);
                self.state.setup.steps = steps;
                self.state.setup.phase = SetupPhase::Ready;
            }
            Event::SetupLog(line) => self.state.setup.log.push(line),
            Event::SetupDone(result) => {
                self.state.setup.phase = match result {
                    Ok(()) => SetupPhase::Done,
                    Err(SetupError::NeedsTerminal(why)) => {
                        self.state.setup.error = Some(why);
                        SetupPhase::NeedsTerminal
                    }
                    Err(SetupError::Failed(why)) => {
                        self.state.setup.error = Some(why);
                        SetupPhase::Failed
                    }
                };
                self.poll();
            }
            Event::Wrote(result) => {
                match result {
                    Ok(values) => {
                        self.state.settings = Some(values);
                        self.state.unconfirmed = false;
                    }
                    Err(failure) => {
                        if failure.write_outcome_unknown() {
                            self.state.unconfirmed = true;
                        }
                        self.state.write_error = Some(failure);
                    }
                }
                self.state.writes_done += 1;
                self.state.phase = Phase::Confirming;
                self.readback_seq = Some(self.read(false));
            }
            Event::Read(r) => {
                if r.poll {
                    self.poll_in_flight = false;
                }
                if r.seq <= self.write_barrier || r.seq <= self.applied_seq {
                    return; // Older than something already shown.
                }
                self.applied_seq = r.seq;
                let mut error = None;
                match r.status {
                    Ok(s) => {
                        self.state.backend = Some(s.backend);
                        self.state.daemon_version = s.version;
                        self.state.auth_url = s.auth_url;
                        self.state.exit_node_approved = s.exit_node_approved;
                        if !self.state.signed_out() {
                            self.state.signing_in = false;
                        }
                    }
                    Err(e) => error = Some(e),
                }
                match r.prefs {
                    Ok(p) => {
                        self.state.settings = Some(p.values);
                        self.state.operator = Some(p.operator);
                        self.state.unconfirmed = false;
                    }
                    Err(e) => error = error.or(Some(e)),
                }
                // Advisory: a failed check is not worth an error on the screen.
                if let Ok(warning) = r.forwarding {
                    self.state.forwarding_warning = warning;
                }
                self.state.read_error = error;
                if self.readback_seq == Some(r.seq) {
                    self.readback_seq = None;
                    self.state.phase = Phase::Idle;
                }
            }
        }
    }
}

async fn within<T>(
    limit: Duration,
    call: impl Future<Output = Result<T, Failure>>,
) -> Result<T, Failure> {
    timeout(limit, call).await.unwrap_or_else(|_| Err(Failure::timeout()))
}

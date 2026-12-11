//! What each page shows for a [`ViewState`]: plain strings in screen order, so
//! the layout and wording are tested without a window.
//!
//!   Main       Run Tailscale, Status, [Sign in >], Settings >
//!              (or Status, Set up Tailscale >, when tailscaled is unreachable;
//!               Finish setup > when this user is not its operator)
//!   Settings   Tailscale DNS, Tailnet subnets, Exit node >, [Log out >]
//!   Exit node  Run as exit node (Off / Pending / On, with a line saying which),
//!              [Enable IP forwarding >], Local network
//!   Sign in    a QR code of the sign-in URL, or what it is waiting for
//!   Set up     the steps that would run, then their output
//!   Log out    a confirmation
//!
//! Menu pages end with the feedback row when there is something to say.

use crate::backend::BackendState;
use crate::controller::{Action, Phase, SetupPhase, ViewState};
use crate::settings::Setting;

/// The app's pages.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Menu {
    #[default]
    Main,
    Settings,
    ExitNode,
    SignIn,
    Setup,
    LogOut,
}

impl Menu {
    /// Where Back goes; None on the first page.
    pub fn parent(self) -> Option<Menu> {
        match self {
            Menu::Main => None,
            Menu::Settings | Menu::SignIn | Menu::Setup => Some(Menu::Main),
            Menu::ExitNode | Menu::LogOut => Some(Menu::Settings),
        }
    }

    /// flipctl page id: each page keeps its own cursor.
    pub fn id(self) -> &'static str {
        match self {
            Menu::Main => "main",
            Menu::Settings => "settings",
            Menu::ExitNode => "exit-node",
            Menu::SignIn => "sign-in",
            Menu::Setup => "setup",
            Menu::LogOut => "log-out",
        }
    }
}

/// What an action row does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Do {
    SignIn,
    LogOut,
    RunSetup,
}

/// One row of a menu, top to bottom.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Row {
    /// An on/off switch: `value` is "On", "Off", or "--" while unknown.
    Switch { setting: Setting, value: &'static str },
    /// Backend status.
    Status(String),
    /// Opens another page.
    Link { label: &'static str, to: Menu },
    /// A value shown but not changed here.
    Info { label: &'static str, value: &'static str },
    /// A line of explanation.
    Text(String),
    /// Does something when chosen.
    Action { label: &'static str, does: Do },
    /// Loading, pending or error feedback: (label, detail).
    Notice(String, String),
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Screen {
    pub rows: Vec<Row>,
    /// Whether the switches and actions accept a change now.
    pub switch_enabled: bool,
    /// Show this URL as a QR code instead of rows (the sign-in page).
    pub qr: Option<String>,
    /// Show these lines as a log instead of rows: (title, lines).
    pub log: Option<(String, Vec<String>)>,
}

impl Screen {
    /// A switch's shown value.
    pub fn switch(&self, s: Setting) -> &'static str {
        self.rows
            .iter()
            .find_map(|r| match r {
                Row::Switch { setting, value } if *setting == s => Some(*value),
                _ => None,
            })
            .unwrap_or("--")
    }

    pub fn status(&self) -> &str {
        self.rows.iter().find_map(|r| if let Row::Status(s) = r { Some(s.as_str()) } else { None }).unwrap_or("")
    }

    pub fn notice(&self) -> Option<(&str, &str)> {
        self.rows.iter().find_map(|r| if let Row::Notice(a, b) = r { Some((a.as_str(), b.as_str())) } else { None })
    }

    /// The setting a row index shows, if that row is a switch.
    pub fn setting_at(&self, row: usize) -> Option<Setting> {
        match self.rows.get(row) {
            Some(Row::Switch { setting, .. }) => Some(*setting),
            _ => None,
        }
    }

    /// The page a row opens, if that row is a link.
    pub fn link_at(&self, row: usize) -> Option<Menu> {
        match self.rows.get(row) {
            Some(Row::Link { to, .. }) => Some(*to),
            _ => None,
        }
    }

    /// What a row does, if that row is an action.
    pub fn action_at(&self, row: usize) -> Option<Do> {
        match self.rows.get(row) {
            Some(Row::Action { does, .. }) => Some(*does),
            _ => None,
        }
    }

    pub fn links(&self) -> Vec<Menu> {
        self.rows.iter().filter_map(|r| if let Row::Link { to, .. } = r { Some(*to) } else { None }).collect()
    }

    pub fn info(&self, label: &str) -> Option<&'static str> {
        self.rows.iter().find_map(|r| match r {
            Row::Info { label: l, value } if *l == label => Some(*value),
            _ => None,
        })
    }
}

/// The main menu.
pub fn screen(s: &ViewState) -> Screen {
    menu(s, Menu::Main)
}

pub fn menu(s: &ViewState, which: Menu) -> Screen {
    let switch = |setting| Row::Switch {
        setting,
        value: match s.value(setting) {
            None => "--",
            // Advertised is not yet an exit node: the tailnet has to approve it.
            Some(true) if setting == Setting::AdvertiseExitNode && s.exit_node_pending() => "Pending",
            Some(true) => "On",
            Some(false) => "Off",
        },
    };
    let status = match (&s.backend, &s.read_error) {
        (Some(b), _) => b.label(),
        (None, None) => "Loading".into(),
        (None, Some(_)) => "Unknown".into(),
    };
    let mut screen = Screen { switch_enabled: s.switch_enabled(), ..Screen::default() };
    let mut rows = match which {
        Menu::Main if s.needs_setup() && s.settings.is_none() => {
            vec![Row::Status(status), Row::Link { label: "Set up Tailscale", to: Menu::Setup }]
        }
        Menu::Main => {
            let mut rows = vec![switch(Setting::WantRunning), Row::Status(status)];
            if s.needs_setup() {
                rows.push(Row::Link { label: "Finish setup", to: Menu::Setup });
            } else if s.signed_out() {
                rows.push(Row::Link { label: "Sign in", to: Menu::SignIn });
            }
            rows.push(Row::Link { label: "Settings", to: Menu::Settings });
            rows
        }
        Menu::Settings => {
            let mut rows = vec![
                switch(Setting::CorpDns),
                switch(Setting::RouteAll),
                Row::Link { label: "Exit node", to: Menu::ExitNode },
            ];
            if s.backend.is_some() && !s.signed_out() && !s.needs_setup() {
                rows.push(Row::Link { label: "Log out", to: Menu::LogOut });
            }
            rows
        }
        Menu::ExitNode => {
            let mut rows = vec![switch(Setting::AdvertiseExitNode)];
            if s.value(Setting::AdvertiseExitNode) == Some(true) {
                rows.push(Row::Text(
                    if s.exit_node_pending() { "Waiting for admin approval" } else { "Others can route through it" }.into(),
                ));
                if s.needs_forwarding() {
                    rows.push(Row::Link { label: "Enable IP forwarding", to: Menu::Setup });
                }
            }
            rows.push(switch(Setting::ExitNodeAllowLanAccess));
            rows
        }
        Menu::SignIn => sign_in(s, &mut screen),
        Menu::Setup => setup_rows(s, &mut screen),
        Menu::LogOut => {
            if s.signed_out() {
                vec![Row::Text("Signed out".into())]
            } else {
                vec![
                    Row::Text("Sign this device out".into()),
                    Row::Text("of the tailnet?".into()),
                    Row::Action { label: "Log out", does: Do::LogOut },
                ]
            }
        }
    };
    if screen.log.is_none() && screen.qr.is_none()
        && let Some((a, b)) = notice(s)
    {
        rows.push(Row::Notice(a, b));
    }
    screen.rows = rows;
    screen
}

fn sign_in(s: &ViewState, screen: &mut Screen) -> Vec<Row> {
    let waiting_for_admin = matches!(&s.backend, Some(BackendState::Other(x)) if x == "NeedsMachineAuth");
    if !s.signed_out() && s.backend.is_some() {
        return vec![Row::Text("Signed in".into())];
    }
    if waiting_for_admin {
        return vec![Row::Text("Waiting for an admin".into()), Row::Text("to approve this device".into())];
    }
    if let Some(url) = &s.auth_url {
        screen.qr = Some(url.clone());
        return vec![Row::Text("Scan to sign in".into())];
    }
    if s.signing_in || s.phase == Phase::Acting(Action::SignIn) || s.phase == Phase::Confirming {
        return vec![Row::Text("Getting a sign-in code".into())];
    }
    vec![Row::Action { label: "Sign in", does: Do::SignIn }]
}

fn setup_rows(s: &ViewState, screen: &mut Screen) -> Vec<Row> {
    let setup = &s.setup;
    match setup.phase {
        SetupPhase::Idle | SetupPhase::Checking => vec![Row::Text("Checking this device".into())],
        SetupPhase::Ready if setup.steps.is_empty() => vec![Row::Text("Nothing to set up".into())],
        SetupPhase::Ready => {
            // The action first, where the cursor starts; what it will do below.
            let mut rows = vec![Row::Action { label: "Set up now", does: Do::RunSetup }];
            rows.extend(setup.steps.iter().map(|step| Row::Text(step.describe())));
            rows
        }
        SetupPhase::Running => {
            screen.log = Some(("Setting up".into(), setup.log.clone()));
            vec![]
        }
        SetupPhase::Done => {
            screen.log = Some(("Set up".into(), setup.log.clone()));
            vec![]
        }
        SetupPhase::NeedsTerminal => {
            let mut lines = vec![
                format!("Cannot run sudo here: {}", setup.error.as_deref().unwrap_or("refused")),
                "Run these in a terminal:".into(),
            ];
            // "$ " marks where each command starts once the app wraps it to the panel.
            lines.extend(setup.manual.iter().map(|c| format!("$ {c}")));
            screen.log = Some(("Needs a terminal".into(), lines));
            vec![]
        }
        SetupPhase::Failed => {
            let mut lines = setup.log.clone();
            lines.push(format!("Failed: {}", setup.error.as_deref().unwrap_or("unknown error")));
            screen.log = Some(("Setup failed".into(), lines));
            vec![]
        }
    }
}

fn notice(s: &ViewState) -> Option<(String, String)> {
    let pair = |a: &str, b: &str| Some((a.to_string(), b.to_string()));
    match s.phase {
        Phase::Writing(Setting::WantRunning, true) => return pair("Turning on", "..."),
        Phase::Writing(Setting::WantRunning, false) => return pair("Turning off", "..."),
        Phase::Writing(..) => return pair("Saving", "..."),
        Phase::Acting(Action::SignIn) => return pair("Signing in", "..."),
        Phase::Acting(Action::LogOut) => return pair("Logging out", "..."),
        Phase::Confirming => return pair("Checking", "..."),
        Phase::Idle => {}
    }
    if s.unconfirmed {
        let why = s.read_error.as_ref().or(s.write_error.as_ref());
        return pair("Unconfirmed", why.map_or("retrying", |f| f.short()));
    }
    if let Some(f) = &s.write_error {
        return pair("Not changed", f.short());
    }
    if s.needs_setup() && s.settings.is_none() {
        return None; // the Set up row says it
    }
    if let Some(f) = &s.read_error {
        return pair(if s.stale() { "Stale" } else { "Error" }, f.short());
    }
    if s.settings.is_none() {
        return pair("Loading", "...");
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::failure::{Failure, FailureKind};
    use crate::settings::Values;

    fn loaded(want: bool, backend: BackendState) -> ViewState {
        ViewState { settings: Some(Values::new(want, true, false)), backend: Some(backend), ..Default::default() }
    }

    #[test]
    fn menus_in_screen_order() {
        let v = loaded(true, BackendState::Running);
        let main = menu(&v, Menu::Main);
        assert_eq!(
            main.rows,
            vec![
                Row::Switch { setting: Setting::WantRunning, value: "On" },
                Row::Status("Running".into()),
                Row::Link { label: "Settings", to: Menu::Settings },
            ]
        );
        assert_eq!((main.setting_at(0), main.setting_at(1), main.link_at(2)), (Some(Setting::WantRunning), None, Some(Menu::Settings)));

        let settings = menu(&v, Menu::Settings);
        assert_eq!(
            settings.rows,
            vec![
                Row::Switch { setting: Setting::CorpDns, value: "On" },
                Row::Switch { setting: Setting::RouteAll, value: "Off" },
                Row::Link { label: "Exit node", to: Menu::ExitNode },
                Row::Link { label: "Log out", to: Menu::LogOut },
            ]
        );

        let exit = menu(&v, Menu::ExitNode);
        assert_eq!(exit.setting_at(0), Some(Setting::AdvertiseExitNode));
        assert_eq!(exit.setting_at(1), Some(Setting::ExitNodeAllowLanAccess));
        assert_eq!(exit.notice(), None);
    }

    #[test]
    fn signed_out_main_offers_sign_in() {
        let v = loaded(true, BackendState::NeedsLogin);
        let main = menu(&v, Menu::Main);
        assert_eq!(main.links(), vec![Menu::SignIn, Menu::Settings]);
        assert_eq!(main.notice(), None, "the Sign in row replaces the CLI hint");
        assert!(!menu(&v, Menu::Settings).links().contains(&Menu::LogOut), "nothing to log out of");
        assert!(menu(&loaded(true, BackendState::Running), Menu::Settings).links().contains(&Menu::LogOut));
    }

    #[test]
    fn sign_in_page_steps() {
        let mut v = loaded(false, BackendState::NeedsLogin);
        assert_eq!(menu(&v, Menu::SignIn).action_at(0), Some(Do::SignIn));
        v.signing_in = true;
        assert_eq!(menu(&v, Menu::SignIn).rows[0], Row::Text("Getting a sign-in code".into()));
        v.auth_url = Some("https://login.tailscale.com/a/abc123".into());
        let page = menu(&v, Menu::SignIn);
        assert_eq!(page.qr.as_deref(), Some("https://login.tailscale.com/a/abc123"));
        v.backend = Some(BackendState::Other("NeedsMachineAuth".into()));
        assert!(menu(&v, Menu::SignIn).qr.is_none(), "approval pending: no code to scan");
        v.backend = Some(BackendState::Running);
        assert_eq!(menu(&v, Menu::SignIn).rows[0], Row::Text("Signed in".into()));
    }

    #[test]
    fn unreachable_daemon_offers_setup() {
        let v = ViewState {
            read_error: Some(Failure::new(FailureKind::SocketUnavailable, "no socket")),
            ..Default::default()
        };
        let main = menu(&v, Menu::Main);
        assert_eq!(main.links(), vec![Menu::Setup]);
        assert_eq!(main.notice(), None);
        // Reachable, but this user is not the operator.
        let v = ViewState { operator: Some(String::new()), user: "user".into(), ..loaded(true, BackendState::Running) };
        assert_eq!(menu(&v, Menu::Main).links(), vec![Menu::Setup, Menu::Settings]);
        let v = ViewState { operator: Some("user".into()), user: "user".into(), ..loaded(true, BackendState::Running) };
        assert_eq!(menu(&v, Menu::Main).links(), vec![Menu::Settings]);
    }

    #[test]
    fn setup_page_steps() {
        use crate::controller::SetupState;
        use crate::setup::Step;
        let mut v = loaded(true, BackendState::Running);
        v.setup = SetupState {
            phase: SetupPhase::Ready,
            steps: vec![Step::Install, Step::SetOperator { user: "user".into() }],
            ..Default::default()
        };
        let page = menu(&v, Menu::Setup);
        assert_eq!(page.action_at(0), Some(Do::RunSetup), "the action is where the cursor starts");
        assert_eq!(page.rows[1], Row::Text("Install tailscale".into()));
        v.setup.phase = SetupPhase::NeedsTerminal;
        v.setup.manual = vec!["sudo tailscale set --operator=user".into()];
        let (title, lines) = menu(&v, Menu::Setup).log.unwrap();
        assert_eq!(title, "Needs a terminal");
        assert_eq!(lines.last().unwrap(), "$ sudo tailscale set --operator=user");
    }

    #[test]
    fn back_goes_up_one_menu() {
        assert_eq!(Menu::ExitNode.parent(), Some(Menu::Settings));
        assert_eq!(Menu::Settings.parent(), Some(Menu::Main));
        assert_eq!(Menu::Main.parent(), None);
        assert_eq!(Menu::SignIn.parent(), Some(Menu::Main));
        assert_eq!(Menu::LogOut.parent(), Some(Menu::Settings));
    }

    fn advertising(approved: Option<bool>) -> ViewState {
        let mut v = loaded(true, BackendState::Running);
        v.settings.as_mut().unwrap().routes = vec!["0.0.0.0/0".into(), "::/0".into()];
        v.exit_node_approved = approved;
        v
    }

    #[test]
    fn exit_node_is_off_pending_or_on() {
        let off = menu(&loaded(true, BackendState::Running), Menu::ExitNode);
        assert_eq!(off.switch(Setting::AdvertiseExitNode), "Off");
        assert_eq!(off.rows.len(), 2, "no state line while off: {:?}", off.rows);

        let pending = menu(&advertising(Some(false)), Menu::ExitNode);
        assert_eq!(pending.switch(Setting::AdvertiseExitNode), "Pending", "advertised is not yet an exit node");
        assert_eq!(pending.rows[1], Row::Text("Waiting for admin approval".into()));

        let on = menu(&advertising(Some(true)), Menu::ExitNode);
        assert_eq!(on.switch(Setting::AdvertiseExitNode), "On");
        assert_eq!(on.rows[1], Row::Text("Others can route through it".into()));
        assert_eq!(on.setting_at(2), Some(Setting::ExitNodeAllowLanAccess));
    }

    #[test]
    fn exit_node_offers_ip_forwarding_when_it_is_off() {
        let mut v = advertising(Some(true));
        v.forwarding_warning = Some("IP forwarding is disabled".into());
        let page = menu(&v, Menu::ExitNode);
        assert_eq!(page.link_at(2), Some(Menu::Setup));
        // Not advertising: forwarding is none of the app's business.
        let mut v = loaded(true, BackendState::Running);
        v.forwarding_warning = Some("IP forwarding is disabled".into());
        assert!(!menu(&v, Menu::ExitNode).links().contains(&Menu::Setup));
    }

    #[test]
    fn errors_reach_every_menu() {
        let mut v = loaded(true, BackendState::Running);
        v.write_error = Some(Failure::new(FailureKind::PermissionDenied, "403"));
        for m in [Menu::Main, Menu::Settings, Menu::ExitNode] {
            assert_eq!(menu(&v, m).notice(), Some(("Not changed", "Permission denied")), "{m:?}");
        }
    }

    #[test]
    fn loading_until_prefs_are_known() {
        let s = screen(&ViewState::default());
        assert_eq!((s.switch(Setting::WantRunning), s.switch_enabled, s.status()), ("--", false, "Loading"));
        assert_eq!(s.switch(Setting::CorpDns), "--");
        assert_eq!(s.notice(), Some(("Loading", "...")));
    }

    #[test]
    fn switch_and_status_are_independent() {
        let s = screen(&loaded(true, BackendState::NeedsLogin));
        assert_eq!((s.switch(Setting::WantRunning), s.status(), s.switch_enabled), ("On", "Sign-in required", true));
        let s = screen(&loaded(true, BackendState::Starting));
        assert_eq!((s.switch(Setting::WantRunning), s.status(), s.notice()), ("On", "Starting", None));
        let s = screen(&loaded(false, BackendState::Stopped));
        assert_eq!((s.switch(Setting::WantRunning), s.status()), ("Off", "Stopped"));
    }

    #[test]
    fn pending_write_disables_switches() {
        let mut v = loaded(false, BackendState::Stopped);
        v.phase = Phase::Writing(Setting::WantRunning, true);
        let s = screen(&v);
        assert!(!s.switch_enabled);
        assert_eq!(s.switch(Setting::WantRunning), "Off", "shows the confirmed value, not the request");
        assert_eq!(s.notice().unwrap().0, "Turning on");
        v.phase = Phase::Writing(Setting::RouteAll, true);
        assert_eq!(screen(&v).notice().unwrap().0, "Saving");
    }

    #[test]
    fn stale_and_unconfirmed_feedback() {
        let mut v = loaded(true, BackendState::Running);
        v.read_error = Some(Failure::new(FailureKind::SocketUnavailable, "x"));
        assert_eq!(screen(&v).notice(), Some(("Stale", "Daemon not running")));
        v.unconfirmed = true;
        let s = screen(&v);
        assert!(!s.switch_enabled);
        assert_eq!(s.notice(), Some(("Unconfirmed", "Daemon not running")));
    }

    #[test]
    fn denied_write_says_not_changed() {
        let mut v = loaded(true, BackendState::Running);
        v.write_error = Some(Failure::new(FailureKind::PermissionDenied, "403"));
        assert_eq!(screen(&v).notice(), Some(("Not changed", "Permission denied")));
        assert!(screen(&v).switch_enabled);
    }
}

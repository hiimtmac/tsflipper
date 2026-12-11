//! Flipper One Tailscale app.
//!
//!   Main       Run Tailscale (WantRunning), Status, [Sign in >], Settings >
//!   Settings   Tailscale DNS (CorpDNS), Tailnet subnets (RouteAll), Exit node >, [Log out >]
//!   Exit node  Run as exit node (shown only), Local network (ExitNodeAllowLANAccess)
//!   Sign in    a QR code of tailscaled's sign-in URL, to scan with a phone
//!   Set up     installs tailscaled and makes this user its operator (one time)
//!
//! Each page is a flipctl page, so it looks and navigates like the rest of the
//! device. Keys (docs/apps.md): Up/Down move the cursor. On a switch, Ok, Left,
//! Right or the fifth soft key (`b`) flip it; on a `>` row, Ok, Right or `b` open
//! it; on an action row, Ok or `b` do it. Back (Backspace) goes up a page, and from
//! the main menu sends the app to the background. Escape ("Close", `z`) quits.
//!
//! Networking and setup live in [`tsflipper_core::Controller`] on its own thread;
//! this file only reads its snapshot and sends it commands.

use std::cell::Cell;

use flipctl_app::paint::Surface;
use flipctl_app::theme::{PANEL_H, PANEL_W, color, metric};
use flipctl_app::{App, Key, Page, Text, Ui, item};
use tsflipper_core::view::{self, Do, Menu};
use tsflipper_core::{Config, Controller, transport};

const PAGES: usize = 6;

fn slot(m: Menu) -> usize {
    match m {
        Menu::Main => 0,
        Menu::Settings => 1,
        Menu::ExitNode => 2,
        Menu::SignIn => 3,
        Menu::Setup => 4,
        Menu::LogOut => 5,
    }
}

struct Tailscale {
    controller: Controller,
    menu: Menu,
    /// The cursor row in each page. Kept here because the soft keys' labels depend
    /// on it and `buttons()` is not given the page state.
    selected: Cell<[usize; PAGES]>,
}

impl Tailscale {
    fn from_env() -> Self {
        let socket = transport::socket_from_env();
        eprintln!("tsflipper: LocalAPI socket {}", socket.display());
        Self {
            controller: Controller::spawn(Config::new(socket), flipctl_app::redraw),
            menu: Menu::Main,
            selected: Cell::new([0; PAGES]),
        }
    }

    fn screen(&self) -> view::Screen {
        view::menu(&self.controller.state(), self.menu)
    }

    fn remember(&self, row: usize) {
        let mut all = self.selected.get();
        all[slot(self.menu)] = row;
        self.selected.set(all);
    }

    /// Go to a page, starting what it is for.
    fn open(&mut self, to: Menu) {
        self.menu = to;
        let state = self.controller.state();
        match to {
            Menu::SignIn if state.auth_url.is_none() && !state.signing_in => self.controller.sign_in(),
            Menu::Setup => self.controller.prepare_setup(),
            _ => {}
        }
    }

    fn act(&self, does: Do) {
        match does {
            Do::SignIn => self.controller.sign_in(),
            Do::LogOut => self.controller.log_out(),
            Do::RunSetup => self.controller.run_setup(),
        }
    }
}

/// The flipctl page for a screen: a QR canvas, a log, or a menu row for row as
/// `view::menu` orders it.
fn page_for(s: &view::Screen, which: Menu) -> Page {
    if let Some(url) = &s.qr {
        return qr_page(url);
    }
    if let Some((title, lines)) = &s.log {
        return Page::log(title.clone(), log_lines(lines)).id(which.id());
    }
    let items = s
        .rows
        .iter()
        .map(|row| match row {
            view::Row::Switch { setting, value } => {
                let r = item(setting.label()).toggle(*value);
                if s.switch_enabled { r } else { r.tag("wait") }
            }
            view::Row::Status(status) => item("Status").status(status.clone()).dim(),
            view::Row::Link { label, .. } => item(*label).status(">"),
            view::Row::Info { label, value } => item(*label).status(*value).dim(),
            view::Row::Text(text) => item(text.clone()).dim(),
            view::Row::Action { label, .. } => {
                let r = item(*label);
                if s.switch_enabled { r } else { r.tag("wait") }
            }
            view::Row::Notice(label, detail) => item(label.clone()).status(detail.clone()).dim(),
        })
        .collect();
    Page::menu(items).id(which.id())
}

/// Pixels a log line may use, from flipctl's own layout tokens: log.slint draws
/// lines at `margin_h` and the scrollbar track at `scrollbar_x - 1`, with a pixel
/// of space before it. Measured in the face the log draws with (HaxrCorp 4090,
/// which `font::tw` measures).
const LOG_LINE_WIDTH: i32 = metric::SCROLLBAR_X - 1 - metric::MARGIN_H - 2;

/// Log lines wrapped to the panel by the panel font's own metrics, so a long
/// command or apt line continues on the next line instead of running off.
fn log_lines(lines: &[String]) -> Vec<String> {
    lines.iter().flat_map(|line| fill(line, LOG_LINE_WIDTH)).collect()
}

/// Wrap `text` into lines of at most `budget` pixels, filling each one: break at
/// the last space if that keeps the line at least three-quarters full, and
/// otherwise mid-word. (`font::wrap` breaks only between words, which leaves a
/// line mostly empty before a long URL.) A space taken as a break is dropped.
fn fill(text: &str, budget: i32) -> Vec<String> {
    use flipctl_app::font::tw;
    let mut out = Vec::new();
    let mut rest: Vec<char> = text.chars().collect();
    while !rest.is_empty() {
        let mut take = 0;
        while take < rest.len() && tw(&rest[..=take].iter().collect::<String>()) <= budget {
            take += 1;
        }
        if take == rest.len() {
            out.push(rest.iter().collect());
            break;
        }
        let take = take.max(1);
        let space = rest[..take].iter().rposition(|c| *c == ' ');
        let cut = match space {
            Some(at) if tw(&rest[..at].iter().collect::<String>()) * 4 >= budget * 3 => at,
            _ => take,
        };
        out.push(rest[..cut].iter().collect());
        rest.drain(..cut);
        if rest.first() == Some(&' ') {
            rest.remove(0);
        }
    }
    if out.is_empty() {
        out.push(String::new());
    }
    out
}

/// The sign-in URL as a QR code between the status bar and the soft keys, with
/// what to do beside it. The URL itself is not printed: it is long, and whoever
/// has it can claim the device.
fn qr_page(url: &str) -> Page {
    let mut surface = Surface::panel();
    let top = metric::STATUS_BAR_H + 1;
    let room = i32::from(PANEL_H) - metric::BUTTON_H - 1 - top;
    let mut texts = Vec::new();
    match qrcodegen::QrCode::encode_text(url, qrcodegen::QrCodeEcc::Low) {
        Ok(code) => {
            let quiet = 2; // modules of white around it; the panel is white already
            let modules = code.size() + 2 * quiet;
            let scale = (room / modules).max(1);
            let side = modules * scale;
            let (x0, y0) = (4, top + (room - side) / 2);
            for y in 0..code.size() {
                for x in 0..code.size() {
                    if code.get_module(x, y) {
                        surface.rect(x0 + (quiet + x) * scale, y0 + (quiet + y) * scale, scale, scale, color::BLACK);
                    }
                }
            }
            let cx = (x0 + side + i32::from(PANEL_W)) as f32 / 2.0;
            for (i, line) in ["Scan with", "your phone", "to sign in"].into_iter().enumerate() {
                texts.push(Text { x: cx, y: (top + 30 + 18 * i as i32) as f32, text: line.into(), ..Text::default() });
            }
        }
        Err(_) => texts.push(Text {
            x: f32::from(PANEL_W / 2),
            y: (top + room / 2) as f32,
            text: "Sign-in URL too long".into(),
            ..Text::default()
        }),
    }
    Page::canvas(flipctl_app::picture(&surface), texts).id("sign-in")
}

/// The fifth soft key says what it would do on the selected row, or nothing.
fn buttons_for(s: &view::Screen, selected: usize) -> [&'static str; 5] {
    let action = if s.qr.is_some() || s.log.is_some() {
        ""
    } else if s.link_at(selected).is_some() {
        "Open"
    } else if s.switch_enabled && s.setting_at(selected).is_some() {
        "Toggle"
    } else if s.switch_enabled && s.action_at(selected).is_some() {
        "Select"
    } else {
        ""
    };
    ["Close", "", "", "", action]
}

impl App for Tailscale {
    fn page(&self) -> Page {
        page_for(&self.screen(), self.menu)
    }

    fn buttons(&self) -> [&str; 5] {
        buttons_for(&self.screen(), self.selected.get()[slot(self.menu)])
    }

    fn key(&mut self, key: Key, ui: &mut Ui) -> bool {
        let screen = self.screen();
        // Back goes up a page; from the main menu flipctl sends the app away.
        if key == Key::Back {
            return match self.menu.parent() {
                Some(up) => {
                    self.remember(ui.selected());
                    self.menu = up;
                    true
                }
                None => false,
            };
        }
        // A QR code or a log: flipctl scrolls a log with Up/Down; nothing else here.
        if screen.qr.is_some() || screen.log.is_some() {
            return false;
        }
        let rows = screen.rows.len().max(1);
        let row = ui.selected().min(rows - 1);
        match key {
            // Up/Down wrap, as flipctl's menu does, and are tracked for the soft keys.
            Key::Up | Key::Down => {
                let by = if key == Key::Down { 1 } else { rows - 1 };
                ui.select((row + by) % rows);
            }
            Key::Ok | Key::Right | Key::Run if screen.link_at(row).is_some() => {
                self.remember(row);
                self.open(screen.link_at(row).unwrap());
                return true;
            }
            Key::Ok | Key::Run if screen.action_at(row).is_some() => self.act(screen.action_at(row).unwrap()),
            Key::Ok | Key::Left | Key::Right | Key::Run => {
                if let Some(setting) = screen.setting_at(row) {
                    self.controller.toggle_setting(setting);
                }
            }
            _ => return false,
        }
        self.remember(ui.selected());
        true
    }

    fn close(&mut self) {
        self.controller.set_active(false);
    }
}

flipctl_app::main!(Tailscale::from_env());

#[cfg(test)]
mod tests {
    //! The page as the panel gets it (256x144 grey, flipctl's software renderer),
    //! for representative states. With TSFLIPPER_RENDER=<dir> the frames are also
    //! written there as PNGs.

    use super::*;
    use flipctl_app::{Status, theme};
    use tsflipper_core::{BackendState, Failure, FailureKind, Phase, Setting, Values, ViewState};

    struct Fixed(view::Screen, Menu);

    impl App for Fixed {
        fn page(&self) -> Page {
            page_for(&self.0, self.1)
        }
        fn buttons(&self) -> [&str; 5] {
            buttons_for(&self.0, 0)
        }
    }

    fn shot(name: &str, state: ViewState) -> Vec<u8> {
        shot_menu(name, state, Menu::Main)
    }

    fn shot_menu(name: &str, state: ViewState, which: Menu) -> Vec<u8> {
        let frame = flipctl_pages::shot(Fixed(view::menu(&state, which), which), Status::default());
        if let Some(dir) = std::env::var_os("TSFLIPPER_RENDER") {
            flipctl_app::render::save(&std::path::Path::new(&dir).join(format!("{name}.png")), &frame);
        }
        frame
    }

    fn states() -> Vec<(&'static str, ViewState)> {
        let on = |b| ViewState { settings: Some(Values::new(true, true, false)), backend: Some(b), ..Default::default() };
        vec![
            ("loading", ViewState::default()),
            ("running", on(BackendState::Running)),
            ("starting", on(BackendState::Starting)),
            ("needs-login", on(BackendState::NeedsLogin)),
            (
                "stopped",
                ViewState {
                    settings: Some(Values::new(false, true, false)),
                    backend: Some(BackendState::Stopped),
                    ..Default::default()
                },
            ),
            ("turning-off", ViewState { phase: Phase::Writing(Setting::WantRunning, false), ..on(BackendState::Running) }),
            ("saving", ViewState { phase: Phase::Writing(Setting::RouteAll, true), ..on(BackendState::Running) }),
            (
                "denied",
                ViewState {
                    write_error: Some(Failure::new(FailureKind::PermissionDenied, "403")),
                    ..on(BackendState::Running)
                },
            ),
            (
                "unconfirmed",
                ViewState {
                    unconfirmed: true,
                    read_error: Some(Failure::new(FailureKind::SocketUnavailable, "gone")),
                    ..on(BackendState::Running)
                },
            ),
            ("unknown-state", on(BackendState::Other("NeedsMachineAuth".into()))),
        ]
    }

    #[test]
    fn every_state_renders_in_tokens_only() {
        let allowed: Vec<u8> = theme::ALL_COLORS.iter().map(|(_, _, r, ..)| *r).collect();
        let bar = usize::from(theme::PANEL_W) * 14; // the status bar's icons are sprites
        for (name, state) in states() {
            let frame = shot(name, state);
            assert_eq!(frame.len(), usize::from(theme::PANEL_W) * usize::from(theme::PANEL_H));
            let off = frame[bar..].iter().filter(|px| !allowed.contains(px)).count();
            assert_eq!(off, 0, "{name}: {off} pixels outside the token palette");
            assert!(frame[bar..].iter().any(|px| *px != frame[bar]), "{name}: blank page");
        }
    }

    #[test]
    fn submenus_render() {
        let v = ViewState {
            settings: Some(Values::new(true, true, false).with(Setting::ExitNodeAllowLanAccess, true)),
            backend: Some(BackendState::Running),
            ..Default::default()
        };
        let settings = shot_menu("menu-settings", v.clone(), Menu::Settings);
        let exit = shot_menu("menu-exit-node", v.clone(), Menu::ExitNode);
        let advertised = v.clone().settings.unwrap().with(Setting::AdvertiseExitNode, true);
        let pending = ViewState { settings: Some(advertised.clone()), exit_node_approved: Some(false), ..v.clone() };
        let pending_shot = shot_menu("menu-exit-node-pending", pending.clone(), Menu::ExitNode);
        let forwarding = ViewState { forwarding_warning: Some("IP forwarding is disabled".into()), ..pending };
        shot_menu("menu-exit-node-forwarding", forwarding, Menu::ExitNode);
        let approved = ViewState { settings: Some(advertised), exit_node_approved: Some(true), ..v.clone() };
        let on_shot = shot_menu("menu-exit-node-on", approved, Menu::ExitNode);
        assert!(pending_shot != on_shot && pending_shot != exit);
        let main = shot("menu-main", v);
        assert!(settings != main && exit != main && settings != exit);
    }

    #[test]
    fn sign_in_qr_renders() {
        let v = ViewState {
            settings: Some(Values::new(true, true, false)),
            backend: Some(BackendState::NeedsLogin),
            auth_url: Some("https://login.tailscale.com/a/1a2b3c4d5e6f7a".into()),
            ..Default::default()
        };
        let frame = shot_menu("sign-in-qr", v.clone(), Menu::SignIn);
        // A QR code has plenty of black modules on the left half.
        let w = usize::from(theme::PANEL_W);
        let black = frame.chunks(w).skip(20).take(90).map(|row| row[..120].iter().filter(|p| **p == 0).count()).sum::<usize>();
        assert!(black > 1500, "QR not drawn: {black} black pixels");
        let menu_page = shot_menu("sign-in-waiting", ViewState { auth_url: None, signing_in: true, ..v }, Menu::SignIn);
        assert_ne!(frame, menu_page);
    }

    #[test]
    fn setup_pages_render() {
        use tsflipper_core::setup::Step;
        use tsflipper_core::{SetupPhase, SetupState};
        let base = ViewState {
            read_error: Some(Failure::new(FailureKind::SocketUnavailable, "no socket")),
            ..Default::default()
        };
        shot("setup-needed", base.clone());
        let steps = vec![
            Step::AddRepository { codename: "trixie".into() },
            Step::Install,
            Step::StartService,
            Step::SetOperator { user: "user".into() },
        ];
        let ready = ViewState { setup: SetupState { phase: SetupPhase::Ready, steps: steps.clone(), ..Default::default() }, ..base.clone() };
        shot_menu("setup-ready", ready, Menu::Setup);
        let terminal = ViewState {
            setup: SetupState {
                phase: SetupPhase::NeedsTerminal,
                manual: tsflipper_core::setup::manual_commands(&steps),
                error: Some("a password is required".into()),
                ..Default::default()
            },
            ..base
        };
        shot_menu("setup-needs-terminal", terminal, Menu::Setup);
    }

    #[test]
    fn log_width_comes_from_flipctls_layout() {
        // At the pinned flipctl: margin 8, scrollbar at 253.
        assert_eq!(LOG_LINE_WIDTH, 242);
    }

    #[test]
    fn log_lines_fit_the_panel_and_lose_nothing() {
        let long = "$ curl -fsSL https://pkgs.tailscale.com/stable/debian/trixie.noarmor.gpg | sudo tee /usr/share/keyrings/tailscale-archive-keyring.gpg >/dev/null";
        let lines = log_lines(&[long.to_string(), String::new(), "short".into()]);
        assert!(lines.len() > 3, "{lines:?}");
        for line in &lines {
            assert!(flipctl_app::font::tw(line) <= LOG_LINE_WIDTH, "{line:?} is {} px", flipctl_app::font::tw(line));
        }
        // Every line but the last of the command uses most of the width.
        let n = lines.len();
        for line in &lines[..n - 3] {
            assert!(flipctl_app::font::tw(line) * 4 >= LOG_LINE_WIDTH * 3, "{line:?} wrapped early");
        }
        let text: String = lines[..n - 2].concat();
        assert_eq!(text.replace(' ', ""), long.replace(' ', ""), "every character kept");
        assert_eq!(&lines[n - 2..], ["", "short"]);

        // Prose breaks at a space when that keeps the line well filled.
        let prose = log_lines(&["Cannot run sudo here: a password is required to set up Tailscale".into()]);
        assert!(prose.len() == 2 && !prose[1].starts_with(' '), "{prose:?}");
        assert!(prose[0].ends_with(|c: char| c.is_alphanumeric() || c == ':'), "broke mid-word: {prose:?}");
    }

    #[test]
    fn states_draw_differently() {
        let frames: Vec<_> = states().into_iter().map(|(n, s)| (n, shot(n, s))).collect();
        for (i, (a, fa)) in frames.iter().enumerate() {
            for (b, fb) in &frames[i + 1..] {
                assert_ne!(fa, fb, "{a} and {b} look the same");
            }
        }
    }
}

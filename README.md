# tsflipper: Flipper One Tailscale app (prototype)

A Rust/Slint app for the Flipper One that shows tailscaled's backend status and
switches a few of its preferences. It talks to the local tailscaled LocalAPI
through a client generated from TypeSpec, over the daemon's Unix socket.

| Page      | Rows                                                                                                                                             |
| --------- | ------------------------------------------------------------------------------------------------------------------------------------------------ |
| Main      | **Run Tailscale** (`WantRunning`), Status, Sign in > (when signed out), Settings >                                                               |
| Settings  | **Tailscale DNS** (`CorpDNS`), **Tailnet subnets** (`RouteAll`), Exit node >, Log out >                                                          |
| Exit node | **Run as exit node** (`AdvertiseRoutes`: Off / Pending / On), Enable IP forwarding > (when needed), **Local network** (`ExitNodeAllowLANAccess`) |
| Sign in   | a **QR code** of tailscaled's sign-in URL, to scan with a phone                                                                                  |
| Set up    | one-time install of tailscaled and operator access, when needed                                                                                  |

Choosing an exit node _to use_ stays with the `tailscale` CLI.

**Run as exit node** offers this device to the tailnet as an exit node:

- **The change:** it adds `0.0.0.0/0` and `::/0` to the advertised routes, keeping any subnet routes. The list is re-read right before each write, as `tailscale set` does.
- **Pending:** until the tailnet's admin approves it (`Status.Self.ExitNodeOption`), the switch reads **Pending** with "Waiting for admin approval" underneath.
- **On:** once approved, it reads **On** with "Others can route through it".
- **IP forwarding:** if tailscaled says forwarding is off (`GET /check-ip-forwarding`), an **Enable IP forwarding** row leads to Set up.

### On a device: install and sign in

The app is a controller for the **system** tailscaled, so it never runs the
daemon itself.

- **Set up**, when tailscaled is unreachable or this user isn't its operator. Opening it plans only the missing steps, and choosing **Set up now** runs them through `sudo -n`, as flipctl installs an app's apt dependencies:
  1. add Tailscale's apt repository (their documented method; Debian doesn't package Tailscale), with the signing key vendored and pinned in `crates/tsflipper-core/assets/`;
  2. `apt-get install tailscale`, whose package installs and starts `tailscaled.service`;
  3. `systemctl enable --now tailscaled` when it's installed but stopped;
  4. `tailscale set --operator=<user>`;
  5. only for running as an exit node with forwarding off: `/etc/sysctl.d/99-tailscale.conf` and `sysctl -p`, as Tailscale's docs say.
- **If sudo needs a password** or is missing, Set up stops before changing anything and shows the same steps as terminal commands.
- **Sign in**, when signed out. It turns WantRunning on if needed and calls `POST /localapi/v0/login-interactive`, then shows the URL tailscaled reports (`Status.AuthURL`) as a QR code. Scan it with a phone and approve the device, and the app sees the node reach Running.
- **Privacy:** the URL is never printed or logged, since whoever opens it first can claim the device.

Everything (code generation, builds, packaging, tests, previews, tailscaled,
Headscale) runs in Docker. The host needs only **Docker Engine, Compose v2, make
and a browser**. Your user must be able to run `docker` (e.g. be in the `docker`
group; log in again after adding it).

![main](docs/screenshots/preview-main.png)
![settings](docs/screenshots/preview-settings.png)
![signed out](docs/screenshots/preview-signed-out.png)
![sign in](docs/screenshots/preview-sign-in-qr.png)
![exit node pending](docs/screenshots/preview-exit-node-pending.png)
![set up](docs/screenshots/preview-setup.png)

## Quick start: the app in your browser

```sh
cd testing
make preview-fake        # first run builds the images (several minutes)
```

Open <http://localhost:6080/vnc.html?autoconnect=1&resize=scale>. That's the
real app on a pseudo device: a 256×144 headless display, driven by a fake
tailscaled.

- **Move:** Up/Down.
- **Toggle:** press `b`, or Return, Left or Right on a switch row.
- **Open a `>` row:** Return, Right or `b`. Backspace goes back.
- **Close:** press `z`; the preview restarts the app.

To try other fake behaviours, run `make preview-fake SCENARIO=deny-writes` (the
command `make scenarios` lists them all). `SCENARIO=needs-login` shows the QR
sign-in; the fake approves it 15 s after the code appears. `SCENARIO=not-operator`
shows Set up. `SCENARIO=exit-node-pending` shows Run as exit node going from
Pending to On (the fake approves after 10 s). Run `make down` when you're done.

**Docker on a remote VM:** forward the preview ports, then open the same URLs
locally:

```sh
ssh -N -L 6080:127.0.0.1:6080 -L 6081:127.0.0.1:6081 -L 6082:127.0.0.1:6082 -L 6083:127.0.0.1:6083 user@vm
```

## Layout

The root holds the app; `testing/` holds everything that tests or emulates it.

| Path                                       | What                                                                                                                                                                                                                                       |
| ------------------------------------------ | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------ |
| `contract/`                                | **App.** Self-contained TypeSpec project (`main.tsp`, `models/`, `routes/`) for `GET /status`, `GET /prefs`, `PATCH /prefs`. It has its own Dockerfile and Makefile, and its output `openapi/tailscale-localapi.openapi.yaml` is committed |
| `crates/tailscale-localapi`                | **App.** The client crate. `Cargo.toml` is hand-written; only `src/lib.rs` is generated, by its own Makefile and `codegen/` image                                                                                                          |
| `crates/tsflipper-core`                    | **App.** Unix-socket transport, error classification, controller, view model; behaviour tests in `tests/`                                                                                                                                  |
| `crates/tsflipper-app`                     | **App.** The flipctl/Slint app, its manifest (`app.toml`), icon, `THIRD-PARTY-LICENSES.md`, and `packaging/` with a Makefile that produces the shippable bundle                                                                            |
| `testing/fake-tailscaled`                  | **Support.** Stateful fake LocalAPI server: test fixture and preview backend                                                                                                                                                               |
| `testing/itests`                           | **Support.** Real-daemon tests (unauthenticated, permissions, signed-in smoke)                                                                                                                                                             |
| `testing/docker/`                          | **Support.** Images: Rust toolchain/test/preview, disposable tailscaled, Headscale                                                                                                                                                         |
| `testing/compose.yaml`, `testing/Makefile` | **Support.** Every test and preview workflow                                                                                                                                                                                               |

## Pinned tools

| Tool                                                 | Version                                                           |
| ---------------------------------------------------- | ----------------------------------------------------------------- |
| Rust                                                 | 1.100.0 (`rust:1.100.0-slim-trixie`, by digest)                   |
| TypeSpec compiler / http / openapi3                  | 1.18.0 (`contract/package-lock.json`, Node 24.22.3 by digest)     |
| Progenitor (`cargo-progenitor`, `progenitor-client`) | 0.17.0; rustfmt from `nightly-2026-11-20` for its formatter       |
| reqwest                                              | 0.13.5 (`ClientBuilder::unix_socket`)                             |
| Slint / flipctl-app / flipctl bundler                | 1.17.1 / `flipperdevices/flipctl-slint@5e62125`                   |
| appimagetool / AppImage runtime                      | 1.9.1 / type2-runtime 20251108 (sha256 in `packaging/tools.lock`) |
| cargo-about                                          | 0.9.3                                                             |
| qrcodegen                                            | 1.8.0 (pure Rust, no dependencies)                                |
| tailscale / tailscaled                               | v1.104.7 (`tailscale/tailscale`, by digest)                       |
| Headscale                                            | 0.29.7 (by digest)                                                |
| Preview                                              | Debian trixie 2026-11-23: sway, wayvnc, noVNC/websockify          |

All Rust crates are locked in `Cargo.lock`; all images are pinned by digest.

## App: contract, client, package

Each step lives in its own folder, has its own Makefile, and runs in its own
Docker image, writing files as your user. `cd` into the folder and run `make`.

```sh
# in contract/
make             # TypeSpec -> openapi/tailscale-localapi.openapi.yaml
make check       # fail if the OpenAPI is stale
make lock        # refresh package-lock.json

# in crates/tailscale-localapi/
make             # OpenAPI -> src/lib.rs
make check       # fail if src/lib.rs is stale

# in crates/tsflipper-app/
make package     # -> dist/tailscale-aarch64.fap.AppImage
make check       # list the bundle, assert its shape
make licenses    # regenerate THIRD-PARTY-LICENSES.md after dependency changes
```

The root `Makefile` is optional glue: `make` / `make check` run the two codegen
steps in order.

**Contract → client.** These are two isolated steps, and the only handoff
between them is the committed OpenAPI file.

- **The contract image** (`contract/Dockerfile`) is Node and TypeSpec only, built from `contract/` alone. Every `.tsp` file shares one namespace, so schema names, and therefore Rust type names, don't depend on the file layout.
- **The client image** (`crates/tailscale-localapi/codegen/`) is Rust and Progenitor only. It gets `contract/openapi/` mounted read-only, and it replaces only `src/lib.rs`.
- **Network:** neither step has network access.

The client takes its transport by injection:

```rust
// crates/tsflipper-core/src/transport.rs
let http = reqwest::Client::builder().unix_socket(socket).build()?;
let client = tailscale_localapi::Client::new_with_client("http://local-tailscaled.sock", http);
```

The app, the fake-server tests and the real-daemon tests all build their client
with `tsflipper_core::transport::connect`. The base URL's host is a
placeholder, but a required one: tailscaled rejects every other Host header.

**Why OpenAPI 3.0:** Progenitor 0.17 accepts only 3.0.x. Its 3.1 support
([progenitor#1268](https://github.com/oxidecomputer/progenitor/issues/1268)) is
blocked on its `openapiv3` parser. The TypeSpec is version-neutral and emits
real 3.0, so nothing is downgraded by hand. To move to 3.1 later, change
`openapi-versions` in `contract/tspconfig.yaml`, pick a generator that reads 3.1
and accepts an injected reqwest 0.13 client, and re-run the tests.

**Packaging** (`crates/tsflipper-app/packaging/`) follows flipctl's own pipeline
(`tools/appimage` and `docs/apps.md` at `5e62125`).

1. **Licences:** it checks that `THIRD-PARTY-LICENSES.md` matches `Cargo.lock`, using cargo-about with `--fail` against an accepted-licence list.
2. **Build:** the app is built natively on an aarch64 host, and cross-built with Debian's aarch64 gcc anywhere else, as flipctl's `ci/cross.Dockerfile` does.
3. **Link check:** the binary must link only `libc`, `libm` and `libgcc_s`, and its glibc symbols must be no newer than the device's trixie (2.41). Today's build needs at most `GLIBC_2.39`.
4. **Stage:** the AppDir is laid out by flipctl's **unmodified** `bundle.py` and `AppRun.in`, which are fetched at the pinned commit. That produces:
   - an `AppRun`;
   - a derived `app.toml` with `wayland = "./AppRun"`;
   - the icon and a `.desktop` file;
   - `usr/bin/tsflipper-app`;
   - the licences, including the panel fonts' own licences.
5. **Pack:** pinned appimagetool packs it with zstd behind the aarch64 type-2 runtime, as `tailscale-aarch64.fap.AppImage` (about 7.6 MB). The build is reproducible: two builds give the same SHA-256 (`SOURCE_DATE_EPOCH` is the commit time, or `Cargo.lock`'s mtime outside git).

**Installing on a device (not verified, no hardware here).** Copy the bundle to
`/home/user/Apps/` on the Flipper; flipctl lists it as **Tailscale**. The device
also needs:

- tailscaled installed and running, with its socket at `/var/run/tailscale/tailscaled.sock`;
- the flipctl session's user set as operator, so the switch can write: `sudo tailscale set --operator=<that user>`. Logging in stays outside the app: `sudo tailscale up`.

**Licence:** the source is MIT (`LICENSE`). The shipped binary is GPL-3.0-only
because it links Slint, as every flipctl app does; `THIRD-PARTY-LICENSES.md`
travels inside the bundle.

## Testing: pseudo device, fake and real daemons

Everything runs from `testing/`:

| Command                             | What                                                                                                      |
| ----------------------------------- | --------------------------------------------------------------------------------------------------------- |
| `make test`                         | fake-socket tests: `cargo test` with in-process fake daemons                                              |
| `make itest`                        | real tailscaled, never logged in: reads, writes, permissions                                              |
| `make smoke`                        | signed-in smoke test, then the QR sign-in end to end, against a fresh Headscale                           |
| `make setup-test`                   | the app's one-time setup on a fresh Debian, from Tailscale's real apt repository (needs internet)         |
| `make all`                          | all four                                                                                                  |
| `make preview-fake [SCENARIO=…]`    | app + fake daemon: <http://localhost:6080/vnc.html?autoconnect=1&resize=scale>                            |
| `make preview-package [SCENARIO=…]` | the **packaged** `.fap.AppImage`, run as flipctl runs it: `:6083`                                         |
| `make preview-real`                 | app + disposable real tailscaled (signed out): `:6081`                                                    |
| `make preview-signed-in`            | app + Headscale-enrolled node (Running): `:6082`                                                          |
| `make screenshot PREVIEW=fake`      | PNG of a running preview (`fake`, `real`, `signed-in`, `package`)                                         |
| `make build`                        | build every image                                                                                         |
| `make cargo ARGS="update -w"`       | cargo with the source writable, as your user (set `HOST_UID`/`HOST_GID` if not 1000)                      |
| `make down` / `make clean`          | stop everything / also delete all state (sockets, keys, caches; Headscale's database is in memory anyway) |

### Fake-socket tests (`make test`)

Each test starts its own fake daemon on a socket in a temporary directory,
removed on drop, and talks to it through the generated client. The tests cover:

- the initial load;
- the switches staying disabled until prefs are known;
- toggling off and on, with read-back;
- each setting changing alone: exactly its own `{Field, FieldSet}` pair, nothing else moved;
- WantRunning on with Starting or NeedsLogin;
- 403 writes, socket EACCES, a missing socket, a daemon exit and restart, and dropped or malformed replies;
- a write applied before its response is lost;
- write timeouts;
- a failed reconciliation followed by recovery;
- one write at a time, across all settings;
- an unconfirmed write locking every switch until it is reconciled;
- a delayed poll racing a toggle;
- run as exit node: exactly the two exit routes written, Pending until approved then On, subnet routes kept (including ones the CLI added meanwhile), and the IP-forwarding setup step offered;
- sign in: WantRunning turned on only when off, the URL shown as a QR code, completion once approved, a refused login;
- log out;
- setup offered to a non-operator, and stopping with terminal commands when sudo isn't usable;
- that unrelated prefs are preserved.

The suite also includes panel-exact render tests for each screen state and each
menu.

### Real-daemon tests (`make itest`)

These run against a disposable tailscaled (userspace networking, `--state=mem:`,
no `/dev/net/tun`, no privileges), on a network with no route out. The test
container has no network at all; its only way in is the shared socket. The
runner drops to a separate identity for each suite:

| Identity                                     | Expectation (verified)                                                                                                                          |
| -------------------------------------------- | ----------------------------------------------------------------------------------------------------------------------------------------------- |
| uid 10001 `flipper`, the operator            | reads; WantRunning, CorpDNS, RouteAll and ExitNodeAllowLANAccess writes with read-back, each changing only its own field; controller round trip |
| uid 10002, in the socket group, not operator | reads work; every `PATCH` gets **403**                                                                                                          |
| uid 10003, outside the socket group          | **EACCES** at the socket                                                                                                                        |

Observed with v1.104.7: a fresh daemon reports `NeedsLogin` with
`WantRunning=false`. Toggling WantRunning either way before login leaves it in
`NeedsLogin` (never `Stopped`). Turning it on makes the daemon try to reach
`controlplane.tailscale.com`, which the isolated network blocks.

### Signed-in smoke test (`make smoke`)

This needs no real tailnet. It runs:

- **`headscale`:** a disposable Headscale control server;
- **`headscale-enroll`:** a one-shot job that creates a user and one single-use, 15-minute pre-auth key per node;
- **`ts-node` and `ts-peer`:** two userspace tailscaled nodes;
- **`smoke`:** the test runner.

Each key reaches its node through a volume as a 0600 file, used with
`tailscale up --auth-key=file:`. Keys are never printed, never in an image,
never in source.

The test checks that:

- the node reaches Running;
- the controller reads that state;
- toggling off gives `WantRunning=false` and `Stopped`;
- toggling on restores Running within 60 s;
- run as exit node shows Pending, the admin (the `login-phone` helper running `headscale nodes approve-routes`) approves it, the app sees it approved, and turning it off removes it;
- `tailscale ping tsflipper-peer` gets a pong. This is a disco ping over the tailnet. It works with userspace networking, where ordinary sockets in a container are _not_ routed through Tailscale.

Then the sign-in test:

1. A third node, `ts-login`, starts signed out and is pointed at Headscale with LocalAPI `POST /start`, which is what `tailscale login --login-server` does first.
2. The app's controller signs it in and gets the URL it would show as a QR code.
3. The `login-phone` service plays the phone: it approves that URL with `headscale auth register`.
4. The test checks that the node reaches Running, then logs out.

Each `make smoke` recreates Headscale and the nodes, so names never collide with an earlier run's.

### Setup test (`make setup-test`)

The app's real setup code, run on a fresh Debian trixie with passwordless sudo and
a `user` account, like a device:

1. The probe finds nothing installed, and the plan is: add repository, install, set operator.
2. The repository and install steps run. The test checks the vendored key landed where apt trusts it, and that `tailscale` installed from `pkgs.tailscale.com`.
3. The test starts tailscaled itself, since a container has no systemd.
4. A write gets a 403 until the operator step runs; afterwards the app's user can write, and the plan is empty.

Everything stays on an internal Compose network. Headscale's embedded DERP
serves plain HTTP there, so the test nodes set the test-only knob
`TS_DEBUG_USE_DERP_HTTP=1`. Set `TSFLIPPER_PEER=` (empty) to skip the peer
check; skipped checks print `SKIPPED <check>: <reason>`.

**Real tailnet (optional, not verified here):** use a dedicated test node. Put an
auth key (ephemeral, pre-approved and tagged is best) in a file outside this
repository with `chmod 600`. Choose a peer your ACLs let that node reach, or
leave `TSFLIPPER_PEER` empty to skip that check.

```sh
TS_AUTHKEY_FILE=$HOME/tsflipper-secrets/ts_authkey TSFLIPPER_PEER=<peer-name-or-100.x> make smoke-tailnet
```

### Previews

Every preview runs the app as an unprivileged user on headless sway, configured
like flipctl's own compositor: one 256×144 output, no borders, no cursor, no
Xwayland. wayvnc exports the display and noVNC serves it to the browser. Ports
bind to `127.0.0.1` by default (`PREVIEW_BIND` overrides).

`preview-package` runs the actual bundle with `FLIPCTL_HOSTED=1` and
AppImage extract-and-run, which is how flipctl starts apps on a device without
FUSE.

Keys, as flipctl delivers the panel's buttons:

| Key            | Device button                    | Action                                                              |
| -------------- | -------------------------------- | ------------------------------------------------------------------- |
| Up / Down      | D-pad                            | move the cursor                                                     |
| `b`            | 5th soft key ("Toggle" / "Open") | flip the selected switch, or open the selected `>` row              |
| Return / Right | Ok / D-pad                       | flip a switch, or open a `>` row                                    |
| Left           | D-pad                            | flip a switch                                                       |
| Backspace      | Back                             | up one menu; from the main menu, background (no-op outside flipctl) |
| `z` / Escape   | 1st soft key ("Close")           | quit (the preview restarts the app)                                 |

Fake scenarios (`make scenarios`): `running`, `stopped`, `needs-login`,
`slow-start`, `stuck-starting`, `deny-writes`, `write-drops`, `write-timeout`,
`slow-reads`, `malformed-status`, `unknown-state`, `exit-node`, `exit-node-pending`,
`no-forwarding`, `not-operator` and `flaky`.

## How it works

**Contract.** The TypeSpec defines:

- `Status`: BackendState, Version, AuthURL, Self (with ExitNodeOption), TailscaleIPs, Health;
- `Prefs`: WantRunning, CorpDNS, RouteAll, ExitNodeAllowLANAccess, AdvertiseRoutes, OperatorUser;
- `MaskedPrefs`: each of the four bools with its `…Set` flag, and AdvertiseRoutes with AdvertiseRoutesSet;
- `POST /login-interactive` and `POST /logout`, both answered with 204;
- `GET /check-ip-forwarding`.

These were checked against `ipn/prefs.go`, `ipn/ipnstate/ipnstate.go` and
`ipn/localapi/localapi.go` at v1.104.7.

- **Nulls:** slices and pointers are nullable, because Go encodes nil as `null`, which a signed-out daemon sends.
- **States:** BackendState is a string, not an enum, so a new daemon state still decodes.
- **Writes:** a toggle sends exactly one pair, e.g. `{"CorpDNS": false, "CorpDNSSet": true}`, or for the exit node `{"AdvertiseRoutes": [...], "AdvertiseRoutesSet": true}`. The fake rejects anything else, and the real tests compare the whole prefs JSON before and after each change.
- **Settings table:** `crates/tsflipper-core/src/settings.rs` describes each switch (JSON field, label, mask), so another bool preference is a contract field plus one table entry.

**Socket permissions.** tailscaled creates its socket as 0666 and relies on
SO_PEERCRED. The test daemons' entrypoint narrows it to `root:flipper 0660`
inside a `0750` directory. No socket is world-writable.

Writes need root, the daemon's own uid, or the operator. The operator is set
with `tailscale set --operator=flipper`. The daemon resolves that _name_ through
its own `/etc/passwd`, so its image has a `flipper` user with uid 10001,
matching the app's. SO_PEERCRED works across the containers because they share
a kernel and use no user namespaces; the permission table above shows it.

**Controller** (`crates/tsflipper-core/src/controller.rs`). It runs on its own
thread with its own Tokio runtime, so no I/O happens on the Slint thread. Its
rules:

- It reads status and prefs at startup and every 2 s.
- The switches are disabled until prefs are known, and while a write or its read-back is in flight.
- Only one write runs at a time, across all settings, and every write is followed by a read-back.
- If a write's outcome is unknown (timeout, drop or bad reply), every switch stays disabled until a prefs read succeeds. Meanwhile the last known values are shown as "Unconfirmed".
- A failed read keeps the last values, marked "Stale".
- Reads carry sequence numbers. A reply older than the latest write or the latest applied read is discarded.
- Failures are classified as socket unavailable, permission denied (EACCES or 403), timeout, disconnected, malformed, or daemon error.

flipctl-app gives an app no foreground/background signal at this revision, so
the app polls for as long as it runs.

**Why core and app are separate crates.** Cargo declares dependencies per
package, not per target. Keeping core apart means its tests, the fake and the
real-daemon tests never compile Slint, flipctl-app or its build script.

**Flipper conventions** (from flipctl-slint `docs/apps.md` at `5e62125`):

- **Screen:** a 256×144 8-bit grey panel; flipctl's own `Page::menu` widgets and tokens.
- **Keys:** the D-pad arrives as arrows, Ok as Return, Back as Backspace, and the soft keys as `z x c v b`. Escape is Close.
- **Backend:** Wayland with Slint's software renderer.
- **Packaging:** an aarch64 `*.fap.AppImage` with `app.toml` at its root.

## Verification status

Verified here (aarch64 host, Docker 29.1.3, Compose 2.40.3):

- **Code generation:** reproducible. `make check` passes for both steps, and splitting the TypeSpec and moving the client left the OpenAPI and the generated Rust code byte-identical (apart from a new two-line header).
- **Fake suite:** 68 tests pass.
- **Real-daemon suites:** pass, including all three permission identities.
- **Headscale smoke test:** passes, including the direct peer ping. Its skip path reports SKIPPED.
- **QR sign-in end to end:** a real tailscaled and a real control server (Headscale). The URL fits a 3 px-per-module QR code on the panel; Running about 2 s after approval; log out back to NeedsLogin.
- **Setup:** passes on a fresh Debian against Tailscale's real apt repository (tailscale 1.104.7), including the 403 before the operator step and full control after it.
- **Run as exit node:** round-trips on a real tailscaled, changing only `AdvertiseRoutes`. Through Headscale it is Pending until the routes are approved, approved about 2 s after, and gone again when turned off.
- **All four previews:** launch, render and become healthy. Toggles work through both `wtype` and a raw RFB (VNC) client, with matching daemon writes. Over VNC, the menus open, a Settings switch toggles, and Back returns with the cursor kept. Screenshots are in `docs/screenshots/`.
- **Packaging:** the bundle builds natively on aarch64 and passes the link, glibc, licence and shape checks. Two builds have the same hash. The packaged AppImage runs in `preview-package` exactly as flipctl would start it, and its toggle works.

Not verified:

- **Physical Flipper One:** installing to `~/Apps`, flipctl listing and launching the bundle, on-device keys, focus and backgrounding, and the device's tailscaled socket path. No hardware here.
- **On-device setup:** whether the device's user really has passwordless sudo (flipctl's own installer relies on it), and the systemd step. Containers have no systemd, so the package starting `tailscaled.service` at boot is untested.
- **IP forwarding:** the test daemons use userspace networking, which needs no forwarding, so tailscaled never reported the warning. The forwarding step itself (sysctl on a TUN device) hasn't run.
- **Exit node with Tailscale's hosted service:** approval was tested only through Headscale.
- **Sign in with Tailscale's hosted service and a real phone:** the QR code has only been checked as an image and through Headscale. No phone has scanned one, and Tailscale's own login page wasn't involved.
- **Cross-building from an x86_64 host:** implemented as flipctl does it, but this host is arm64 with no x86 emulation.
- **Real tailnet:** the smoke test against Tailscale's hosted control plane (`testing/compose.tailnet.yaml`). Headscale is not Tailscale SaaS. The secret mount itself was checked with a dummy file.
- **noVNC in a real browser:** the page loads and the WebSocket→VNC handshake completes, but no browser was driven. The first key sent within milliseconds of a VNC connection can be lost while wayvnc's virtual keyboard appears.

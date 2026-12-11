# syntax=docker/dockerfile:1.7
# One toolchain stage shared by every Rust workflow, one build stage, and small
# runtime images for the fake daemon, the integration tests and the preview.
# Everything runs as the unprivileged user flipper (uid/gid 10001).

ARG RUST_IMAGE=rust:1.100.0-slim-trixie@sha256:3b199fd6db7d709274df56565b8f4003f9e30d7bfcff9d53148c86053b7855e2
ARG DEBIAN_IMAGE=debian:trixie-20261123-slim@sha256:8aa5a7bf5a1955bddbe7d74fcdd0b91ab30e74362a8b73af672b0481b35b44a0
ARG TAILSCALE_IMAGE=tailscale/tailscale:v1.104.7@sha256:72c1e19e0aedca96b8533bbb0b4368564410ff20b17e53b804eb6c1f04a31be4

# --- dev: toolchain + GUI build deps; `cargo test` runs here ------------------
FROM ${RUST_IMAGE} AS dev
RUN apt-get update \
 && apt-get install -y --no-install-recommends pkg-config libwayland-dev libxkbcommon-dev git ca-certificates \
 && rm -rf /var/lib/apt/lists/*
RUN groupadd -g 10001 flipper && useradd -u 10001 -g 10001 -m flipper \
 && mkdir -p /cargo /target && chown flipper:flipper /cargo /target
# Registry and git checkouts in /cargo, build output in /target: both are volumes
# (or cache mounts) owned by flipper, so the source can be mounted read-only.
ENV CARGO_HOME=/cargo CARGO_TARGET_DIR=/target PATH=/usr/local/cargo/bin:$PATH
USER flipper
WORKDIR /src

# --- build: release binaries for the runtime images ---------------------------
FROM dev AS build
COPY --chown=flipper:flipper . /src
RUN --mount=type=cache,id=tsflipper-cargo,target=/cargo,uid=10001,gid=10001 \
    --mount=type=cache,id=tsflipper-target,target=/target,uid=10001,gid=10001 \
    set -eu; mkdir -p /home/flipper/out; \
    cargo build --locked --release -p tsflipper-app -p fake-tailscaled; \
    cp /target/release/tsflipper /target/release/fake-tailscaled /home/flipper/out/; \
    # Compiled on its own first: inside $(...) below a compile error would not
    # stop the build, and stale or missing test binaries would ship.
    cargo test --locked --release -p tsflipper-itests --no-run; \
    for exe in $(cargo test --locked --release -p tsflipper-itests --no-run --message-format=json \
                 | grep -o '"executable":"[^"]*"' | cut -d'"' -f4); do \
        name="$(basename "$exe")"; cp "$exe" "/home/flipper/out/itest-${name%-*}"; \
    done; \
    for suite in unauthenticated readonly signed_in sign_in setup; do \
        test -x "/home/flipper/out/itest-$suite" || { echo "missing test binary itest-$suite" >&2; exit 1; }; \
    done; \
    ls -l /home/flipper/out

# --- runtime base ---------------------------------------------------------------
FROM ${DEBIAN_IMAGE} AS runtime
RUN groupadd -g 10001 flipper && useradd -u 10001 -g 10001 -M -d /nonexistent -s /usr/sbin/nologin flipper \
 && groupadd -g 10002 other && useradd -u 10002 -g 10002 -M -d /nonexistent -s /usr/sbin/nologin other

# --- fake: fake-tailscaled for the preview ------------------------------------
FROM runtime AS fake
COPY --from=build /home/flipper/out/fake-tailscaled /usr/local/bin/
# A new socket volume takes this directory's owner and mode.
RUN mkdir -p /run/tailscale && chown flipper:flipper /run/tailscale && chmod 0750 /run/tailscale
USER flipper
ENTRYPOINT ["fake-tailscaled"]

# --- itest: prebuilt real-daemon tests + tailscale CLI, runnable as any uid ---
FROM ${TAILSCALE_IMAGE} AS tailscale
FROM runtime AS itest
COPY --from=tailscale /usr/local/bin/tailscale /usr/local/bin/tailscale
COPY --from=build /home/flipper/out/itest-* /usr/local/bin/
COPY testing/itests/run-itests.sh /usr/local/bin/run-itests
ENV TSFLIPPER_TAILSCALE_CLI=/usr/local/bin/tailscale
# Starts as root only to setpriv into each test identity (see run-itests.sh).
ENTRYPOINT ["run-itests"]

# --- setup-test: a fresh Debian "device" with passwordless sudo, for the app's
# one-time setup against Tailscale's real apt repository ------------------------
FROM runtime AS setup-test
RUN apt-get update \
 && apt-get install -y --no-install-recommends sudo ca-certificates procps \
 && rm -rf /var/lib/apt/lists/* \
 && useradd -m -u 1000 -s /bin/sh user \
 && echo 'user ALL=(ALL) NOPASSWD: ALL' > /etc/sudoers.d/user && chmod 0440 /etc/sudoers.d/user
COPY --from=build /home/flipper/out/itest-setup /usr/local/bin/
USER user
ENV USER=user TSFLIPPER_SETUP_TEST=1
ENTRYPOINT ["/usr/local/bin/itest-setup", "--test-threads=1", "--nocapture"]

# --- preview: the app on headless sway, exported by wayvnc and noVNC ----------
FROM runtime AS preview
RUN apt-get update \
 && apt-get install -y --no-install-recommends \
      sway wayvnc novnc python3-websockify grim wtype libwayland-client0 libxkbcommon0 procps \
 && rm -rf /var/lib/apt/lists/*
COPY --from=build /home/flipper/out/tsflipper /usr/local/bin/tsflipper
COPY testing/docker/preview/ /opt/preview/
USER flipper
ENV XDG_RUNTIME_DIR=/tmp/xdg SWAYSOCK=/tmp/xdg/sway-ipc.sock WAYLAND_DISPLAY=wayland-1 HOME=/tmp \
    TAILSCALE_SOCKET=/run/tailscale/tailscaled.sock
EXPOSE 6080
HEALTHCHECK --interval=2s --timeout=3s --start-period=20s --retries=10 CMD ["/opt/preview/healthcheck.sh"]
ENTRYPOINT ["/opt/preview/start.sh"]

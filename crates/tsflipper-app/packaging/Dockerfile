# Builds and packs the Tailscale app as a flipctl bundle,
# tailscale-aarch64.fap.AppImage. The build context is this folder; the workspace
# is mounted read-only at run time (see ../Makefile).
#
# On an aarch64 builder the app is built natively. On any other builder it is
# cross-built for aarch64-unknown-linux-gnu with Debian's cross gcc, as flipctl's
# ci/cross.Dockerfile does: nothing links a C library except libc.
ARG RUST_IMAGE=rust:1.100.0-slim-trixie@sha256:3b199fd6db7d709274df56565b8f4003f9e30d7bfcff9d53148c86053b7855e2
FROM ${RUST_IMAGE}

RUN apt-get update \
 && apt-get install -y --no-install-recommends \
      python3 desktop-file-utils file squashfs-tools binutils curl ca-certificates git \
 && if [ "$(dpkg --print-architecture)" != arm64 ]; then \
      apt-get install -y --no-install-recommends gcc-aarch64-linux-gnu libc6-dev-arm64-cross binutils-aarch64-linux-gnu \
      && rustup target add aarch64-unknown-linux-gnu; \
    fi \
 && rm -rf /var/lib/apt/lists/*

RUN cargo install --locked cargo-about --version 0.9.3 --features cli --root /opt/cargo-about \
 && rm -rf /usr/local/cargo/registry /usr/local/cargo/git

# flipctl's own bundler (bundle.py, AppRun.in) and the fonts' license files, at the
# same commit the app's flipctl-app dependency is pinned to.
ARG FLIPCTL_REV=5e621252533ee43eed74b6d08719195bdc2b5473
RUN git init -q /opt/flipctl \
 && git -C /opt/flipctl remote add origin https://github.com/flipperdevices/flipctl-slint.git \
 && git -C /opt/flipctl sparse-checkout set tools/appimage third_party/flipctl-fonts \
 && git -C /opt/flipctl fetch -q --depth 1 --filter=blob:none origin "$FLIPCTL_REV" \
 && git -C /opt/flipctl checkout -q FETCH_HEAD \
 && test "$(git -C /opt/flipctl rev-parse HEAD)" = "$FLIPCTL_REV" \
 && rm -rf /opt/flipctl/.git

# appimagetool for this builder and the aarch64 runtime, checked against tools.lock.
COPY tools.lock /opt/packaging/tools.lock
RUN set -eu; mkdir -p /opt/packaging/tools; cd /opt/packaging/tools; \
    for name in "appimagetool-$(uname -m)" runtime-aarch64; do \
      line="$(grep "^$name " /opt/packaging/tools.lock)"; \
      url="$(echo "$line" | cut -d' ' -f2)"; sum="$(echo "$line" | cut -d' ' -f3)"; \
      curl -fsSL -o "$name" "$url"; echo "$sum  $name" | sha256sum -c --quiet; chmod 755 "$name"; \
    done; \
    ln -s "appimagetool-$(uname -m)" appimagetool

COPY about.toml about.hbs package.sh /opt/packaging/
# Caches are volumes; a new volume takes this mode, so any --user can write them.
RUN mkdir -p /cache/cargo /cache/target && chmod 1777 /cache/cargo /cache/target
ENV PATH=/opt/cargo-about/bin:/opt/packaging/tools:$PATH CARGO_HOME=/cache/cargo CARGO_TARGET_DIR=/cache/target HOME=/tmp
ENTRYPOINT ["/opt/packaging/package.sh"]
CMD ["package"]

#!/bin/sh
# Runs in the packager image. Mounts: the workspace at /src (read-only), this app
# crate at /app (written: dist/, THIRD-PARTY-LICENSES.md).
#   package    build, check and pack dist/tailscale-aarch64.fap.AppImage
#   licenses   regenerate THIRD-PARTY-LICENSES.md from Cargo.lock
#   check      list the packed bundle and assert its shape
set -eu
mode="${1:-package}"
app_id=tailscale                                  # bundle name, app.toml and icon names
program=tsflipper-app                             # crate name; bundle.py's usr/bin/<program>
bundle="$app_id-aarch64.fap.AppImage"
target=aarch64-unknown-linux-gnu
tools=/opt/packaging/tools
flipctl=/opt/flipctl
work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT
say() { echo "== $*"; }

licenses() { # $1: output file
  (cd /src && cargo about generate --fail --manifest-path crates/tsflipper-app/Cargo.toml \
     -c /opt/packaging/about.toml /opt/packaging/about.hbs -o "$1")
}

check_bundle() { # $1: AppImage
  offset="$(stat -c %s "$tools/runtime-aarch64")"
  listing="$(unsquashfs -o "$offset" -d "" -ll "$1")"
  printf '%s\n' "$listing" | sed 's/^/  /'
  for want in AppRun app.toml "$app_id.png" "$app_id.desktop" "usr/bin/$program" \
              "usr/share/doc/$program/THIRD-PARTY-LICENSES.md" "usr/share/doc/$program/LICENSE"; do
    printf '%s\n' "$listing" | grep -qE " /$want\$" || { echo "bundle: missing $want" >&2; exit 1; }
  done
  unsquashfs -o "$offset" -cat "$1" app.toml | sed 's/^/  app.toml: /'
  say "bundle shape ok"
}

case "$mode" in
  licenses)
    licenses /app/THIRD-PARTY-LICENSES.md
    say "wrote THIRD-PARTY-LICENSES.md"
    exit 0 ;;
  check)
    check_bundle "/app/dist/$bundle"
    exit 0 ;;
  package) ;;
  *) echo "usage: package | licenses | check" >&2; exit 2 ;;
esac

say "licenses are current"
licenses "$work/THIRD-PARTY-LICENSES.md"
diff -q /app/THIRD-PARTY-LICENSES.md "$work/THIRD-PARTY-LICENSES.md" >/dev/null \
  || { echo "THIRD-PARTY-LICENSES.md is stale (dependencies changed): run make licenses" >&2; exit 1; }

if [ "$(uname -m)" = aarch64 ]; then
  say "building $program (native aarch64)"
  (cd /src && cargo build --locked --release -p "$program")
  bin="$CARGO_TARGET_DIR/release/tsflipper"; readelf=readelf
else
  say "cross-building $program for $target"
  (cd /src && CARGO_TARGET_AARCH64_UNKNOWN_LINUX_GNU_LINKER=aarch64-linux-gnu-gcc \
     cargo build --locked --release -p "$program" --target "$target")
  bin="$CARGO_TARGET_DIR/$target/release/tsflipper"; readelf=aarch64-linux-gnu-readelf
fi

say "link surface: libc, libm, libgcc_s only (flipctl docs/apps.md)"
needed="$($readelf -d "$bin" | awk '/NEEDED/ { gsub(/[][]/, "", $5); print $5 }' | sort | tr '\n' ' ')"
[ "$needed" = "libc.so.6 libgcc_s.so.1 libm.so.6 " ] || { echo "links more than libc/libm/libgcc_s: $needed" >&2; exit 1; }
glibc="$($readelf -V "$bin" | grep -o 'GLIBC_[0-9.]*' | sort -uV | tail -1)"
echo "  NEEDED: $needed; newest symbol: $glibc (the device runs Debian trixie, glibc 2.41)"
[ "$(printf '%s\nGLIBC_2.41\n' "$glibc" | sort -V | tail -1)" = GLIBC_2.41 ] \
  || { echo "needs $glibc, newer than the device's 2.41" >&2; exit 1; }

say "staging the AppDir with flipctl's bundle.py"
mkdir -p "$work/$app_id" "$work/repo/third_party"
cp /app/app.toml /app/icon.png /app/Cargo.toml /app/THIRD-PARTY-LICENSES.md "$work/$app_id/"
cp /src/LICENSE "$work/repo/LICENSE"
ln -s "$flipctl/third_party/flipctl-fonts" "$work/repo/third_party/flipctl-fonts"
python3 -I "$flipctl/tools/appimage/bundle.py" stage "$work/$app_id" "$work/AppDir" \
  --binary "$bin" --version "${VERSION:-0.0.0}" --repo "$work/repo"

say "packing $bundle"
ARCH=aarch64 appimagetool --appimage-extract-and-run -n --comp zstd \
  --mksquashfs-opt -Xcompression-level --mksquashfs-opt 19 \
  --runtime-file "$tools/runtime-aarch64" "$work/AppDir" "$work/$bundle" 2>&1 | grep -v '^$' | sed 's/^/  /'
mkdir -p /app/dist
cp "$work/$bundle" "/app/dist/$bundle"
(cd /app/dist && sha256sum "$bundle" > "$bundle.sha256")
check_bundle "/app/dist/$bundle"
say "$(du -h "/app/dist/$bundle" | cut -f1) dist/$bundle  sha256 $(cut -c1-16 "/app/dist/$bundle.sha256")..."

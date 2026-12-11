#!/bin/sh
# Headless sway (configured like flipctl's own compositor), a 256x144 output,
# wayvnc on loopback, noVNC on :6080, and the app, restarted if it is closed.
set -eu
mkdir -p "$XDG_RUNTIME_DIR" && chmod 700 "$XDG_RUNTIME_DIR"
export WLR_BACKENDS=headless WLR_LIBINPUT_NO_DEVICES=1 WLR_RENDERER=pixman WLR_HEADLESS_OUTPUTS=1

env -u WAYLAND_DISPLAY sway -c /opt/preview/sway.conf >/tmp/sway.log 2>&1 &
i=0
until swaymsg -t get_outputs >/dev/null 2>&1; do
  i=$((i + 1)); [ "$i" -le 100 ] || { echo "preview: sway did not start" >&2; cat /tmp/sway.log >&2; exit 1; }
  sleep 0.1
done

swaymsg 'output HEADLESS-1 mode 256x144@30Hz' >/dev/null

wayvnc 127.0.0.1 5900 >/tmp/wayvnc.log 2>&1 &
websockify --web /usr/share/novnc 0.0.0.0:6080 127.0.0.1:5900 >/tmp/websockify.log 2>&1 &

echo "preview: socket $TAILSCALE_SOCKET; open http://localhost:${PREVIEW_PORT:-6080}/vnc.html?autoconnect=1&resize=scale"
echo "preview: keys: arrows=D-pad, Return=Ok, Backspace=Back, z x c v b=soft keys (z=Close, b=Toggle)"
# PREVIEW_APP: the program to run; the packaged-bundle preview sets it to the
# .fap.AppImage, run as flipctl runs it (FLIPCTL_HOSTED=1, extract-and-run).
while :; do
  ${PREVIEW_APP:-tsflipper} || true
  echo "preview: app exited; restarting in 1s"
  sleep 1
done

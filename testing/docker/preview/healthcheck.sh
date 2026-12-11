#!/bin/sh
# Healthy once noVNC is served, the VNC server is up and the app has a window.
set -eu
python3 - <<'PY'
import socket, sys
for port, probe in ((6080, b"GET /vnc.html HTTP/1.0\r\n\r\n"), (5900, b"")):
    s = socket.create_connection(("127.0.0.1", port), timeout=2)
    if probe:
        s.sendall(probe)
    data = s.recv(16)
    if port == 6080 and b" 200 " not in data + s.recv(16):
        sys.exit(1)
    if port == 5900 and not data.startswith(b"RFB"):
        sys.exit(1)
PY
# A client window exists (views carry a pid; outputs and workspaces do not).
swaymsg -t get_tree | grep -q '"pid": [0-9]'
pgrep -x "${PREVIEW_PROCESS:-tsflipper}" >/dev/null

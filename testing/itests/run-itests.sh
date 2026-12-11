#!/bin/sh
# Run the prebuilt real-daemon suites, each as its own unprivileged identity.
# Starts as root only to drop privileges with setpriv (a uid change from 0 clears
# all capabilities); root never opens the socket.
#
#   run-itests unauthenticated   operator suite + permission checks
#   run-itests signed_in         opt-in smoke test against an enrolled node
#   run-itests sign_in           the app signs a signed-out node in (QR flow)
set -u
status=0
run() { # uid gid groups suite [VAR=value...]
  uid=$1 gid=$2 groups=$3 suite=$4; shift 4
  echo
  echo "== $suite as uid=$uid gid=$gid groups=${groups:-none}"
  if [ -n "$groups" ]; then g="--groups=$groups"; else g="--clear-groups"; fi
  env "$@" setpriv --reuid="$uid" --regid="$gid" "$g" --no-new-privs \
    "/usr/local/bin/itest-$suite" --test-threads=1 --nocapture || { status=1; echo "== FAILED $suite (uid $uid)"; }
}
for what in "$@"; do
  case "$what" in
    unauthenticated)
      run 10001 10001 "" unauthenticated
      run 10002 10002 10001 readonly TSFLIPPER_EXPECT_READONLY=1
      run 10003 10003 "" readonly TSFLIPPER_EXPECT_NO_ACCESS=1
      ;;
    signed_in) run 10001 10001 "" signed_in ;;
    sign_in) run 10001 10001 "" sign_in TSFLIPPER_REAL_SOCKET="${TSFLIPPER_LOGIN_SOCKET:-}" ;;
    *) echo "run-itests: unknown suite $what" >&2; exit 2 ;;
  esac
done
echo
[ "$status" = 0 ] && echo "== all itest suites passed" || echo "== some itest suites FAILED"
exit "$status"

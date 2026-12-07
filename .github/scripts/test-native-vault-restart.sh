#!/usr/bin/env bash
# Run only inside the disposable D-Bus/keyring session created by CI.
set -euo pipefail
: "${DBUS_SESSION_BUS_ADDRESS:?isolated D-Bus session required}"
: "${XDG_DATA_HOME:?isolated keyring data directory required}"
: "${XDG_RUNTIME_DIR:?isolated runtime directory required}"
export GHOSTFTP_NATIVE_RESTART_ROOT="$(mktemp -d)"
probe() {
  GHOSTFTP_NATIVE_RESTART_MODE="$1" cargo test --locked -p ghostftp --lib native_vault_restart_probe -- --ignored --nocapture
}
cleanup() {
  local status=$? cleanup_status=0
  probe cleanup || cleanup_status=$?
  rm -rf -- "$GHOSTFTP_NATIVE_RESTART_ROOT" || cleanup_status=$?
  if (( status != 0 )); then exit "$status"; fi
  exit "$cleanup_status"
}
trap cleanup EXIT
owner_pid() {
  local result
  result="$(gdbus call --session --timeout 2 --dest org.freedesktop.DBus --object-path /org/freedesktop/DBus \
    --method org.freedesktop.DBus.GetConnectionUnixProcessID org.freedesktop.secrets)" || return 1
  [[ "$result" =~ ^\(uint32[[:space:]]([1-9][0-9]*),\)$ ]] || return 1
  printf '%s\n' "${BASH_REMATCH[1]}"
}
wait_owner() {
  local pid
  for _ in {1..100}; do
    if pid="$(owner_pid 2>/dev/null)"; then
      printf '%s\n' "$pid"
      return 0
    fi
    sleep 0.1
  done
  echo "Secret Service did not register a D-Bus owner" >&2
  return 1
}
verify_owner() {
  local pid="$1"
  test "$(stat -c %u "/proc/$pid")" = "$(id -u)" || return 1
  test "$(basename "$(readlink "/proc/$pid/exe")")" = "gnome-keyring-daemon" || return 1
  # Never target a system service or an unrelated session.
  grep -zFxq "DBUS_SESSION_BUS_ADDRESS=$DBUS_SESSION_BUS_ADDRESS" "/proc/$pid/environ"
}
ready_owner() {
  local pid
  # A real service call triggers D-Bus activation and waits for readiness.
  timeout 10s gdbus call --session --dest org.freedesktop.secrets \
    --object-path /org/freedesktop/secrets --method org.freedesktop.DBus.Peer.Ping >/dev/null || return 1
  pid="$(wait_owner)" || return 1
  verify_owner "$pid" || return 1
  printf '%s\n' "$pid"
}
pid="$(ready_owner)"
echo "Secret Service ready before write: PID $pid"
probe write
# Do not silently accept a replacement provider between write and kill.
test "$(owner_pid)" = "$pid"
verify_owner "$pid"
kill -KILL "$pid"
for _ in {1..100}; do
  # NameHasOwner distinguishes a missing provider from a broken D-Bus connection.
  owner="$(gdbus call --session --timeout 2 --dest org.freedesktop.DBus \
    --object-path /org/freedesktop/DBus --method org.freedesktop.DBus.NameHasOwner org.freedesktop.secrets)"
  if [[ "$owner" == "(false,)" ]]; then break; fi
  sleep 0.1
done
if [[ "$owner" != "(false,)" ]]; then
  echo "old Secret Service owner still present" >&2
  exit 1
fi
printf '%s' 'isolated-ci-keyring' | gnome-keyring-daemon --unlock --components=secrets >/dev/null
# The next probe must use the restarted daemon and persisted credential bytes.
new_pid="$(ready_owner)"
test "$pid" != "$new_pid"
echo "Secret Service restarted: PID $pid -> $new_pid"
probe read
test "$(owner_pid)" = "$new_pid"

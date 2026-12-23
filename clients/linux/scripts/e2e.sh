#!/usr/bin/env bash
# Linux end-to-end test of the real backends: Xvfb, a private session bus,
# at-spi2-core and two GTK fixture windows (the target, and another app
# stacked over it). Runs on Linux only (CI: ubuntu-latest). Nothing on a
# real screen is captured or touched: each run starts its own display.
#
# Ubuntu packages:
#   sudo apt-get install -y xvfb openbox at-spi2-core dbus dbus-x11 python3-gi gir1.2-gtk-3.0
# and, for the hidden KWin test, on a computer with a graphics device:
#   sudo apt-get install -y kwin-wayland kwin-common xwayland
#
# Set FALLINGFAST_PYTHON to a Python with the brain installed to also run the
# whole client against the brain with the scripted fake model.
set -euo pipefail

ROOT=$(cd "$(dirname "$0")/../../.." && pwd)
# The fixture needs PyGObject, which the distribution's Python has.
FIXTURE_PYTHON=${FIXTURE_PYTHON:-/usr/bin/python3}

if [ "$(uname -s)" != "Linux" ]; then
  echo "e2e.sh runs on Linux only" >&2
  exit 2
fi

# Re-run inside a private D-Bus session so nothing reaches the user's bus.
if [ -z "${FALLINGFAST_E2E_INNER:-}" ]; then
  exec env FALLINGFAST_E2E_INNER=1 dbus-run-session -- "$0" "$@"
fi

mkdir -p "$ROOT/.scratch"
SCRATCH=$(mktemp -d "$ROOT/.scratch/linux-e2e.XXXXXXXX")
# Sockets go here: the path of one may have 107 bytes, and a checkout is deep.
RUN=$(mktemp -d "${TMPDIR:-/tmp}/ff-e2e.XXXXXX")
PIDS=()
cleanup() {
  local result=$?
  for p in "${PIDS[@]}"; do kill "$p" 2>/dev/null || true; done
  for p in "${PIDS[@]}"; do wait "$p" 2>/dev/null || true; done
  rm -rf --one-file-system -- "$RUN"
  if [ "$result" -eq 0 ]; then
    rm -rf -- "$SCRATCH"
  else
    printf 'Xvfb test logs kept in %s\n' "$SCRATCH" >&2
  fi
}
trap cleanup EXIT

# Xvfb selects an unused display and writes the number once it is ready.
Xvfb -displayfd 3 -screen 0 1280x800x24 -nolisten tcp +extension COMPOSITE +extension RANDR \
  3>"$SCRATCH/display" >"$SCRATCH/xvfb.log" 2>&1 &
PIDS+=($!)
for _ in $(seq 100); do
  [ -s "$SCRATCH/display" ] && break
  kill -0 "${PIDS[0]}" 2>/dev/null || break
  sleep 0.05
done
if ! read -r DISPLAY_NUM <"$SCRATCH/display" || [[ ! "$DISPLAY_NUM" =~ ^[0-9]+$ ]]; then
  echo "Xvfb did not report a display" >&2
  cat "$SCRATCH/xvfb.log" >&2
  exit 1
fi
printf 'Xvfb ready on display :%s\n' "$DISPLAY_NUM"
export DISPLAY=":$DISPLAY_NUM"

# The accessibility bus (at-spi2-core). The registry daemon starts on demand.
LAUNCHER=""
for c in /usr/libexec/at-spi-bus-launcher /usr/lib/at-spi2-core/at-spi-bus-launcher /usr/lib/at-spi-bus-launcher; do
  [ -x "$c" ] && LAUNCHER="$c" && break
done
if [ -z "$LAUNCHER" ]; then
  echo "at-spi-bus-launcher not found: install at-spi2-core" >&2
  exit 2
fi
"$LAUNCHER" --launch-immediately >"$SCRATCH/atspi.log" 2>&1 &
PIDS+=($!)
export NO_AT_BRIDGE=0 GTK_A11Y=atspi
sleep 0.5

start_fixture() { # status name color x y
  rm -f "$1"
  "$FIXTURE_PYTHON" "$ROOT/clients/linux/fixtures/gtk_fixture.py" "$1" --name "$2" --color "$3" --at "$4" "$5" \
    >"$1.log" 2>&1 &
  PIDS+=($!)
  for _ in $(seq 200); do
    [ -s "$1" ] && return 0
    sleep 0.05
  done
  echo "fixture $2 did not start:" >&2
  cat "$1.log" >&2
  exit 1
}

start_fixture "$SCRATCH/target.json" fallingfast-fixture '#2050c0' 100 100
start_fixture "$SCRATCH/other.json" fallingfast-other '#e02020' 300 200
sleep 0.5

# Two apps for the assistant's own desktop to find by name.
mkdir -p "$SCRATCH/data/applications"
printf '[Desktop Entry]\nType=Application\nName=Desk Fixture\nExec="%s" "%s" "%s" --name desk-fixture %%U\nStartupWMClass=desk-fixture\n' \
  "$FIXTURE_PYTHON" "$ROOT/clients/linux/fixtures/gtk_fixture.py" "$SCRATCH/desk.json" \
  >"$SCRATCH/data/applications/desk-fixture.desktop"
printf '[Desktop Entry]\nType=Application\nName=List Fixture\nExec="%s" "%s"\nStartupWMClass=list-fixture\n' \
  "$FIXTURE_PYTHON" "$ROOT/clients/linux/fixtures/list_fixture.py" >"$SCRATCH/data/applications/list-fixture.desktop"
printf '[Desktop Entry]\nType=Application\nName=Quits At Once\nExec=true\n' >"$SCRATCH/data/applications/quits.desktop"
export FALLINGFAST_DESK_STATUS="$SCRATCH/desk.json"

export FALLINGFAST_LINUX_E2E=1
export FALLINGFAST_FIXTURE_STATUS="$SCRATCH/target.json"
export FALLINGFAST_OTHER_STATUS="$SCRATCH/other.json"
cargo test --locked --manifest-path "$ROOT/clients/Cargo.toml" -p fallingfast-linux --test xvfb_e2e -- --nocapture
cargo test --locked --manifest-path "$ROOT/clients/Cargo.toml" -p fallingfast-linux --test x11_keys -- --nocapture
XDG_DATA_HOME="$SCRATCH/data" XDG_RUNTIME_DIR="$RUN" FALLINGFAST_OWN_DESKTOP=xvfb \
  cargo test --locked --manifest-path "$ROOT/clients/Cargo.toml" -p fallingfast-linux --test own_desktop_e2e -- --nocapture --test-threads=1
# The same on a hidden KWin (skipped where there is none, or no graphics
# device). Its apps: one on Wayland and one on KWin's Xwayland.
mkdir -p "$SCRATCH/kwin/applications" "$SCRATCH/kwin/config"
cp "$SCRATCH/data/applications/"{quits,list-fixture}.desktop "$SCRATCH/kwin/applications/"
printf '[Desktop Entry]\nType=Application\nName=Desk Fixture\nExec="%s" "%s" "%s" --name desk-fixture --ask\nStartupWMClass=desk-fixture\n' \
  "$FIXTURE_PYTHON" "$ROOT/clients/linux/fixtures/gtk_fixture.py" "$SCRATCH/kwin.json" \
  >"$SCRATCH/kwin/applications/desk-fixture.desktop"
printf '[Desktop Entry]\nType=Application\nName=X Fixture\nExec=env GDK_BACKEND=x11 "%s" "%s" "%s" --name x-fixture\nStartupWMClass=x-fixture\n' \
  "$FIXTURE_PYTHON" "$ROOT/clients/linux/fixtures/gtk_fixture.py" "$SCRATCH/kwin.x11.json" \
  >"$SCRATCH/kwin/applications/x-fixture.desktop"
XDG_DATA_HOME="$SCRATCH/kwin" XDG_CONFIG_HOME="$SCRATCH/kwin/config" XDG_RUNTIME_DIR="$RUN" \
  FALLINGFAST_OWN_DESKTOP=kwin FALLINGFAST_DESK_STATUS="$SCRATCH/kwin.json" \
  cargo test --locked --manifest-path "$ROOT/clients/Cargo.toml" -p fallingfast-linux --test kwin_desk_e2e -- --nocapture

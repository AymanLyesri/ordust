#!/bin/bash
set -u
STATE="${1:?usage: screenshot.sh STATE_DIR OUT.png [BIN]}"
OUT="$2"
BIN="${3:-/home/ayman/Projects/ordust/target/release/ordust}"
PARENT_RUNTIME="${XDG_RUNTIME_DIR:-/run/user/1000}"
PARENT_DISPLAY="${WAYLAND_DISPLAY:-wayland-1}"
BASE=$(mktemp -d /tmp/on-XXXXXX)
RUNTIME="$BASE/run"
mkdir -p "$RUNTIME" "$BASE/config" "$BASE/home"
ln -sf "$PARENT_RUNTIME/$PARENT_DISPLAY" "$RUNTIME/wayland-1"
cat > "$BASE/hyprland.lua" <<LUA
hl.config({
  general = { border_size = 0, gaps_in = 0, gaps_out = 0 },
  decoration = { rounding = 0 },
  animations = { enabled = false },
  misc = { disable_hyprland_logo = true, disable_splash_rendering = true, disable_autoreload = true },
})
hl.monitor({ output = "", mode = "highres", position = "auto", scale = 1 })
LUA
HPID=""
APID=""
cleanup() {
  [ -n "$APID" ] && kill "$APID" 2>/dev/null
  [ -n "$HPID" ] && kill "$HPID" 2>/dev/null
  sleep 0.2
  [ -n "$APID" ] && kill -9 "$APID" 2>/dev/null
  [ -n "$HPID" ] && kill -9 "$HPID" 2>/dev/null
  if [ -z "${KEEP:-}" ]; then rm -rf "$BASE"; fi
}
trap cleanup EXIT
env -u HYPRLAND_INSTANCE_SIGNATURE HOME="$BASE/home" XDG_CONFIG_HOME="$BASE/config" XDG_CACHE_HOME="$BASE/cache" XDG_STATE_HOME="$BASE/state" XDG_RUNTIME_DIR="$RUNTIME" WAYLAND_DISPLAY=wayland-1 Hyprland -c "$BASE/hyprland.lua" > "$BASE/hypr.log" 2>&1 &
HPID=$!
SIG=""
for i in $(seq 1 200); do
  SIG=$(ls -dt "$RUNTIME"/hypr/* 2>/dev/null | head -1 | xargs -r basename)
  if [ -n "$SIG" ] && [ -S "$RUNTIME/wayland-1" ] && [ ! -L "$RUNTIME/wayland-1" ]; then
    if HYPRLAND_INSTANCE_SIGNATURE="$SIG" WAYLAND_DISPLAY=wayland-1 XDG_RUNTIME_DIR="$RUNTIME" hyprctl monitors -j 2>/dev/null | grep -q "\"name\""; then
      break
    fi
  fi
  sleep 0.05
done
if [ -z "$SIG" ] || [ -L "$RUNTIME/wayland-1" ]; then
  echo "nested start failed"; tail -20 "$BASE/hypr.log"; exit 1
fi
export XDG_RUNTIME_DIR="$RUNTIME" WAYLAND_DISPLAY=wayland-1 HYPRLAND_INSTANCE_SIGNATURE="$SIG"
hyprctl output create headless >/dev/null 2>&1
hyprctl output remove WAYLAND-1 >/dev/null 2>&1
MON=""
for i in $(seq 1 60); do
  MON=$(hyprctl monitors -j 2>/dev/null | python3 -c "import json,sys
try: d=json.load(sys.stdin)
except Exception: sys.exit(0)
for m in d:
  if \"HEADLESS\" in m[\"name\"]: print(m[\"name\"]); break" 2>/dev/null)
  [ -n "$MON" ] && break
  sleep 0.05
done
hyprctl dismissnotify >/dev/null 2>&1
WS=$(hyprctl monitors -j 2>/dev/null | python3 -c "import json,sys
try: d=json.load(sys.stdin)
except Exception: sys.exit(0)
for m in d:
  if m[\"name\"]==\"$MON\": print(m[\"activeWorkspace\"][\"name\"]); break" 2>/dev/null)
OPENAI_API_KEY=dummy ORDUST_MODEL=dummy ORDUST_CONFIG="$STATE/config.json" "$BIN" --state-dir "$STATE" >"$BASE/app.log" 2>&1 &
APID=$!
ADDR=""
for i in $(seq 1 150); do
  ADDR=$(hyprctl clients -j 2>/dev/null | python3 -c "import json,sys
try: d=json.load(sys.stdin)
except Exception: sys.exit(0)
for c in d:
  if \"ordust\" in (c.get(\"class\") or \"\").lower() or \"ordust\" in (c.get(\"title\") or \"\").lower():
    print(c.get(\"address\",\"\")); break" 2>/dev/null)
  [ -n "$ADDR" ] && break
  sleep 0.02
done
if [ -n "$ADDR" ] && [ -n "$MON" ]; then
  hyprctl dispatch "hl.dsp.window.move({ window = \"address:$ADDR\", workspace = \"$WS\" })" >/dev/null 2>&1
  sleep 0.8
  grim -o "$MON" "$OUT"
else
  echo "ordust window not found"; tail -20 "$BASE/app.log"
fi
echo "monitor=$MON ws=$WS addr=$ADDR out=$OUT base=$BASE"

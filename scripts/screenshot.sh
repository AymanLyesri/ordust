#!/bin/bash
set -u
STATE="${1:?usage: screenshot.sh STATE_DIR OUT.png [BIN]}"
OUT="$2"
BIN="${3:-/home/ayman/Projects/ordust/target/release/ordust}"
BASE=$(mktemp -d /tmp/on-XXXXXX)
RUNTIME="$BASE/run"
mkdir -p "$RUNTIME" "$BASE/config" "$BASE/home" "$BASE/cache" "$BASE/state" "$(dirname "$OUT")"
chmod 700 "$RUNTIME"
cat > "$BASE/headless_size.c" <<"EOF"
#define _GNU_SOURCE
#include <dlfcn.h>
struct wlr_backend;
struct wlr_output;
struct wlr_output *wlr_headless_add_output(struct wlr_backend *b, unsigned int w, unsigned int h) {
  (void)w; (void)h;
  static struct wlr_output *(*real)(struct wlr_backend *, unsigned int, unsigned int);
  if (!real) real = dlsym(RTLD_NEXT, "wlr_headless_add_output");
  return real ? real(b, 1920, 1080) : 0;
}
EOF
cc -shared -fPIC -O2 -o "$BASE/headless_size.so" "$BASE/headless_size.c" -ldl || { echo "headless size helper build failed"; exit 1; }
CPID=""
cleanup() {
  [ -n "$CPID" ] && kill "$CPID" 2>/dev/null
  sleep 0.2
  [ -n "$CPID" ] && kill -9 "$CPID" 2>/dev/null
  if [ -z "${KEEP:-}" ]; then rm -rf "$BASE"; fi
}
trap cleanup EXIT
env -u WAYLAND_DISPLAY -u DISPLAY -u HYPRLAND_INSTANCE_SIGNATURE \
  HOME="$BASE/home" XDG_CONFIG_HOME="$BASE/config" XDG_CACHE_HOME="$BASE/cache" \
  XDG_STATE_HOME="$BASE/state" XDG_RUNTIME_DIR="$RUNTIME" \
  WLR_BACKENDS=headless WLR_HEADLESS_OUTPUTS=1 WLR_RENDERER=gles2 \
  LIBGL_ALWAYS_SOFTWARE=1 WLR_LIBINPUT_NO_DEVICES=1 WLR_XWAYLAND=/bin/false \
  LD_PRELOAD="$BASE/headless_size.so" cage -D -- env -u DISPLAY -u HYPRLAND_INSTANCE_SIGNATURE \
  OPENAI_API_KEY=dummy ORDUST_MODEL=dummy ORDUST_CONFIG="$STATE/config.json" \
  "$BIN" --state-dir "$STATE" > "$BASE/app.log" 2>&1 &
CPID=$!
SOCK=""
for i in $(seq 1 200); do
  SOCK=$(ls "$RUNTIME" 2>/dev/null | grep -E '^wayland-[0-9]+$' | head -1)
  [ -n "$SOCK" ] && break
  sleep 0.02
done
if [ -z "$SOCK" ]; then
  echo "cage start failed"; tail -20 "$BASE/app.log"; exit 1
fi
OK=""
for i in $(seq 1 150); do
  XDG_RUNTIME_DIR="$RUNTIME" WAYLAND_DISPLAY="$SOCK" grim -o HEADLESS-1 "$BASE/shot.png" >/dev/null 2>&1
  if [ -s "$BASE/shot.png" ]; then
    MEAN=$(identify -format '%[fx:mean]' "$BASE/shot.png" 2>/dev/null || echo 0)
    if awk -v m="$MEAN" 'BEGIN { exit !(m + 0 > 0) }'; then OK=1; break; fi
  fi
  sleep 0.1
done
if [ -n "$OK" ]; then
  sleep 0.3
  XDG_RUNTIME_DIR="$RUNTIME" WAYLAND_DISPLAY="$SOCK" grim -o HEADLESS-1 "$OUT"
  echo "out=$OUT state=$STATE sock=$SOCK base=$BASE"
else
  echo "ordust window not rendered"; tail -30 "$BASE/app.log"; exit 1
fi

#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."
cargo build --release
./target/release/ordust --help >/dev/null
echo "smoke: release build and --help ok"
if [ -n "${ORDUST_SMOKE_CONFIG:-}" ]; then
  echo "smoke: headless run using ORDUST_SMOKE_CONFIG (no secrets printed)"
  echo "Reply with exactly: SMOKE_OK" | ORDUST_CONFIG="$ORDUST_SMOKE_CONFIG" ./target/release/ordust run --name smoke --json
else
  echo "smoke: ORDUST_SMOKE_CONFIG is not set; skipping the live model call"
  echo "smoke: offline checks: cargo test"
  echo "smoke: live headless smoke: ORDUST_SMOKE_CONFIG=/path/to/config.json (mode 600) scripts/smoke.sh"
fi

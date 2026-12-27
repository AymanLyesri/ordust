#!/bin/sh
set -eu
cargo build --release
./target/release/ordust --help > /dev/null
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
./target/release/ordust tree --state-dir "$tmp"

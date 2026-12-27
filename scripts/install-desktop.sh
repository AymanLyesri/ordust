#!/bin/sh
set -eu
root=$(CDPATH= cd -- "$(dirname -- "$0")/.." && pwd)
apps="$HOME/.local/share/applications"
icons="$HOME/.local/share/icons/hicolor/scalable/apps"
mkdir -p "$apps" "$icons"
cp "$root/packaging/ordust.desktop" "$apps/ordust.desktop"
cp "$root/packaging/ordust.svg" "$icons/ordust.svg"

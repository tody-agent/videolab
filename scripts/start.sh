#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
BIN="$ROOT_DIR/target/release/videolab-studio"

if [ ! -x "$BIN" ]; then
  echo "Chưa tìm thấy binary native ($BIN). Đang chạy ./scripts/setup.sh..."
  "$ROOT_DIR/scripts/setup.sh"
fi

exec "$BIN" "$@"

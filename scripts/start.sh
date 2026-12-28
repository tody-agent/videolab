#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
PORT="${PORT:-8420}"

if [ ! -x "$ROOT_DIR/.venv/bin/uvicorn" ]; then
  echo "Chưa tìm thấy .venv/bin/uvicorn. Hãy chạy ./scripts/setup.sh trước." >&2
  exit 1
fi

echo "==> VideoLab Studio đang khởi động tại http://127.0.0.1:${PORT}"
exec "$ROOT_DIR/.venv/bin/uvicorn" backend.app:app --app-dir "$ROOT_DIR" --host 127.0.0.1 --port "$PORT"

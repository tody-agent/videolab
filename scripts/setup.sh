#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT_DIR"

echo "==> VideoLab Studio — Kiểm tra môi trường..."

check_cmd() {
  if command -v "$1" >/dev/null 2>&1; then
    echo "  [OK] $1 ($(command -v "$1"))"
  else
    echo "  [THIẾU] $1 — vui lòng cài đặt trước khi chạy đầy đủ."
  fi
}

check_cmd ffmpeg
check_cmd ffprobe
check_cmd python3
check_cmd node
check_cmd pnpm
check_cmd uv
check_cmd yt-dlp
check_cmd gflow
check_cmd agy

echo ""
echo "==> Cài đặt môi trường Python (.venv)..."
if command -v uv >/dev/null 2>&1; then
  if [ ! -d ".venv" ]; then
    uv venv .venv --python 3.12 || uv venv .venv
  fi
  uv pip install --python .venv/bin/python -e ".[dev]"
else
  if [ ! -d ".venv" ]; then
    python3 -m venv .venv
  fi
  .venv/bin/pip install --upgrade pip
  .venv/bin/pip install -e ".[dev]"
fi

echo ""
echo "==> Cài đặt & build giao diện (frontend/dist)..."
pnpm --dir frontend install
pnpm --dir frontend build

echo ""
echo "==> Hoàn tất cài đặt VideoLab Studio!"
echo "Bước tiếp theo:"
echo "  1. (Nếu chạy chế độ Tự động) Cài & đăng nhập gflow-cli:"
echo "       uv tool install 'gflow-cli[tts,chain]'"
echo "       gflow auth login --browser chrome"
echo "  2. (Nếu chạy chế độ Tự động) Kiểm tra agy CLI:"
echo "       agy --version"
echo "  3. Khởi động ứng dụng:"
echo "       ./scripts/start.sh"
echo "  4. Hoặc chạy ngay chế độ Demo nhanh (không cần đăng nhập, không tốn credit)."

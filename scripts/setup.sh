#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT_DIR"

echo "==> VideoLab Studio (Native Tauri v2 + Rust) — Kiểm tra môi trường..."

check_cmd() {
  if command -v "$1" >/dev/null 2>&1; then
    echo "  [OK] $1 ($(command -v "$1"))"
  else
    echo "  [THIẾU] $1 — vui lòng cài đặt trước khi build/chạy."
  fi
}

check_cmd cargo
check_cmd rustc
check_cmd node
check_cmd pnpm
check_cmd ffmpeg
check_cmd ffprobe
check_cmd yt-dlp
check_cmd gflow
check_cmd agy

echo ""
echo "==> Cài đặt & build giao diện (frontend/dist)..."
pnpm --dir frontend install
pnpm --dir frontend build

echo ""
echo "==> Biên dịch Native Desktop App & Rust Engine (release)..."
cargo build --release

echo ""
echo "==> Kiểm tra tự chẩn đoán binary..."
./target/release/videolab-studio --check

echo ""
echo "==> Hoàn tất cài đặt VideoLab Studio Native!"
echo "Bước tiếp theo:"
echo "  1. Mở trực tiếp ứng dụng Native Desktop (không cần Chrome, không cần Python):"
echo "       ./scripts/start.sh"
echo "  2. (Tùy chọn) Chạy ở chế độ Headless Web Server:"
echo "       ./scripts/start.sh --server --port 8420"
echo "  3. (Nếu chạy chế độ Tự động) Đảm bảo đã đăng nhập gflow-cli & agy CLI:"
echo "       gflow auth login --browser chrome"
echo "       agy --version"

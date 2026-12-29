#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT_DIR"

VERSION="${1:-$(grep -m1 '^version' Cargo.toml | sed -E 's/.*"([^"]+)".*/\1/')}"
OUT_DIR="${2:-$ROOT_DIR/dist}"
mkdir -p "$OUT_DIR"

if [ ! -f "$ROOT_DIR/frontend/dist/index.html" ]; then
  echo "frontend/dist/index.html missing; building frontend SPA first..."
  pnpm --dir frontend install --frozen-lockfile
  pnpm --dir frontend build
fi

HOST_UID="$(id -u)"
HOST_GID="$(id -g)"

STAGE_DIR="$(mktemp -d -t videolab-macos-app-XXXXXX)"
RCODESIGN_DIR="$(mktemp -d -t videolab-rcodesign-XXXXXX)"
FFMPEG_STAGE="$(mktemp -d -t videolab-ffmpeg-stage-XXXXXX)"
trap 'rm -rf "$STAGE_DIR" "$RCODESIGN_DIR" "$FFMPEG_STAGE"' EXIT

FFMPEG_STATIC_TAG="${FFMPEG_STATIC_TAG:-b6.1.1}"
FFMPEG_STATIC_BASE="https://github.com/eugeneware/ffmpeg-static/releases/download/${FFMPEG_STATIC_TAG}"
if [ "${SKIP_BUNDLED_FFMPEG:-0}" != "1" ]; then
  echo "==> Downloading static macOS arm64 & x64 ffmpeg/ffprobe (${FFMPEG_STATIC_TAG})..."
  for pair in \
    "ffmpeg-darwin-arm64.gz:ffmpeg-arm64" \
    "ffmpeg-darwin-x64.gz:ffmpeg-x64" \
    "ffprobe-darwin-arm64.gz:ffprobe-arm64" \
    "ffprobe-darwin-x64.gz:ffprobe-x64"; do
    asset="${pair%%:*}"
    out_name="${pair##*:}"
    curl -fsSL "${FFMPEG_STATIC_BASE}/${asset}" | gunzip -c > "${FFMPEG_STAGE}/${out_name}"
    chmod 0755 "${FFMPEG_STAGE}/${out_name}"
  done
  curl -fsSL "${FFMPEG_STATIC_BASE}/darwin-arm64.LICENSE" -o "${FFMPEG_STAGE}/FFMPEG_LICENSE.txt"
else
  echo "==> SKIP_BUNDLED_FFMPEG=1: skipping bundled ffmpeg/ffprobe download."
fi

echo "==> Cross-compiling Native Tauri v2 + Rust macOS Universal (arm64 + x86_64) via osxcross..."
docker run --rm \
  -v "$ROOT_DIR":/work \
  -v "$FFMPEG_STAGE":/ffmpeg-stage \
  -w /work \
  -e MACOSX_DEPLOYMENT_TARGET=13.0 \
  -e CC_aarch64_apple_darwin=oa64-clang \
  -e CXX_aarch64_apple_darwin=oa64-clang++ \
  -e CARGO_TARGET_AARCH64_APPLE_DARWIN_LINKER=oa64-clang \
  -e CC_x86_64_apple_darwin=o64-clang \
  -e CXX_x86_64_apple_darwin=o64-clang++ \
  -e CARGO_TARGET_X86_64_APPLE_DARWIN_LINKER=o64-clang \
  joseluisq/rust-linux-darwin-builder:latest \
  bash -c "
    set -euo pipefail
    rustup toolchain install stable --profile minimal --target aarch64-apple-darwin --target x86_64-apple-darwin
    rustup default stable
    export AR_aarch64_apple_darwin=\$(ls /usr/local/osxcross/target/bin/aarch64-apple-darwin*-ar | head -n1)
    export AR_x86_64_apple_darwin=\$(ls /usr/local/osxcross/target/bin/x86_64-apple-darwin*-ar | head -n1)
    export RUSTFLAGS='-C link-arg=-framework -C link-arg=WebKit'

    cargo build --release --target aarch64-apple-darwin
    cargo build --release --target x86_64-apple-darwin

    mkdir -p target/universal-apple-darwin/release
    /usr/local/osxcross/target/bin/lipo -create \
      target/aarch64-apple-darwin/release/videolab-studio \
      target/x86_64-apple-darwin/release/videolab-studio \
      -output target/universal-apple-darwin/release/videolab-studio
    chmod 0755 target/universal-apple-darwin/release/videolab-studio
    file target/universal-apple-darwin/release/videolab-studio

    if [ -f /ffmpeg-stage/ffmpeg-arm64 ] && [ -f /ffmpeg-stage/ffmpeg-x64 ]; then
      /usr/local/osxcross/target/bin/lipo -create \
        /ffmpeg-stage/ffmpeg-arm64 \
        /ffmpeg-stage/ffmpeg-x64 \
        -output /ffmpeg-stage/ffmpeg-universal
      /usr/local/osxcross/target/bin/lipo -create \
        /ffmpeg-stage/ffprobe-arm64 \
        /ffmpeg-stage/ffprobe-x64 \
        -output /ffmpeg-stage/ffprobe-universal
      chmod 0755 /ffmpeg-stage/ffmpeg-universal /ffmpeg-stage/ffprobe-universal
      file /ffmpeg-stage/ffmpeg-universal /ffmpeg-stage/ffprobe-universal
      chown ${HOST_UID}:${HOST_GID} /ffmpeg-stage/ffmpeg-universal /ffmpeg-stage/ffprobe-universal 2>/dev/null || true
    fi

    chown -R ${HOST_UID}:${HOST_GID} target src-tauri/gen 2>/dev/null || true
  "

UNIV_BIN="$ROOT_DIR/target/universal-apple-darwin/release/videolab-studio"
if [ ! -f "$UNIV_BIN" ]; then
  echo "ERROR: Universal Mach-O binary was not created at $UNIV_BIN" >&2
  exit 1
fi

APP_DIR="$STAGE_DIR/VideoLab Studio.app"
mkdir -p "$APP_DIR/Contents/MacOS" "$APP_DIR/Contents/Resources"

cp "$UNIV_BIN" "$APP_DIR/Contents/MacOS/videolab-studio"
chmod 0755 "$APP_DIR/Contents/MacOS/videolab-studio"
cp "$ROOT_DIR/src-tauri/icons/icon.icns" "$APP_DIR/Contents/Resources/icon.icns"
printf "APPL????" > "$APP_DIR/Contents/PkgInfo"

if [ -f "${FFMPEG_STAGE}/ffmpeg-universal" ] && [ -f "${FFMPEG_STAGE}/ffprobe-universal" ]; then
  mkdir -p "$APP_DIR/Contents/MacOS/bin"
  cp "${FFMPEG_STAGE}/ffmpeg-universal" "$APP_DIR/Contents/MacOS/bin/ffmpeg"
  cp "${FFMPEG_STAGE}/ffprobe-universal" "$APP_DIR/Contents/MacOS/bin/ffprobe"
  chmod 0755 "$APP_DIR/Contents/MacOS/bin/ffmpeg" "$APP_DIR/Contents/MacOS/bin/ffprobe"
  cp "${FFMPEG_STAGE}/FFMPEG_LICENSE.txt" "$APP_DIR/Contents/Resources/FFMPEG_LICENSE.txt"
fi

cat > "$APP_DIR/Contents/Info.plist" <<EOF
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleDevelopmentRegion</key>
  <string>vi</string>
  <key>CFBundleDisplayName</key>
  <string>VideoLab Studio</string>
  <key>CFBundleExecutable</key>
  <string>videolab-studio</string>
  <key>CFBundleIconFile</key>
  <string>icon.icns</string>
  <key>CFBundleIdentifier</key>
  <string>com.todyagent.videolab</string>
  <key>CFBundleInfoDictionaryVersion</key>
  <string>6.0</string>
  <key>CFBundleName</key>
  <string>VideoLab Studio</string>
  <key>CFBundlePackageType</key>
  <string>APPL</string>
  <key>CFBundleShortVersionString</key>
  <string>${VERSION}</string>
  <key>CFBundleVersion</key>
  <string>${VERSION}</string>
  <key>LSMinimumSystemVersion</key>
  <string>13.0</string>
  <key>NSHighResolutionCapable</key>
  <true/>
</dict>
</plist>
EOF

echo "==> Ad-hoc code-signing Universal .app bundle with rcodesign (required by Apple Silicon M1-M4)..."
curl -fsSL "https://github.com/indygreg/apple-platform-rs/releases/download/apple-codesign%2F0.29.0/apple-codesign-0.29.0-x86_64-unknown-linux-musl.tar.gz" \
  | tar -xz -C "$RCODESIGN_DIR" --strip-components=1

# Sign lipo'd nested Mach-O binaries before signing the outer .app bundle so Apple Silicon never SIGKILLs them.
if [ -f "$APP_DIR/Contents/MacOS/bin/ffmpeg" ]; then
  "$RCODESIGN_DIR/rcodesign" sign "$APP_DIR/Contents/MacOS/bin/ffmpeg"
fi
if [ -f "$APP_DIR/Contents/MacOS/bin/ffprobe" ]; then
  "$RCODESIGN_DIR/rcodesign" sign "$APP_DIR/Contents/MacOS/bin/ffprobe"
fi
"$RCODESIGN_DIR/rcodesign" sign "$APP_DIR"

APP_ZIP="$(cd "$OUT_DIR" && pwd)/VideoLab-Studio-v${VERSION}-macOS-Universal-App.zip"
DMG_OUT="$(cd "$OUT_DIR" && pwd)/VideoLab-Studio-v${VERSION}-macOS-Universal.dmg"
rm -f "$APP_ZIP" "$DMG_OUT"

echo "==> Packaging macOS Universal App ZIP and Drag-and-Drop DMG..."
(
  cd "$STAGE_DIR"
  zip -qry "$APP_ZIP" "VideoLab Studio.app"
)

ln -s /Applications "$STAGE_DIR/Applications"
genisoimage -V "VideoLab Studio" -R -J -joliet-long -o "$DMG_OUT" "$STAGE_DIR" >/dev/null 2>&1

ls -lh "$APP_ZIP" "$DMG_OUT"

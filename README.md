# VideoLab Studio — Native Desktop TikTok Affiliate Video Studio (Tauri v2 + Rust)

**VideoLab Studio** là ứng dụng **Native Desktop mã nguồn mở 100% (Tauri v2 + Rust)** giúp sản xuất video **TikTok Affiliate dọc `9:16` (`1080×1920`) có sẵn âm thanh gốc** từ **1 đường dẫn video TikTok mẫu** — khởi động tức thì trong **`< 0.3 giây`**, không cần mở Google Chrome, không cần Python/`.venv`, và không cần `edge-tts`.

## Điểm nổi bật

- **100% Native Desktop (Tauri v2 + Pure Rust Engine):**
  - Mở trực tiếp bằng cửa sổ WebView gốc của hệ điều hành (`WKWebView` trên macOS, `WebView2` trên Windows, `WebKitGTK` trên Linux) — **không mở Chrome `--app`, không khởi chạy Python/FastAPI/PyInstaller**, chiếm chỉ ~35–50 MB RAM và phản hồi UI mượt mà không giật lag.
  - Tự động lưu SQLite ở chế độ **WAL non-blocking**, quét trạng thái công cụ (`preflight`) bất đồng bộ có bộ nhớ đệm `< 5ms`, và hỗ trợ HTTP Range `206 Partial Content` cho trình phát `<video>` mượt mà.
- **Video tự có sẵn âm thanh gốc (Zero `edge-tts`):**
  - Tích hợp khối **`Audio & Sound Design`** trực tiếp vào motion prompt của `omni-1.2` / `veo-lite` với 3 chế độ: `Giọng nữ tự nhiên + âm thanh gốc (VN)`, `Giọng nam rõ chữ + âm thanh gốc (VN)`, hoặc `Chỉ âm thanh ASMR sản phẩm (Không thoại)`.
  - Dựng thành phẩm `final.mp4` bằng **1-pass FFmpeg filtergraph** bảo toàn kênh âm thanh stereo gốc của từng clip, tự động nhận diện bộ mã hóa phần cứng GPU (`h264_videotoolbox` / `h264_nvenc` / fallback `libx264`), kèm tùy chọn bật/tắt đóng phụ đề tiếng Việt `.ass` vùng an toàn TikTok Shop.
- **Vừa học vừa làm (Dual-Track song song):**
  - **Luồng A (`learner`):** Tự phân tích nhịp cắt, hook mở đầu và lý do video gốc hiệu quả (`rea-video` nếu có, mặc định fallback `ffmpeg scdet` + contact sheet qua `agy CLI`), hiển thị 4 thẻ bài học tiếng Việt ở Bước 2 và tự lưu vào **Kho Xu Hướng**.
  - **Luồng B (`product_lock` & dựng video):** Khóa chặt hình dáng, màu sắc, chữ trên nhãn và tỷ lệ so với bàn tay (`ProductLockSpec`), tạo frame **Nano Banana 3** qua `gflow-cli` (`--ref` file cục bộ) và render clip có sẵn âm thanh gốc.
- **Kiểm duyệt 2 chặng & tự sửa lỗi (Strict 2-Stage QA):**
  - **Chặng 1 (Pre-Video Frame QA):** Soi từng frame `nano3` so với ảnh sản phẩm gốc (tối đa 2 lượt tự sửa). Nếu vẫn lỗi sẽ **dừng cứng tại Bước 3** để bảo vệ credit video.
  - **Chặng 2 (Final Video & TikTok Shop Policy QA):** Đối chiếu toàn bộ `final.mp4` (hình ảnh, chữ nhãn, watermark và âm thanh gốc tiếng Việt), tự động làm sạch lời thoại và render lại clip vi phạm. Chặn cứng nút Xuất `.mp4` và `.zip` nếu còn vi phạm cứng (`policy_blocked`); cổng xác nhận rõ ràng nếu chỉ còn cảnh báo mềm (`+0 win_score`).

## Tải bản cài đặt sẵn (Native 1-file — tích hợp sẵn `ffmpeg` & `ffprobe`)

Tải bản mới nhất tại **[GitHub Releases](https://github.com/tody-agent/videolab/releases/latest)**:

| Nền tảng | File tải về | Cách mở |
|---|---|---|
| 🍎 **macOS Universal (M1–M4 & Intel)** | `VideoLab-Studio-v*-macOS-Universal.dmg` | Mở `.dmg`, kéo **VideoLab Studio.app** vào `Applications` |
| 🍎 **macOS Universal App (ZIP)** | `VideoLab-Studio-v*-macOS-Universal-App.zip` | Giải nén để lấy thẳng **VideoLab Studio.app** |
| 🪟 **Windows 10/11 (64-bit)** | `VideoLab-Studio-v*-Windows-x64-Setup.exe` | Chạy trình cài đặt 1-click NSIS |
| 🪟 **Windows Portable** | `VideoLab-Studio-v*-Windows-x64-portable.zip` | Giải nén & mở trực tiếp `videolab-studio.exe` |

> **Lưu ý mở lần đầu trên macOS:** Vì ứng dụng mã nguồn mở chưa ký chứng chỉ Apple Developer, lần đầu hãy chuột phải → **Open** (hoặc chạy `xattr -dr com.apple.quarantine "/Applications/VideoLab Studio.app"`).

## Build & Chạy từ mã nguồn

Yêu cầu: **Rust** (`cargo` / `rustc` 1.80+), **Node.js 22+** & `pnpm`, `ffmpeg` & `ffprobe` (trên Ubuntu/Debian cần thêm gói thư viện hệ thống Tauri v2: `libwebkit2gtk-4.1-dev libgtk-3-dev libayatana-appindicator3-dev librsvg2-dev patchelf`).

```bash
chmod +x scripts/setup.sh scripts/start.sh
./scripts/setup.sh

# Mở cửa sổ ứng dụng Native Desktop trực tiếp:
./scripts/start.sh

# Hoặc chạy ở chế độ Headless Web Server tại http://127.0.0.1:8420:
./scripts/start.sh --server --port 8420
```

Trên Windows:

```bat
scripts\start.bat
```

## Cài đặt công cụ chạy thực tế (`gflow-cli` + `agy CLI`)

Bản cài đặt desktop đã tích hợp sẵn `ffmpeg` và `ffprobe` (chế độ **Demo nhanh** và tải file `.mp4` hoạt động ngay mà không cần cài thêm). Nếu chạy từ mã nguồn hoặc dùng chế độ **Tự động**:

1. Cài và đăng nhập **`gflow-cli`**:
   ```bash
   gflow auth login --browser chrome
   gflow auth status --profile default
   ```
2. Đảm bảo **`agy CLI`** và **`yt-dlp`** (kèm `ffmpeg` nếu chạy từ mã nguồn) đã có trên `PATH`:
   ```bash
   agy --version
   ffmpeg -version
   yt-dlp --version
   ```
3. Mở mục **Kết nối & Tín dụng** trong ứng dụng, chọn chế độ âm thanh gốc (`Giọng nữ tự nhiên`, `Giọng nam rõ chữ`, hoặc `Chỉ âm thanh ASMR sản phẩm`) và bấm **Kiểm tra lại**.

## Kiến trúc thư mục

```text
videolab/
├── Cargo.toml                  # Rust Workspace (videolab-core + videolab-studio)
├── crates/
│   └── videolab-core/          # Pure Rust Engine:
│       ├── policies/           # Quy tắc lọc từ khóa TikTok Shop Việt Nam (nhúng vào binary)
│       └── src/
│           ├── config.rs       # Đường dẫn dữ liệu chuẩn OS & tự mở rộng PATH
│           ├── db.rs           # SQLite bundled WAL mode + starter characters & formulas
│           ├── models.rs       # Serde data models & chuẩn hóa preset âm thanh gốc
│           ├── server.rs       # Axum REST + SSE + HTTP Range 206 streaming + SPA fallback
│           └── pipeline/       # orchestrator, ingestor, agy_client, gflow_runner, imaging,
│                               # learner, product_lock, script_planner, policy_filter,
│                               # prompt_compiler (native audio), qa_auditor, assembler (1-pass)
├── src-tauri/                  # Tauri v2 Native Desktop shell & OS Save Dialog bridge
├── frontend/                   # React 18 + TypeScript + Vite (Cupertino CSS tối ưu compositing)
├── scripts/
│   ├── setup.sh                # Build frontend/dist + cargo build --release + self-check
│   ├── start.sh                # Mở thẳng binary native (hoặc --server) trên macOS/Linux
│   └── start.bat               # Mở thẳng videolab-studio.exe trên Windows
└── docs/
    ├── superpowers/specs/      # Tài liệu thiết kế kỹ thuật VideoLab Studio
    └── legacy-glabs/           # Lưu trữ tài liệu tham khảo G-Labs Studio cũ
```

## Phát triển & Kiểm thử

```bash
# Kiểm thử toàn bộ Rust workspace (DB, Policy, Native Audio Prompt, 1-Pass FFmpeg, Orchestrator, Axum E2E)
cargo test --workspace

# Kiểm thử giao diện Frontend (Vitest)
pnpm --dir frontend test --run

# Build giao diện & đóng gói binary Native Release
pnpm --dir frontend build
cargo build --release
./target/release/videolab-studio --check
```

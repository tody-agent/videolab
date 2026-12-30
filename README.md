# VideoLab Studio — Native Desktop TikTok Affiliate Video Studio (Tauri v2 + Rust)

**VideoLab Studio** là ứng dụng **Native Desktop mã nguồn mở 100% (Tauri v2 + Rust)** giúp sản xuất video **TikTok Affiliate dọc `9:16` (`1080×1920`) có sẵn âm thanh gốc** từ **1 đường dẫn video TikTok mẫu** — khởi động tức thì trong **`< 0.3 giây`**, không cần mở Google Chrome, không cần Python/`.venv`, không cần `rea-video` ngoài, và không cần `edge-tts`.

## Giao diện ứng dụng

| Bước 1 — Nhập 1 link TikTok mẫu | Kho Xu Hướng & Quy tắc QA tự học |
|---|---|
| ![Bước 1 — Nhập link & cấu hình](docs/screenshots/step1-input.png) | ![Kho Xu Hướng & Quy tắc QA](docs/screenshots/trend-library.png) |

| Mổ xẻ chi tiết video mẫu (`forensics-rs` — Bước 2) | Đối chiếu bản Remake & Cảnh báo kỹ thuật (Bước 4) |
|---|---|
| ![Mổ xẻ chi tiết video mẫu](docs/screenshots/step2-forensics-dialog.png) | ![Đối chiếu với video mẫu](docs/screenshots/step4-remake-compare.png) |

## Điểm nổi bật

- **100% Native Desktop (Tauri v2 + Pure Rust Engine):**
  - Mở trực tiếp bằng cửa sổ WebView gốc của hệ điều hành (`WKWebView` trên macOS, `WebView2` trên Windows, `WebKitGTK` trên Linux) — **không mở Chrome `--app`, không khởi chạy Python/FastAPI/PyInstaller**, chiếm chỉ ~35–50 MB RAM và phản hồi UI mượt mà không giật lag.
  - Tự động lưu SQLite ở chế độ **WAL non-blocking** (kèm migration `PRAGMA table_info` + `ALTER TABLE` tương thích ngược), quét trạng thái công cụ (`preflight`) bất đồng bộ có bộ nhớ đệm `< 5ms`, tự động tải công cụ media thiếu 1 chạm, và hỗ trợ HTTP Range `206 Partial Content` cho trình phát `<video>` mượt mà.
- **Động cơ Mổ xẻ & Đối chiếu Video Thuần Rust (`forensics-rs` / `crates/videolab-forensics`):**
  - **100% Pure Rust (0 phụ thuộc C/C++ `*-sys`):** Giải mã streaming giới hạn (`<= 320×640`, `<= 12 fps`, `<= 180s` và audio `22050 Hz` mono) qua pipe `ffmpeg`/`ffprobe` được gia cố bảo mật.
  - **Mổ xẻ đầu vào chạy ngầm (`source.mp4`):** Tự phát hiện điểm cắt & chuyển cảnh mềm (`hard_cut`, `jump_cut`, `fade_black`, `fade_white`, `flash`, `dissolve`, `wipe_slide`), ước lượng quỹ đạo camera (`6×6` góc Shi-Tomasi + RANSAC similarity), đo độ nét Laplacian / nhiễu Immerkær / vùng an toàn TikTok (tránh 12% đỉnh, 22% đáy, 15% mép phải), và phân tích âm thanh DSP bằng `rustfft` (STFT + HPSS rolling ring buffer: thoại `300–3400 Hz`, `BPM`, `beat_sync_ratio`, `SFX`).
  - **Hậu kiểm & đối chiếu đầu ra (`final.mp4`):** Dùng chính ranh giới `clip_durations` của từng cảnh đã ghép để so khớp 3 trụ (*Nhịp cắt 35%*, *Chuyển động máy 35%*, *Âm thanh 30%* — tự chuẩn hóa lại khi thiếu kênh tiếng hoặc ở chế độ ASMR), phát hiện clip đứng hình (`dup_frame_ratio`) / rớt tiếng trên clip gốc trước khi trộn BGM, **0 lượt gọi `agy` thêm** và **0 credit `gflow` phát sinh**.
  - **Giao diện Progressive Disclosure (`100dvh` 4 bước):** Chạy ngầm không làm rối màn hình; người dùng chủ động mở hộp thoại `<dialog>` gốc khi cần (**Xem mổ xẻ chi tiết** ở Bước 2 / **Chi tiết mổ xẻ** trong Kho Xu Hướng, và **Đối chiếu với video mẫu** kèm nút **Sửa Cảnh X** ở Bước 4).
- **Video tự có sẵn âm thanh gốc (Zero `edge-tts`):**
  - Tích hợp khối **`Audio & Sound Design`** trực tiếp vào motion prompt của `omni-1.2` / `veo-lite` với 3 chế độ: `Giọng nữ tự nhiên + âm thanh gốc (VN)`, `Giọng nam rõ chữ + âm thanh gốc (VN)`, hoặc `Chỉ âm thanh ASMR sản phẩm (Không thoại)`.
  - Dựng thành phẩm `final.mp4` bằng **1-pass FFmpeg filtergraph** bảo toàn kênh âm thanh stereo gốc của từng clip, tự động nhận diện bộ mã hóa phần cứng GPU (`h264_videotoolbox` / `h264_nvenc` / fallback `libx264`), kèm tùy chọn bật/tắt đóng phụ đề tiếng Việt `.ass` vùng an toàn TikTok Shop.
- **Vừa học vừa làm (Dual-Track song song):**
  - **Luồng A (`learner`):** Nhận dữ liệu đo thật từ `forensics-rs` (mốc khung nét nhất từng cảnh, chuyển cảnh, góc máy, BPM, thoại) kết hợp `agy CLI`, hiển thị 4 thẻ bài học tiếng Việt ở Bước 2 và tự lưu công thức kèm báo cáo mổ xẻ vào **Kho Xu Hướng**.
  - **Luồng B (`product_lock` & dựng video):** Tự chọn 2–3 khung khóa sản phẩm nét nhất và sạch chữ/UI TikTok nhất (`pick_best_product_frames`) thay cho mốc thời gian cứng, khóa chặt hình dáng/màu sắc/nhãn/tỷ lệ bàn tay (`ProductLockSpec`), tạo frame **Nano Banana 3** qua `gflow-cli` (`--ref` file cục bộ) và render clip có sẵn âm thanh gốc.
- **Kiểm duyệt 2 chặng & gia cố bảo mật:**
  - **Chặng 1 (Pre-Video Frame QA):** Soi từng frame `nano3` so với ảnh sản phẩm gốc (tối đa 2 lượt tự sửa). Nếu vẫn lỗi sẽ **dừng cứng tại Bước 3** để bảo vệ credit video.
  - **Chặng 2 (Final Video & TikTok Shop Policy QA):** Đối chiếu toàn bộ `final.mp4` (hình ảnh, chữ nhãn, watermark và âm thanh gốc tiếng Việt), nhận báo cáo `compare_remake` ở mức tham khảo (không tự chặn cứng hay trừ `win_score`), tự động làm sạch lời thoại và render lại clip vi phạm chính sách.
  - **Gia cố bảo mật subprocess & cache:** Lọc biến môi trường allowlist đa nền tảng (`scrubbed_cli_env`) khi gọi `agy`, bọc biên dữ liệu không tin cậy (`UNTRUSTED_MEDIA_NOTICE` / `<untrusted_reference_data>`), cache SHA-256 streaming quyền `0o600` trên Unix, từ chối symlink và áp dụng `-nostdin -protocol_whitelist file,pipe` kèm watchdog timeout cho mọi pipe `ffmpeg`/`ffprobe` trong `videolab-forensics`.

## Tải bản cài đặt sẵn (Native 1-file — tích hợp sẵn `ffmpeg` & `ffprobe`)

Tải bản mới nhất tại **[GitHub Releases](https://github.com/tody-agent/videolab/releases/latest)** (xem lịch sử thay đổi tại [CHANGELOG.md](CHANGELOG.md)):

| Nền tảng | File tải về | Cách mở |
|---|---|---|
| 🍎 **macOS Universal (M1–M4 & Intel)** | `VideoLab-Studio-v*-macOS-Universal.dmg` | Mở `.dmg`, kéo **VideoLab Studio.app** vào `Applications` |
| 🍎 **macOS Universal App (ZIP)** | `VideoLab-Studio-v*-macOS-Universal-App.zip` | Giải nén để lấy thẳng **VideoLab Studio.app** |
| 🪟 **Windows 10/11 (64-bit)** | `VideoLab-Studio-v*-Windows-x64-Setup.exe` | Chạy trình cài đặt 1-click NSIS |
| 🪟 **Windows Portable** | `VideoLab-Studio-v*-Windows-x64-portable.zip` | Giải nén & mở trực tiếp `videolab-studio.exe` |

> **Lưu ý mở lần đầu trên macOS:** Vì ứng dụng mã nguồn mở chưa ký chứng chỉ Apple Developer, lần đầu hãy chuột phải → **Open** (hoặc chạy `xattr -dr com.apple.quarantine "/Applications/VideoLab Studio.app"`).

## Build & Chạy từ mã nguồn

Yêu cầu: **Rust** (`cargo` / `rustc` stable 1.88+), **Node.js 22+** & `pnpm`, `ffmpeg` & `ffprobe` (trên Ubuntu/Debian cần thêm gói thư viện hệ thống Tauri v2 để build cửa sổ desktop `src-tauri`: `libwebkit2gtk-4.1-dev libgtk-3-dev libayatana-appindicator3-dev librsvg2-dev patchelf`).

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

Bản cài đặt desktop đã tích hợp sẵn `ffmpeg`, `ffprobe` và động cơ mổ xẻ **`forensics-rs`** (chế độ **Demo nhanh** và tải file `.mp4` hoạt động ngay mà không cần cài thêm). Nếu chạy từ mã nguồn hoặc dùng chế độ **Tự động**:

1. Cài và đăng nhập **`gflow-cli`** (hoặc bấm **Đăng nhập Google Flow** trực tiếp trong mục **Kết nối & Tín dụng**):
   ```bash
   gflow auth login --browser chrome
   gflow auth status --profile default
   ```
2. Đảm bảo **`agy CLI`** và **`yt-dlp`** (kèm `ffmpeg` nếu chạy từ mã nguồn — hoặc bấm **Tự động cài công cụ thiếu** trong mục **Kết nối & Tín dụng**) đã sẵn sàng:
   ```bash
   agy --version
   ffmpeg -version
   yt-dlp --version
   ```
3. Mở mục **Kết nối & Tín dụng** trong ứng dụng, xác nhận thẻ **`forensics-rs`** (*Tích hợp sẵn Pure Rust*), chọn chế độ âm thanh gốc (`Giọng nữ tự nhiên`, `Giọng nam rõ chữ`, hoặc `Chỉ âm thanh ASMR sản phẩm`) và bấm **Kiểm tra lại**.

## Kiến trúc thư mục

```text
videolab/
├── Cargo.toml                  # Rust Workspace (videolab-core + videolab-forensics + videolab-studio)
├── CHANGELOG.md                # Lịch sử phát hành & thay đổi
├── crates/
│   ├── videolab-forensics/     # Pure Rust Forensics Engine (0 C/C++ bindings):
│   │   └── src/
│   │       ├── lib.rs          # Single-pass streaming analyze_video() & re-exports
│   │       ├── models.rs       # Serde models cho báo cáo mổ xẻ & đối chiếu
│   │       ├── media_pipe.rs   # Validate đường dẫn/symlink + pipe ffmpeg/ffprobe an toàn
│   │       ├── shots_transitions.rs # Crop viền tĩnh, histogram 4×4×4 Bhattacharyya, chuyển cảnh
│   │       ├── motion_camera.rs     # Lưới 6×6 Shi-Tomasi, khớp patch, RANSAC similarity
│   │       ├── spatial_visual.rs    # Laplacian, Immerkær noise, TikTok safe-zone & chọn frame SP
│   │       ├── audio_dsp.rs         # rustfft STFT + rolling HPSS, thoại, BPM, beat-sync, SFX
│   │       └── compare.rs           # Đối chiếu 3 trụ (tự renormalize), ASMR/BGM & cảnh báo
│   └── videolab-core/          # Pure Rust Pipeline & API Engine:
│       ├── policies/           # Quy tắc lọc từ khóa TikTok Shop Việt Nam (nhúng vào binary)
│       └── src/
│           ├── config.rs       # Đường dẫn dữ liệu chuẩn OS, mở rộng PATH & find_tool_binary
│           ├── db.rs           # SQLite bundled WAL mode + migration forensics + starter data
│           ├── models.rs       # Serde data models & chuẩn hóa preset âm thanh gốc
│           ├── server.rs       # Axum REST + SSE + HTTP Range 206 streaming + SPA fallback
│           └── pipeline/       # orchestrator, ingestor (3-tier probe), tool_installer,
│                               # agy_client (hardened), gflow_runner, imaging, learner,
│                               # product_lock, script_planner, policy_filter,
│                               # prompt_compiler (native audio), qa_auditor, assembler (1-pass)
├── src-tauri/                  # Tauri v2 Native Desktop shell & OS Save Dialog bridge
├── frontend/                   # React 18 + TypeScript + Vite (Cupertino CSS + native <dialog>)
├── scripts/
│   ├── setup.sh                # Build frontend/dist + cargo build --release + self-check
│   ├── start.sh                # Mở thẳng binary native (hoặc --server) trên macOS/Linux
│   ├── start.bat               # Mở thẳng videolab-studio.exe trên Windows
│   └── build-macos-universal-linux.sh # Cross-compile & ad-hoc sign macOS Universal trên Linux
└── docs/
    ├── screenshots/            # Ảnh chụp giao diện thực tế (Bước 1, Forensics, Đối chiếu, Kho Xu Hướng)
    ├── superpowers/
    │   ├── specs/              # Tài liệu thiết kế kỹ thuật VideoLab Studio & forensics-rs
    │   └── plans/              # Kế hoạch triển khai TDD chi tiết
    └── legacy-glabs/           # Lưu trữ tài liệu tham khảo G-Labs Studio cũ
```

## Phát triển & Kiểm thử

```bash
# Kiểm thử toàn bộ Rust workspace (DB, Forensics DSP/CV, Security, Policy, Orchestrator, Axum E2E)
cargo test --workspace

# (Trên môi trường Linux headless không cài libwebkit2gtk/glib-2.0 cho src-tauri:)
cargo test --workspace --exclude videolab-studio
cargo clippy -p videolab-forensics --all-targets -- -D warnings

# Kiểm thử giao diện Frontend (Vitest)
pnpm --dir frontend test --run

# Build giao diện & đóng gói binary Native Release
pnpm --dir frontend build
cargo build --release
./target/release/videolab-studio --check
```

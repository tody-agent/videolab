# Changelog

Mọi thay đổi đáng chú ý của **VideoLab Studio** được ghi nhận tại đây theo chuẩn [Keep a Changelog](https://keepachangelog.com/vi/1.1.0/).

## [Unreleased]

## [0.3.0] - 2026-12-30

### Thêm mới (Added)
- **Crate thuần Rust `crates/videolab-forensics` (`forensics-rs`, PR [#3](https://github.com/tody-agent/videolab/pull/3)):**
  - **100% Pure Rust (0 thư viện C/C++ `*-sys`):** Chỉ dùng `serde`, `serde_json`, `rustfft`, `which` (`tempfile` cho test), giữ nguyên quy trình cross-compile macOS Universal trên Linux và Windows x64.
  - **Giải mã streaming an toàn (`media_pipe.rs`):** Giới hạn chiều rộng `<= 320px`, chiều cao `<= 640px` (chẵn, tỷ lệ gốc, chống OOM với video tỷ lệ dị biệt), `<= 12 fps`, tối đa `2.160` khung hình (`<= 180s`, gắn cờ `truncated: true` khi dài hơn) và audio `f32le` mono `22050 Hz`.
  - **Phát hiện cảnh & chuyển cảnh (`shots_transitions.rs`):** Cắt viền letterbox tĩnh theo toàn trục thời gian, histogram màu `4×4×4` khoảng cách Bhattacharyya + `luma_mad` ngưỡng cục bộ, phân loại `hard_cut`, `jump_cut`, `fade_black`, `fade_white`, `flash`, `dissolve`, `wipe_slide`, và hỗ trợ `known_boundaries` để giữ khớp 1-1 chỉ số cảnh khi phân tích `final.mp4`.
  - **Ước lượng chuyển động camera (`motion_camera.rs`):** Lưới `6×6` góc Shi-Tomasi (tối đa 8 góc/ô, rolling 3-row gradient), khớp patch coarse-to-fine có early-exit pruning + kiểm tra forward-backward, RANSAC similarity ưu tiên viền (`2.0×`) phân loại `CameraTrajectory`, `MotionRegime` và `dup_frame_ratio`.
  - **Đo không gian & chọn khung khóa sản phẩm (`spatial_visual.rs`):** Tính Laplacian sharpness, nhiễu Immerkær, `flat_ratio`, `palette95`, độ bão hòa, `safe_zone_clean_score` (tránh 12% đỉnh, 22% đáy, 15% mép phải TikTok), `infer_production_guess` và `pick_best_product_frames()`.
  - **Phân tích âm thanh DSP (`audio_dsp.rs`):** STFT (`N_FFT=1024`, `HOP=256`, Hann) dùng `rustfft` kết hợp rolling 17-frame HPSS ring buffer (~35 KB), phát hiện thoại `300–3400 Hz` + điều biến `3–8 Hz`, ước lượng `60–180 BPM` (có guard độ chồng lấp `n - lag >= 16`), tỷ lệ khớp beat `±90ms` (`beat_sync_ratio`) và phân loại `SFX`.
  - **Đối chiếu thành phẩm (`compare.rs`):** `compare_remake()` chấm 3 trụ (*Nhịp cắt 35%*, *Chuyển động máy 35%*, *Âm thanh 30%*, tự chuẩn hóa lại khi thiếu âm thanh hoặc đối chiếu theo `planned_shots`), hỗ trợ `asmr_no_voice`, kiểm tra `raw_clip_rms_dbfs` khi bật `bgm_enabled`, hiển thị nhãn tiếng Việt 1-based (`Cảnh 1`, `Đẩy vào`, ...) và phát hiện `frozen_clip`, `silent_speech_clip`, `pacing_drift`, `camera_mismatch`, `no_audio`.
- **Tích hợp chạy ngầm hai đầu trong `videolab-core`:**
  - Đầu vào: Tự chạy `analyze_video(source.mp4, None)` 1 lần sau `ingest_source`, lưu SQLite và phát SSE `source_forensics_ready`; cấp dữ liệu cho `learner.rs`, chọn 2–3 ứng viên nét nhất cho `product_lock.rs` (thay mốc cứng `22%`/`58%`), gợi ý nhịp/camera cho `script_planner.rs` và `prompt_compiler.rs`.
  - Đầu ra: Tự chạy `analyze_video(final.mp4, Some(&known_boundaries))` theo `AssembleResult.clip_durations` và `compare_remake()` ở Bước 4 (lượt đầu, sau retry QA2, và khi dựng lại 1 cảnh ở `regenerate_single_shot`), phát SSE `output_forensics_ready` và tự xóa forensics cũ nếu bản dựng lại bị lỗi phân tích.
  - Migration SQLite tương thích ngược (`db.rs`): Tự thêm 4 cột nullable `runs.source_forensics_json`, `runs.output_forensics_json`, `runs.forensics_comparison_json`, `trend_formulas.forensics_json` qua `PRAGMA table_info` + `ALTER TABLE`.
- **Giao diện Cupertino Progressive Disclosure (`frontend/`):**
  - Thêm 2 hộp thoại `<dialog closedby="any">` gốc (kèm fallback light-dismiss và bảng responsive `@container`): `ForensicsDetailDialog.tsx` (mở từ nút **Xem mổ xẻ chi tiết** ở Bước 2 hoặc **Chi tiết mổ xẻ** trong Kho Xu Hướng) và `RemakeCompareDialog.tsx` (mở từ nút **Đối chiếu với video mẫu** ở Bước 4 kèm nút **Sửa Cảnh X** nhảy thẳng vào trình sửa cảnh).
  - Cập nhật màn hình **Kết nối & Tín dụng** thay thẻ `rea-video` Python tùy chọn bằng **`forensics-rs`** (*Tích hợp sẵn Pure Rust*), đồng thời giữ tương thích trường `rea_video` trong `GET /api/preflight`.
  - Cập nhật `detailEvents` trong `App.tsx` để tự làm mới ngay khi nhận SSE `source_forensics_ready` / `output_forensics_ready`.

### Bảo mật (Security)
- **Gia cố `crates/videolab-core/src/pipeline/agy_client.rs`:**
  - Lọc biến môi trường allowlist đa nền tảng (`scrubbed_cli_env()` giữ biến hệ thống Windows/Linux/macOS, proxy và `AGY_*`, loại bỏ các khóa API ngoài như `GEMINI_API_KEY`, `OPENAI_API_KEY`, `ANTHROPIC_API_KEY`, `GITHUB_TOKEN`).
  - Gắn khung biên dữ liệu không tin cậy (`UNTRUSTED_MEDIA_NOTICE`) cho mọi lượt gọi có media hoặc thẻ `<untrusted_reference_data>`.
  - Chuyển khóa cache sang **SHA-256** đọc streaming từng khối 64 KB (`agy_cache_v3`), từ chối symlink ở cả media lẫn file cache, đặt quyền `0o600` trên Unix.
- **Gia cố `crates/videolab-forensics/src/media_pipe.rs`:** Kiểm tra file thường, từ chối symlink/ký tự điều khiển/protocol (`://`, `concat:`, `subfile:`, `http:`, `https:`), canonicalize đường dẫn, truyền `-nostdin -protocol_whitelist file,pipe`, và giữ watchdog timeout hoạt động xuyên suốt quá trình đóng tiến trình.

### Thay đổi (Changed)
- **QA Chặng 2 giữ mức tham khảo (`qa_auditor.rs`):** Kết quả và `anomalies` từ `compare_remake()` hiển thị trong `RemakeCompareDialog` và nạp tham khảo cho `agy` khi chạy live; **không** tự đặt `hard_blocked`/`has_soft_warnings`/`retry_route`, **không** trừ `win_score` và tốn **0 credit `gflow`** thêm.
- Đồng bộ tìm binary (`ffmpeg`, `agy`) trong `learner.rs`, `product_lock.rs`, `agy_client.rs` sang `config::find_tool_binary`.

---

## [0.2.2] - 2026-12-29

### Thêm mới & Cải tiến (Added & Changed)
- Nhúng sẵn static `ffmpeg` & `ffprobe` trong gói cài đặt desktop để chạy Demo nhanh và xử lý video mà không cần cài thủ công.
- Bổ sung cơ chế đọc thông số video 3 tầng (`ffprobe` → `ffmpeg` → parser MP4 thuần) và thống nhất `config::find_tool_binary` / mở rộng `PATH` GUI.
- Giữ nguyên đuôi file video tải lên (`.mov`, `.webm`, `.mp4`) và cải thiện fallback mã hóa phần mềm `libx264` trong `assembler.rs`.

---

## [0.2.1] - 2026-12-29

### Sửa lỗi & Cải tiến (Fixed & Added)
- Sửa nhận diện trạng thái đăng nhập `gflow auth status` khi có `cookies_present: True` và hỗ trợ fallback profile mặc định đặt tên tùy chỉnh.
- Tự kế thừa `PATH` từ login shell trên macOS GUI app.
- Thêm nút **Tự động cài công cụ thiếu** (`ffmpeg`, `ffprobe`, `yt-dlp`) và nút **Đăng nhập Google Flow** 1 chạm trong màn hình **Kết nối & Tín dụng**, cùng gợi ý trạng thái sẵn sàng ở Bước 1.

---

## [0.2.0] - 2026-12-28

### Thay đổi lớn (Changed)
- Viết lại toàn bộ VideoLab Studio sang **Native Desktop Tauri v2 + Pure Rust (`crates/videolab-core` + `src-tauri`)**, loại bỏ Python/FastAPI/PyInstaller và `edge-tts`.
- Chuyển sang tạo âm thanh gốc trực tiếp trong video (`omni-1.2` / `veo-lite` với khối `Audio & Sound Design`) và ghép thành phẩm **1-pass FFmpeg** (tự chọn GPU `h264_videotoolbox` / `h264_nvenc` / `libx264`).
- Thiết lập CI cross-compile & ad-hoc sign **macOS Universal (.dmg & .app.zip)** trên `ubuntu-latest` và bộ cài **Windows x64 NSIS / Portable**.
- Port bộ giải gói JSON envelope `agy CLI 1.6.4` và cơ chế tự loại bỏ cache lỗi.

---

## [0.1.1] - 2026-12-28

### Sửa lỗi (Fixed)
- Sửa giải gói JSON envelope (`duration_seconds` / `status`) của `agy CLI 1.6.4` và bỏ qua file cache bị lưu nguyên envelope.

---

## [0.1.0] - 2026-12-28

### Thêm mới (Added)
- Phiên bản đầu tiên của VideoLab Studio với quy trình 4 bước TikTok Affiliate, Dual-Track Learner + Product Lock, QA 2 chặng, Kho Xu Hướng và giao diện Cupertino.

# Thiết kế Kỹ thuật: Tích hợp Động cơ Mổ xẻ & Đối chiếu Video Thuần Rust (`crates/videolab-forensics`)

- **Ngày:** 2026-12-29
- **Nhánh:** `feat/native-forensics-engine`
- **Phạm vi / Quy mô:** Dự án tính năng đầy đủ (Full Project trong monorepo `videolab`)
- **Trạng thái:** Draft — Chờ người dùng duyệt thiết kế

---

## 1. Mục đích & Lý do xây dựng (Intent & Why)

Trong mã nguồn `videolab` v0.2.0 hiện tại (Tauri v2 + Pure Rust), phần tích hợp `rea-video` mới chỉ dừng ở kiểm tra trạng thái sự tồn tại của CLI Python ngoài máy (`which::which("rea-video")` trong `crates/videolab-core/src/pipeline/gflow_runner.rs` và thẻ trạng thái trong `frontend/src/components/ConnectionsView.tsx`), chưa từng được gọi trong pipeline thực tế:

- **Luồng A (`crates/videolab-core/src/pipeline/learner.rs`):** Chỉ dùng `ffmpeg scdet` đơn giản để cắt cảnh rồi ghép tối đa 6 ảnh tĩnh gửi `agy` CLI. Chưa đo được kiểu chuyển cảnh mềm (`fade`, `dissolve`, `wipe/slide`), quỹ đạo góc máy (`push_in`, `pull_out`, `pan`, `tilt`, `handheld`, `ken_burns_still`), độ nét/nhiễu/đặc trưng đồ họa, hay đặc trưng âm thanh DSP (BPM, độ khớp cắt với nhịp beat, tỷ lệ thoại, khoảng lặng, SFX).
- **Luồng B1 (`crates/videolab-core/src/pipeline/product_lock.rs`):** Chỉ trích ứng viên sản phẩm ở 2 mốc thời gian cứng (`22%` và `58%` thời lượng video), dễ dính frame mờ chuyển động hoặc bị chữ/UI TikTok che mất nhãn.
- **Bước 4 (`crates/videolab-core/src/pipeline/qa_auditor.rs` & `orchestrator.rs`):** Chưa có bước đo định lượng trên `final.mp4` để kiểm chứng xem thành phẩm "học theo" video mẫu có khớp nhịp cắt, góc máy và nhịp âm thanh hay không, cũng chưa tự phát hiện sớm các lỗi vật lý như clip đứng hình/lặp frame hoặc rớt tiếng.
- **Bảo mật (`crates/videolab-core/src/pipeline/agy_client.rs` & pipe `ffmpeg`/`ffprobe` mới trong `videolab-forensics`):** Chưa đưa đủ các lớp gia cố đã kiểm toán bên `rea-video` (lọc biến môi trường khi gọi `agy`, khung phân tách dữ liệu không tin cậy chống prompt injection từ video, SHA-256 cache kèm quyền `0o600`, từ chối symlink và whitelist protocol cho pipe `ffmpeg`/`ffprobe` mới).

Thiết kế này viết lại các thuật toán mổ xẻ định lượng cốt lõi của `rea-video` sang **Pure Rust** (`crates/videolab-forensics`) để tạo thành **vòng khép kín hai đầu nhưng chạy ngầm**:
1. **Đầu vào (Mổ xẻ để học & chuẩn bị dựng):** Đo `source.mp4` ngay sau `ingest_source` để nuôi `learner.rs`, chọn khung khóa sản phẩm nét nhất cho `product_lock.rs`, và dẫn hướng góc máy/nhịp cắt cho `script_planner.rs` & `prompt_compiler.rs`.
2. **Đầu ra (Mổ xẻ để hậu kiểm & đối chiếu):** Đo `final.mp4` ngay sau khi ghép xong, so khớp định lượng với bản gốc (hoặc với mục tiêu `shots` / `pinned_formula.forensics`), nạp bằng chứng vào `qa_auditor.rs` Chặng 2.
3. **Giao diện không làm rối người dùng:** Giữ nguyên bố cục 1 màn hình `100dvh` 4 bước hiện tại; toàn bộ mổ xẻ chạy ngầm và chỉ mở `<dialog>` chi tiết khi người dùng bấm nút **Xem mổ xẻ chi tiết** (Bước 2 / Kho Xu Hướng) hoặc **Đối chiếu với video mẫu** (Bước 4).

---

## 2. Mục tiêu, Phi mục tiêu & Điều tối kỵ (Goals, Non-Goals, Anti-Goals)

### Mục tiêu (Goals)
- **100% Pure Rust (`crates/videolab-forensics`), 0 thư viện C/C++:** Chỉ thêm các crate thuần Rust (`rustfft` và `sha2` nếu chưa có trực tiếp trong workspace), bảo toàn tuyệt đối quy trình cross-compile macOS Universal trên `ubuntu-latest` (`.github/workflows/release.yml`, `scripts/build-macos-universal-linux.sh`) và Windows x64 installer.
- **Chạy ngầm nhanh & nhẹ:** Mục tiêu `< 2.0s` trên video TikTok dọc `15–30s`, bộ nhớ tăng thêm `< 60 MB` nhờ giải mã streaming theo cặp frame thay vì giữ toàn bộ video trong RAM. Bước đo và đối chiếu `final.mp4` tiêu tốn **0 lượt gọi `agy` thêm** và **0 credit `gflow`**.
- **Nâng cấp chất lượng khóa sản phẩm & dẫn hướng prompt:** `product_lock.rs` chọn 2–3 ứng viên nét nhất từ các cảnh khác nhau, ưu tiên ít mờ chuyển động và sạch vùng chữ/UI TikTok (tránh 12% đỉnh, 22% đáy, 15% mép phải). `learner.rs`, `script_planner.rs`, và `prompt_compiler.rs` nhận số liệu đo thật (`camera_motion`, `net_zoom_pct`, `motion_regime`, `bpm`, `beat_sync_ratio`, `speech_ratio`).
- **Gia cố bảo mật đồng bộ với kết quả kiểm toán `rea-video`:**
  - `agy_client.rs`: Áp dụng `scrubbed_cli_env()` (chỉ giữ biến môi trường thiết yếu theo allowlist, loại bỏ key API không liên quan), gắn biên phân tách dữ liệu không tin cậy (untrusted-media framing) vào prompt trước khi gọi `agy`, chuyển cache key sang **SHA-256** streaming (thay SHA-1), từ chối symlink khi đọc/ghi cache/media, và đặt quyền file cache `0o600` trên Unix.
  - `media_pipe.rs` (và các chỗ gọi `ffmpeg`/`ffprobe` trong `videolab-forensics`): Kiểm tra file thường/canonicalize/từ chối symlink, truyền `-nostdin -protocol_whitelist file,pipe`, kiểm soát timeout và dung lượng output giới hạn.
- **Xem chi tiết khi cần (Progressive Disclosure):** Cung cấp 2 hộp thoại `<dialog>` gốc gọn nhẹ (`ForensicsDetailDialog.tsx` và `RemakeCompareDialog.tsx`), hỗ trợ đầy đủ `Esc`, light-dismiss và truy cập lại bản mổ xẻ gốc từ **Kho Xu Hướng**.

### Phi mục tiêu (Non-Goals)
- **Không nhúng model ML/ONNX C++ offline:** Không tích hợp `onnxruntime`, `sherpa-onnx`, `rapidocr`, hay `demucs` để tách stem `.wav`, chạy ASR hay OCR hoàn toàn offline (việc hiểu lời thoại và chữ trên hình tiếp tục dùng lượt gọi `agy` sẵn có).
- **Không port các tính năng ngoài luồng TikTok Affiliate:** Không đưa `moments/reveal` (soi mánh ảo thuật), `code-remake` (Remotion), `pdf.py` (headless Chrome), `capsule-cinema`, hay trình xuất báo cáo HTML/VIDEO.md độc lập vào `videolab`.
- **Không thêm Step thứ 5 hay trang cuộn dọc:** Giữ nguyên kiến trúc 4 bước `100dvh` và 4 mục sidebar.

### Điều tối kỵ — coi như thất bại dù chạy được (Anti-Goals)
- Làm gãy CI cross-compile macOS Universal trên `ubuntu-latest` hoặc phát sinh phụ thuộc Python / OpenCV / thư viện động C++.
- Tự động bật modal/popup làm gián đoạn luồng tạo video tự động 1 chạm.
- Để lỗi ở tầng đo đạc phụ (ví dụ video không có track âm thanh, container lạ, video quá ngắn) làm fail cứng cả lượt chạy pipeline (bắt buộc graceful degradation với cảnh báo nhẹ).
- Tự động chặn cứng xuất video (`hard_blocked` / `policy_blocked`) chỉ vì cảnh báo định lượng từ `compare_remake()` thay vì vi phạm chính sách TikTok Shop hoặc watermark.

---

## 3. Các phương án đã cân nhắc (Approaches)

| Phương án | Mô tả | Điểm mạnh | Đánh đổi | Kết luận |
|---|---|---|---|---|
| **Phương án 1: Crate thuần Rust `crates/videolab-forensics`** | Xử lý pixel & âm thanh DSP trực tiếp trên luồng raw `ffmpeg` (`rgb24` + `f32le`) kết hợp `agy` sẵn có; chỉ dùng crate thuần Rust (`image`, `rustfft`, `sha2`) | Nhanh (`< 2s`), chính xác đến từng frame/beat, không tốn thêm lượt `agy`, giữ nguyên 100% CI cross-compile macOS Universal & app nhẹ | Khối lượng code thuật toán Rust lớn hơn Phương án 2; không tách file stem nhạc/lời offline | **ĐÃ CHỌN** |
| **Phương án 2: Chuỗi filter `ffmpeg` (`scdet`/`astats`/`silencedetect`) + mở rộng prompt `agy`** | Chỉ parse log filter sẵn có của `ffmpeg` và đẩy thêm câu hỏi nhận xét sang `agy` | Triển khai nhanh nhất, ít code Rust mới | Không đo được chuyển cảnh mềm, quỹ đạo zoom/pan thực tế, BPM/beat-sync hay độ nét chọn frame SP; phụ thuộc bản build `ffmpeg` và tốn thêm quota `agy` | Loại |
| **Phương án 3: Port đầy đủ mô hình ML offline qua `ort` (ONNX Runtime C++)** | Nhúng thêm `onnxruntime` và tự tải ~200–400 MB model tách stem, ASR, OCR offline | Chạy được ASR/OCR/tách nhạc không cần `agy` | Kéo thư viện C++ dễ làm gãy cross-compile macOS Universal trên Linux, làm app nặng thêm hàng trăm MB và trùng lặp khả năng nghe-nhìn của `agy` | Loại |

---

## 4. Quyết định đã chốt & Quyết định kỹ thuật đề xuất (Decided How vs Builder Calls)

### A. Do người dùng chốt
- Viết lại phần mổ xẻ cốt lõi của `rea-video` sang **Pure Rust** (`crates/videolab-forensics`) và tích hợp native vào `videolab` (bỏ phụ thuộc CLI Python `rea-video`).
- Dùng cho **cả hai đầu**: mổ xẻ video mẫu đầu vào để học hỏi/làm theo, và mổ xẻ `final.mp4` sau khi tạo để kiểm tra mức độ học theo.
- **Chạy ngầm mặc định**, giữ giao diện gọn gàng; khi cần người dùng bấm vào để mở xem chi tiết.
- Chọn **Phương án 1** (xử lý pixel & âm thanh DSP thuần Rust trực tiếp trên luồng raw `ffmpeg` + `agy` sẵn có).
- **Vai trò đối chiếu định lượng ở QA Chặng 2 (1a):** Kết quả và `anomalies` từ `compare_remake()` hiển thị trong `RemakeCompareDialog` và truyền làm ngữ cảnh tham khảo cho prompt `agy` (khi chạy live), **không** tự bật `has_soft_warnings` hay `hard_blocked`, **không** tự trừ `win_score` và **không** tự tiêu credit `gflow` để tạo lại clip.
- **Phạm vi gia cố subprocess media (2a):** Áp dụng đầy đủ kiểm tra đường dẫn/symlink/`-nostdin`/`-protocol_whitelist file,pipe`/timeout trong `crates/videolab-forensics/src/media_pipe.rs` cùng toàn bộ gia cố `agy_client.rs`; giữ nguyên các lệnh `ffmpeg` sẵn có của `videolab-core` (`assembler.rs`, `ingestor.rs`, ...) để không ảnh hưởng `lavfi` và filter phụ đề ASS đa nền tảng.

### B. Quyết định kỹ thuật đề xuất (Builder Calls — để người dùng kiểm tra)
1. **Giới hạn luồng giải mã streaming:** Hình xuất `rgb24` rộng `320px` (tối đa `12 fps` cho đo chuyển động/độ nét; đồng thời hạ xuống ảnh xám `96px` trong bộ nhớ cho đo chuyển cảnh), trần `180s` (`2.160` mẫu). Âm thanh xuất `f32le` mono `22050 Hz`, trần `180s`. Video dài hơn `180s` chỉ phân tích `180s` đầu và đặt cờ `truncated: true`.
2. **Ranh giới cảnh chính xác khi đo `final.mp4`:** `analyze_video()` nhận thêm tham số tùy chọn `known_boundaries: Option<&[(f64, f64)]>`. Với `source.mp4` vẫn chạy dò điểm cắt tự động (blind shot detection); riêng với `final.mp4`, pipeline truyền đúng thời lượng từng clip đã ghép (từ `AssembleResult` / probe `shot_XX.mp4`) để tránh gộp nhầm 2 cảnh tương tự nhau và đảm bảo nút **`Sửa Cảnh X`** mở đúng shot.
3. **Chế độ `demo_mode = true`:** Chạy thật `videolab-forensics` trên `source.mp4` demo và `final.mp4` demo (đều là video thật do `ffmpeg` sinh ra) để cả 2 hộp thoại chi tiết đều hiển thị số liệu đo thực 100%, không cần dữ liệu giả lập riêng.
4. **Thứ tự ưu tiên bản gốc khi đối chiếu (`compare_remake`):** Khi lượt chạy có video nguồn (`skip_ingest = false`), luôn dùng `source_forensics` làm mốc đối chiếu chính (`compared_against: "source_video"`) cho khớp với nhãn nút **Đối chiếu với video mẫu** (ghi chú nếu có thêm công thức ghim). Khi `skip_ingest = true`, dùng `pinned_formula.forensics` nếu có (`"pinned_formula"`), nếu không thì đối chiếu với cấu trúc mục tiêu từ `shots` (`"planned_shots"`).
5. **Xử lý âm thanh dưới `asmr_no_voice`, `bgm_enabled` và thiếu track:**
   - Với `voice_preset == "asmr_no_voice"`: tắt cảnh báo `silent_speech_clip` và bỏ phạt lệch `speech_ratio` (chỉ chấm tính liên tục âm thanh/nhịp).
   - Khi `bgm_enabled == true`: đo `rms_dbfs` / `silent_speech_clip` trên từng clip gốc `shot_XX.mp4` trước khi trộn nhạc nền để nhạc lặp không che mất cảnh bị rớt tiếng.
   - Khi một trong hai video thiếu âm thanh/nhạc hoặc so với `planned_shots` (không có `bpm`/`speech_ratio`), tự chuẩn hóa lại (renormalize) trọng số `35/35/30` trên các trụ đo được.
6. **Migration SQLite tương thích ngược:** Khi mở DB (`crates/videolab-core/src/db.rs`), kiểm tra `PRAGMA table_info` và chạy `ALTER TABLE` thêm các cột nullable: `runs.source_forensics_json`, `runs.output_forensics_json`, `runs.forensics_comparison_json`, `trend_formulas.forensics_json`. Các bản ghi cũ chưa có dữ liệu forensics vẫn deserialize bình thường (`None`).
7. **Cập nhật màn hình `Kết nối & Tín dụng`:** Thay thẻ `rea-video` Python tùy chọn trên `ConnectionsView.tsx` bằng thẻ **`forensics-rs` (Sẵn sàng · Tích hợp sẵn Pure Rust)**; trên JSON phản hồi của `GET /api/preflight`, thêm trường `forensics_engine` và giữ lại trường `rea_video` (ánh xạ tương thích) để không phá vỡ test/contract cũ.

---

## 5. Kiến trúc chi tiết & Luồng dữ liệu (Detailed Architecture)

### 5.1. Cấu trúc crate mới: `crates/videolab-forensics/`

Thêm `"crates/videolab-forensics"` vào `[workspace.members]` trong `Cargo.toml` gốc. Phụ thuộc của `videolab-forensics`: `serde`, `serde_json`, `rustfft`, `sha2`, `hex`, `which`, `tempfile` (tất cả Pure Rust, 0 C/C++ bindings).

```text
crates/videolab-forensics/
├── Cargo.toml
└── src/
    ├── lib.rs               # Public API: analyze_video(path, known_boundaries), pick_best_product_frames(), compare_remake()
    ├── models.rs            # Struct serde đầy đủ cho báo cáo mổ xẻ & đối chiếu
    ├── media_pipe.rs        # Bảo mật đường dẫn/symlink + pipe ffmpeg/ffprobe an toàn
    ├── shots_transitions.rs # Cắt viền tĩnh, histogram 4×4×4 Bhattacharyya, phát hiện chuyển cảnh
    ├── motion_camera.rs     # Lưới 6×6 góc Shi-Tomasi, khớp patch, RANSAC similarity, quỹ đạo camera
    ├── spatial_visual.rs    # Laplacian sharpness, Immerkær noise, flat_ratio, palette95, chọn frame SP
    ├── audio_dsp.rs         # STFT (rustfft) + HPSS, thoại 300–3400Hz, BPM, beat_sync, SFX transients
    └── compare.rs           # Đối chiếu mẫu ↔ thành phẩm, điểm khớp 3 trụ (tự renormalize) & bất thường
```

#### Mô hình dữ liệu cốt lõi (`models.rs`)
- `VideoForensicsReport`:
  - `schema_version`: `u32` (mặc định `1`)
  - `duration_sec`: `f64`, `width`: `u32`, `height`: `u32`, `fps`: `f64`, `has_audio`: `bool`, `truncated`: `bool`
  - `shots`: `Vec<ForensicShot>`
  - `avg_shot_sec`: `f64`
  - `transition_counts`: `HashMap<String, usize>` (các loại: `start`, `hard_cut`, `jump_cut`, `fade_black`, `fade_white`, `flash`, `dissolve`, `wipe_slide`)
  - `production_guess`: `ProductionGuess` (`live_action | ai_generated | code_graphic | still_motion | mixed`, kèm `confidence: f64` và `evidence_vi: Vec<String>`)
  - `audio`: `Option<AudioForensics>`
  - `candidate_frames`: `Vec<CandidateFrame>` (tối đa 3 khung tốt nhất: `timestamp_sec`, `shot_index`, `sharpness`, `safe_zone_score`, `motion_blur_penalty`)
  - `analysis_ms`: `u64`
  - `warnings`: `Vec<String>` (ghi lại degraded mode, ví dụ thiếu kênh âm thanh hoặc video bị cắt ngưỡng `180s`)
- `ForensicShot`:
  - `shot_index`: `usize` (0-based khớp `ShotSpec.shot_index` của `videolab`)
  - `start_sec`: `f64`, `end_sec`: `f64`, `duration_sec`: `f64`
  - `transition_in`: `TransitionKind`
  - `camera`: `CameraTrajectory` (`static | push_in | pull_out | pan_left | pan_right | tilt_up | tilt_down | handheld | ken_burns_still | unknown`, kèm `net_zoom_pct: f64`, `pan_x_pct: f64`, `pan_y_pct: f64`, `stability_score: f64`)
  - `motion_regime`: `MotionRegime` (`static_hold | anchored_pose | articulated_action`)
  - `dup_frame_ratio`: `f64` (`0.0..=1.0`)
  - `spatial`: `SpatialMetrics` (`sharpness`, `noise_sigma`, `flat_ratio`, `palette95`, `saturation`, `safe_zone_clean_score`)
  - `has_speech`: `bool`, `rms_dbfs`: `Option<f64>`
  - `peak_frame_sec`: `f64` (mốc nét nhất trong cảnh)
- `AudioForensics`:
  - `duration_sec`: `f64`, `rms_dbfs`: `f64`, `peak_dbfs`: `f64`, `silent_ratio`: `f64`
  - `speech_ratio`: `f64`, `voice_segments`: `Vec<VoiceSegment>` (`start_sec`, `end_sec`)
  - `music_present`: `bool`, `bpm`: `Option<f64>`, `beat_times_sec`: `Vec<f64>`, `beat_sync_ratio`: `Option<f64>` (tỷ lệ điểm cắt nằm trong `±90ms` quanh beat)
  - `sfx_hits`: `Vec<SfxHit>` (`t_sec`, `kind`: `whoosh | impact | pop | ding | click | hit`, `strength: f64`, `near_cut: bool`)
- `RemakeComparisonReport`:
  - `compared_against`: `"source_video" | "pinned_formula" | "planned_shots"`
  - `overall_match_score`: `u8` (`0..=100`)
  - `pacing_score`: `u8` (trọng số cơ sở **35%**)
  - `camera_motion_score`: `u8` (trọng số cơ sở **35%**)
  - `audio_score`: `Option<u8>` (trọng số cơ sở **30%**, tự chuẩn hóa lại khi không có dữ liệu âm thanh đối chiếu)
  - `source_avg_shot_sec`: `f64`, `output_avg_shot_sec`: `f64`
  - `source_bpm`: `Option<f64>`, `output_bpm`: `Option<f64>`
  - `source_speech_ratio`: `Option<f64>`, `output_speech_ratio`: `Option<f64>`
  - `shot_rows`: `Vec<ShotComparisonRow>` (`shot_index`, `source_camera`, `output_camera`, `source_duration_sec`, `output_duration_sec`, `dup_frame_ratio`, `rms_dbfs`, `status`: `match | warn | drift`, `note_vi: String`)
  - `anomalies`: `Vec<ForensicAnomaly>` (`code`: `frozen_clip | silent_speech_clip | pacing_drift | camera_mismatch | no_audio`, `shot_index: Option<usize>`, `severity`: `"info" | "warn"`, `message_vi: String`)

#### Các thuật toán chính
1. **`media_pipe.rs` (Bảo mật & Streaming):**
   - Hàm `validate_local_media_path(path: &Path) -> Result<PathBuf, String>`: kiểm tra không phải symlink (`fs::symlink_metadata`), là regular file, `fs::canonicalize`, từ chối chuỗi có protocol prefix (`://`, `concat:`, `subfile:`) và control chars.
   - Chạy `ffprobe` / `ffmpeg` với `-nostdin -protocol_whitelist file,pipe`, đọc stdout theo luồng (`BufReader`), giới hạn tổng thời lượng `<= 180s` bằng `-t 180`, có cơ chế kill + timeout rõ ràng.
   - Không mở 2 pass decode nặng: stream 1 xuất `rgb24` ở chiều rộng `320px` (giữ chẵn chiều cao, tốc độ tối đa `12 fps`), lưu ảnh xám thu nhỏ `96px` để chạy `shots_transitions.rs` (hoặc chia đoạn trực tiếp theo `known_boundaries` nếu được truyền vào), đồng thời xử lý trực tuyến cặp frame liền kề cho `motion_camera.rs` và `spatial_visual.rs` (chỉ giữ vài khung mẫu mỗi cảnh để tiết kiệm RAM). Stream 2 (chỉ chạy khi `has_audio == true`) xuất `f32le` mono `22050 Hz`.
2. **`shots_transitions.rs`:**
   - Khi không có `known_boundaries`, tự cắt bỏ viền tĩnh (`crop_box`) như letterbox/banner cố định trước khi đo khác biệt.
   - Với mỗi cặp khung `96px`, tính khoảng cách Bhattacharyya trên histogram màu `4×4×4` (`64` bin), độ lệch tuyệt đối trung bình độ sáng (`luma_mad`), và tỷ lệ pixel đổi đáng kể.
   - Ngưỡng cục bộ thích ứng (so sánh với cửa sổ lân cận) để tách `hard_cut` và `jump_cut`; phân tích đoạn dốc chuyển tiếp mượt (`plateau → ramp → plateau`) để phân loại `fade_black`, `fade_white`, `flash`, `dissolve`, `wipe_slide`.
3. **`motion_camera.rs`:**
   - Trên mỗi cặp frame `320px` (tính ở kênh xám `f32`), chia lưới `6×6` ô, lấy tối đa `8` điểm đặc trưng góc Shi-Tomasi (`min_eigenval`) mỗi ô để nền không bị chủ thể ở giữa lấn át.
   - Khớp chuyển vị từng điểm bằng tìm kiếm patch phân tầng (coarse-to-fine block matching trong Rust thuần), lọc nhất quán forward-backward, rồi chạy **RANSAC similarity transform** (`dx, dy, scale, rotation`) ưu tiên các ô rìa khung hình (`edge` weighted ×2).
   - Từ chuỗi bước theo thời gian, tổng hợp `camera` (`static`, `push_in`, `pull_out`, `pan_left`, `pan_right`, `tilt_up`, `tilt_down`, `handheld`, `ken_burns_still`, `unknown`), `net_zoom_pct`, `dup_frame_ratio` (phát hiện frame lặp/đứng hình), và `motion_regime` (`static_hold`, `anchored_pose`, `articulated_action`).
4. **`spatial_visual.rs`:**
   - Tính Laplacian variance (`sharpness`), ước lượng nhiễu Immerkær (`noise_sigma`), tỷ lệ khối phẳng `8×8` (`flat_ratio`), số màu 4-bit chiếm 95% ảnh (`palette95`), độ bão hòa màu, và `safe_zone_clean_score` (đo mật độ cạnh mạnh/chữ ở dải 12% đỉnh, 22% đáy, 15% phải so với vùng trung tâm).
   - Phân loại sơ bộ `production_guess` (`live_action`, `ai_generated`, `code_graphic`, `still_motion`, `mixed`) kèm lý do tiếng Việt ngắn gọn.
   - `pick_best_product_frames(report, max_count)`: chọn 2–3 mốc `peak_frame_sec` từ các cảnh khác nhau tối ưu hóa `sharpness * safe_zone_clean_score` (loại khung quá tối/quá cháy sáng hoặc `dup_frame_ratio` chuyển cảnh mờ).
5. **`audio_dsp.rs`:**
   - Dùng `rustfft` thực hiện STFT (`N_FFT = 1024`, `HOP = 256`, cửa sổ Hann).
   - Phân tách HPSS đơn giản bằng median filter theo trục thời gian (harmonic bed) và trục tần số (percussive transients).
   - **Thoại:** năng lượng dải `300–3400 Hz` kết hợp điều biến âm tiết `3–8 Hz` → `voice_segments` và `speech_ratio`.
   - **Nhạc & Beat:** theo dõi độ bền năng lượng harmonic qua khoảng nghỉ thoại + tự tương quan onset envelope (`60–180 BPM`) → `bpm`, `beat_times_sec`, `beat_sync_ratio` (tỷ lệ ranh giới cảnh rơi vào `±90ms` quanh beat).
   - **SFX:** các đỉnh năng lượng percussive vượt ngưỡng cục bộ nhưng không nằm đều trên lưới beat / âm tiết thoại → phân loại sơ bộ `whoosh | impact | pop | ding | click | hit`, đánh dấu `near_cut`.
6. **`compare.rs`:**
   - Hàm `compare_remake(reference, output, ctx)` trong đó `ctx` gồm `planned_shots`, `voice_preset`, `bgm_enabled`, và tùy chọn mảng `raw_clip_rms_dbfs: &[Option<f64>]` (đo từ từng `shot_XX.mp4` chưa trộn BGM).
   - Trọng số cơ sở `35%` `pacing_score` / `35%` `camera_motion_score` / `30%` `audio_score`, tự chuẩn hóa lại trên các trụ có đủ dữ liệu.
   - Trường hợp có `source_forensics` (khi `skip_ingest = false`) hoặc `pinned_formula.forensics` (khi `skip_ingest = true`):
     - `pacing_score`: so sánh `avg_shot_sec`, số lượng cảnh và độ tương đồng tỷ lệ thời lượng từng cảnh.
     - `camera_motion_score`: ghép theo chỉ số cảnh `0..N` (hoặc nội suy theo tỷ lệ vị trí thời gian nếu lệch số cảnh), thưởng khi cùng nhóm chuyển động (`push/pull`, `pan/tilt`, `static`, `handheld`), phạt nặng khi cảnh gốc chuyển động nhưng thành phẩm bị đứng hình (`dup_frame_ratio > 0.92`).
     - `audio_score`: nếu `voice_preset == "asmr_no_voice"` thì bỏ kiểm tra `silent_speech_clip` và `speech_ratio`; ngược lại kiểm tra `rms_dbfs < -52 dBFS` trên clip gốc (nếu `bgm_enabled`) hoặc trên `final.mp4`, và so sánh `beat_sync_ratio` nếu cả hai đều có nhạc nền.
   - Trường hợp `skip_ingest = true` và công thức ghim không có `forensics`: đối chiếu `output` trực tiếp với `planned_shots` (so khớp thời lượng dự kiến vs thực tế, hướng `camera_angle`, clip có tiếng ở cảnh có `script_vi` khi khác `asmr_no_voice`, và kiểm tra `dup_frame_ratio`).

---

### 5.2. Tích hợp vào `crates/videolab-core`

1. **Gia cố `agy_client.rs` (từ kết quả kiểm toán `rea-video`):**
   - `scrubbed_cli_env()`: lọc môi trường theo allowlist đa nền tảng:
     - Chung: `PATH`, `HOME`, `LANG`, `LC_*`, `TMPDIR`, `TEMP`, `TMP`, `TERM`, `SHELL`, `SSL_CERT_*`, `REQUESTS_CA_BUNDLE`, `NODE_EXTRA_CA_CERTS`, `HTTPS_PROXY`, `HTTP_PROXY`, `NO_PROXY`, `https_proxy`, `http_proxy`, `no_proxy`.
     - Windows: `USERPROFILE`, `LOCALAPPDATA`, `APPDATA`, `SYSTEMROOT`, `WINDIR`, `COMSPEC`, `PATHEXT`, `HOMEDRIVE`, `HOMEPATH`, `SYSTEMDRIVE`.
     - Linux desktop/keyring: `XDG_*`, `DBUS_SESSION_BUS_ADDRESS`, `USER`, `LOGNAME`.
     - Biến auth riêng cho `agy` (nếu có): `AGY_*`. Tuyệt đối loại bỏ các khóa API không liên quan (`GEMINI_API_KEY`, `OPENAI_API_KEY`, `ANTHROPIC_API_KEY`, `GITHUB_TOKEN`, ...).
   - Gắn tiền tố biên dữ liệu không tin cậy (untrusted-media notice) cho mọi lượt gọi `ask_json` có media hoặc văn bản lấy từ video.
   - Đổi `compute_cache_key` sang **SHA-256** streaming theo từng chunk (thay `fs::read` toàn bộ file vào RAM và thay `Sha1`).
   - Từ chối symlink cho cả media đầu vào và file cache; đặt quyền `0o600` khi ghi cache trên Unix (`std::os::unix::fs::PermissionsExt`).
2. **`learner.rs`:**
   - Nhận thêm `forensics: Option<&VideoForensicsReport>`.
   - Ưu tiên dùng danh sách `shots` / `transition_in` / `peak_frame_sec` từ `forensics` để trích `contact_sheet.jpg` (fallback `extract_scenes_ffmpeg_sync` hiện có nếu `forensics` là `None` hoặc lỗi).
   - Bổ sung tóm tắt định lượng (số cảnh, kiểu chuyển cảnh, hướng camera, `bpm`, `beat_sync_ratio`, `speech_ratio`, `production_guess`) vào prompt của `agy` (có bọc biên dữ liệu không tin cậy), đồng thời gắn `formula.forensics` trước khi lưu `trend_formulas`.
3. **`product_lock.rs`:**
   - Nhận thêm `forensics: Option<&VideoForensicsReport>`.
   - Khi khóa từ `source_video` (không có `custom_product_photos`), dùng `pick_best_product_frames()` (tối đa 3 mốc `peak_frame_sec`) để trích `candidate_*.png` thay cho mảng cứng `[0.22, 0.58]`; chỉ fallback về `[0.22, 0.58]` nếu `forensics` không có ứng viên hợp lệ.
4. **`script_planner.rs` & `prompt_compiler.rs`:**
   - Truyền thông số `forensics` của video mẫu (nhịp cắt đo thật, kiểu camera từng cảnh gốc, `motion_regime`) làm gợi ý mềm cho `plan_script` (giữ nguyên toàn bộ quy tắc lọc chính sách TikTok Shop và grounded product facts).
   - `compile_motion_prompt` dùng gợi ý `motion_regime` / hướng camera gọn nhẹ (tôn trọng ràng buộc `low_motion` khi retry `motion_morph`).
5. **`qa_auditor.rs`:**
   - `audit_video_stage2` nhận thêm `comparison: Option<&RemakeComparisonReport>`.
   - Truyền tóm tắt đối chiếu và `anomalies` định lượng (clip đứng hình `frozen_clip`, rớt tiếng `silent_speech_clip`, lệch nhịp/góc máy) làm ngữ cảnh tham khảo cho prompt `agy` (khi chạy live) và cung cấp dữ liệu hiển thị cho `RemakeCompareDialog`.
   - `evaluate_stage2` **không bao giờ** tự đặt `hard_blocked = true`, `has_soft_warnings = true`, hoặc `retry_route` chỉ từ các bất thường của `compare_remake()` (bảo toàn hành vi `demo_mode` E2E hiện có: `status == "completed"`, `win_score_delta == 2`).
6. **`orchestrator.rs`:**
   - Trong `start_run_locked`, ngay sau khi có `source_video_path`: chạy `videolab_forensics::analyze_video(path, None)` 1 lần trong `tokio::task::spawn_blocking` (nếu `run.source_forensics` chưa có). Lưu `runs.source_forensics_json` và phát sự kiện SSE `source_forensics_ready`. Nếu lỗi → log warning + tiếp tục với `None`.
   - Chia sẻ `source_forensics` cho cả Luồng A (`learner`) và Luồng B1 (`product_lock`), sau đó truyền vào Luồng B2 (`script_planner`).
   - Trong `run_stage4_and_qa2_locked` (cả lượt đầu lẫn sau retry QA2) và trong nhánh rebuild Bước 4 của `regenerate_single_shot`: chạy `videolab_forensics::analyze_video(&final_mp4, Some(&known_boundaries))` (và đo `rms_dbfs` clip gốc `shot_XX.mp4` khi `bgm_enabled == true`), rồi gọi `compare_remake()`, lưu `output_forensics_json` và `forensics_comparison_json`, phát sự kiện SSE `output_forensics_ready`, và truyền `comparison` vào `audit_video_stage2`.
   - Đảm bảo `run_stage4_and_qa2_locked` gọi `compare_remake()` với **giới hạn thời gian hợp lý** để không bao giờ treo Bước 4.
7. **`models.rs`, `db.rs`, `server.rs`:**
   - Mở rộng `RunRecord`, `TrendFormula`, `RunPatch` thêm các trường optional (`source_forensics`, `output_forensics`, `forensics_comparison`, `forensics`).
   - `GET /api/runs/:id` (`RunDetail`) và `GET /api/library/formulas` (hoặc `/api/formulas` hiện có) tự trả về JSON đã parse (mặc định `null` nếu bản ghi cũ).
   - Cập nhật `GET /api/preflight` trong `gflow_runner.rs`: thêm `"forensics_engine": { "installed": true, "mode": "native-rust" }` và giữ tương thích khóa `rea_video`.

---

### 5.3. Giao diện người dùng (`frontend/src/`)

Giữ nguyên 100% khung cố định `100dvh`, 4 bước và 4 mục sidebar. Hai hộp thoại mới tái sử dụng đúng pattern `<dialog>` native (accessibility `aria-labelledby`, `Esc`, `closedby="any"` kèm fallback light-dismiss) của `ShotEditorDialog.tsx`:

1. **Bước 2 (`Step2Learn.tsx`):**
   - Trong hàng thông số / footer dưới 4 thẻ bài học, thêm nút gọn **`Xem mổ xẻ chi tiết`** (bật khi `run.source_forensics` đã sẵn sàng; nếu đang chạy thì hiện trạng thái nhẹ `"Đang đo thông số..."`).
   - Khi bấm, mở **`ForensicsDetailDialog.tsx`**:
     - Tóm tắt 4 chỉ số ngang: *Số cảnh*, *Nhịp cắt trung bình*, *BPM / % cắt khớp beat*, *Phỏng đoán cách quay (`production_guess`)*.
     - Dòng âm thanh: *Tỷ lệ thoại*, *Âm lượng (RMS dBFS)*, *Số điểm nhấn SFX*.
     - Bảng danh sách cảnh: `#`, *Thời gian*, *Chuyển cảnh*, *Góc máy / Zoom %*, *Mức chuyển động*, *Thoại*, *Độ nét*.
2. **Kho Xu Hướng (`TrendLibraryView.tsx`):**
   - Trên mỗi thẻ công thức có `formula.forensics != null`, thêm nút phụ nhỏ **`Chi tiết mổ xẻ`** mở lại chính `ForensicsDetailDialog.tsx` ở chế độ xem công thức đã lưu.
3. **Bước 4 (`Step4AuditExport.tsx`):**
   - Bên cạnh tiêu đề/badge `Kiểm duyệt TikTok Shop Việt Nam` (hoặc ngay dưới 4 dòng kiểm duyệt), thêm nút gọn **`Đối chiếu với video mẫu`** (hiển thị kèm điểm khớp nhanh ví dụ **`92%`** khi có `run.forensics_comparison`).
   - Khi bấm, mở **`RemakeCompareDialog.tsx`**:
     - Thanh điểm tổng thể **`overall_match_score`** + 3 thanh trụ điểm (*Nhịp & cấu trúc 35%*, *Góc máy & chuyển động 35%*, *Âm thanh & nhịp thoại 30%*).
     - Danh sách bất thường định lượng (nếu có: clip đứng hình, rớt tiếng, lệch nhịp/góc máy).
     - Bảng đối chiếu từng cảnh **Mẫu ↔ Thành phẩm** (`Cảnh #`, `Góc máy gốc ↔ mới`, `Thời lượng gốc ↔ mới`, `Tỷ lệ lặp frame`, `Âm lượng`, trạng thái `Khớp / Lưu ý / Lệch`) kèm nút **`Sửa Cảnh X`** gọi thẳng `onJumpToShot(idx)` và đóng dialog.
4. **Kết nối & Tín dụng (`ConnectionsView.tsx`):**
   - Cập nhật thẻ `rea-video` thành **`forensics-rs`** (`Sẵn sàng` — *"Tích hợp sẵn Pure Rust (DSP + chuyển động + đối chiếu)"*, hint `"Không cần cài Python hay rea-video"`).

---

### 5.4. Chiến lược kiểm thử (TDD & Verification)

- **Unit & integration tests trong `crates/videolab-forensics`:** Dùng `ffmpeg` sinh các video tổng hợp nhỏ (2 màu cắt cứng để kiểm chứng `hard_cut`; zoom/pan bằng `zoompan` filter để kiểm chứng `push_in`/`pan`; khung đứng yên lặp frame để kiểm chứng `frozen_clip` / `dup_frame_ratio`; sóng sine/click đều theo 120 BPM + đoạn câm để kiểm chứng `bpm`/`beat_sync_ratio`/`silent_speech_clip`). Kiểm tra cả nhánh video không có audio, symlink rejection và giới hạn protocol.
- **Tests trong `crates/videolab-core`:** Test migration SQLite trên DB cũ chưa có cột forensics; test `agy_client` (`scrubbed_cli_env`, untrusted framing, SHA-256 cache `0o600`, từ chối symlink); test `learner` + `product_lock` ưu tiên `source_forensics`; test `qa_auditor` giữ nguyên không `hard_blocked` từ cảnh báo định lượng; test `orchestrator` chạy demo E2E sinh đủ `source_forensics`, `output_forensics`, `forensics_comparison` trong `RunDetail`.
- **Frontend tests (`vitest`):** Test hiển thị nút `Xem mổ xẻ chi tiết`, `Đối chiếu với video mẫu`, mở/đóng 2 `<dialog>`, nút `Sửa Cảnh X` nhảy đúng shot, và thẻ `forensics-rs` trong `ConnectionsView`.
- **CI Cross-compile check:** `cargo check --workspace` và `cargo test --workspace` + `pnpm --dir frontend test --run` + `pnpm --dir frontend build` (và đảm bảo không thêm bất kỳ crate `*-sys`/C++ nào vào `Cargo.lock`).

---

## 6. Những phần để dành cho người lập kế hoạch & thi công (What's Left to the Builder)

- Tinh chỉnh chính xác các hằng số/ngưỡng nội bộ của Shi-Tomasi, block matching, RANSAC inlier ratio, HPSS median window và Laplacian normalization sao cho ổn định trên cả video tổng hợp trong test lẫn video TikTok quay thực tế.
- Chi tiết bố cục CSS Cupertino, responsive breakpoint, màu pill và khoảng cách bên trong `ForensicsDetailDialog.tsx` và `RemakeCompareDialog.tsx` (bám sát biến CSS hiện có trong `frontend/src/styles/cupertino.css`).
- Thứ tự chia nhỏ các task TDD trong file kế hoạch triển khai ở bước `writing-plans`.

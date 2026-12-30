# Thiết kế Kỹ thuật: Tích hợp Động cơ Nhận dạng Lời thoại Thuần Rust (`tinyasr`) Hai Đầu vào `videolab`

- **Ngày:** 2026-12-30
- **Nhánh:** `feat/tinyasr-speech-analysis`
- **Phạm vi / Quy mô:** Dự án tính năng đầy đủ (Full Project trong monorepo `videolab`)
- **Trạng thái:** Draft — Chờ người dùng duyệt thiết kế

---

## 1. Mục đích & Lý do xây dựng (Intent & Why)

Trong `videolab` sau khi tích hợp `crates/videolab-forensics` (PR #3), tầng phân tích âm thanh (`audio_dsp.rs`) mới dừng ở mức tín hiệu DSP (`rms_dbfs`, `speech_ratio`, `voice_segments`, `bpm`, `beat_sync_ratio`, `sfx_hits`) mà chưa chuyển được giọng nói thành nội dung văn bản:

- **Đầu vào (`crates/videolab-core/src/pipeline/learner.rs` & `script_planner.rs`):** Để hiểu nội dung lời thoại và ngôn ngữ của video mẫu, `learner.rs` hiện phải đính kèm cả file `source.mp4` nặng cùng `contact_sheet.jpg` gửi sang `agy CLI` — vừa chậm, vừa phải chờ phản hồi của `agy` mới biết ngôn ngữ và cấu trúc thoại gốc.
- **Đầu ra (`crates/videolab-core/src/pipeline/qa_auditor.rs` & `orchestrator.rs`):** Bộ lọc từ cấm TikTok Shop (`policy_filter::check_text_policy`) mới kiểm tra trên file phụ đề dự kiến (`subtitles.srt`), chưa tự nghe được lời thoại *thực tế* mà model video (`omni-1.2` / `veo-lite`) đọc ra trong `final.mp4` (dễ bỏ sót trường hợp AI đọc lệch kịch bản, tự chen từ cấm, hoặc trượt sang ngoại ngữ khác khi chưa có `agy` kiểm tra).

Thiết kế này tích hợp **`dkaraush/tinyasr`** (thư viện ASR + Silero VAD + Language ID `tinylid` viết **100% Pure Rust, 0 dependency, `#![deny(unsafe_code)]`, giấy phép Apache-2.0**) vào cả hai đầu của `videolab-forensics` & `videolab-core`:
1. **Nhanh và ưu tiên 3 ngôn ngữ thực chiến:** Nhận diện ngôn ngữ (`tinylid`) và bóc tách lời thoại có mốc thời gian ngay tại chỗ (~0.3–1.5s cho clip 15–30s), ưu tiên **Tiếng Việt (`vi`)**, **Tiếng Anh (`en`)**, **Tiếng Trung (`zh`)**.
2. **Lộ trình chuyển đổi an toàn:** Giai đoạn đầu mặc định chạy **song song** với `agy` (`asr_mode = "parallel"`) để đối chiếu và bổ sung bằng chứng lời thoại cho `learner`, `script_planner`, `qa_auditor`.
3. **Công tắc giảm tải `agy`:** Cung cấp chế độ **`fast_offload`** trong cài đặt để ở Bước 2 chỉ gửi `contact_sheet.jpg` + lời thoại `tinyasr` + số liệu forensics thay vì gửi toàn bộ file `source.mp4` sang `agy` (tự động fallback gửi kèm video nếu chưa tải model hoặc gặp ngôn ngữ ngoài `vi`/`en`/`zh`).

---

## 2. Mục tiêu, Phi mục tiêu & Điều tối kỵ (Goals, Non-Goals, Anti-Goals)

### Mục tiêu (Goals)
- **100% Pure Rust, 0 thư viện C/C++:** Giữ nguyên tuyệt đối khả năng cross-compile macOS Universal trên `ubuntu-latest` (`scripts/build-macos-universal-linux.sh`) và Windows x64 installer (`.github/workflows/release.yml`).
- **Không phình repo git hay bộ cài đặt:** Vendor riêng phần mã nguồn Rust Apache-2.0 của `tinyasr` (~742 KB, 23 file tại commit `c2e03f26442ab2e4b9e14c3919a85eede2f86d84`) vào `crates/tinyasr/`; **không** khai báo `git = "https://github.com/dkaraush/tinyasr"` trong `Cargo.toml` (vì repo gốc nặng ~2.0 GB do commit sẵn 75 model `.tzf.gz`).
- **Quản lý model tải theo nhu cầu & toàn vẹn cao:** Lưu model giải nén tại `data_dir/models/tinyasr/`; tải `.gz` theo yêu cầu 1 chạm từ mirror cố định (HuggingFace primary + GitHub raw fallback), xác thực **SHA-256 trên payload sau giải nén** bằng `flate2` thuần Rust (trần giải nén `<= 256 MiB` chống zip-bomb), từ chối symlink, quyền file `0o600` trên Unix và đổi tên nguyên tử.
- **Tái sử dụng luồng audio sẵn có (0 lần gọi `ffmpeg` thêm):** Dùng ngay hàm `tinyasr::lid::resample()` (windowed-sinc thuần Rust) chuyển PCM mono `22_050 Hz` sẵn có trong `videolab-forensics` sang `16_000 Hz`.
- **Tương thích ngược & suy giảm êm (Graceful Degradation):** Mọi trường JSON mới trên `AudioForensics`, `ForensicShot`, `RemakeComparisonReport`, `ShotComparisonRow`, `AppSettings` đều dùng `#[serde(default)]` (không cần migration cột SQLite mới). Thiếu model, gặp ngôn ngữ ngoài `vi`/`en`/`zh`, video câm hoặc lỗi ASR không bao giờ làm sập pipeline.
- **Giữ nguyên bố cục 4 bước `100dvh`:** Chỉ bổ sung thẻ quản lý model + 1 mục chọn chế độ ASR trong `ConnectionsView`, khối hiển thị lời thoại gọn trong `ForensicsDetailDialog` và `RemakeCompareDialog`, và cập nhật nhãn nút/ngôn ngữ sớm tại `Step2Learn`.

### Phi mục tiêu (Non-Goals)
- Không tạo màn hình/tab độc lập hay endpoint `/api/transcribe` cho file media rời ngoài luồng pipeline hiện có.
- Không đóng gói sẵn các file model `.tzf` (~35–111 MiB) vào binary hoặc gói cài `.dmg`/`.exe`.
- Không thay thế `agy` ở các tác vụ hiểu hình ảnh (khóa sản phẩm `product_lock`, QA Chặng 1, kiểm tra watermark/nhất quán hình ảnh ở QA Chặng 2).
- Không dùng chế độ live microphone streaming (`tinyasr::Session`), chỉ dùng `tinyasr::Transcription` (full-context second pass) + `tinyasr::lid::Model`.

### Điều tối kỵ (Anti-Goals)
- Kéo repo 2.0 GB vào Cargo hoặc phát sinh bất kỳ crate `*-sys`/C++ nào trong `Cargo.lock`.
- Phá vỡ các bài test E2E hiện có (`demo_mode` phải tiếp tục trả `status == "completed"`, `win_score_delta == 2`, `qa2.passed == true`, không dính cảnh báo giả `NoSpeech`/`ScriptDrift` từ âm chuông demo tổng hợp).
- Để kết quả ASR tự chặn cứng xuất video (`hard_blocked = true`) trong giai đoạn đầu khi chưa có xác nhận từ `agy` / `subtitles.srt`.
- Để văn bản lời thoại trích từ video mẫu thoát khỏi biên phân tách `<untrusted_reference_data>` gây prompt injection.

---

## 3. Các phương án đã cân nhắc (Approaches)

| Phương án | Mô tả | Điểm mạnh | Đánh đổi | Kết luận |
|---|---|---|---|---|
| **Phương án A: Tích hợp 2 đầu vào `videolab-forensics` + song song & công tắc giảm tải `agy`** | Vendor `crates/tinyasr`, chạy `tinylid` + `tinyasr` trên cả `source.mp4` và `final.mp4`, mặc định chạy song song với `agy` (`parallel`) kèm công tắc `fast_offload` bỏ gửi `source.mp4` ở Bước 2 | Phục vụ trọn vẹn cả học video mẫu lẫn hậu kiểm lời thoại thực tế ở Bước 4; tái dùng toàn bộ hạ tầng forensics/SQLite/SSE; giữ nguyên layout 4 bước và lộ trình giảm dần `agy` mượt mà | Chạm cả 2 đầu pipeline và 2 dialog chi tiết | **ĐÃ CHỌN** |
| **Phương án B: Chỉ tích hợp đầu vào (`source.mp4`)** | Chỉ chạy `tinyasr` cho Bước 2 (`learner` + `script_planner`), bỏ qua `final.mp4` ở Bước 4 | Ít code hơn (~65% phương án A) | Không phát hiện được AI đọc lệch kịch bản, trượt ngôn ngữ hay lọt từ cấm trong âm thanh thật ở Bước 4 | Loại |
| **Phương án C: Công cụ/API bóc lời thoại file độc lập (`/api/transcribe`)** | Thêm API & panel thả file rời để bóc băng/SRT độc lập ngoài pipeline | Tiện dùng như công cụ bóc băng đa năng | Phá vỡ khung 4 bước gọn nhẹ và không tự rút ngắn thời gian chờ `agy` trong luồng tạo video | Loại |

---

## 4. Quyết định đã chốt & Quyết định kỹ thuật đề xuất (Decided How vs Builder Calls)

### A. Do người dùng chốt
- Tích hợp `dkaraush/tinyasr` vào **`videolab`** theo **Phương án A** (2 đầu vào `videolab-forensics`, chạy song song trong giai đoạn đầu, có công tắc giảm tải `agy`).
- Ưu tiên 3 ngôn ngữ: **Tiếng Việt (`vi`)**, **Tiếng Anh (`en`)**, **Tiếng Trung (`zh`)**.

### B. Quyết định kỹ thuật đề xuất (Builder Calls — mời người dùng kiểm tra khi duyệt)
1. **Xác thực SHA-256 trên file sau giải nén + ghim commit bất biến ở cả 2 mirror:** Qua kiểm chứng thực tế, 3/5 file `.gz` (`tinylid.bin.gz`, `vi.tzf.gz`, `zh.tzf.gz`) khác nhau vài byte metadata header gzip giữa HuggingFace và GitHub raw, nhưng **cả 5/5 đều giải nén ra đúng 1 mã SHA-256 giống hệt nhau từng bit**. Vì vậy manifest sẽ ghim commit bất biến ở cả 2 mirror (HuggingFace `0b8ad96c026b90e3d47e20fa2b3d7b0c87a68239` + GitHub `c2e03f26442ab2e4b9e14c3919a85eede2f86d84`) và kiểm SHA-256 trên luồng dữ liệu **đã giải nén** (có trần `<= 256 MiB`); nếu mirror 1 lỗi mạng hoặc lệch hash sẽ tự fallback sang mirror 2.
2. **Gộp thiết lập ASR thành 1 trường `asr_mode` duy nhất trong `AppSettings`:** Dùng 3 trạng thái `"parallel"` (mặc định giai đoạn đầu), `"fast_offload"` (giảm tải `agy` ở Bước 2), `"off"` (tắt ASR cục bộ) — tránh cặp cờ dư thừa `asr_enabled + asr_mode` gây trạng thái mâu thuẫn.
3. **Kích hoạt `SpeechLanguageMismatch` và `ScriptDrift` kể cả khi không trả `AsrStatus::Ok`:**
   - Nếu người dùng chỉ tải gói nhẹ Tiếng Việt (~41 MB) mà AI ở `final.mp4` lại nói tiếng Anh (`ModelNotInstalled`) hoặc tiếng Hàn/Nhật (`UnsupportedLanguage`) với độ tin cậy `tinylid >= 0.75`, `compare.rs` vẫn phát `SpeechLanguageMismatch` và ghi rõ vào `OutputTranscriptComparison` (thêm trường `status` và `note_vi`).
   - Nếu `final.mp4` không phải `asmr_no_voice` và kịch bản có lời thoại (`>= 6` từ) nhưng Silero VAD trả `NoSpeech` (nhạc nền/foley giữ RMS > `-52 dBFS` nhưng không có tiếng người), phát 1 cảnh báo tổng thể `ScriptDrift`.
4. **Tắt ASR trên `demo_mode`:** `render_demo_clip_sync` tạo âm thanh chuông/sine tổng hợp kèm 4 kịch bản mẫu tiếng Việt; trong `demo_mode`, `orchestrator.rs` truyền `asr = None` để giữ test E2E nhanh, ổn định và không sinh cảnh báo giả dù máy đã tải sẵn model.
5. **Giữ kết quả hậu kiểm lời thoại ở QA Chặng 2 ở mức tham khảo (Informational-Only) trong giai đoạn đầu:** Đồng bộ với quyết định ở PR #3, các cảnh báo `SpeechLanguageMismatch`, `ScriptDrift` và `policy_warnings_vi` từ `tinyasr` được hiển thị rõ trong `RemakeCompareDialog` và nạp vào prompt cho `agy` QA Chặng 2 xác nhận, **không** tự đặt `hard_blocked = true` hay `has_soft_warnings = true` độc lập (tránh chặn oan do nhận diện nhầm tên thương hiệu trên giọng AI nhiễu).
6. **Cache model tiết kiệm RAM trong tiến trình:** Giữ thường trực 1 `Arc<tinyasr::lid::Model>` (~33 MB RAM) và tối đa **1** `Arc<tinyasr::Models>` ngôn ngữ gần nhất (~120 MB RAM, tự đổi khi chuyển ngôn ngữ) với số luồng `available_parallelism().clamp(1, 4)`. Không tải `tinypar.tpar.gz` ở v1 vì clip TikTok Affiliate ngắn (`15–60s`) đã căn theo từng câu và từng cảnh.
7. **Nâng timeout forensics lên `45s`:** Tăng `FORENSICS_TIMEOUT_SEC` từ `25s` lên `45s` để đủ biên chạy `tinyasr` cho video dài tới `180s` trên máy CPU cũ, trong khi clip `15–30s` thực tế vẫn hoàn tất trong ~1–2s.

---

## 5. Kiến trúc chi tiết & Luồng dữ liệu (Detailed Architecture)

### 5.1. Crate nội bộ mới: `crates/tinyasr/`
- Thêm `"crates/tinyasr"` vào `[workspace.members]` của `Cargo.toml` gốc.
- Sao chép nguyên vẹn `src/**` và `LICENSE` từ `dkaraush/tinyasr` commit `c2e03f26442ab2e4b9e14c3919a85eede2f86d84` (~742 KB, 23 file), kèm `crates/tinyasr/UPSTREAM.md` ghi rõ nguồn, giấy phép Apache-2.0, commit SHA.
- `crates/tinyasr/Cargo.toml`: `edition = "2024"`, `license = "Apache-2.0"`, `[lib] crate-type = ["rlib"]`, `[features] default = ["std"]; std = []`, `[dependencies]` trống, bỏ `[profile.release]` để không tạo cảnh báo Cargo workspace.

### 5.2. Mở rộng `crates/videolab-forensics/`
Thêm phụ thuộc thuần Rust vào `crates/videolab-forensics/Cargo.toml`:
- `tinyasr = { path = "../tinyasr" }`
- `flate2 = { version = "1", default-features = false, features = ["rust_backend"] }` (đã dùng `miniz_oxide` trong `Cargo.lock`)
- `sha2 = "0.10"`, `hex = "0.4"`

#### Module mới: `crates/videolab-forensics/src/asr.rs`
1. **Bảng manifest model ghim bất biến (`AsrModelSpec`):**
   - Primary base: `https://huggingface.co/TelegramMessenger/TinyASR/resolve/0b8ad96c026b90e3d47e20fa2b3d7b0c87a68239/models`
   - Fallback base: `https://raw.githubusercontent.com/dkaraush/tinyasr/c2e03f26442ab2e4b9e14c3919a85eede2f86d84/models`

   | Vai trò / Mã | File lưu đĩa | Archive tải | Dung lượng tải | SHA-256 file sau giải nén (đã đối chiếu khớp 2 mirror) | Mã ngôn ngữ `tinyasr` |
   |---|---|---|---|---|---|
   | Core VAD | `silero_vad.onnx` | `silero_vad.onnx.gz` | 1.9 MiB | `f6f4407b41e05e277e7f5cfd9b9ae957b1dfe763c6076a934734c0b448e09b31` | — |
   | Core LID | `tinylid.bin` | `tinylid.bin.gz` | 3.8 MiB | `fd4535843d26625a3267b5ca269e145007c62188da718672930bb409653e64bc` | — |
   | Tiếng Việt (`vi`) | `vi.tzf` | `vi.tzf.gz` | 35.1 MiB | `6c4f2ad58ad6444bae8c636c98d0ed6ef8305f266bac5769d948dcb366ade31f` | `"vi"` |
   | Tiếng Anh (`en`) | `en-ru-uk.tzf` | `en-ru-uk.tzf.gz` | 33.4 MiB | `78ab8bfdf294829dcc804ec9403283bb9ce4e69483ea59812c49ea5934b7ee69` | `"en"` |
   | Tiếng Trung (`zh`) | `zh.tzf` | `zh.tzf.gz` | 37.2 MiB | `77e634e6b16298862169df056b9f279dc9d4fd13f982eccc4f690c86a35e1bdd` | `"zh-Hans"` |

2. **Kiểm tra trạng thái model (`inspect_asr_models`):**
   - Kiểm tra `models_dir` và từng file không phải symlink (`symlink_metadata`), là regular file có kích thước > 0.
   - Trả về `AsrModelsStatus { models_dir, core_ready, installed_languages, available_languages }`.
3. **Luồng nhận diện & chuyển lời thoại (`transcribe_pcm_22k`):**
   - Resample PCM `22_050 Hz` -> `16_000 Hz` bằng `tinyasr::lid::resample(&pcm, AUDIO_SAMPLE_RATE, tinyasr::SAMPLE_RATE)`.
   - Nếu thiếu `silero_vad.onnx` hoặc `tinylid.bin`: trả `AsrStatus::ModelNotInstalled` kèm `note_vi` hướng dẫn vào *Kết nối & Tín dụng*.
   - Nạp/dùng lại `Arc<tinyasr::lid::Model>` từ cache RAM (đã `set_vad` + `set_threads(1..=4)`), gọi `lid.detect(&pcm_16k, &[])`:
     - `None` -> trả `AsrStatus::NoSpeech`, `detected_language: Some("silent")`.
     - `Some((lang, p))` với `lang` không thuộc `vi`/`en`/`zh` và `p >= 0.50` -> trả `AsrStatus::UnsupportedLanguage`, `detected_language: Some(lang)`, `language_confidence: Some(p)`.
     - Nếu `lang` thuộc `vi`/`en`/`zh` (hoặc `zh-Hans`/`zh-Hant` -> `"zh"`): chọn gói tương ứng. Nếu `p < 0.50`, chạy thêm `lid.detect(&pcm_16k, &["vi", "en", "zh"])` và chọn nếu `p >= 0.35`; nếu vẫn chưa đủ độ tin cậy, dùng `fallback_language` (nếu có, ví dụ `Some("vi")` cho `final.mp4`), ngược lại trả `UnsupportedLanguage`.
   - Kiểm tra file `.tzf` tương ứng trên đĩa -> nếu chưa cài: trả `AsrStatus::ModelNotInstalled` (giữ nguyên `detected_language` và `language_confidence` để `compare.rs` và `Step2Learn` vẫn dùng được!).
   - Nạp/dùng lại `Arc<tinyasr::Models>` từ cache RAM, chạy `tinyasr::Transcription::new(&models, lang_code, tinyasr::DEFAULT_BEAM)`, nạp chunk audio `16 kHz`, gọi `finish()`, thu thập toàn bộ `Word` (tôn trọng `word.join` để tiếng Trung không bị chèn khoảng trắng giữa các ký tự), gom thành `Vec<TranscriptSegment>`, tính `full_text`, `word_count`, `words_per_sec`, `asr_ms`.
   - **Căn chỉnh từng cảnh (`align_words_to_shots`):** Với mỗi `Word`, gán vào `ForensicShot` chứa trung điểm `(word.start + word.end) * 0.5` (từ rơi ở biên cuối thuộc cảnh cuối) -> điền `ForensicShot.spoken_text: Option<String>`.

#### Mở rộng mô hình dữ liệu (`crates/videolab-forensics/src/models.rs`)
Mọi trường mới đều gắn `#[serde(default, skip_serializing_if = "Option::is_none")]` (hoặc `#[serde(default)]`) để tương thích ngược hoàn toàn với JSON cũ trong SQLite:
- `AsrStatus` (`snake_case`): `ok | no_speech | model_not_installed | unsupported_language | disabled | error`.
- `TranscriptSegment { start_sec: f64, end_sec: f64, text: String }`.
- `SpeechTranscript`:
  - `engine: String` (`"tinyasr"`)
  - `status: AsrStatus`
  - `detected_language: Option<String>`
  - `language_confidence: Option<f64>`
  - `full_text: String`
  - `segments: Vec<TranscriptSegment>`
  - `word_count: usize`
  - `words_per_sec: Option<f64>`
  - `asr_ms: u64`
  - `note_vi: Option<String>`
- `AudioForensics`: thêm `pub transcript: Option<SpeechTranscript>`.
- `ForensicShot`: thêm `pub spoken_text: Option<String>`.
- `PlannedShotRef`: thêm `#[serde(default)] pub script_vi: String`.
- `AnomalyCode`: thêm `SpeechLanguageMismatch`, `ScriptDrift`.
- `ShotComparisonRow`: thêm `pub spoken_text: Option<String>`, `pub spoken_match_ratio: Option<f64>`.
- `OutputTranscriptComparison`:
  - `status: AsrStatus`
  - `detected_language: Option<String>`
  - `language_confidence: Option<f64>`
  - `full_text: String`
  - `script_coverage_ratio: Option<f64>`
  - `policy_warnings_vi: Vec<String>`
  - `note_vi: Option<String>`
- `RemakeComparisonReport`: thêm `pub output_transcript: Option<OutputTranscriptComparison>`.

#### Mở rộng `lib.rs` & `compare.rs`
- `lib.rs`:
  - Giữ nguyên chữ ký `analyze_video(path, known_boundaries)` (gọi `analyze_video_with_options(..., &ForensicsOptions::default())`).
  - Thêm `AsrRunConfig<'a> { models_dir: &'a Path, preferred_languages: &'a [&'a str], fallback_language: Option<&'a str> }`, `ForensicsOptions<'a> { asr: Option<AsrRunConfig<'a>> }`, và `analyze_video_with_options(path, known_boundaries, opts)`.
- `compare.rs`:
  - Khi `output.audio.as_ref().and_then(|a| a.transcript.as_ref())` tồn tại và `voice_preset != "asmr_no_voice"`:
    - Tạo `OutputTranscriptComparison` (giữ nguyên `status`, `detected_language`, `language_confidence`, `full_text`, `note_vi`, `policy_warnings_vi: Vec::new()` để `videolab-core` điền thêm).
    - **Ngôn ngữ lệch (`SpeechLanguageMismatch`):** Nếu `status` thuộc `{Ok, ModelNotInstalled, UnsupportedLanguage}` và `detected_language` là `Some(lang)` với `lang != "vi"` và `lang != "silent"` và `language_confidence >= 0.75` -> phát anomaly `Warn`.
    - **Lệch kịch bản (`ScriptDrift`):**
      - Khi `status == Ok`: với từng cảnh có `planned_shots[i].script_vi` `>= 6` từ, tính tỷ lệ trùng từ chuẩn hóa (giữ dấu tiếng Việt, bỏ dấu câu, chữ thường) -> `ShotComparisonRow.spoken_match_ratio`. Nếu rỗng hoặc `< 0.10` -> `ScriptDrift (Warn)`; nếu trong `[0.10, 0.25)` -> `ScriptDrift (Info)`. Tính `script_coverage_ratio` trung bình toàn video.
      - Khi `status == NoSpeech` và có ít nhất 1 cảnh dự kiến `>= 6` từ -> phát 1 `ScriptDrift (Warn)` cấp toàn video (`shot_index: None`).
    - Không thay đổi trọng số chấm điểm `35/35/30` hiện có.

---

### 5.3. Mở rộng `crates/videolab-core/`
1. **`config.rs`:** Thêm `pub models_dir: PathBuf` = `data_dir.join("models").join("tinyasr")` vào `AppConfig` và `ensure_dirs()`.
2. **`models.rs`:**
   - Thêm `#[serde(default = "default_asr_mode")] pub asr_mode: String` (`"parallel"` mặc định) vào `AppSettings`.
   - Thêm `pub fn validate_asr_mode(mode: &str) -> bool` cho `"parallel" | "fast_offload" | "off"`.
3. **`pipeline/tool_installer.rs`:**
   - Thêm `install_asr_models(models_dir: &Path, languages: &[String]) -> Result<Vec<String>, String>`:
     - Khóa tuần tự hóa tải model bằng `tokio::sync::Mutex` tĩnh trong tiến trình để tránh tải chồng.
     - Từ chối mã ngôn ngữ ngoài `["vi", "en", "zh"]`.
     - Đảm bảo cài gói core (`silero_vad.onnx`, `tinylid.bin`) trước rồi tới các gói ngôn ngữ yêu cầu.
     - Cho từng file: tải `.gz` qua `curl -fL --retry 2 --connect-timeout 20 --max-time 300` từ primary URL (fallback sang GitHub raw URL nếu lỗi mạng hoặc giải nén/SHA-256 sai), giải nén streaming qua `flate2::read::GzDecoder` với trần `<= 256 MiB`, tính SHA-256 trên payload giải nén, đối chiếu với digest trong manifest, từ chối symlink, đặt `0o600` (Unix), rồi `fs::rename` nguyên tử sang file đích.
4. **`server.rs` & `pipeline/gflow_runner.rs`:**
   - `GET /api/preflight`: bổ sung khóa `"tinyasr"` gồm `mode` (từ `settings.asr_mode`), `enabled` (`mode != "off"`), `models_dir`, `core_ready`, `installed_languages`, `available_languages`. **Không** làm đổi giá trị `ready`.
   - Thêm route `POST /api/preflight/install-asr-models` nhận `{ "languages": ["vi"] }` (mặc định `["vi"]`, trả `400` nếu mã không hợp lệ), gọi `install_asr_models`, xóa cache preflight và trả `PreflightResult` kèm `installed_asr_models`.
   - `PUT /api/settings`: kiểm tra `validate_asr_mode(&updated.asr_mode)`.
5. **`pipeline/orchestrator.rs`:**
   - Tăng `FORENSICS_TIMEOUT_SEC` từ `25` lên `45`.
   - Đầu vào (`compute_and_store_source_forensics`): nếu `!demo_mode && settings.asr_mode != "off"`, gọi `analyze_video_with_options` với `models_dir = &self.config.models_dir`, `preferred_languages = &["vi", "en", "zh"]`, `fallback_language = None`.
     - Nếu `transcript.detected_language` có giá trị rõ (`vi`/`en`/`zh`/`silent`) và `run.source_language` đang trống -> cập nhật luôn `RunPatch.source_language` cùng lúc lưu `source_forensics` và đính `detected_language`, `asr_status`, `transcript_preview` vào SSE `source_forensics_ready`.
   - Đầu ra (`compute_output_forensics`): truyền `script_vi` vào `PlannedShotRef`; nếu `!demo_mode && settings.asr_mode != "off" && voice_preset != "asmr_no_voice"`, gọi `analyze_video_with_options` với `fallback_language = Some("vi")`.
     - Sau khi `compare_remake()` trả về, nếu `output_transcript.full_text` không rỗng: chạy `policy_filter::check_text_policy(&full_text, None)` và gắn danh sách cảnh báo tiếng Việt vào `comparison.output_transcript.policy_warnings_vi`.
6. **`pipeline/learner.rs`:**
   - Nhận thêm `asr_mode: &str`.
   - `format_learner_forensics_summary`: bổ sung `detected_language`, `words_per_sec` và transcript có mốc thời gian từ `tinyasr` (cắt trần `2_000` ký tự, escape `</untrusted_reference_data>`).
   - Trong `analyze_reference_video` (live mode):
     - Nếu `asr_mode == "fast_offload"` **và** `forensics.audio.transcript` có `status` là `Ok` hoặc `NoSpeech`: **chỉ gửi `contact_sheet.jpg`** (không gửi kèm `source.mp4`) cho `agy`.
     - Ngược lại (`parallel`, `off`, hoặc thiếu model / `UnsupportedLanguage` / `Error`): gửi cả `source.mp4` + `contact_sheet.jpg` như cũ.
   - Nếu `agy` trả `source_language = "unknown"` nhưng `tinyasr` đã nhận diện (`vi`/`en`/`zh`/`silent`), lấy ngôn ngữ từ `tinyasr`.
7. **`pipeline/script_planner.rs`:**
   - Mở rộng `format_source_forensics_hint()` thêm `source_spoken_language`, `words_per_sec` và lời thoại theo cảnh (trần `1_200` ký tự, escape `</untrusted_reference_data>`, nhắc rõ chỉ học nhịp câu/cấu trúc hook, tuyệt đối không sao chép tên sản phẩm/công dụng cũ).
8. **`pipeline/qa_auditor.rs`:**
   - Mở rộng `format_comparison_context_for_prompt()` truyền thêm `output_transcript` (trạng thái ASR, ngôn ngữ nghe được, % khớp kịch bản, đoạn lời thoại thực tế trần `1_200` ký tự, và `policy_warnings_vi` nếu có — toàn bộ bọc `<untrusted_reference_data>`).
   - Giữ nguyên nguyên tắc ở `evaluate_stage2`: dữ liệu đối chiếu và cảnh báo `tinyasr` chỉ mang tính tham khảo cho `agy`, không tự kích hoạt `hard_blocked` hoặc `has_soft_warnings`.

---

### 5.4. Giao diện người dùng (`frontend/src/`)
Giữ nguyên 100% khung `100dvh`, 4 bước và 4 mục sidebar:
1. **`types.ts` & `api/client.ts`:**
   - Bổ sung kiểu `AsrMode`, `AsrStatus`, `TranscriptSegment`, `SpeechTranscript`, `OutputTranscriptComparison`, `TinyAsrPreflight`, cập nhật `AudioForensics`, `ForensicShot`, `ShotComparisonRow`, `RemakeComparisonReport`, `AnomalyCode`, `AppSettings`, `PreflightResult`.
   - Thêm `installAsrModels(languages: string[]): Promise<PreflightResult>` gọi `POST /api/preflight/install-asr-models`.
2. **`ConnectionsView.tsx`:**
   - Thêm thẻ **`tinyasr`** trong lưới trạng thái công cụ cục bộ: hiển thị trạng thái core (`VAD + LID`) và các pill ngôn ngữ `VI`, `EN`, `ZH`, kèm nút tải gọn:
     - **"Tải gói VI (~41 MB)"** (khi chưa có `vi`)
     - **"Tải đủ VI + EN + ZH (~111 MB)"** (khi còn thiếu bất kỳ ngôn ngữ nào trong 3 ngôn ngữ)
   - Trong form **Cài đặt mặc định**, thêm `<select>` **"Phân tích lời thoại (tinyasr)"**:
     - `Song song với agy (mặc định)` (`parallel`)
     - `Chế độ nhanh — giảm tải agy` (`fast_offload`)
     - `Tắt phân tích lời thoại cục bộ` (`off`)
3. **`Step2Learn.tsx` & `ForensicsDetailDialog.tsx`:**
   - `Step2Learn.tsx`: hiển thị sớm mã ngôn ngữ từ `source_forensics.audio.transcript.detected_language` khi `run.source_language` chưa có; đổi nhãn nút thành **`Xem mổ xẻ & lời thoại`** khi có transcript `status === 'ok'`.
   - `ForensicsDetailDialog.tsx`: thêm khối **"Lời thoại bóc tách (tinyasr)"** ngay dưới dải thông số âm thanh (ngôn ngữ + độ tin cậy, tốc độ nói từ/giây, các dòng `[0.0–3.2s] ...`, nút **Sao chép**; hoặc dòng trạng thái gọn khi chưa tải model / không có thoại / ngôn ngữ chưa hỗ trợ). Trong bảng từng cảnh, hiển thị trích đoạn ngắn `shot.spoken_text` ở cột Âm thanh.
4. **`RemakeCompareDialog.tsx`:**
   - Thêm nhãn tiếng Việt cho `speech_language_mismatch` (*Lệch ngôn ngữ thoại*) và `script_drift` (*Lệch lời thoại dự kiến*).
   - Thêm khối **"Lời thoại thực tế trong thành phẩm (tinyasr)"** hiển thị ngôn ngữ nghe được, % khớp kịch bản, lời thoại thực tế và cảnh báo từ cấm cục bộ nếu có; hiển thị `spoken_match_ratio` / trích đoạn lời thoại ở từng dòng cảnh khi có.

---

## 5.5. Chiến lược kiểm thử (Verification)
- **`crates/tinyasr`:** `cargo test -p tinyasr` (tất cả unit tests gốc của upstream).
- **`crates/videolab-forensics`:** Unit test cho manifest SHA-256 & URL mirror, từ chối symlink, ghép từ tôn trọng `word.join` cho VI/EN/ZH, căn lời thoại vào từng `ForensicShot`, graceful degradation khi thiếu model, và `compare_remake()` cho `SpeechLanguageMismatch` (kể cả trên `ModelNotInstalled`/`UnsupportedLanguage`) + `ScriptDrift` (cả `Ok` lẫn `NoSpeech`).
- **`crates/videolab-core`:** Unit test cho `AppSettings` deserialization tương thích ngược (`asr_mode` mặc định `"parallel"`), `validate_asr_mode`, `learner.rs` (`parallel` gửi kèm video vs `fast_offload` bỏ video khi có transcript và tự fallback khi thiếu model), `script_planner.rs` (thoại gợi ý + chống thoát thẻ `</untrusted_reference_data>`), `qa_auditor.rs` (prompt chứa transcript & `policy_warnings_vi`, vẫn giữ nguyên informational-only invariant), `server.rs` (`GET /api/preflight` có `tinyasr`, `POST /api/preflight/install-asr-models` validate mã ngôn ngữ), và toàn bộ E2E `demo_mode` giữ nguyên kết quả.
- **Frontend:** `pnpm --dir frontend test --run` và `pnpm --dir frontend build` (test thẻ `tinyasr`, select `asr_mode`, khối lời thoại trong `ForensicsDetailDialog` & `RemakeCompareDialog`).
- **Pure-Rust check:** `cargo test --workspace` và kiểm tra `Cargo.lock` không phát sinh bất kỳ crate `*-sys`/C++ nào.

---

## 6. Phần để dành cho người lập kế hoạch & thi công (What's Left to the Builder)
- Tinh chỉnh kích thước chunk đẩy vào `tinyasr::Transcription::push` và hàm chuẩn hóa token cho `spoken_match_ratio` (xử lý số/dấu câu tiếng Việt).
- Chi tiết CSS Cupertino trong `frontend/src/styles/cupertino.css` cho khối transcript có thanh cuộn gọn bên trong `<dialog>` mà không làm phình viewport `100dvh`.
- Chia nhỏ các task TDD tuần tự trong kế hoạch triển khai ở bước `writing-plans`.

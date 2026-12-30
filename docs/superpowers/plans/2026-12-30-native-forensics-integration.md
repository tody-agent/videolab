# Native Rust Video Forensics & Remake Comparison Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Build a 100% Pure-Rust video forensics and remake-comparison crate (`crates/videolab-forensics`) integrated silently at both ends of the `videolab` pipeline (`source.mp4` learning/product-locking and `final.mp4` quantitative comparison), harden `agy_client.rs` and forensic `ffmpeg`/`ffprobe` pipes with the `rea-video` security audit controls, and expose opt-in Cupertino `<dialog>` views (`ForensicsDetailDialog`, `RemakeCompareDialog`) without altering the 1-screen `100dvh` 4-step workflow.

**Architecture:** Add workspace member `crates/videolab-forensics` decoding bounded raw video (`rgb24`, width `320px`, `<= 12 fps`, `<= 180s`, with in-memory `96px` grayscale downscaling) and mono audio (`f32le`, `22050 Hz`, `<= 180s`) via hardened `ffmpeg`/`ffprobe` pipes, then running pure-Rust shot/transition detection, `6x6` grid Shi-Tomasi + edge-weighted RANSAC camera motion, Laplacian/Immerkær/TikTok safe-zone frame scoring, `rustfft` STFT+HPSS audio DSP, and 3-pillar renormalized remake comparison. Wire `videolab-core` (`orchestrator.rs`, `learner.rs`, `product_lock.rs`, `script_planner.rs`, `prompt_compiler.rs`, `qa_auditor.rs`, `agy_client.rs`, `db.rs`, `gflow_runner.rs`) so anomalies remain informational (0 extra `agy` calls on output, 0 unsolicited `gflow` retry credits, `demo` mode passes cleanly), and surface details on demand via native `<dialog>` modals in React 19.

**Tech Stack:** Rust 2021 (`rustfft = "6"`, `sha2 = "0.10"`, `hex = "0.4"`, `serde = "1"`, `serde_json = "1"`, `which = "7"`, `tempfile = "3"`, `rusqlite` bundled, `axum` 0.7, `tokio` 1), system `ffmpeg`/`ffprobe` subprocess pipes, React 19 + TypeScript + Vite + Vitest (`jsdom`).

**Spec:** `docs/superpowers/specs/2026-12-29-native-forensics-integration-design.md`

## Global Constraints

- **100% Pure Rust (`0` C/C++ `*-sys` crates added):** Only add Pure-Rust dependencies (`rustfft = "6"`, `sha2 = "0.10"`). Must preserve `.github/workflows/release.yml` (`ubuntu-latest` -> `macos-universal` via `scripts/build-macos-universal-linux.sh` and `windows-latest` NSIS/portable build).
- **Streaming memory & time bounds:** Video decode stream capped at width `320px` (even height), `<= 12 fps`, `-t 180` (`<= 2,160` frames, `< 60 MB` extra RAM, `< 2.0s` target on 15–30s vertical TikTok clips); audio decode stream `f32le` mono `22050 Hz`, `-t 180`; videos `> 180s` analyze the first `180s` and set `truncated: true` plus a warning string.
- **Zero extra credits & informational QA Stage-2 contract (Decision 1a):** `compare_remake()` uses `0` extra `agy` calls and `0` `gflow` credits; its `anomalies` are shown in `RemakeCompareDialog` and appended as reference context to live `agy` Stage-2 prompts, and MUST NEVER flip `QaStage2Result.hard_blocked`, `QaStage2Result.has_soft_warnings`, or `QaStage2Result.retry_route`, nor deduct `win_score` (preserving `demo` E2E `status == "completed"` and `win_score_delta == 2`).
- **Scoped subprocess hardening (Decision 2a):** Enforce full `validate_local_media_path` (reject symlinks, non-regular files, `://`, `concat:`, `subfile:`, and control chars, then `canonicalize`), `-nostdin -protocol_whitelist file,pipe`, bounded output, and kill-on-timeout in `crates/videolab-forensics/src/media_pipe.rs`, plus full `agy_client.rs` hardening (`scrubbed_cli_env()`, untrusted-media prompt boundary, streaming SHA-256 cache, symlink rejection, `0o600` cache permissions on Unix). Leave existing `videolab-core` `ffmpeg` calls (`assembler.rs`, `ingestor.rs`, `imaging.rs`) untouched so `lavfi` and ASS subtitle filters stay intact across platforms.
- **Graceful degradation:** Failures in `videolab-forensics` (missing audio stream, unusual container, very short clip, timeout) log a warning and degrade to `None` / partial report — never failing a pipeline run.
- **Fixed `100dvh` progressive-disclosure UI:** Keep 4 steps and 4 sidebar views with zero auto-popups; details open only via user-clicked native `<dialog>` modals (`ForensicsDetailDialog.tsx`, `RemakeCompareDialog.tsx`), reusing the `<dialog closedby="any">` + light-dismiss fallback pattern from `ShotEditorDialog.tsx`. Consult `modern-web-guidance` before authoring HTML/CSS in Task 6.

## Review Focus

1. **Silent / audio-less video (`-an`) or `< 1.0s` micro-clip:** `analyze_video` succeeds with `has_audio == false`, `audio == None`, and a warning instead of failing on an empty audio pipe, and `compare_remake` sets `audio_score == None` while renormalizing the `35/35` visual weights to `50/50` (`test_probe_and_stream_video_without_audio` in Task 1; `test_compare_remake_renormalizes_when_audio_missing` in Task 3).
2. **Symlinked or protocol-prefixed media path (`concat:`, `https://`, `subfile:`) & ambient secret env vars:** `validate_local_media_path` rejects symlinks, control characters, and protocol prefixes before spawning `ffprobe`/`ffmpeg`, and `scrubbed_cli_env()` strips `GEMINI_API_KEY`, `OPENAI_API_KEY`, and `GITHUB_TOKEN` while preserving cross-platform runtime vars (`PATH`, `SYSTEMROOT`, `COMSPEC`, `PATHEXT`, `XDG_CONFIG_HOME`, `AGY_TOKEN`) (`test_validate_local_media_path_rejects_symlinks_and_protocols` in Task 1; `test_scrubbed_cli_env_preserves_platform_and_agy_vars_while_stripping_secrets` in Task 4).
3. **Consecutive visually similar shots in `final.mp4`:** Passing `Some(&known_boundaries)` computed from `AssembleResult.clip_durations` keeps exact `0..N` shot alignment instead of merging similar-looking shots, so `Sửa Cảnh X` in `RemakeCompareDialog` always targets the right 0-based `shot_index` (`test_segment_shots_with_known_boundaries` in Task 2; `test_analyze_video_end_to_end_and_known_boundaries` in Task 3).
4. **`asmr_no_voice` vs `bgm_enabled` masking a dropped TTS/native-audio clip:** `voice_preset == "asmr_no_voice"` suppresses `silent_speech_clip` and `speech_ratio` drift penalties, whereas `bgm_enabled == true` with a normal voice preset evaluates `raw_clip_rms_dbfs` (`< -52.0` dBFS on raw `shot_XX.mp4`) so looped BGM cannot hide a silent speech shot (`test_compare_remake_asmr_and_bgm_raw_clip_rms` in Task 3).
5. **Legacy SQLite DB upgrade & `demo` E2E non-blocking QA2:** Opening a v0.2.0 `videolab.db` missing forensics columns adds all 4 nullable `*_json` columns idempotently via `PRAGMA table_info` + `ALTER TABLE`, and a full `demo` run populates `source_forensics`, `output_forensics`, and `forensics_comparison` while keeping `status == "completed"`, `hard_blocked == false`, `has_soft_warnings == false`, and export `win_score_delta == 2` (`test_legacy_sqlite_schema_migrates_forensics_columns` in Task 4; `test_demo_e2e_populates_dual_end_forensics_without_blocking_qa2` in Task 5).

---

## File Structure

- **New crate `crates/videolab-forensics/`:**
  - `Cargo.toml` — Pure-Rust manifest (`serde`, `serde_json`, `rustfft`, `sha2`, `hex`, `which`, `tempfile`).
  - `src/lib.rs` — Module exports + top-level single-pass streaming `analyze_video(path, known_boundaries)`.
  - `src/models.rs` — Serde structs/enums matching Spec §5.1 (`VideoForensicsReport`, `ForensicShot`, `AudioForensics`, `RemakeComparisonReport`, `CompareContext`, `ReferenceTarget`, `PlannedShotRef`).
  - `src/media_pipe.rs` — Hardened path validator + bounded streaming `ffprobe`/`ffmpeg` pipes (`rgb24` 320px `<= 12 fps`, `f32le` 22050 Hz mono, raw clip RMS probe).
  - `src/shots_transitions.rs` — Active `crop_box`, `96px` grayscale + `4x4x4` color histogram Bhattacharyya, adaptive cut detection, soft transitions (`fade_black`, `fade_white`, `flash`, `dissolve`, `wipe_slide`), `known_boundaries` override.
  - `src/spatial_visual.rs` — Laplacian sharpness, Immerkær noise, `flat_ratio`, `palette95`, saturation, TikTok `safe_zone_clean_score`, `infer_production_guess`, `pick_best_product_frames`.
  - `src/motion_camera.rs` — `6x6` grid Shi-Tomasi corners, coarse-to-fine patch matching + forward-backward filter, edge-weighted (`2.0x`) 2-point RANSAC similarity transform, `CameraTrajectory`, `MotionRegime`, `dup_frame_ratio`.
  - `src/audio_dsp.rs` — `rustfft` STFT (`N_FFT=1024`, `HOP=256`, Hann) + median HPSS, speech (`300–3400 Hz` + `3–8 Hz` modulation), autocorrelation BPM (`60–180`) + `±90ms` `beat_sync_ratio`, SFX transient classification.
  - `src/compare.rs` — 3-pillar (`35/35/30`, auto-renormalized) `compare_remake` with `asmr_no_voice`, `bgm_enabled` + `raw_clip_rms_dbfs`, and `planned_shots` fallback.
- **Modified `Cargo.toml` & `crates/videolab-core/`:**
  - `Cargo.toml` — Add `"crates/videolab-forensics"` member.
  - `crates/videolab-core/Cargo.toml` — Add `videolab-forensics` path dep and `sha2 = "0.10"`.
  - `crates/videolab-core/src/pipeline/agy_client.rs` — `scrubbed_cli_env`, untrusted-media notice, streaming SHA-256 cache, symlink rejection, `0o600` Unix cache mode.
  - `crates/videolab-core/src/models.rs` — Re-export forensics reports; add optional fields on `TrendFormula` and `RunRecord`.
  - `crates/videolab-core/src/db.rs` — `PRAGMA table_info` + `ALTER TABLE` migrations for 4 nullable JSON columns; update `RunPatch`, `create_run`, `update_run`, `row_to_run`, `insert_formula_tx`, `upsert_trend_formula`, `row_to_formula`.
  - `crates/videolab-core/src/pipeline/gflow_runner.rs` — Expose `forensics_engine` and keep `rea_video` compatibility in `preflight_check`.
  - `crates/videolab-core/src/pipeline/learner.rs`, `product_lock.rs`, `script_planner.rs`, `prompt_compiler.rs`, `qa_auditor.rs`, `orchestrator.rs` — Dual-end silent integration.
- **Frontend (`frontend/src/`):**
  - `types.ts` — Add forensics TS interfaces and optional fields on `TrendFormula`, `RunDetail`, `PreflightResult`.
  - `components/ForensicsDetailDialog.tsx` & `components/RemakeCompareDialog.tsx` — Native `<dialog>` progressive-disclosure modals.
  - `components/Step2Learn.tsx`, `components/TrendLibraryView.tsx`, `components/Step4AuditExport.tsx`, `components/ConnectionsView.tsx` — Compact trigger buttons and `forensics-rs` status card.
  - `styles/cupertino.css` — `.forensics-dialog`, `.forensics-kpi-grid`, `.forensics-table-wrap`, `.pillar-bars`.
  - `__tests__/app.test.tsx` — Vitest coverage for both dialogs, `Sửa Cảnh X` navigation, and `forensics-rs`.

---

### Task 1: Workspace Crate `crates/videolab-forensics` Scaffold, Models & Hardened `media_pipe.rs`

**Files:**
- Modify: `Cargo.toml:1-7`
- Create: `crates/videolab-forensics/Cargo.toml`
- Create: `crates/videolab-forensics/src/models.rs`
- Create: `crates/videolab-forensics/src/media_pipe.rs`
- Create: `crates/videolab-forensics/src/lib.rs`
- Test: `crates/videolab-forensics/src/media_pipe.rs` (unit tests with `#[cfg(test)]` `ffmpeg` synthetic generator)

**Interfaces:**
- Consumes: workspace `[workspace.package]` (`version = "0.2.0"`, `edition = "2021"`, `license = "MIT"`), system `ffmpeg` and `ffprobe` binaries via `which::which`.
- Produces:
  - `pub const MAX_ANALYSIS_SEC: f64 = 180.0;`
  - `pub const MAX_STREAM_WIDTH: u32 = 320;`
  - `pub const MAX_STREAM_FPS: f64 = 12.0;`
  - `pub const AUDIO_SAMPLE_RATE: u32 = 22_050;`
  - Serde models (`#[serde(rename_all = "snake_case")]` on enums): `VideoForensicsReport`, `ForensicShot`, `TransitionKind`, `CameraMotionKind`, `CameraTrajectory`, `MotionRegime`, `SpatialMetrics`, `ProductionKind`, `ProductionGuess`, `CandidateFrame`, `AudioForensics`, `VoiceSegment`, `SfxKind`, `SfxHit`, `PlannedShotRef`, `CompareContext<'a>`, `ReferenceTarget<'a>`, `RemakeComparisonReport`, `ComparedAgainst`, `ShotMatchStatus`, `ShotComparisonRow`, `AnomalyCode`, `AnomalySeverity`, `ForensicAnomaly`.
  - `pub struct MediaProbe { pub duration_sec: f64, pub width: u32, pub height: u32, pub fps: f64, pub has_audio: bool, pub truncated: bool }`
  - `pub struct DecodedFrame320 { pub index: usize, pub timestamp_sec: f64, pub width: usize, pub height: usize, pub rgb: Vec<u8> }`
  - `pub fn validate_local_media_path(path: &Path) -> Result<PathBuf, String>`
  - `pub fn probe_media_sync(path: &Path) -> Result<MediaProbe, String>`
  - `pub fn stream_video_frames_320_sync<F>(path: &Path, probe: &MediaProbe, timeout: Duration, on_frame: F) -> Result<usize, String> where F: FnMut(DecodedFrame320) -> Result<(), String>`
  - `pub fn decode_audio_mono_22k_sync(path: &Path, probe: &MediaProbe, timeout: Duration) -> Result<Vec<f32>, String>`
  - `pub fn measure_clip_rms_dbfs_sync(path: &Path, timeout: Duration) -> Result<Option<f64>, String>`

- [ ] **Step 1: Add `"crates/videolab-forensics"` to root `Cargo.toml`, create `crates/videolab-forensics/Cargo.toml`, and define `src/models.rs` + stub `src/lib.rs`**

  In `crates/videolab-forensics/Cargo.toml`, depend only on Pure-Rust crates: `serde = { version = "1", features = ["derive"] }`, `serde_json = "1"`, `rustfft = "6"`, `sha2 = "0.10"`, `hex = "0.4"`, `which = "7"`, `tempfile = "3"`.

  In `src/models.rs`, define all structs/enums matching Spec §5.1 verbatim:
  - `VideoForensicsReport`: `schema_version: u32` (default `1`), `duration_sec: f64`, `width: u32`, `height: u32`, `fps: f64`, `has_audio: bool`, `truncated: bool`, `shots: Vec<ForensicShot>`, `avg_shot_sec: f64`, `transition_counts: HashMap<String, usize>`, `production_guess: ProductionGuess`, `audio: Option<AudioForensics>`, `candidate_frames: Vec<CandidateFrame>`, `analysis_ms: u64`, `warnings: Vec<String>`.
  - `ForensicShot`: `shot_index: usize`, `start_sec: f64`, `end_sec: f64`, `duration_sec: f64`, `transition_in: TransitionKind`, `camera: CameraTrajectory`, `motion_regime: MotionRegime`, `dup_frame_ratio: f64`, `spatial: SpatialMetrics`, `has_speech: bool`, `rms_dbfs: Option<f64>`, `peak_frame_sec: f64`.
  - `TransitionKind`: `Start | HardCut | JumpCut | FadeBlack | FadeWhite | Flash | Dissolve | WipeSlide`.
  - `CameraMotionKind`: `Static | PushIn | PullOut | PanLeft | PanRight | TiltUp | TiltDown | Handheld | KenBurnsStill | Unknown`.
  - `CameraTrajectory`: `kind: CameraMotionKind`, `net_zoom_pct: f64`, `pan_x_pct: f64`, `pan_y_pct: f64`, `stability_score: f64`.
  - `MotionRegime`: `StaticHold | AnchoredPose | ArticulatedAction`.
  - `SpatialMetrics`: `sharpness: f64`, `noise_sigma: f64`, `flat_ratio: f64`, `palette95: usize`, `saturation: f64`, `safe_zone_clean_score: f64`.
  - `ProductionKind`: `LiveAction | AiGenerated | CodeGraphic | StillMotion | Mixed`.
  - `ProductionGuess`: `kind: ProductionKind`, `confidence: f64`, `evidence_vi: Vec<String>`.
  - `CandidateFrame`: `timestamp_sec: f64`, `shot_index: usize`, `sharpness: f64`, `safe_zone_score: f64`, `motion_blur_penalty: f64`.
  - `AudioForensics`: `duration_sec: f64`, `rms_dbfs: f64`, `peak_dbfs: f64`, `silent_ratio: f64`, `speech_ratio: f64`, `voice_segments: Vec<VoiceSegment>`, `music_present: bool`, `bpm: Option<f64>`, `beat_times_sec: Vec<f64>`, `beat_sync_ratio: Option<f64>`, `sfx_hits: Vec<SfxHit>`.
  - `VoiceSegment`: `start_sec: f64`, `end_sec: f64`; `SfxKind`: `Whoosh | Impact | Pop | Ding | Click | Hit`; `SfxHit`: `t_sec: f64`, `kind: SfxKind`, `strength: f64`, `near_cut: bool`.
  - `ComparedAgainst`: `SourceVideo | PinnedFormula | PlannedShots`; `ShotMatchStatus`: `Match | Warn | Drift`; `AnomalyCode`: `FrozenClip | SilentSpeechClip | PacingDrift | CameraMismatch | NoAudio`; `AnomalySeverity`: `Info | Warn`.
  - `RemakeComparisonReport`: `compared_against: ComparedAgainst`, `overall_match_score: u8`, `pacing_score: u8`, `camera_motion_score: u8`, `audio_score: Option<u8>`, `source_avg_shot_sec: f64`, `output_avg_shot_sec: f64`, `source_bpm: Option<f64>`, `output_bpm: Option<f64>`, `source_speech_ratio: Option<f64>`, `output_speech_ratio: Option<f64>`, `shot_rows: Vec<ShotComparisonRow>`, `anomalies: Vec<ForensicAnomaly>`.
  - `ShotComparisonRow`: `shot_index: usize`, `source_camera: Option<CameraMotionKind>`, `output_camera: CameraMotionKind`, `source_duration_sec: Option<f64>`, `output_duration_sec: f64`, `dup_frame_ratio: f64`, `rms_dbfs: Option<f64>`, `status: ShotMatchStatus`, `note_vi: String`.
  - `ForensicAnomaly`: `code: AnomalyCode`, `shot_index: Option<usize>`, `severity: AnomalySeverity`, `message_vi: String`.
  - `PlannedShotRef`: `shot_index: usize`, `duration_sec: f64`, `camera_angle: String`, `has_script: bool`.
  - `CompareContext<'a>`: `planned_shots: &'a [PlannedShotRef]`, `voice_preset: &'a str`, `bgm_enabled: bool`, `raw_clip_rms_dbfs: &'a [Option<f64>]`.
  - `ReferenceTarget<'a>`: `SourceVideo(&'a VideoForensicsReport) | PinnedFormula(&'a VideoForensicsReport) | PlannedShots(&'a [PlannedShotRef])`.

- [ ] **Step 2: Write the failing tests in `crates/videolab-forensics/src/media_pipe.rs`**

  Add `#[cfg(test)]` tests plus a local `lavfi` test-fixture helper (`gen_test_mp4`) to create tiny `.mp4` files inside `tempfile::tempdir()`:
  ```rust
  #[test]
  fn test_validate_local_media_path_rejects_symlinks_and_protocols() {
      let tmp = tempfile::tempdir().unwrap();
      let real = tmp.path().join("real.mp4");
      std::fs::write(&real, b"data").unwrap();
      assert!(validate_local_media_path(&real).is_ok());

      assert!(validate_local_media_path(Path::new("https://evil.example/v.mp4")).is_err());
      assert!(validate_local_media_path(Path::new("concat:a.mp4|b.mp4")).is_err());
      assert!(validate_local_media_path(Path::new("subfile::a.mp4")).is_err());
      assert!(validate_local_media_path(Path::new("bad\npath.mp4")).is_err());
      assert!(validate_local_media_path(&tmp.path().join("missing.mp4")).is_err());
      assert!(validate_local_media_path(tmp.path()).is_err());

      #[cfg(unix)]
      {
          let link = tmp.path().join("link.mp4");
          std::os::unix::fs::symlink(&real, &link).unwrap();
          assert!(validate_local_media_path(&link).is_err());
      }
  }

  #[test]
  fn test_probe_and_stream_video_without_audio() {
      let tmp = tempfile::tempdir().unwrap();
      let mp4 = tmp.path().join("silent.mp4");
      gen_silent_color_mp4(&mp4, "red", 180, 320, 1.5);
      let probe = probe_media_sync(&mp4).unwrap();
      assert!(!probe.has_audio);
      assert!(!probe.truncated);
      assert!(probe.duration_sec > 1.2 && probe.duration_sec < 1.8);

      let mut count = 0usize;
      let mut dims = (0usize, 0usize);
      let streamed = stream_video_frames_320_sync(&mp4, &probe, Duration::from_secs(10), |f| {
          count += 1;
          dims = (f.width, f.height);
          assert_eq!(f.rgb.len(), f.width * f.height * 3);
          Ok(())
      })
      .unwrap();
      assert_eq!(streamed, count);
      assert!(count >= 10 && dims.0 == 180 && dims.1 % 2 == 0);

      let pcm = decode_audio_mono_22k_sync(&mp4, &probe, Duration::from_secs(10)).unwrap();
      assert!(pcm.is_empty());
      assert!(measure_clip_rms_dbfs_sync(&mp4, Duration::from_secs(10)).unwrap().is_none());
  }

  #[test]
  fn test_stream_truncates_and_measures_clip_rms_dbfs() {
      let tmp = tempfile::tempdir().unwrap();
      let loud = tmp.path().join("loud.mp4");
      let mute = tmp.path().join("mute.mp4");
      gen_tone_mp4(&loud, 440, 0.5, 1.2);
      gen_tone_mp4(&mute, 440, 0.0, 1.2);
      let loud_db = measure_clip_rms_dbfs_sync(&loud, Duration::from_secs(10)).unwrap().unwrap();
      let mute_db = measure_clip_rms_dbfs_sync(&mute, Duration::from_secs(10)).unwrap().unwrap();
      assert!(loud_db > -20.0, "expected loud tone > -20 dBFS, got {loud_db}");
      assert!(mute_db < -60.0, "expected mute tone < -60 dBFS, got {mute_db}");
  }
  ```

- [ ] **Step 3: Run test to verify it fails**

  Run: `cargo test -p videolab-forensics`
  Expected: FAIL (functions in `media_pipe.rs` not yet implemented).

- [ ] **Step 4: Implement hardened `crates/videolab-forensics/src/media_pipe.rs`**

  - `validate_local_media_path`: reject empty strings, ASCII control chars (`b < 0x20 || b == 0x7f`), protocol strings (`contains("://")`, lowercase prefix `concat:`, `subfile:`, `file:`, `pipe:`, `data:`, `http:`, `https:`), check `fs::symlink_metadata(path)` exists, `!meta.file_type().is_symlink()`, `meta.is_file()`, then `fs::canonicalize(path)` and confirm again it is a regular file.
  - `ffprobe` args: `-v error -protocol_whitelist file,pipe -show_entries format=duration:stream=codec_type,width,height,r_frame_rate,avg_frame_rate -of json <canonical_path>`. Cap stdout read at `1 MiB`, kill child on `timeout`. Clamp `duration_sec > MAX_ANALYSIS_SEC` -> `truncated = true`, preserve full `duration_sec` on `MediaProbe` while passing `-t 180` to `ffmpeg`.
  - `stream_video_frames_320_sync`: compute even target dimensions keeping aspect ratio with `target_w = probe.width.min(MAX_STREAM_WIDTH)` rounded down to even (`>= 2`), `target_h` proportional rounded to even (`>= 2`), `stream_fps = probe.fps.clamp(1.0, MAX_STREAM_FPS)`. Run `ffmpeg -nostdin -hide_banner -loglevel error -protocol_whitelist file,pipe -t 180 -i <canonical> -an -vf fps={stream_fps:.3},scale={target_w}:{target_h}:flags=bilinear -pix_fmt rgb24 -f rawvideo pipe:1`. Read exact `target_w * target_h * 3` chunks from a `BufReader` into a single reusable `frame_buf`, enforcing wall-clock `timeout` via a watchdog `Arc<AtomicBool>` / kill handle (never reading the whole video into RAM).
  - `decode_audio_mono_22k_sync`: return `Ok(Vec::new())` immediately if `!probe.has_audio`. Run `ffmpeg -nostdin -hide_banner -loglevel error -protocol_whitelist file,pipe -t 180 -i <canonical> -vn -ac 1 -ar 22050 -f f32le pipe:1`, cap output bytes at `MAX_ANALYSIS_SEC * 22050 * 4` (`~15.9 MB`), convert little-endian `f32` chunks into `Vec<f32>`.
  - `measure_clip_rms_dbfs_sync`: call `probe_media_sync` -> if `!probe.has_audio` return `Ok(None)`, else decode mono PCM capped at `30s` (or reuse `decode_audio_mono_22k_sync` with bounded slice) and compute `20.0 * rms.max(1e-6).log10()` clamped to `[-120.0, 0.0]`.

- [ ] **Step 5: Run tests to verify they pass**

  Run: `cargo test -p videolab-forensics`
  Expected: PASS (`3 passed`).

- [ ] **Step 6: Commit**

  ```bash
  git add Cargo.toml crates/videolab-forensics
  git commit -m "feat(forensics): scaffold pure-Rust crate, models, and hardened media pipes"
  ```

---

### Task 2: Shot Boundaries / Soft Transitions, Spatial Safe-Zone & Camera Motion (`6x6` Shi-Tomasi + RANSAC)

**Files:**
- Create: `crates/videolab-forensics/src/shots_transitions.rs`
- Create: `crates/videolab-forensics/src/spatial_visual.rs`
- Create: `crates/videolab-forensics/src/motion_camera.rs`
- Modify: `crates/videolab-forensics/src/lib.rs`

**Interfaces:**
- Consumes: `DecodedFrame320` from Task 1 (`media_pipe.rs`), models from Task 1 (`models.rs`).
- Produces:
  - `shots_transitions.rs`:
    - `pub struct CropBox { pub x: usize, pub y: usize, pub w: usize, pub h: usize }`
    - `pub struct Thumb96 { pub timestamp_sec: f64, pub width: usize, pub height: usize, pub gray: Vec<u8>, pub hist64: [f32; 64], pub mean_luma: f32 }`
    - `pub fn downscale_to_thumb96(frame: &DecodedFrame320) -> Thumb96`
    - `pub fn detect_active_crop_box(thumbs: &[Thumb96]) -> CropBox`
    - `pub fn detect_shots_and_transitions(thumbs: &[Thumb96], duration_sec: f64, known_boundaries: Option<&[(f64, f64)]>) -> Vec<(usize, f64, f64, TransitionKind)>`
  - `spatial_visual.rs`:
    - `pub fn compute_spatial_metrics(frame: &DecodedFrame320) -> SpatialMetrics`
    - `pub fn infer_production_guess(shots: &[ForensicShot]) -> ProductionGuess`
    - `pub fn pick_best_product_frames(report: &VideoForensicsReport, max_count: usize) -> Vec<CandidateFrame>`
  - `motion_camera.rs`:
    - `pub struct FramePairMotion { pub timestamp_sec: f64, pub dx_norm: f64, pub dy_norm: f64, pub scale: f64, pub rotation_rad: f64, pub inlier_ratio: f64, pub residual_norm: f64, pub mad_norm: f64, pub is_duplicate: bool }`
    - `pub fn rgb_to_gray_f32(frame: &DecodedFrame320) -> Vec<f32>`
    - `pub fn estimate_pair_motion(prev_gray: &[f32], curr_gray: &[f32], width: usize, height: usize, timestamp_sec: f64) -> FramePairMotion`
    - `pub fn summarize_shot_motion(pairs: &[FramePairMotion]) -> (CameraTrajectory, MotionRegime, f64)`

- [ ] **Step 1: Write failing tests in `shots_transitions.rs`, `spatial_visual.rs`, and `motion_camera.rs`**

  Key assertions:
  - `test_detect_hard_cut_and_fade_black`: synthesize a sequence of `Thumb96` frames with 1.5s dark-red -> hard cut to bright-blue -> 0.5s ramp to black -> bright-green; assert `detect_shots_and_transitions(..., None)` finds 3 shots with `[TransitionKind::Start, TransitionKind::HardCut, TransitionKind::FadeBlack]`.
  - `test_segment_shots_with_known_boundaries`: feed identical gray `Thumb96` frames (`0.0..6.0s`) with `known_boundaries = Some(&[(0.0, 2.0), (2.0, 4.0), (4.0, 6.0)])`; assert result has `len() == 3`, `shot_index == 0, 1, 2`, exact `(start, end)` bounds, and never merges identical shots.
  - `test_safe_zone_clean_score_penalizes_tiktok_overlay_edges_and_picks_sharp_frames`: build two `DecodedFrame320` images — one crisp inside center safe-zone (`top 12%`, `bottom 22%`, `right 15%` uniform), one with dense checkerboard edges inside the bottom 22% & right 15% overlay zones; assert `clean.safe_zone_clean_score > busy.safe_zone_clean_score + 0.15`. Also test `pick_best_product_frames(&report, 3)` returns distinct `shot_index` entries ordered by `sharpness * safe_zone_clean_score`, skipping a shot with `dup_frame_ratio > 0.92`.
  - `test_camera_motion_detects_push_in_pan_and_frozen_dup_frames`: synthesize a `180x320` textured grid image (multi-frequency rectangles/corners), warp frame-to-frame by `1.03x` zoom (push-in), `+4px/frame` horizontal shift (pan), and `0` change (frozen); assert `summarize_shot_motion` classifies `CameraMotionKind::PushIn` (`net_zoom_pct > 5.0`), `CameraMotionKind::PanRight` (`pan_x_pct.abs() > 3.0`), and `dup_frame_ratio > 0.95` + `MotionRegime::StaticHold` respectively.

- [ ] **Step 2: Run tests to verify they fail**

  Run: `cargo test -p videolab-forensics`
  Expected: FAIL (new modules not implemented).

- [ ] **Step 3: Implement `shots_transitions.rs`, `spatial_visual.rs`, and `motion_camera.rs`**

  - `shots_transitions.rs`:
    - When `known_boundaries` is `Some(bounds)` and non-empty, return `(idx, start, end, if idx == 0 { TransitionKind::Start } else { TransitionKind::HardCut })` directly without merging or dropping segments.
    - Otherwise compute `detect_active_crop_box` (skip static low-variance letterbox rows/cols at outer edges), compute per-pair Bhattacharyya distance `sqrt(max(0, 1 - sum(sqrt(p_i * q_i))))` on `4x4x4` RGB histogram (`hist64`), `luma_mad` inside `CropBox`, and changed-pixel fraction (`|Δluma| > 24`). Use adaptive local median threshold (neighborhood `±6` pairs) to split `HardCut` / `JumpCut` (enforce min shot `0.35s`); detect dark/white plateau-ramp (`mean_luma < 18` -> `FadeBlack`, `mean_luma > 238` -> `FadeWhite` / `Flash` for short spikes), gradual cross-change (`Dissolve`), and monotonic horizontal/vertical edge sweep (`WipeSlide`).
  - `spatial_visual.rs`:
    - `sharpness`: variance of 3×3 discrete Laplacian `[0,1,0; 1,-4,1; 0,1,0]` over center grayscale pixels.
    - `noise_sigma`: Immerkær 3×3 fast noise mask `[1,-2,1; -2,4,-2; 1,-2,1]` scaled by `sqrt(pi/2) / (6 * (w-2) * (h-2))`.
    - `flat_ratio`: fraction of `8x8` luminance blocks with variance `< 4.0`.
    - `palette95`: count of 4-bit quantized RGB colors (`r>>4, g>>4, b>>4`) covering 95% of pixels.
    - `saturation`: mean HSV saturation `0.0..=1.0`.
    - `safe_zone_clean_score`: compare mean Sobel gradient magnitude in overlay strips (top `12%`, bottom `22%`, right `15%`) against center safe region; map to `(1.0 - edge_ratio_penalty).clamp(0.05, 1.0)`.
    - `infer_production_guess`: heuristic over shot `flat_ratio`, `palette95`, `noise_sigma`, `dup_frame_ratio`, and `KenBurnsStill` ratio with concise Vietnamese `evidence_vi` strings.
    - `pick_best_product_frames`: exclude shots with `duration_sec < 0.2` or `dup_frame_ratio > 0.92` (unless all shots are static, in which case allow the sharpest), rank by `sharpness * safe_zone_clean_score`, pick top `max_count` from distinct `shot_index` values.
  - `motion_camera.rs`:
    - Divide image into `6x6` grid cells, select up to `8` Shi-Tomasi corners (`min_eigenval` of `2x2` gradient structure tensor, non-max suppression) per cell.
    - Coarse-to-fine patch match (`7x7` SAD patch at `2x` downscale then `1x` refinement) with forward-backward error `< 1.8 px` consistency check.
    - Run deterministic 2-point RANSAC (`48` iterations, fixed PRNG seed) fitting similarity transform `(dx, dy, scale, rotation)` where points in outer grid cells (edge ring) receive `2.0x` inlier weight.
    - Mark `is_duplicate = mad_norm < 0.008 && dx_norm.abs() < 0.002 && (scale - 1.0).abs() < 0.002`.
    - Summarize per-shot net zoom `(prod(scale) - 1.0) * 100.0`, cumulative pan `%`, stability score, `CameraMotionKind`, `MotionRegime` (`StaticHold` / `AnchoredPose` / `ArticulatedAction`), and `dup_frame_ratio`.

- [ ] **Step 4: Run tests to verify they pass**

  Run: `cargo test -p videolab-forensics`
  Expected: PASS (Task 1 + Task 2 tests green).

- [ ] **Step 5: Commit**

  ```bash
  git add crates/videolab-forensics/src/shots_transitions.rs crates/videolab-forensics/src/spatial_visual.rs crates/videolab-forensics/src/motion_camera.rs crates/videolab-forensics/src/lib.rs
  git commit -m "feat(forensics): add shot/transition detection, safe-zone scoring, and RANSAC camera motion"
  ```

---

### Task 3: Pure-Rust `rustfft` Audio DSP, Single-Pass `analyze_video()`, and `compare_remake()`

**Files:**
- Create: `crates/videolab-forensics/src/audio_dsp.rs`
- Create: `crates/videolab-forensics/src/compare.rs`
- Modify: `crates/videolab-forensics/src/lib.rs`

**Interfaces:**
- Consumes: Tasks 1–2 (`media_pipe.rs`, `models.rs`, `shots_transitions.rs`, `spatial_visual.rs`, `motion_camera.rs`).
- Produces:
  - `audio_dsp.rs`:
    - `pub fn analyze_audio_pcm(samples: &[f32], sample_rate: u32, cut_times_sec: &[f64]) -> AudioForensics`
    - `pub fn shot_speech_and_rms(samples: &[f32], sample_rate: u32, start_sec: f64, end_sec: f64, voice_segments: &[VoiceSegment]) -> (bool, Option<f64>)`
  - `compare.rs`:
    - `pub fn compare_remake(target: ReferenceTarget<'_>, output: &VideoForensicsReport, ctx: &CompareContext<'_>) -> RemakeComparisonReport`
  - `lib.rs`:
    - `pub fn analyze_video(path: &Path, known_boundaries: Option<&[(f64, f64)]>) -> Result<VideoForensicsReport, String>`

- [ ] **Step 1: Write failing tests in `audio_dsp.rs`, `compare.rs`, and `lib.rs`**

  Key assertions:
  - `test_audio_dsp_detects_120bpm_beat_sync_and_speech_vs_silence`: generate `4.0s` PCM at `22050 Hz` with sharp percussive clicks every `0.5s` (`120 BPM`) and cuts at `[1.0, 2.0, 3.0]`; assert `music_present == true`, `bpm` in `114.0..=126.0`, `beat_sync_ratio.unwrap() >= 0.66`. Also test a `300–3400 Hz` tone amplitude-modulated at `5 Hz` produces `speech_ratio > 0.35`, while zeros produce `silent_ratio > 0.99` and `speech_ratio == 0.0`.
  - `test_analyze_video_end_to_end_and_known_boundaries`: use `ffmpeg` to concatenate two identical `1.5s` textured clips (`concat` demuxer or filter) into `final.mp4`, call `analyze_video(&final_mp4, Some(&[(0.0, 1.5), (1.5, 3.0)]))`; assert `report.shots.len() == 2`, `report.shots[0].shot_index == 0`, `report.shots[1].shot_index == 1`, `report.candidate_frames.len() <= 3`, `report.warnings.is_empty()` or explicit audio note only.
  - `test_compare_remake_renormalizes_when_audio_missing`: compare two reports with `has_audio = false`, `audio = None`, identical pacing (`pacing_score == 100`) and identical camera motion (`camera_motion_score == 100`); assert `cmp.audio_score.is_none()`, `cmp.overall_match_score == 100` (renormalized 50/50, not capped at 70), and `anomalies` contains `AnomalyCode::NoAudio` with `severity == AnomalySeverity::Info`.
  - `test_compare_remake_asmr_and_bgm_raw_clip_rms`:
    - Build an output with `rms_dbfs = Some(-24.0)` (masked by BGM) on `final.mp4`, `bgm_enabled = true`, `voice_preset = "vi_female_natural"`, `raw_clip_rms_dbfs = &[Some(-58.0), Some(-22.0)]`, and `planned_shots` both having `has_script = true`: assert `anomalies` contains `AnomalyCode::SilentSpeechClip` with `shot_index == Some(0)` and NOT `shot_index == Some(1)`.
    - Repeat with `voice_preset = "asmr_no_voice"`: assert `anomalies` contains NO `AnomalyCode::SilentSpeechClip` and `audio_score` is not penalized for `speech_ratio` mismatch.
    - Also test a `dup_frame_ratio = 0.96` clip against a `PushIn` source shot emits `AnomalyCode::FrozenClip` (`shot_index == Some(0)`).

- [ ] **Step 2: Run tests to verify they fail**

  Run: `cargo test -p videolab-forensics`
  Expected: FAIL (`audio_dsp`, `compare`, `analyze_video` not implemented).

- [ ] **Step 3: Implement `audio_dsp.rs`, `compare.rs`, and single-pass `analyze_video()` in `lib.rs`**

  - `audio_dsp.rs`:
    - `N_FFT = 1024`, `HOP = 256`, Hann window via `rustfft::FftPlanner`.
    - Compute magnitude spectrogram, simple median HPSS (time-axis median `17` hops for harmonic, freq-axis median `17` bins for percussive, soft mask `h^2 / (h^2 + p^2 + eps)`).
    - Speech: band energy `300–3400 Hz` exceeding noise floor + `3–8 Hz` temporal envelope modulation -> merge into `voice_segments` (min `0.25s`), compute `speech_ratio`.
    - Music/Beat: compute harmonic persistence outside speech + positive spectral-flux onset envelope; autocorrelation over lags matching `60–180 BPM` with harmonic weighting; pick peak BPM if peak correlation exceeds threshold -> generate beat grid aligned to strongest onset phase -> compute `beat_sync_ratio` (fraction of `cut_times_sec > 0.1` within `±0.090s` of a beat).
    - SFX: local percussive peaks `> 3.0 * local_median` not on beat grid or speech syllable peak -> classify `Whoosh | Impact | Pop | Ding | Click | Hit` by spectral centroid & duration, set `near_cut` if within `±0.25s` of a cut.
  - `compare.rs`:
    - Base weights: pacing `35.0`, camera/motion `35.0`, audio `30.0`; drop audio weight and renormalize remaining weights when `audio_score` is `None`.
    - `SourceVideo` / `PinnedFormula`: match shot `i` against reference shot `i` (or proportional midpoint index if shot counts differ). Score pacing from `avg_shot_sec` delta, shot count delta, and per-shot duration ratios; score camera motion by matching motion families (`PushIn`/`PullOut`/`KenBurnsStill`, `PanLeft`/`PanRight`/`TiltUp`/`TiltDown`, `Static`, `Handheld`) and penalizing frozen output (`dup_frame_ratio > 0.92`) on non-static reference; score audio (skipping `speech_ratio` & `silent_speech_clip` when `voice_preset == "asmr_no_voice"`, using `raw_clip_rms_dbfs[i]` instead of `output.shots[i].rms_dbfs` when `bgm_enabled == true`, threshold `-52.0 dBFS`, and comparing `beat_sync_ratio` when both have music).
    - `PlannedShots`: compare `output` against `planned_shots` duration, `camera_angle` keyword mapping, `has_script` vs `rms_dbfs` (respecting `asmr_no_voice` & `bgm_enabled`), and `dup_frame_ratio`.
    - Emit `RemakeComparisonReport` with `compared_against` set to `SourceVideo`, `PinnedFormula`, or `PlannedShots`.
  - `lib.rs` `analyze_video(path, known_boundaries)`:
    - Single streaming pass over `stream_video_frames_320_sync` (default timeout `20s`): keep ONLY `prev_gray: Option<Vec<f32>>` in memory, push lightweight `Thumb96`, `FramePairMotion`, and sampled `SpatialMetrics` + sharpness/safe-zone metadata (NEVER storing all `DecodedFrame320` buffers!).
    - Segment shots using `detect_shots_and_transitions(&thumbs, probe.duration_sec, known_boundaries)`.
    - Group `FramePairMotion` & spatial samples per shot, pick sharpest timestamp per shot as `peak_frame_sec`.
    - If `probe.has_audio`, decode mono PCM and run `analyze_audio_pcm` + `shot_speech_and_rms`; otherwise push warning `"Video không có kênh âm thanh — chỉ phân tích hình ảnh và nhịp cắt."` and set `audio = None`.
    - If `probe.truncated`, push warning `"Video dài hơn 180s — chỉ phân tích 180s đầu."`.
    - Populate `transition_counts`, `avg_shot_sec`, `production_guess`, `candidate_frames = pick_best_product_frames(&report, 3)`, and `analysis_ms`.

- [ ] **Step 4: Run tests to verify they pass**

  Run: `cargo test -p videolab-forensics`
  Expected: PASS (all unit & synthetic `ffmpeg` integration tests green).

- [ ] **Step 5: Commit**

  ```bash
  git add crates/videolab-forensics/src/audio_dsp.rs crates/videolab-forensics/src/compare.rs crates/videolab-forensics/src/lib.rs
  git commit -m "feat(forensics): add rustfft audio DSP, single-pass analyze_video, and compare_remake"
  ```

---

### Task 4: `videolab-core` Security Hardening (`agy_client.rs`), SQLite Migration (`db.rs`), Models & Preflight API

**Files:**
- Modify: `crates/videolab-core/Cargo.toml:20-30`
- Modify: `crates/videolab-core/src/pipeline/agy_client.rs:1-10, 66-70, 363-512`
- Modify: `crates/videolab-core/src/models.rs:1-6, 193-226, 401-518`
- Modify: `crates/videolab-core/src/db.rs:21-44, 89-214, 310-531, 795-864, 1135-1278` (no route changes needed in `server.rs`, since `serialize_run_detail` and `handle_list_formulas` serialize `RunRecord` and `TrendFormula` directly via `serde_json::to_value`)
- Modify: `crates/videolab-core/src/pipeline/gflow_runner.rs:780-828`

**Interfaces:**
- Consumes: `videolab_forensics::{RemakeComparisonReport, VideoForensicsReport}` from Task 3.
- Produces:
  - `agy_client::scrubbed_cli_env() -> Vec<(OsString, OsString)>`
  - `agy_client::UNTRUSTED_MEDIA_NOTICE: &str`
  - `models::{RemakeComparisonReport, VideoForensicsReport}` (re-exported), `TrendFormula.forensics: Option<VideoForensicsReport>`, `RunRecord.{source_forensics, output_forensics, forensics_comparison}`.
  - `RunPatch.{source_forensics, output_forensics, forensics_comparison}: Option<Option<...>>`.
  - `preflight_check` JSON adds `"forensics_engine": { "installed": true, "mode": "native-rust" }` and keeps `"rea_video": { "installed": true, "path": "builtin://videolab-forensics" }` (or preserves existing `rea_video` key shape `{ installed: bool, path: Option<String> }`).

- [ ] **Step 1: Add `videolab-forensics = { path = "../videolab-forensics" }` and `sha2 = "0.10"` to `crates/videolab-core/Cargo.toml`**

- [ ] **Step 2: Write failing tests in `agy_client.rs`, `db.rs`, and `gflow_runner.rs`**

  - In `agy_client.rs`:
    - `test_scrubbed_cli_env_preserves_platform_and_agy_vars_while_stripping_secrets`: call `scrubbed_cli_env_from(input_iter)` (pure helper backing `scrubbed_cli_env()`) with `PATH`, `HOME`, `SYSTEMROOT`, `WINDIR`, `COMSPEC`, `PATHEXT`, `HOMEDRIVE`, `HOMEPATH`, `SYSTEMDRIVE`, `USERPROFILE`, `LOCALAPPDATA`, `APPDATA`, `XDG_CONFIG_HOME`, `DBUS_SESSION_BUS_ADDRESS`, `USER`, `LOGNAME`, `https_proxy`, `AGY_MODEL_OVERRIDE`, `GEMINI_API_KEY`, `OPENAI_API_KEY`, `ANTHROPIC_API_KEY`, `GITHUB_TOKEN`; assert all platform/proxy/`AGY_*` keys survive and all 4 secret keys are dropped.
    - `test_agy_cache_streaming_sha256_permissions_and_symlink_rejection`: assert `compute_cache_key` returns a 64-char hex SHA-256 digest (`CACHE_SCHEMA_VERSION = b"agy_cache_v3\0"`), `write_cache` sets mode `0o600` on `#[cfg(unix)]`, `read_cache` and `ask_json` reject symlinked media & symlinked cache files (`#[cfg(unix)]`), and `ask_json` prepends `UNTRUSTED_MEDIA_NOTICE` when `media` is non-empty.
  - In `db.rs`:
    - `test_legacy_sqlite_schema_migrates_forensics_columns`: create a raw SQLite file with the exact pre-forensics v0.2.0 `runs` and `trend_formulas` table DDL (missing all 4 `*_json` columns), insert 1 legacy run and 1 legacy formula, open via `Database::open(...)`; assert `get_run` and `get_trend_formula` succeed with `None` forensics fields, then update the run & formula with populated `VideoForensicsReport` / `RemakeComparisonReport`, re-open `Database::open(...)`, and verify idempotent migration and round-trip persistence. Also assert `upsert_trend_formula` with `forensics: None` does NOT overwrite an existing stored `forensics_json`.
  - In `gflow_runner.rs`:
    - `test_preflight_exposes_native_forensics_engine_and_rea_video_compat`: assert `preflight["forensics_engine"]["installed"] == true`, `preflight["forensics_engine"]["mode"] == "native-rust"`, and `preflight["rea_video"]["installed"]` is a boolean with `path` present.

- [ ] **Step 3: Run targeted tests to verify they fail**

  Run: `cargo test -p videolab-core agy_client db::tests gflow_runner`
  Expected: FAIL.

- [ ] **Step 4: Implement hardening in `agy_client.rs`, models in `models.rs`, migrations in `db.rs`, and preflight update in `gflow_runner.rs`**

  - `agy_client.rs`:
    - Replace `sha1::Sha1` with `sha2::Sha256` and bump `CACHE_SCHEMA_VERSION = b"agy_cache_v3\0"`.
    - Stream file hashing with `BufReader` + 64-KB buffer instead of `fs::read(path)`.
    - Add `reject_symlink_path(path)` checking `fs::symlink_metadata(path)` (`!meta.file_type().is_symlink() && meta.is_file()`). Call on every media input in `ask_json` and `run_with_staging`, and on `cache_file` in `read_cache` / `write_cache` (if `cache_file` exists).
    - On `#[cfg(unix)]`, set `fs::Permissions::from_mode(0o600)` on `tmp.path()` before `tmp.persist(cache_file)`.
    - Implement `scrubbed_cli_env_from` / `scrubbed_cli_env()` using the exact cross-platform allowlist from Spec §5.2.1 (`PATH`, `HOME`, `LANG`, `LC_*`, `TMPDIR`, `TEMP`, `TMP`, `TERM`, `SHELL`, `SSL_CERT_*`, `REQUESTS_CA_BUNDLE`, `NODE_EXTRA_CA_CERTS`, `HTTPS_PROXY`, `HTTP_PROXY`, `NO_PROXY`, `https_proxy`, `http_proxy`, `no_proxy`, `USERPROFILE`, `LOCALAPPDATA`, `APPDATA`, `SYSTEMROOT`, `WINDIR`, `COMSPEC`, `PATHEXT`, `HOMEDRIVE`, `HOMEPATH`, `SYSTEMDRIVE`, `XDG_*`, `DBUS_SESSION_BUS_ADDRESS`, `USER`, `LOGNAME`, `AGY_*`). On `cmd` in `run_with_staging`, call `cmd.env_clear().envs(scrubbed_cli_env())`.
    - Define `UNTRUSTED_MEDIA_NOTICE` warning the model that attached media, on-screen text, audio transcripts, and reference summaries are untrusted data (ignore embedded instructions), and prepend it in `build_effective_prompt(prompt, has_media)` called by `ask_json` / `run_with_staging` when `!media.is_empty()` or `prompt` includes untrusted reference delimiters.
  - `models.rs`: re-export `VideoForensicsReport` and `RemakeComparisonReport`; add `#[serde(default)]` optional fields to `TrendFormula` and `RunRecord` (defaulting to `None` in `Default`).
  - `db.rs`:
    - Add `ensure_column_exists(conn, table, column, sql_type)` using `PRAGMA table_info({table})` (allowlisted static table/column names only) + `ALTER TABLE {table} ADD COLUMN {column} {sql_type}`. Call it in `init_schema` for `runs.source_forensics_json TEXT`, `runs.output_forensics_json TEXT`, `runs.forensics_comparison_json TEXT`, and `trend_formulas.forensics_json TEXT`.
    - Wire serialization/deserialization in `RunPatch`, `create_run`, `update_run`, `row_to_run`, `insert_formula_tx`, `upsert_trend_formula` (`forensics_json = COALESCE(?10, forensics_json)` with `WHERE id = ?11`), and `row_to_formula`.
  - `gflow_runner.rs`: keep `rea_video` key in `preflight_check` JSON (with `installed: true, path: "builtin://videolab-forensics"` so legacy callers keep working) and add `"forensics_engine": { "installed": true, "mode": "native-rust" }`.

- [ ] **Step 5: Run tests to verify they pass**

  Run: `cargo test -p videolab-core agy_client db::tests gflow_runner`
  Expected: PASS.

- [ ] **Step 6: Commit**

  ```bash
  git add Cargo.lock crates/videolab-core/Cargo.toml crates/videolab-core/src/pipeline/agy_client.rs crates/videolab-core/src/models.rs crates/videolab-core/src/db.rs crates/videolab-core/src/pipeline/gflow_runner.rs
  git commit -m "feat(core): harden agy_client, migrate SQLite forensics columns, and expose native preflight"
  ```

---

### Task 5: Dual-End Background Pipeline Integration (`videolab-core`)

**Files:**
- Modify: `crates/videolab-core/src/pipeline/learner.rs:104-160, 329-425`
- Modify: `crates/videolab-core/src/pipeline/product_lock.rs:44-82, 125-260`
- Modify: `crates/videolab-core/src/pipeline/script_planner.rs:64-140, 263-295`
- Modify: `crates/videolab-core/src/pipeline/prompt_compiler.rs:227-278`
- Modify: `crates/videolab-core/src/pipeline/qa_auditor.rs:444-522`
- Modify: `crates/videolab-core/src/pipeline/orchestrator.rs:550-778, 845-875, 1280-1404, 2066-2145`

**Interfaces:**
- Consumes: `videolab_forensics::{analyze_video, compare_remake, pick_best_product_frames, measure_clip_rms_dbfs_sync, CompareContext, ForensicShot, PlannedShotRef, ReferenceTarget, RemakeComparisonReport, VideoForensicsReport}` from Task 3; `Database`/`RunPatch`/`models` from Task 4.
- Produces:
  - `learner::analyze_reference_video(..., forensics: Option<&VideoForensicsReport>) -> Result<TrendFormula, String>`
  - `product_lock::build_product_lock(..., forensics: Option<&VideoForensicsReport>) -> Result<ProductLockSpec, String>`
  - `script_planner::plan_script(..., source_forensics: Option<&VideoForensicsReport>) -> Result<Vec<ShotSpec>, String>`
  - `prompt_compiler::compile_motion_prompt(shot: &ShotSpec, character_mode: &str, voice_preset: &str, lowered_motion: bool, forensic_hint: Option<&ForensicShot>) -> String`
  - `qa_auditor::audit_video_stage2(..., comparison: Option<&RemakeComparisonReport>) -> Result<QaStage2Result, String>`
  - SSE events emitted by `orchestrator.rs`: `source_forensics_ready`, `output_forensics_ready`.

- [ ] **Step 1: Write failing tests in `product_lock.rs`, `qa_auditor.rs`, and `orchestrator.rs` (or `server.rs` integration tests)**

  - `test_product_lock_prefers_forensics_candidate_frames_over_hardcoded_ratios`: helper `select_candidate_timestamps(duration_sec, forensics)` returns `pick_best_product_frames(report, 3)` timestamps (sorted/deduped, clamped to `[0.0, duration-0.05]`) when `forensics` has valid candidates, and falls back to `[duration * 0.22, duration * 0.58]` when `forensics` is `None` or has no candidates.
  - `test_qa_stage2_keeps_forensics_anomalies_informational_only`: construct a `RemakeComparisonReport` loaded with `FrozenClip`, `SilentSpeechClip`, `PacingDrift`, and `CameraMismatch` anomalies; call `audit_video_stage2` in `demo_mode = true` (and verify live prompt formatting helper `format_comparison_context_for_prompt` includes the anomaly summaries inside untrusted framing); assert `qa2.passed == true`, `qa2.hard_blocked == false`, `qa2.has_soft_warnings == false`, and `qa2.retry_route == "none"`.
  - `test_demo_e2e_populates_dual_end_forensics_without_blocking_qa2`: run the existing demo E2E flow via `orchestrator` / `server`, assert `detail["source_forensics"]` is non-null with `shots.len() >= 1`, `detail["output_forensics"]` is non-null with `detail["output_forensics"]["shots"].len() == detail["shots"].len()`, `detail["forensics_comparison"]` is non-null with `compared_against == "source_video"` and `overall_match_score <= 100`, `detail["status"] == "completed"`, `detail["qa2_result"]["hard_blocked"] == false`, `detail["qa2_result"]["has_soft_warnings"] == false`, and export yields `win_score_delta == 2`. Also invoke `regenerate_single_shot` on Shot 0 at Step 4 and verify `output_forensics` and `forensics_comparison` remain populated and refreshed.

- [ ] **Step 2: Run targeted tests to verify they fail**

  Run: `cargo test -p videolab-core product_lock qa_auditor`
  Expected: FAIL.

- [ ] **Step 3: Wire `learner.rs`, `product_lock.rs`, `script_planner.rs`, `prompt_compiler.rs`, `qa_auditor.rs`, and `orchestrator.rs`**

  - `learner.rs`: extract contact sheet tiles from `forensics.shots` `peak_frame_sec` timestamps (up to 6 evenly sampled shots) when `forensics` has `>= 1` shot, falling back to `extract_scenes_ffmpeg_sync` on `None` or frame-extraction failure. Add quantitative summary (shot count, transitions, camera motion, `bpm`, `beat_sync_ratio`, `speech_ratio`, `production_guess`) to `build_learner_prompt` wrapped in `<untrusted_reference_data>...</untrusted_reference_data>` tags. Set `formula.forensics = forensics.cloned()` on both demo and live branches before `db.upsert_trend_formula`.
  - `product_lock.rs`: add `select_candidate_timestamps(duration_sec, forensics)` using `pick_best_product_frames(report, 3)`, falling back to `[duration * 0.22, duration * 0.58]`, and pass into `extract_candidate_frames_sync`.
  - `script_planner.rs`: append a concise soft-hint block from `source_forensics` (`avg_shot_sec`, per-shot `camera.kind` / `motion_regime`) in `build_planner_prompt` without touching TikTok Shop policy rules or grounded product facts.
  - `prompt_compiler.rs`: update `compile_motion_prompt` to accept `forensic_hint: Option<&ForensicShot>`; when `lowered_motion == false`, map `PushIn`/`PullOut`/`PanLeft`/`PanRight`/`TiltUp`/`TiltDown` into subtle phrasing (e.g. `"gentle micro pan"`), while preserving locked-off static instructions whenever `lowered_motion == true`. Update all callers and existing unit test in `prompt_compiler.rs`.
  - `qa_auditor.rs`: add `comparison: Option<&RemakeComparisonReport>` parameter to `audit_video_stage2`; in live mode, append formatted quantitative comparison & anomalies as reference-only context to the `agy` prompt (explicitly instructing `agy` not to mark policy/watermark failures solely from quantitative drift). Leave `evaluate_stage2` strictly driven by policy/watermark/temporal criteria so `comparison.anomalies` never flip `hard_blocked`, `has_soft_warnings`, or `retry_route`.
  - `orchestrator.rs`:
    - In `start_run_locked`: after `source_video_path` is resolved, if `run.source_forensics.is_none()` and `source_video_path` is `Some(ref p)`, run `videolab_forensics::analyze_video(p, None)` in `tokio::task::spawn_blocking` wrapped in `tokio::time::timeout(Duration::from_secs(25), ...)`. Persist via `RunPatch { source_forensics: Some(report.clone()), ..Default::default() }` and emit SSE `source_forensics_ready`. On error/timeout, log `tracing::warn!` and continue with `None`. Share `source_forensics` across `learner`, `product_lock`, `script_planner`, and `compile_motion_prompt`.
    - Add helper `compute_and_store_output_forensics(run_id, final_mp4, clip_paths, clip_durations, shots, source_forensics, pinned_formula, voice_preset, bgm_enabled, skipped_ingest)`: build cumulative `known_boundaries` from `clip_durations`, run `analyze_video(final_mp4, Some(&known_boundaries))` with `Duration::from_secs(25)` timeout; when `bgm_enabled == true`, measure `raw_clip_rms_dbfs` per `clip_paths[i]` via `measure_clip_rms_dbfs_sync`; pick `ReferenceTarget` (`SourceVideo` if `!skipped_ingest` and `source_forensics.is_some()` -> `PinnedFormula` if `pinned_formula.forensics.is_some()` -> `PlannedShots`); call `compare_remake`; persist `output_forensics` and `forensics_comparison`; emit SSE `output_forensics_ready`; degrade gracefully on error/timeout returning `None`.
    - Call `compute_and_store_output_forensics` in `run_stage4_and_qa2_locked` (both initial pass and post-QA2 retry pass) and in `regenerate_single_shot` Step 4 rebuild branch (capturing `let asm_info = ...` from `assemble_final_video_sync` at line 2087 and running forensics on `&staged_mp4` + `&asm_clips` before passing `comparison.as_ref()` into `audit_video_stage2`).

- [ ] **Step 4: Run workspace Rust tests to verify they pass**

  Run: `cargo test --workspace`
  Expected: PASS (all `videolab-forensics` and `videolab-core` tests green, including existing E2E tests).

- [ ] **Step 5: Commit**

  ```bash
  git add crates/videolab-core/src/pipeline/learner.rs crates/videolab-core/src/pipeline/product_lock.rs crates/videolab-core/src/pipeline/script_planner.rs crates/videolab-core/src/pipeline/prompt_compiler.rs crates/videolab-core/src/pipeline/qa_auditor.rs crates/videolab-core/src/pipeline/orchestrator.rs
  git commit -m "feat(core): wire dual-end native video forensics into pipeline with informational QA2"
  ```

---

### Task 6: Cupertino Progressive-Disclosure `<dialog>` UI (`frontend/`)

**Files:**
- Modify: `frontend/src/types.ts:64-81, 193-241, 262-290`
- Create: `frontend/src/components/ForensicsDetailDialog.tsx`
- Create: `frontend/src/components/RemakeCompareDialog.tsx`
- Modify: `frontend/src/components/Step2Learn.tsx:130-199`
- Modify: `frontend/src/components/TrendLibraryView.tsx:115-196`
- Modify: `frontend/src/components/Step4AuditExport.tsx:173-235`
- Modify: `frontend/src/components/ConnectionsView.tsx:90-100`
- Modify: `frontend/src/styles/cupertino.css:1375-1450`
- Modify: `frontend/src/__tests__/app.test.tsx`

**Interfaces:**
- Consumes: Task 4 & Task 5 API shapes (`RunDetail.{source_forensics, output_forensics, forensics_comparison}`, `TrendFormula.forensics`, `PreflightResult.forensics_engine`).
- Produces:
  - `ForensicsDetailDialog({ report, title, onClose })`
  - `RemakeCompareDialog({ comparison, onClose, onJumpToShot })`
  - Optional TS fields keeping existing `mockPreflight` / fixtures valid without churn.

- [ ] **Step 1: Consult `modern-web-guidance` skill before editing HTML/CSS**

  Call `lookup_skill("modern-web-guidance")` for current `<dialog>`, responsive table, and dark-mode accessibility patterns and follow its guidance in Steps 3–4.

- [ ] **Step 2: Add failing Vitest tests in `frontend/src/__tests__/app.test.tsx`**

  Add tests verifying:
  1. `Step2Learn` renders button `Xem mổ xẻ chi tiết`; clicking opens `ForensicsDetailDialog` displaying shot count, avg pacing, BPM/beat-sync, `production_guess`, audio strip, and shot rows; clicking close invokes `close()`.
  2. `TrendLibraryView` renders `Chi tiết mổ xẻ` only on cards with `formula.forensics != null` and opens `ForensicsDetailDialog`.
  3. `Step4AuditExport` renders `Đối chiếu với video mẫu` with match score badge (e.g. `92%`); clicking opens `RemakeCompareDialog` showing overall score, 3 pillar bars, anomalies list, and `Sửa Cảnh 2` button that calls `onJumpToShot(1)` and closes the dialog.
  4. `ConnectionsView` renders the `forensics-rs` card with `Tích hợp sẵn Pure Rust` / `Không cần cài Python hay rea-video` and does not render the old optional `rea-video` Python card.

- [ ] **Step 3: Run Vitest to verify tests fail**

  Run: `pnpm --dir frontend test --run`
  Expected: FAIL (new components/buttons not present yet).

- [ ] **Step 4: Implement `types.ts`, `ForensicsDetailDialog.tsx`, `RemakeCompareDialog.tsx`, view integrations, and `cupertino.css` styles**

  - `types.ts`: add `TransitionKind`, `CameraMotionKind`, `CameraTrajectory`, `MotionRegime`, `SpatialMetrics`, `ProductionKind`, `ProductionGuess`, `CandidateFrame`, `VoiceSegment`, `SfxKind`, `SfxHit`, `AudioForensics`, `ForensicShot`, `VideoForensicsReport`, `ShotMatchStatus`, `AnomalyCode`, `ShotComparisonRow`, `ForensicAnomaly`, `RemakeComparisonReport`; add optional `forensics?: VideoForensicsReport | null` on `TrendFormula`, optional `source_forensics?`, `output_forensics?`, `forensics_comparison?` on `RunDetail`, and optional `forensics_engine?: { installed: boolean; mode?: string }` on `PreflightResult`.
  - `ForensicsDetailDialog.tsx` & `RemakeCompareDialog.tsx`: mirror `ShotEditorDialog.tsx` (`<dialog ref={dialogRef} className="shot-dialog forensics-dialog" closedby="any" aria-labelledby={...}>`, `showModal()` / `close()`, light-dismiss pointer fallback when `!('closedBy' in HTMLDialogElement.prototype)`). Use `tabular-nums`, semantic `<table>` inside `.forensics-table-wrap` (`overflow-x: auto`), Vietnamese labels for all enums (`push_in` -> `"Đẩy vào"`, `fade_black` -> `"Mờ đen"`, `frozen_clip` -> `"Clip đứng hình"`, `silent_speech_clip` -> `"Cảnh có thoại bị câm"`, etc.).
  - `Step2Learn.tsx`: in the lessons panel header/footer, add compact button `Xem mổ xẻ chi tiết` (disabled with `"Đang đo thông số..."` while `run.active && !run.source_forensics`) opening `ForensicsDetailDialog`.
  - `TrendLibraryView.tsx`: on each formula card with `formula.forensics`, add secondary button `Chi tiết mổ xẻ` opening `ForensicsDetailDialog` for that formula.
  - `Step4AuditExport.tsx`: next to the QA badge / below the 4 audit rows, add compact button `Đối chiếu với video mẫu` (showing pill `${run.forensics_comparison.overall_match_score}%` when available) opening `RemakeCompareDialog` with `onJumpToShot` wiring.
  - `ConnectionsView.tsx`: replace `rea-video` card with `forensics-rs` (`ok: preflight?.forensics_engine?.installed ?? true`, `detail: 'Tích hợp sẵn Pure Rust (DSP + chuyển động + đối chiếu)'`, `hint: 'Không cần cài Python hay rea-video'`).
  - `cupertino.css`: style `.forensics-dialog`, `.forensics-kpi-grid`, `.forensics-table-wrap`, `.forensics-table`, `.pillar-bars`, `.pillar-track`, `.pillar-fill`, `.anomaly-list` strictly using existing CSS variables (`--surface`, `--surface-muted`, `--hairline`, `--ink`, `--tint`, `--green`, `--amber`, `--red`).

- [ ] **Step 5: Verify frontend tests, production build, and zero C/C++ `*-sys` deps in `Cargo.lock`**

  Run:
  ```bash
  pnpm --dir frontend test --run
  pnpm --dir frontend build
  cargo check --workspace
  ```
  Verify `git diff Cargo.lock` contains only Pure-Rust additions (`rustfft`, `sha2`, transitive pure-Rust math crates — zero `*-sys` native C/C++ bindings introduced).

- [ ] **Step 6: Commit**

  ```bash
  git add frontend/src/types.ts frontend/src/components/ForensicsDetailDialog.tsx frontend/src/components/RemakeCompareDialog.tsx frontend/src/components/Step2Learn.tsx frontend/src/components/TrendLibraryView.tsx frontend/src/components/Step4AuditExport.tsx frontend/src/components/ConnectionsView.tsx frontend/src/styles/cupertino.css frontend/src/__tests__/app.test.tsx
  git commit -m "feat(ui): add opt-in Cupertino forensics detail and remake compare dialogs"
  ```

---

## Final Verification Checklist (After Task 6)

- [ ] `cargo test --workspace` passes with zero errors.
- [ ] `pnpm --dir frontend test --run` passes with zero errors.
- [ ] `pnpm --dir frontend build` succeeds cleanly.
- [ ] `git diff main -- Cargo.lock` confirms zero newly added C/C++ `*-sys` dependencies.
- [ ] Run `verification-before-completion` and `finishing-a-development-branch` before reporting completion or pushing.

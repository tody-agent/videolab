# VideoLab TikTok Affiliate Video Studio Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Build a self-contained, single-screen 4-step Apple HIG / Cupertino local web studio inside `tody-agent/videolab` that turns 1 TikTok reference video link (plus optional local character, custom product photos, or notes) into a policy-audited `1080×1920` `.mp4` affiliate video using `ffroliva/gflow-cli`, `agy` CLI, optional `rea-video`, `edge-tts`, and `ffmpeg`, while learning viral formulas and QA prompt-fix lessons into SQLite.

**Architecture:** Python 3.12 FastAPI backend (`backend/`) orchestrates two parallel tracks over SQLite + SSE (`data/videolab.db`): Track A analyzes the reference video into Vietnamese lessons & `trend_formulas`, while Track B locks product geometry/labels, compiles 6-block Nano Banana 3 prompts, generates storyboard frames via a per-profile sequential `gflow-cli` queue, runs Stage-1 pre-video Frame QA (hard-stopping on exhaustion), synthesizes TTS-first Vietnamese narration, renders clips (`omni-1.2` or `veo-lite`), assembles `1080×1920` `.mp4` with safe-zone `.ass` captions via `ffmpeg`, and runs Stage-2 final Video & TikTok Shop Policy QA. A React + TypeScript + Vite frontend (`frontend/`) renders the zero-scroll desktop 4-step Cupertino UI with real `<video>` playback, native `<dialog>` shot editor, and `Gần đây` popover, plus deterministic Demo/Offline mode so the entire app runs and tests cleanly without live Flow credits.

**Tech Stack:** Python 3.12 (`uv`, `fastapi`, `uvicorn`, `pydantic>=2`, `httpx`, `pyyaml`, `pillow`, `python-multipart`, `edge-tts`, `yt-dlp`, `pytest`, `pytest-asyncio`), `ffmpeg`/`ffprobe`, SQLite, React 18 + TypeScript + Vite + Vitest + Vanilla CSS (Apple HIG / Cupertino tokens).

**Spec:** `docs/superpowers/specs/2026-12-28-tiktok-affiliate-studio-design.md`

## Global Constraints

- Legacy G-Labs Studio docs (`WORKFLOW_JSON_SPEC.md`, `WEBHOOK_INTEGRATION.vi.md`, `WEBHOOK_INTEGRATION.en.md`, `System-Prompt_CHARACTER-SHEET-GENERATOR.md`, `G-Labs_Studio_Auth_Helper.zip`, `docs/readme/`, `docs/screenshots/`) are preserved under `docs/legacy-glabs/` via `git mv`.
- All `gflow-cli` calls execute through a **per-profile sequential queue (`concurrency = 1` per Chrome profile)**; each run pins fixed `profile_name` + `flow_project_id`; multi-profile parallelism runs across separate runs.
- On `flow.google.com` and `labs.google`, character & product references MUST be stored locally on disk as PNG/JPEG files and passed via absolute `--ref /abs/path/...` (`<= 14` refs for `nano3`), never UUID entities or `@Name`.
- `gflow video i2v` with `veo-lite` MUST omit `--duration`, `--resolution`, and `--end-frame` (fixed 8s); `omni-1.2` passes `--duration <3..15>`.
- `agy` CLI subprocess format: `agy -p <prompt> --output-format json --sandbox --print-timeout <N>s [--model <id>]` (omit `--model` when empty in settings); stage media in isolated `TemporaryDirectory`; cap concurrency at `2`; cache by SHA-1 of `(prompt, media_sha1s, model)`.
- **TTS-first timing:** `edge-tts` (`vi-VN-HoaiMyNeural` / `vi-VN-NamMinhNeural`) runs before `video_generator` so actual audio duration sets `--duration` for `omni-1.2` (with `veo-lite` narration capped to `<= 7.5s` / shot).
- **Default character & product rulings:** `auto_pov` (hands-only POV, no face) is default; `auto_synth` generates 1 new synthetic AI face via `nano3` per run; custom uploaded product photos (`1–4`) lock strictly onto those photos (ignoring source TikTok's product) with optional `custom_product_note`.
- **QA gates & credit caps:** Stage-1 Frame QA (`product_identity >= 90`, `label_text_legibility >= 85` when visible, `scale_accuracy >= 90`, `anatomy_and_artifacts == True`, `policy_visual_clean == True`), max `2` retries → **hard-stop at Step 3 (`status="needs_frame_fix"`)** with `0` video calls. Stage-2 Final Video QA (`temporal_product_consistency`, `audio_policy_clean`, `watermark_free`, `visual_flow_and_pacing`), max `1` routed retry + mandatory Stage-2 re-audit → **hard-block export (`HTTP 409`)** if `audio_policy_clean` or `watermark_free` fails; soft warnings require `allow_warning=true` and award **`+0 win_score`** (clean pass-1 QA awards `+1`, clean export awards `+2`).
- **TikTok `9:16` safe zone & copyright:** Output `1080×1920` `30fps` H.264/AAC `.mp4`; `.ass` captions keep bottom `22%` (`MarginV >= 422`, target `440`) and right `15%` (`MarginR >= 162`, target `170`) clear; **default no BGM** (optional local royalty-free file from `data/bgm/`).
- **UI shell:** Single-screen desktop (`height: 100dvh; overflow: hidden` at `>= 1024px`), 4-item left sidebar (`Tạo Video Affiliate`, `Kho Nhân Vật`, `Kho Xu Hướng`, `Kết nối & Tín dụng`), 4-step segmented bar (`1 · Nhập Link`, `2 · Phân tích & Học`, `3 · Storyboard & SP`, `4 · Kiểm duyệt & Xuất`), titlebar `Gần đây` popover (10 runs), native `<dialog closedby="any">` shot editor with Safari `closedBy` fallback and `overscroll-behavior: contain`, Vanilla CSS Cupertino Light/Dark theme, zero cliché tropes.

## Review Focus

1. **Same-profile concurrent `gflow` race:** Two runs or two shots targeting `profile="default"` concurrently must never overlap execution; pinned test in Task 2 (`test_gflow_runner_serializes_same_profile_and_parallelizes_distinct`).
2. **Stage-1 QA failure burning video credits:** A frame failing QA1 on initial + 2 retries in auto mode (`pause_at_step3=False`) must hard-stop at Step 3 with `video_calls == 0`; pinned test in Task 5 (`test_stage1_exhaustion_hard_stops_without_video_calls`).
3. **Stage-2 hard policy block & `win_score` integrity:** Attempting `/api/runs/{id}/export` when `audio_policy_clean` or `watermark_free` is False must return `409`; soft-warned export must reject without `allow_warning=true` and award `+0` to `win_score`; pinned tests in Task 1 & Task 5.
4. **Vietnamese caption clipping & `9:16` geometry:** `assembler.py` must emit `1080×1920` H.264 + AAC video with Vietnamese UTF-8 `.ass` captions positioned above bottom 22% (`MarginV >= 422`) and right 15% (`MarginR >= 162`); pinned test in Task 4 (`test_assembler_builds_1080x1920_mp4_with_safe_zone_ass`).
5. **Custom product swap & empty-URL pinned formula run:** Uploading custom product photos with a `pinned_formula_id` and no TikTok URL must succeed without calling `yt-dlp`, and product lock must use only the uploaded photos while ignoring the source video's product claims; pinned tests in Task 3 & Task 5.

---

### Task 1: Repo Reorganization, Python Environment & SQLite Self-Improving Store

**Files:**
- Move via `git mv`: `WORKFLOW_JSON_SPEC.md`, `WEBHOOK_INTEGRATION.vi.md`, `WEBHOOK_INTEGRATION.en.md`, `System-Prompt_CHARACTER-SHEET-GENERATOR.md`, `G-Labs_Studio_Auth_Helper.zip`, `docs/readme`, `docs/screenshots` → `docs/legacy-glabs/`
- Create: `.gitignore`, `pyproject.toml`, `backend/__init__.py`, `backend/config.py`, `backend/models.py`, `backend/db.py`
- Test: `tests/__init__.py`, `tests/test_db.py`

**Interfaces:**
- Produces:
  - `backend/config.py`: `AppConfig` dataclass + `load_config(base_dir: Path | None = None) -> AppConfig` with `repo_root`, `data_dir`, `db_path`, `runs_dir`, `characters_dir`, `bgm_dir`, `cache_dir`, `exports_dir`, `frontend_dist_dir`, `ensure_dirs()`.
  - `backend/models.py`: Pydantic v2 models `ProductLockSpec`, `NarrativeBeat`, `LessonCard`, `TrendFormula`, `QaFixRule`, `ShotSpec`, `QaStage1Result`, `QaStage2Result`, `CharacterProfile`, `RunRecord`, `AppSettings`, `CreateRunRequest`, `RegenerateShotRequest`, `ExportRequest`.
  - `backend/db.py`: `Database(db_path: Path, characters_dir: Path | None = None, seed_defaults: bool = True)`:
    - `create_run(req: dict) -> RunRecord`, `get_run(run_id: str) -> RunRecord | None`, `update_run(run_id: str, **fields) -> RunRecord`, `list_recent_runs(limit: int = 10) -> list[RunRecord]`, `list_interrupted_runs() -> list[RunRecord]`
    - `upsert_shots(run_id: str, shots: list[ShotSpec]) -> None`, `get_shots(run_id: str) -> list[ShotSpec]`, `update_shot(run_id: str, shot_index: int, **fields) -> ShotSpec`
    - `list_characters() -> list[CharacterProfile]`, `get_character(char_id: str) -> CharacterProfile | None`, `create_character(profile: CharacterProfile) -> CharacterProfile`, `delete_character(char_id: str) -> bool`
    - `upsert_trend_formula(formula: TrendFormula) -> TrendFormula`, `get_trend_formula(formula_id: str) -> TrendFormula | None`, `list_trend_formulas(category: str | None = None, query: str | None = None) -> list[TrendFormula]`, `get_top_formulas(category: str, limit: int = 3) -> list[TrendFormula]`, `award_formula_score(formula_id: str, delta: int, first_try_qa: bool = False) -> None`
    - `add_or_bump_qa_rule(rule: QaFixRule) -> QaFixRule`, `list_qa_rules(category: str | None = None, enabled_only: bool = False, limit: int = 50) -> list[QaFixRule]`, `toggle_qa_rule(rule_id: str, enabled: bool) -> QaFixRule`
    - `get_settings() -> AppSettings`, `update_settings(settings: AppSettings) -> AppSettings`

- [ ] **Step 1: Reorganize legacy G-Labs docs into `docs/legacy-glabs/`, add `.gitignore` and `pyproject.toml`, install `.venv` with `uv`**
  - `git mv` legacy files/dirs into `docs/legacy-glabs/`.
  - Create `.gitignore` ignoring `.venv/`, `__pycache__/`, `.pytest_cache/`, `node_modules/`, `frontend/dist/`, `backend/data/`, `.superpowers/`, `*.pyc`, `*.db`.
  - Create `pyproject.toml` with package `videolab-studio`, Python `>=3.12`, dependencies `fastapi`, `uvicorn[standard]`, `pydantic>=2.0`, `httpx`, `pyyaml`, `pillow`, `python-multipart`, `edge-tts`, `yt-dlp`, optional dev extra `pytest`, `pytest-asyncio`, and `[tool.pytest.ini_options]` `asyncio_mode = "auto"`.
  - Run: `uv venv .venv && uv pip install --python .venv/bin/python -e ".[dev]"`
  - Expected: exit 0.

- [ ] **Step 2: Write failing tests in `tests/test_db.py`**
  - Assert schema initializes cleanly with `seed_defaults=False` (empty tables) and `seed_defaults=True` (3 characters with valid PNG files on disk + 3 trend formulas).
  - Assert `upsert_trend_formula` deduplicates by `source_url`, `get_top_formulas("Mỹ phẩm", limit=3)` orders by `win_score DESC`.
  - Assert `award_formula_score` increments `win_score` by `+1` and `qa_pass_first_try_count` by `+1` on `first_try_qa=True`, and by `+2` on clean export; zero delta leaves score unchanged.
  - Assert `add_or_bump_qa_rule` deduplicates on `(category, failure_type, rule_en.lower())` bumping `hit_count`, and `toggle_qa_rule` filters it out when `enabled_only=True`.
  - Assert `list_recent_runs(limit=10)` returns newest 10 and `list_interrupted_runs()` returns only non-terminal runs (`queued`, `running`, `needs_frame_fix`, `paused_step3`).

- [ ] **Step 3: Run tests to verify RED**
  - Run: `.venv/bin/pytest tests/test_db.py -v`
  - Expected: FAIL (`ModuleNotFoundError: No module named 'backend'`).

- [ ] **Step 4: Implement `backend/__init__.py`, `backend/config.py`, `backend/models.py`, `backend/db.py`**
  - Use stdlib `sqlite3` with `row_factory = sqlite3.Row`, `PRAGMA foreign_keys = ON`, `WAL` mode, and JSON serialization for nested arrays/dicts.
  - Generate crisp minimal starter avatar PNGs via Pillow (`400x400`) when `seed_defaults=True` and `characters_dir` is provided so `face_path` always points to an existing local PNG.

- [ ] **Step 5: Run tests to verify GREEN & commit**
  - Run: `.venv/bin/pytest tests/test_db.py -v`
  - Expected: PASS (all green, zero warnings).
  - Commit: `git add -A && git commit -m "feat: reorganize legacy docs and add config, models, and SQLite store"`

---

### Task 2: External CLI Wrappers, Per-Profile Sequential Queue & Media Ingestor

**Files:**
- Create: `backend/pipeline/__init__.py`, `backend/pipeline/agy_client.py`, `backend/pipeline/gflow_runner.py`, `backend/pipeline/ingestor.py`
- Test: `tests/test_runners.py`

**Interfaces:**
- Consumes: `backend.config.AppConfig`, `backend.models.ProductLockSpec`, `backend.models.ShotSpec`.
- Produces:
  - `agy_client.py`: `AgyError(RuntimeError)` (with `.signed_out: bool`), `extract_json_object(raw: str) -> dict`, `AgyClient(cache_dir: Path | None = None, model: str = "", timeout_sec: int = 300, max_concurrency: int = 2, runner: Callable | None = None, responder: Callable | None = None)`:
    - `async def ask_json(self, prompt: str, media: list[tuple[Path, str]] | None = None) -> dict`
    - `def is_available(self) -> bool`
  - `gflow_runner.py`: `GflowError(RuntimeError)` (with `.signed_out: bool`, `.exit_code: int`), `build_image_i2i_cmd(...) -> list[str]`, `build_video_i2v_cmd(...) -> list[str]`, `GflowRunner(demo_mode: bool = False, exec_fn: Callable | None = None)`:
    - `async def create_project(self, title: str, profile: str = "default") -> str`
    - `async def generate_image_i2i(self, prompt: str, refs: list[Path], out_file: Path, project_id: str, profile: str = "default", model: str = "nano3", aspect: str = "9:16", shot_label: str = "", product_name: str = "") -> Path`
    - `async def generate_video_i2v(self, initial_frame: Path, prompt: str, out_file: Path, project_id: str, profile: str = "default", model: str = "omni-1.2", duration_sec: int | None = None, aspect: str = "9:16") -> Path`
    - `async def preflight_check(self, profile: str = "default") -> dict`
    - `render_demo_frame(...) -> Path`, `render_demo_clip(...) -> Path` (uses real Pillow + `ffmpeg` to produce authentic `1080×1920` PNG frames & H.264 `.mp4` clips showing the product cutout in distinct backgrounds!)
  - `ingestor.py`: `IngestError(RuntimeError)`, `validate_tiktok_url(url: str) -> bool`, `probe_video(path: Path) -> dict`, `generate_demo_source_video(out_path: Path) -> Path`, `async def ingest_source(out_dir: Path, source_url: str | None = None, uploaded_file: Path | None = None, use_chrome_cookies: bool = False, demo_mode: bool = False) -> dict`.

- [ ] **Step 1: Write failing tests in `tests/test_runners.py`**
  - `test_gflow_runner_serializes_same_profile_and_parallelizes_distinct`: launch 2 concurrent tasks on `"default"` and verify `max_active["default"] == 1`, plus 1 task on `"acc2"` verifying total concurrent active reaches `2`.
  - `test_build_image_i2i_validates_local_refs_and_limit`: reject non-existent path, reject `> 14` refs, verify exact flags `--model nano3 --aspect 9:16 --ref ... --out-file ... --project ... --profile ...`.
  - `test_build_video_i2v_omits_duration_for_veo_lite`: assert `"--duration"` not in `veo-lite` command and `"--duration", "6"` present in `omni-1.2` command.
  - `test_agy_client_uses_sha1_cache_and_classifies_auth_error`: verify second call with identical prompt/media hits cache (exec called once), empty model omits `--model`, auth stderr raises `AgyError(signed_out=True)`.
  - `test_ingestor_probes_real_ffmpeg_mp4_and_validates_url`: generate a 3s `1080×1920` `.mp4` via `generate_demo_source_video`, assert `probe_video` returns `width==1080, height==1920, duration_sec>=2.8`, and `validate_tiktok_url` accepts `tiktok.com`/`vt.tiktok.com` and rejects `javascript:` / non-TikTok URLs.

- [ ] **Step 2: Run tests to verify RED**
  - Run: `.venv/bin/pytest tests/test_runners.py -v`
  - Expected: FAIL (`ModuleNotFoundError`).

- [ ] **Step 3: Implement `backend/pipeline/agy_client.py`, `backend/pipeline/gflow_runner.py`, `backend/pipeline/ingestor.py`**
  - Enforce `asyncio.Lock` map keyed by `profile_name` inside `GflowRunner`.
  - Enforce `TemporaryDirectory` media staging and `asyncio.Semaphore(max_concurrency)` inside `AgyClient`.
  - Ensure `demo_mode=True` renders real `1080×1920` PNG frames (with clean morning vanity / Japandi tile / travertine stone / minimalist desk themes + amber bottle / uploaded product cutout thumbnail) and real `ffmpeg` H.264 `1080×1920` clips with subtle zoompan motion.

- [ ] **Step 4: Run tests to verify GREEN & commit**
  - Run: `.venv/bin/pytest tests/test_runners.py -v`
  - Expected: PASS.
  - Commit: `git add backend/pipeline/__init__.py backend/pipeline/agy_client.py backend/pipeline/gflow_runner.py backend/pipeline/ingestor.py tests/test_runners.py && git commit -m "feat: add agy client, per-profile gflow queue runner, and TikTok ingestor"`

---

### Task 3: Track-A Learner, Product Lock, TikTok Policy Filter & 6-Block Prompt Compiler

**Files:**
- Create: `backend/policies/tiktok_shop_vn.yaml`, `backend/pipeline/policy_filter.py`, `backend/pipeline/learner.py`, `backend/pipeline/product_lock.py`, `backend/pipeline/script_planner.py`, `backend/pipeline/prompt_compiler.py`
- Test: `tests/test_intelligence.py`

**Interfaces:**
- Consumes: `AgyClient`, `GflowRunner`, `Database`, `backend.models.*`.
- Produces:
  - `policy_filter.py`: `PolicyViolation(BaseModel)`, `check_text_policy(text: str, policy_path: Path | None = None) -> list[PolicyViolation]`, `sanitize_text_deterministic(text: str) -> str`.
  - `learner.py`: `extract_scenes_ffmpeg(video_path: Path, out_dir: Path) -> tuple[list[float], Path]` (runs `ffmpeg scdet` + builds contact sheet JPEG), `async def analyze_reference_video(video_path: Path, source_url: str, duration_sec: float, agy: AgyClient, db: Database, out_dir: Path, demo_mode: bool = False) -> TrendFormula`.
  - `product_lock.py`: `async def build_product_lock(run_dir: Path, agy: AgyClient, source_video: Path | None = None, custom_product_photos: list[Path] | None = None, custom_product_note: str = "", demo_mode: bool = False) -> ProductLockSpec`, `async def resolve_character_refs(mode: str, run_dir: Path, db: Database, gflow: GflowRunner, project_id: str, profile: str = "default", persona_hint: str = "") -> tuple[list[Path], str]`.
  - `script_planner.py`: `async def plan_script(product_lock: ProductLockSpec, source_formula: TrendFormula | None, pinned_formula: TrendFormula | None, top_formulas: list[TrendFormula], agy: AgyClient, video_model: str = "omni-1.2", user_note: str = "", custom_product_mode: bool = False, demo_mode: bool = False) -> list[ShotSpec]`.
  - `prompt_compiler.py`: `compile_nano3_prompt(shot: ShotSpec, product_lock: ProductLockSpec, product_ref_count: int, char_ref_count: int, qa_rules: list[QaFixRule], patch_instruction: str = "", has_speaking_lips: bool = False) -> str`, `compile_motion_prompt(shot: ShotSpec, lowered_motion: bool = False) -> str`.

- [ ] **Step 1: Write failing tests in `tests/test_intelligence.py`**
  - `test_policy_filter_catches_vietnamese_banned_claims`: verifies `"cam kết khỏi 100% sau 3 ngày, inbox qua Zalo"` triggers `absolute_claim` and `off_platform_redirect` violations, while `"mình dùng thử thấy thấm khá nhanh và dễ chịu"` passes cleanly.
  - `test_learner_ffmpeg_scdet_fallback_creates_contact_sheet`: generates a 2-color abrupt-cut 4s video with `ffmpeg`, runs `analyze_reference_video` with stubbed `AgyClient` (no `rea-video` needed), asserts contact sheet JPEG exists, 4 `lessons_learned` + `narrative_beats` returned, and saved in SQLite `trend_formulas`.
  - `test_product_lock_custom_photos_ignore_source_product`: provides 2 local PNGs + `custom_product_note="Kem chống nắng SPF50"` with a `source_video`, verifies extracted refs come strictly from uploaded photos and `product_name` / grounding do not pull source video product text.
  - `test_resolve_character_refs_modes`: verifies `auto_pov` returns `[]` with 0 `gflow` calls, `auto_synth` calls `generate_image_i2i` once (or creates synthetic anchor PNG) and returns `[synth_char.png]`, saved character returns `[face_path, body_path]`.
  - `test_prompt_compiler_6_blocks_and_qa_rules`: verifies compiled Nano Banana 3 prompt contains all 6 blocks (reference bindings matching exact counts, verbatim `exact_label_text`, scale ratio, off-camera closed-lip UGC framing, `22%` bottom & `15%` right safe zones, negative constraints + active `qa_fix_rules` + `patch_instruction`).
  - `test_script_planner_veo_lite_caps_narration_and_sanitizes_policy`: verifies `veo-lite` shots keep `estimated_duration_sec <= 7.5`, zero policy violations remain after planning.

- [ ] **Step 2: Run tests to verify RED**
  - Run: `.venv/bin/pytest tests/test_intelligence.py -v`
  - Expected: FAIL.

- [ ] **Step 3: Implement YAML policy file and all 5 pipeline modules**
  - Keep `tiktok_shop_vn.yaml` comprehensive (medical/absolute claims, fake scarcity, off-platform redirects, competitor defamation, plus soft Vietnamese replacement suggestions).
  - Support any source video language or silent/music-only clip inside `learner.py` prompt instructing `agy` to always output Vietnamese lessons and script guidance.
  - Strictly ground `script_planner.py` in `product_lock.exact_label_text` + visible traits + `custom_product_note` / `user_note`.

- [ ] **Step 4: Run tests to verify GREEN & commit**
  - Run: `.venv/bin/pytest tests/test_intelligence.py -v`
  - Expected: PASS.
  - Commit: `git add backend/policies backend/pipeline/policy_filter.py backend/pipeline/learner.py backend/pipeline/product_lock.py backend/pipeline/script_planner.py backend/pipeline/prompt_compiler.py tests/test_intelligence.py && git commit -m "feat: add parallel learner, product lock, policy filter, and 6-block prompt compiler"`

---

### Task 4: TTS-First Voiceover, Real `FFmpeg` Safe-Zone Assembler & 2-Stage QA Auditor

**Files:**
- Create: `backend/pipeline/voice_tts.py`, `backend/pipeline/assembler.py`, `backend/pipeline/qa_auditor.py`
- Test: `tests/test_media_and_qa.py`

**Interfaces:**
- Consumes: `AgyClient`, `Database`, `policy_filter`, `backend.models.*`.
- Produces:
  - `voice_tts.py`: `async def synthesize_shot_tts(text: str, out_path: Path, voice_id: str = "vi-VN-HoaiMyNeural", demo_mode: bool = False) -> float` (returns exact measured duration in seconds via `ffprobe`; deterministic sine/speech-cadence WAV generator when `demo_mode=True` or `edge-tts` fails offline in tests), `compute_target_duration(tts_sec: float, video_model: str) -> int` (`clamp(ceil(tts_sec + 0.4), 3, 15)` for `omni-1.2`, `8` capped warning check for `veo-lite`).
  - `assembler.py`: `format_srt(segments: list[tuple[float, float, str]]) -> str`, `format_ass(segments: list[tuple[float, float, str]]) -> str` (uses `PlayResX: 1080`, `PlayResY: 1920`, `MarginV: 440`, `MarginL: 70`, `MarginR: 170`, readable semi-opaque box/outline), `assemble_final_video(clips: list[Path], tts_files: list[Path], scripts: list[str], out_mp4: Path, out_srt: Path, out_ass: Path, bgm_path: Path | None = None, bgm_volume: float = 0.14) -> dict`, `crop_edge_watermark(clip_in: Path, clip_out: Path) -> Path`, `build_clips_zip(clips: list[Path], srt_path: Path, zip_out: Path) -> Path`.
  - `qa_auditor.py`:
    - `async def audit_frame_stage1(frame_path: Path, product_lock: ProductLockSpec, shot: ShotSpec, agy: AgyClient, demo_mode: bool = False, simulated_fail_count: int = 0) -> QaStage1Result`
    - `async def audit_video_stage2(final_mp4: Path, srt_text: str, product_lock: ProductLockSpec, agy: AgyClient, demo_mode: bool = False) -> QaStage2Result`
    - Enforces hard thresholds (`product_identity >= 90`, `label_text_legibility >= 85` when visible, `scale_accuracy >= 90`, `anatomy_and_artifacts == True`, `policy_visual_clean == True`).
    - Returns `retry_route: Literal["none", "audio_policy", "edge_watermark", "frame_watermark", "motion_morph"]`, `hard_blocked: bool` (`not audio_policy_clean or not watermark_free`), `has_soft_warnings: bool`.

- [ ] **Step 1: Write failing tests in `tests/test_media_and_qa.py`**
  - `test_assembler_builds_1080x1920_mp4_with_safe_zone_ass`: generates 2 real `ffmpeg` test clips + 2 WAV audio files, runs `assemble_final_video` with Vietnamese accented captions (`"Da xỉn màu? Thử ngay chai serum nhẹ tênh!"`), verifies via `ffprobe` that `final.mp4` is `1080×1920` H.264 + AAC, duration matches `sum(clip_durations)`, `.ass` contains `MarginV` `>= 422` and `MarginR` `>= 162`, `.srt` exists, and `build_clips_zip` contains both clips + `.srt`.
  - `test_crop_edge_watermark_preserves_1080x1920`: runs `crop_edge_watermark` on a real clip and asserts output stays `1080×1920`.
  - `test_qa_stage1_thresholds_and_patch_instruction`: asserts score `84` on `label_text_legibility` (when visible) fails and emits non-empty `patch_instruction`; `label_visible=False` ignores legibility score.
  - `test_qa_stage2_routing_and_hard_block`: asserts banned text in `.srt` deterministically marks `audio_policy_clean=False`, `hard_blocked=True`, `retry_route="audio_policy"`; edge watermark routes to `"edge_watermark"`; temporal morph routes to `"motion_morph"` with `hard_blocked=False, has_soft_warnings=True`.

- [ ] **Step 2: Run tests to verify RED**
  - Run: `.venv/bin/pytest tests/test_media_and_qa.py -v`
  - Expected: FAIL.

- [ ] **Step 3: Implement `voice_tts.py`, `assembler.py`, `qa_auditor.py`**
  - In `assembler.py`, default `bgm_path=None` (no BGM). Normalize every clip to `1080×1920`, `30fps`, `yuv420p`, `tpad=stop_mode=clone` when clip is shorter than audio + `0.25s`, mix stereo `44100Hz` AAC, burn `.ass` via `ffmpeg -vf subtitles=...`. Handle paths cleanly without shell injection (`subprocess.run` list args only, escape `.ass` path safely for filtergraph).

- [ ] **Step 4: Run tests to verify GREEN & commit**
  - Run: `.venv/bin/pytest tests/test_media_and_qa.py -v`
  - Expected: PASS.
  - Commit: `git add backend/pipeline/voice_tts.py backend/pipeline/assembler.py backend/pipeline/qa_auditor.py tests/test_media_and_qa.py && git commit -m "feat: add TTS-first voiceover, FFmpeg safe-zone assembler, and 2-stage QA auditor"`

---

### Task 5: Dual-Track Orchestrator & FastAPI REST + SSE Server

**Files:**
- Create: `backend/pipeline/orchestrator.py`, `backend/app.py`
- Test: `tests/test_api_e2e.py`

**Interfaces:**
- Consumes: All modules from Tasks 1–4.
- Produces:
  - `orchestrator.py`: `PipelineOrchestrator(config: AppConfig, db: Database, agy: AgyClient, gflow: GflowRunner)`:
    - `subscribe(run_id: str) -> asyncio.Queue`, `unsubscribe(run_id: str, q: asyncio.Queue)`
    - `async def start_run(run_id: str) -> None` (dual-track: spawns Track A `learner` + Track B1 `product_lock` concurrently; awaits Track A summary with timeout/fallback before Track B2; runs Track B3 + QA1 with hard-stop at Step 3 if exhausted; honors `pause_at_step3`; runs Track B4 + QA2 with routed single retry + mandatory re-audit)
    - `async def continue_from_step3(run_id: str) -> None`
    - `async def regenerate_single_shot(run_id: str, shot_index: int, script_vi: str | None = None, background_vi: str | None = None, image_prompt_en: str | None = None) -> RunRecord`
    - `async def resume_run(run_id: str) -> None`
  - `app.py`: `create_app(config: AppConfig | None = None, db: Database | None = None, orchestrator: PipelineOrchestrator | None = None) -> FastAPI`, module-level `app = create_app()`:
    - `GET /api/health`
    - `GET /api/preflight`
    - `GET/PUT /api/settings`
    - `GET/POST/DELETE /api/characters` (+ multipart photo upload)
    - `GET /api/library/formulas`, `GET /api/library/qa-rules`, `PATCH /api/library/qa-rules/{rule_id}`
    - `POST /api/runs` (JSON or multipart supporting URL, uploaded `.mp4`, custom product photos `1–4`, `custom_product_note`, `character_mode`, `character_id`, `extra_note`, `pinned_formula_id`, `pause_at_step3`, `run_mode="auto"|"demo"`), `GET /api/runs`, `GET /api/runs/{run_id}`, `GET /api/runs/{run_id}/events` (SSE), `POST /api/runs/{run_id}/continue`, `POST /api/runs/{run_id}/resume`, `POST /api/runs/{run_id}/shots/{idx}/regenerate`, `POST /api/runs/{run_id}/export` (returns `409` if `policy_blocked`; requires `allow_warning=true` if `completed_with_warnings` and awards `+0 win_score`; awards `+2 win_score` on clean export), `GET /api/runs/{run_id}/bundle.zip`, `GET /api/runs/{run_id}/media/{kind}/{filename}` (with safe path-traversal guard!).
    - Mounts `frontend/dist` at `/` (SPA fallback to `index.html`) when `frontend/dist` exists.

- [ ] **Step 1: Write failing tests in `tests/test_api_e2e.py`**
  - `test_full_1link_demo_run_produces_playable_mp4_and_learns_formula`: `POST /api/runs` with TikTok URL + `run_mode="demo"`, await completion, verify `GET /api/runs/{id}` has `step == 4`, `status == "completed"`, 4 shots, real `1080×1920` `final.mp4` served with HTTP 200 at `/media/output/final.mp4`, new `trend_formula` persisted, and clean `/export` awards `+2 win_score`.
  - `test_stage1_exhaustion_hard_stops_without_video_calls`: stub QA1 to fail 3× on shot 0 even with `pause_at_step3=False`, verify `status == "needs_frame_fix"`, `step == 3`, and `video_calls == 0`.
  - `test_pause_step3_edit_regenerate_and_continue`: run with `pause_at_step3=True`, edit shot 1 via `POST /api/runs/{id}/shots/1/regenerate`, verify shot 1 updated without touching shots 0/2/3, then `POST /api/runs/{id}/continue` to reach Step 4 completed.
  - `test_stage2_policy_block_and_soft_warning_export_gate`: verify `policy_blocked` returns HTTP `409` on `/export`; verify `completed_with_warnings` returns `409` without `allow_warning=true`, returns `200` with `allow_warning=true`, and adds `+0` to `win_score`.
  - `test_pinned_formula_with_custom_product_photos_skips_url_download`: upload 2 PNGs + `pinned_formula_id` without `source_url`, verify run succeeds cleanly and `ingestor` was never called.
  - `test_media_endpoint_blocks_path_traversal`: assert `../db.sqlite` returns `400`/`404`.

- [ ] **Step 2: Run tests to verify RED**
  - Run: `.venv/bin/pytest tests/test_api_e2e.py -v`
  - Expected: FAIL.

- [ ] **Step 3: Implement `backend/pipeline/orchestrator.py` and `backend/app.py`**
  - Keep strict path-validation (`resolve().is_relative_to(run_dir.resolve())`) on all media endpoints.
  - Ensure `demo_mode` in `start_run` produces **real `1080×1920` PNG frames + WAV TTS + real `ffmpeg`-rendered `.mp4` clips + burned Vietnamese `.ass` captions** so live browser E2E tests actual media end-to-end!
  - In `demo_mode`, simulate 1 self-healed retry on Shot 2 (index 2, "Cảnh 3") so the UI demonstrates the self-healing Stage-1 QA flow transparently and deterministically!
  - Record `qa_fix_rules` automatically whenever a retry after a failed Stage-1 QA passes.

- [ ] **Step 4: Run full backend test suite to verify GREEN & commit**
  - Run: `.venv/bin/pytest -v`
  - Expected: ALL tests PASS across `test_db.py`, `test_runners.py`, `test_intelligence.py`, `test_media_and_qa.py`, `test_api_e2e.py`.
  - Commit: `git add backend/pipeline/orchestrator.py backend/app.py tests/test_api_e2e.py && git commit -m "feat: add dual-track orchestrator and FastAPI REST/SSE server"`

---

### Task 6: Single-Screen 4-Step Apple HIG / Cupertino Frontend (`frontend/`) & Launchers

**Files:**
- Create: `frontend/package.json`, `frontend/tsconfig.json`, `frontend/vite.config.ts`, `frontend/index.html`, `frontend/src/main.tsx`, `frontend/src/styles/cupertino.css`, `frontend/src/types.ts`, `frontend/src/api/client.ts`, `frontend/src/App.tsx`, `frontend/src/components/Sidebar.tsx`, `frontend/src/components/TopStepperBar.tsx`, `frontend/src/components/RecentRunsPopover.tsx`, `frontend/src/components/Step1Input.tsx`, `frontend/src/components/Step2Learn.tsx`, `frontend/src/components/Step3Storyboard.tsx`, `frontend/src/components/ShotEditorDialog.tsx`, `frontend/src/components/Step4AuditExport.tsx`, `frontend/src/components/CharactersView.tsx`, `frontend/src/components/TrendLibraryView.tsx`, `frontend/src/components/ConnectionsView.tsx`, `frontend/src/__tests__/app.test.tsx`, `scripts/setup.sh`, `scripts/start.sh`, `scripts/start.bat`, `README.md`.

**Interfaces:**
- Consumes: Task 5 REST + SSE endpoints (`/api/*`).
- Produces: Production build in `frontend/dist/` served cleanly by FastAPI `backend/app.py` at `http://127.0.0.1:8420`, desktop launchers, and updated Vietnamese root `README.md`.

- [ ] **Step 1: Scaffold `frontend/` with React 18, TypeScript, Vite, Vitest, Testing Library, and install via `pnpm`**
  - Verify `pnpm --dir frontend install` exits 0.

- [ ] **Step 2: Write failing frontend unit tests in `frontend/src/__tests__/app.test.tsx`**
  - Tests rendering the 4-item sidebar and 4-step segmented bar.
  - Tests Step 1 progressive controls (character selector includes `Tự động (Tay cầm / POV)`, `Tự sinh gương mặt AI mới`, and saved characters; attaching custom product photo reveals `Tên / Điểm nổi bật SP` input).
  - Tests clicking `Áp dụng vào Bước 1` in `Kho Xu Hướng` navigates to Step 1 and renders the pinned formula chip.
  - Tests Step 4 hard-disabling `Xuất video hoàn chỉnh (.mp4)` when `status === "policy_blocked"`.

- [ ] **Step 3: Run tests to verify RED**
  - Run: `pnpm --dir frontend test --run`
  - Expected: FAIL.

- [ ] **Step 4: Implement Cupertino Vanilla CSS design system, all components, launchers, and `README.md`**
  - Follow **Apple HIG / Cupertino**: Light & Dark mode via `@media (prefers-color-scheme: dark)` + manual theme toggle in topbar, system SF Pro font stack, translucent sticky titlebar (`backdrop-filter: blur(20px)`), crisp hairline borders, tactile hover/active/focus-visible, single-screen `100dvh; overflow: hidden` on desktop (`>= 1024px`) with zero page-level vertical scrolling.
  - No cliché tropes (no purple-on-dark, no glowing neon borders, no gradient keywords, no pulsing headline pills, no 3+ nested cards).
  - Use native `<dialog closedby="any">` (no `role="dialog"`, no `aria-modal`, opened with `showModal()`, mandatory `overscroll-behavior: contain` CSS and JS `closedBy` fallback) in `ShotEditorDialog.tsx`, and native `popover` (with safe fallback positioning) in `RecentRunsPopover.tsx` and the engine status popover.
  - Include real `<video controls playsInline>` player in `Step4AuditExport.tsx` pointing to `/api/runs/${run.id}/media/output/final.mp4`.
  - Default `Chế độ chạy` to smart Auto (`auto` — uses real `gflow`/`agy` when logged in, gracefully offers or falls back to Demo clearly labeled in UI; explicit `Demo nhanh (không tốn credit)` toggle in Step 1 micro-bar & Connections view so the user can test immediately).
  - Create `scripts/setup.sh`, `scripts/start.sh`, `scripts/start.bat` (`chmod +x scripts/*.sh`), and rewrite root `README.md` in Vietnamese for VideoLab Studio.

- [ ] **Step 5: Verify frontend tests, production build & commit**
  - Run: `pnpm --dir frontend test --run && pnpm --dir frontend build`
  - Expected: ALL tests PASS and `frontend/dist/index.html` built cleanly with exit 0.
  - Commit: `git add frontend scripts README.md && git commit -m "feat: build single-screen 4-step Cupertino frontend and launchers"`

---

### Task 7: Live Browser E2E Verification, Whole-Branch Review & Final Integration

- [ ] **Step 1: Run full backend + frontend verification commands**
  - Run: `.venv/bin/pytest -v && pnpm --dir frontend test --run && pnpm --dir frontend build`
  - Expected: 0 failures, exit 0.
- [ ] **Step 2: Start local FastAPI daemon & execute Browser Subagent E2E test**
  - Start `.venv/bin/uvicorn backend.app:app --host 127.0.0.1 --port 8420` with `IsDaemon: true`.
  - Delegate `"browser"` subagent (`Model: "flash"`, `Workspace: "inherit"`) to test `http://127.0.0.1:8420` end-to-end (1-screen zero-scroll check at `1280×800`, full Demo 1-link run Step 1 → Step 2 → Step 3 edit shot in native `<dialog>` & regenerate → Step 4 `<video>` metadata check `1080×1920`, export MP4, `Kho Xu Hướng` pin formula chip, `Kho Nhân Vật`, `Kết nối & Tín dụng`, zero console errors / HTTP 500s).
- [ ] **Step 3: Run whole-branch review (`references/final-review.md`)**
  - Generate `review-package` from `git merge-base main HEAD` to `HEAD`, dispatch fresh `"research"` subagent (`Model: "inherit"`) pointing at deferred minors and rulings in `progress.md`.
  - If any Critical/Important defects (or E2E bugs) appear: dispatch ONE `"self"` fix subagent covering all findings, re-run verification, and run ONE scoped re-review.
- [ ] **Step 4: Tear down daemon, clean SDD workspace, collect all Rulings, and present `finishing-a-development-branch` menu**
  - Stop background `uvicorn` daemon via `manage_task` (`kill`).
  - Remove `<sdd_workspace>` (`rm -rf`).
  - Present summary + exhaustive `Các quyết định kỹ thuật đã chốt (Rulings I made)` + exact 3-option `finishing-a-development-branch` menu.

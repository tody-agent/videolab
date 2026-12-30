use crate::config::AppConfig;
use crate::db::{Database, RunPatch, ShotPatch};
use crate::models::{
    new_id, normalize_voice_preset, utc_now_iso, QaFixRule, QaStage1Result, QaStage2Result,
    RunEvent, RunRecord, DEFAULT_VOICE_PRESET,
};
use crate::pipeline::{
    agy_client::AgyClient, assembler, gflow_runner::GflowRunner, ingestor, learner, policy_filter,
    product_lock, prompt_compiler, qa_auditor, script_planner,
};
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::{broadcast, Mutex as AsyncMutex};
use tokio::task::JoinHandle;
use videolab_forensics::{
    analyze_video_with_options, compare_remake, measure_clip_rms_dbfs_sync, AsrRunConfig,
    CompareContext, ForensicShot, ForensicsOptions, PlannedShotRef, ReferenceTarget,
    RemakeComparisonReport, VideoForensicsReport, ASR_PRIORITY_LANGS,
};

pub const MAX_STAGE1_RETRIES: usize = 2;
pub const MAX_EVENT_HISTORY: usize = 200;
pub const TRACK_A_TIMEOUT_SEC: u64 = 120;
pub const FORENSICS_TIMEOUT_SEC: u64 = 45;

pub fn attach_spoken_policy_warnings(comparison: &mut RemakeComparisonReport) {
    let Some(ref mut ot) = comparison.output_transcript else {
        return;
    };
    let text = ot.full_text.trim();
    if text.is_empty() {
        ot.policy_warnings_vi.clear();
        return;
    }
    let violations = policy_filter::check_text_policy(text, None);
    ot.policy_warnings_vi = violations
        .into_iter()
        .map(|v| {
            let prefix = if v.severity == "hard" {
                "Phát hiện từ nhạy cảm"
            } else {
                "Cảnh báo từ ngữ"
            };
            format!("{prefix} (\"{}\"): {}", v.matched_text, v.reason_vi)
        })
        .collect();
}

fn build_known_boundaries(clip_durations: &[f64]) -> Vec<(f64, f64)> {
    let mut cursor = 0.0;
    let mut bounds = Vec::with_capacity(clip_durations.len());
    for &dur in clip_durations {
        let safe_dur = if dur.is_finite() && dur > 0.0 { dur } else { 0.0 };
        let start = cursor;
        cursor += safe_dur;
        bounds.push((start, cursor));
    }
    bounds
}

fn is_skipped_ingest(run: &RunRecord) -> bool {
    !run.custom_product_photos.is_empty()
        && run.source_url.trim().is_empty()
        && run
            .source_video_path
            .as_deref()
            .map(str::trim)
            .unwrap_or("")
            .is_empty()
}

fn forensic_hint_for_shot(
    forensics: Option<&VideoForensicsReport>,
    shot_index: usize,
) -> Option<&ForensicShot> {
    forensics.and_then(|f| f.shots.get(shot_index))
}

pub fn is_terminal_status(status: &str) -> bool {
    matches!(
        status,
        "completed"
            | "completed_with_warnings"
            | "policy_blocked"
            | "needs_frame_fix"
            | "paused_step3"
            | "failed"
            | "cancelled"
    )
}

#[derive(Debug, Clone)]
pub struct RunStateError(pub String);

impl std::fmt::Display for RunStateError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.0)
    }
}

impl std::error::Error for RunStateError {}

struct EventBusState {
    seq: HashMap<String, u64>,
    history: HashMap<String, Vec<RunEvent>>,
    senders: HashMap<String, broadcast::Sender<RunEvent>>,
}

#[derive(Clone)]
pub struct PipelineOrchestrator {
    pub config: AppConfig,
    pub db: Database,
    pub agy: AgyClient,
    pub gflow: GflowRunner,
    bus: Arc<Mutex<EventBusState>>,
    active_tasks: Arc<Mutex<HashMap<String, JoinHandle<()>>>>,
    run_locks: Arc<Mutex<HashMap<String, Arc<AsyncMutex<()>>>>>,
}

impl PipelineOrchestrator {
    pub fn new(config: AppConfig, db: Database, agy: AgyClient, gflow: GflowRunner) -> Self {
        Self {
            config,
            db,
            agy,
            gflow,
            bus: Arc::new(Mutex::new(EventBusState {
                seq: HashMap::new(),
                history: HashMap::new(),
                senders: HashMap::new(),
            })),
            active_tasks: Arc::new(Mutex::new(HashMap::new())),
            run_locks: Arc::new(Mutex::new(HashMap::new())),
        }
    }

    pub fn get_run_lock(&self, run_id: &str) -> Arc<AsyncMutex<()>> {
        let mut map = self.run_locks.lock().unwrap();
        map.entry(run_id.to_string())
            .or_insert_with(|| Arc::new(AsyncMutex::new(())))
            .clone()
    }

    pub fn is_run_locked(&self, run_id: &str) -> bool {
        let lock = self.get_run_lock(run_id);
        let locked = lock.try_lock().is_err();
        locked
    }

    pub fn is_run_active(&self, run_id: &str) -> bool {
        let mut map = self.active_tasks.lock().unwrap();
        if let Some(handle) = map.get(run_id) {
            if !handle.is_finished() {
                return true;
            }
            map.remove(run_id);
        }
        false
    }

    fn run_dir(&self, run_id: &str) -> PathBuf {
        self.config.runs_dir.join(run_id)
    }

    fn effective_gflow(&self, demo_mode: bool) -> GflowRunner {
        if demo_mode && !self.gflow.demo_mode && !self.gflow.has_exec_fn() {
            GflowRunner::new(true).with_bin_dir(self.config.bin_dir.clone())
        } else {
            self.gflow.clone()
        }
    }

    fn check_runtime_readiness(
        &self,
        demo_mode: bool,
        needs_url_download: bool,
    ) -> Option<String> {
        let mut missing = Vec::new();
        if crate::config::find_tool_binary("ffmpeg", Some(&self.config.bin_dir)).is_none() {
            missing.push("ffmpeg");
        }
        if !demo_mode && !self.agy.has_responder() && !self.gflow.has_exec_fn() && !self.gflow.demo_mode {
            if crate::config::find_tool_binary(&self.gflow.gflow_bin, Some(&self.config.bin_dir)).is_none() {
                missing.push("gflow-cli");
            }
            if crate::config::find_tool_binary(&self.agy.bin_name, Some(&self.config.bin_dir)).is_none() {
                missing.push("agy CLI");
            }
            if needs_url_download
                && crate::config::find_tool_binary("yt-dlp", Some(&self.config.bin_dir)).is_none()
            {
                missing.push("yt-dlp");
            }
        }
        if missing.is_empty() {
            None
        } else if demo_mode {
            Some(format!(
                "Chưa tìm thấy {} trên máy. Vui lòng vào mục 'Kết nối & Tín dụng' để kiểm tra hoặc cài đặt bản VideoLab Studio mới nhất có tích hợp sẵn FFmpeg.",
                missing.join(" và ")
            ))
        } else {
            Some(format!(
                "Chưa tìm thấy {} trên máy. Vui lòng vào mục 'Kết nối & Tín dụng' để cài đặt và đăng nhập, hoặc chuyển sang chế độ 'Demo nhanh' để trải nghiệm ngay.",
                missing.join(" và ")
            ))
        }
    }

    fn resolve_voice_preset(&self, run: &RunRecord) -> String {
        let settings = self.db.get_settings().unwrap_or_default();
        if run.character_mode == "saved" {
            if let Some(ref cid) = run.character_id {
                if let Ok(Some(ch)) = self.db.get_character(cid) {
                    if !ch.voice_id.trim().is_empty() {
                        return normalize_voice_preset(&ch.voice_id).to_string();
                    }
                }
            }
        }
        let raw = if settings.default_voice_id.trim().is_empty() {
            DEFAULT_VOICE_PRESET
        } else {
            settings.default_voice_id.trim()
        };
        normalize_voice_preset(raw).to_string()
    }

    fn resolve_bgm_and_subtitles(&self) -> (Option<PathBuf>, f64, bool) {
        let settings = self.db.get_settings().unwrap_or_default();
        let burn_subs = settings.burn_subtitles;
        if !settings.bgm_enabled {
            return (None, settings.bgm_volume, burn_subs);
        }
        let Some(ref fname) = settings.bgm_filename else {
            return (None, settings.bgm_volume, burn_subs);
        };
        let clean = fname.trim();
        if clean.is_empty() || clean.contains('/') || clean.contains('\\') || clean.contains("..") {
            return (None, settings.bgm_volume, burn_subs);
        }
        let candidate = self.config.bgm_dir.join(clean);
        if candidate.is_file() {
            (Some(candidate), settings.bgm_volume, burn_subs)
        } else {
            (None, settings.bgm_volume, burn_subs)
        }
    }

    pub fn subscribe(&self, run_id: &str) -> (Vec<RunEvent>, broadcast::Receiver<RunEvent>) {
        let mut bus = self.bus.lock().unwrap();
        let history = bus.history.get(run_id).cloned().unwrap_or_default();
        let sender = bus
            .senders
            .entry(run_id.to_string())
            .or_insert_with(|| broadcast::channel(512).0);
        (history, sender.subscribe())
    }

    pub fn get_event_history(&self, run_id: &str) -> Vec<RunEvent> {
        let bus = self.bus.lock().unwrap();
        bus.history.get(run_id).cloned().unwrap_or_default()
    }

    pub fn emit(
        &self,
        run_id: &str,
        event_type: &str,
        message: &str,
        step: Option<i64>,
        status: Option<&str>,
        data: serde_json::Value,
    ) -> RunEvent {
        let mut bus = self.bus.lock().unwrap();
        let next_seq = bus.seq.get(run_id).copied().unwrap_or(0) + 1;
        bus.seq.insert(run_id.to_string(), next_seq);

        let ev = RunEvent {
            seq: next_seq,
            event_type: event_type.to_string(),
            run_id: run_id.to_string(),
            step,
            status: status.map(str::to_string),
            message: message.to_string(),
            data,
            ts: utc_now_iso(),
        };

        let hist = bus.history.entry(run_id.to_string()).or_default();
        hist.push(ev.clone());
        if hist.len() > MAX_EVENT_HISTORY {
            let excess = hist.len() - MAX_EVENT_HISTORY;
            hist.drain(0..excess);
        }

        if let Some(tx) = bus.senders.get(run_id) {
            let _ = tx.send(ev.clone());
        }
        ev
    }

    fn update_and_emit(
        &self,
        run_id: &str,
        event_type: &str,
        message: &str,
        mut patch: RunPatch,
        data: serde_json::Value,
    ) -> Result<RunRecord, String> {
        patch.progress_message = Some(message.to_string());
        let updated = self.db.update_run(run_id, patch)?;
        self.emit(
            run_id,
            event_type,
            message,
            Some(updated.step),
            Some(&updated.status),
            data,
        );
        Ok(updated)
    }

    fn mark_failed(&self, run_id: &str, err_msg: &str) {
        let short_progress: String = format!("Lỗi: {err_msg}").chars().take(180).collect();
        if let Ok(Some(run)) = self.db.get_run(run_id) {
            let _ = self.db.update_run(
                run_id,
                RunPatch {
                    status: Some("failed".to_string()),
                    progress_message: Some(short_progress),
                    error: Some(Some(err_msg.to_string())),
                    ..Default::default()
                },
            );
            self.emit(
                run_id,
                "error",
                err_msg,
                Some(run.step),
                Some("failed"),
                serde_json::json!({ "error": err_msg }),
            );
        }
    }

    pub fn spawn_run(&self, run_id: &str) -> Result<(), RunStateError> {
        if self.is_run_active(run_id) {
            return Err(RunStateError(format!(
                "Lượt chạy {run_id} đang được xử lý."
            )));
        }
        let orch = self.clone();
        let rid = run_id.to_string();
        let rid_key = rid.clone();
        let handle = tokio::spawn(async move {
            if let Err(e) = orch.start_run(&rid).await {
                orch.mark_failed(&rid, &e);
            }
        });
        self.active_tasks.lock().unwrap().insert(rid_key, handle);
        Ok(())
    }

    pub fn spawn_continue(&self, run_id: &str) -> Result<(), RunStateError> {
        if self.is_run_active(run_id) {
            return Err(RunStateError(format!(
                "Lượt chạy {run_id} đang được xử lý."
            )));
        }
        let orch = self.clone();
        let rid = run_id.to_string();
        let rid_key = rid.clone();
        let handle = tokio::spawn(async move {
            if let Err(e) = orch.continue_from_step3(&rid).await {
                orch.mark_failed(&rid, &e);
            }
        });
        self.active_tasks.lock().unwrap().insert(rid_key, handle);
        Ok(())
    }

    pub fn spawn_resume(&self, run_id: &str) -> Result<(), RunStateError> {
        if self.is_run_active(run_id) {
            return Err(RunStateError(format!(
                "Lượt chạy {run_id} đang được xử lý."
            )));
        }
        let orch = self.clone();
        let rid = run_id.to_string();
        let rid_key = rid.clone();
        let handle = tokio::spawn(async move {
            if let Err(e) = orch.resume_run(&rid).await {
                orch.mark_failed(&rid, &e);
            }
        });
        self.active_tasks.lock().unwrap().insert(rid_key, handle);
        Ok(())
    }

    pub async fn shutdown(&self) {
        let handles: Vec<JoinHandle<()>> = {
            let mut map = self.active_tasks.lock().unwrap();
            map.drain().map(|(_, h)| h).collect()
        };
        for h in handles {
            h.abort();
            let _ = h.await;
        }
    }

    pub async fn start_run(&self, run_id: &str) -> Result<(), String> {
        let lock = self.get_run_lock(run_id);
        let _guard = lock.lock().await;
        self.start_run_locked(run_id).await
    }

    pub async fn resume_run(&self, run_id: &str) -> Result<(), String> {
        let run = self
            .db
            .get_run(run_id)?
            .ok_or_else(|| format!("Run not found: {run_id}"))?;
        if run.status == "paused_step3" && run.step == 3 {
            return self.continue_from_step3(run_id).await;
        }
        self.start_run(run_id).await
    }

    pub async fn continue_from_step3(&self, run_id: &str) -> Result<(), String> {
        let lock = self.get_run_lock(run_id);
        let _guard = lock.lock().await;
        let run = self
            .db
            .get_run(run_id)?
            .ok_or_else(|| format!("Run not found: {run_id}"))?;
        let shots = self.db.get_shots(run_id)?;
        if shots.is_empty() {
            return Err("Chưa có cảnh storyboard nào để tiếp tục.".to_string());
        }
        let failing: Vec<usize> = shots
            .iter()
            .filter(|s| {
                let has_frame = s
                    .frame_path
                    .as_deref()
                    .map(|p| Path::new(p).is_file())
                    .unwrap_or(false);
                let qa_ok = s.qa1_result.as_ref().map(|q| q.passed).unwrap_or(false);
                !has_frame || !qa_ok
            })
            .map(|s| s.shot_index + 1)
            .collect();
        if !failing.is_empty() {
            return Err(format!(
                "Cảnh {failing:?} chưa đạt QA Chặng 1 — vui lòng sửa trước khi tạo video."
            ));
        }

        let demo_mode = run.run_mode == "demo";
        let eff_gflow = self.effective_gflow(demo_mode);
        self.update_and_emit(
            run_id,
            "step_changed",
            "Tiếp tục sang Bước 4: Dựng clip có sẵn âm thanh gốc & kiểm duyệt cuối...",
            RunPatch {
                status: Some("running".to_string()),
                step: Some(4),
                error: Some(None),
                ..Default::default()
            },
            serde_json::json!({}),
        )?;
        self.run_stage4_and_qa2_locked(run_id, demo_mode, &eff_gflow)
            .await
    }

    async fn start_run_locked(&self, run_id: &str) -> Result<(), String> {
        let mut run = self
            .db
            .get_run(run_id)?
            .ok_or_else(|| format!("Run not found: {run_id}"))?;

        let demo_mode = run.run_mode == "demo";
        let settings = self.db.get_settings().unwrap_or_default();
        self.agy.set_model(&settings.agy_model);

        let has_uploaded_video = run
            .source_video_path
            .as_deref()
            .map(Path::new)
            .map(Path::is_file)
            .unwrap_or(false);
        let has_custom_photos = run
            .custom_product_photos
            .iter()
            .any(|p| Path::new(p).is_file());
        let needs_url_download = !demo_mode
            && !has_uploaded_video
            && !(has_custom_photos && run.source_url.trim().is_empty())
            && !run.source_url.trim().is_empty();

        if let Some(readiness_err) = self.check_runtime_readiness(demo_mode, needs_url_download) {
            self.db.update_run(
                run_id,
                RunPatch {
                    status: Some("failed".to_string()),
                    progress_message: Some(readiness_err.clone()),
                    error: Some(Some(readiness_err.clone())),
                    ..Default::default()
                },
            )?;
            self.emit(
                run_id,
                "error",
                &readiness_err,
                Some(run.step),
                Some("failed"),
                serde_json::json!({ "error": readiness_err }),
            );
            return Ok(());
        }

        let eff_gflow = self.effective_gflow(demo_mode);
        let run_dir = self.run_dir(run_id);
        fs::create_dir_all(&run_dir).map_err(|e| e.to_string())?;

        run = self.update_and_emit(
            run_id,
            "run_started",
            "Đang khởi tạo luồng xử lý song song...",
            RunPatch {
                status: Some("running".to_string()),
                step: Some(1),
                error: Some(None),
                ..Default::default()
            },
            serde_json::json!({}),
        )?;

        let pinned_formula = match run.pinned_formula_id.as_deref() {
            Some(fid) if !fid.is_empty() => self.db.get_trend_formula(fid)?,
            _ => None,
        };

        let custom_photo_paths: Vec<PathBuf> = run
            .custom_product_photos
            .iter()
            .map(PathBuf::from)
            .filter(|p| p.is_file())
            .collect();

        let existing_uploaded_video = run
            .source_video_path
            .as_deref()
            .map(PathBuf::from)
            .filter(|p| p.is_file());

        let skip_ingest = !custom_photo_paths.is_empty()
            && run.source_url.trim().is_empty()
            && existing_uploaded_video.is_none();

        let mut source_video_path: Option<PathBuf> = None;
        let mut source_duration_sec = run.source_duration_sec;

        if let Some(ref existing_vid) = existing_uploaded_video {
            if source_duration_sec > 0.0 {
                source_video_path = Some(existing_vid.clone());
            }
        }

        if source_video_path.is_none() && !skip_ingest {
            let msg = if demo_mode || existing_uploaded_video.is_some() {
                "Đang chuẩn bị video nguồn tham khảo..."
            } else {
                "Đang tải video TikTok mẫu qua yt-dlp..."
            };
            self.update_and_emit(
                run_id,
                "progress",
                msg,
                RunPatch {
                    step: Some(1),
                    status: Some("running".to_string()),
                    ..Default::default()
                },
                serde_json::json!({}),
            )?;

            let ingested = ingestor::ingest_source(
                &run_dir.join("source"),
                if run.source_url.trim().is_empty() {
                    None
                } else {
                    Some(run.source_url.trim())
                },
                existing_uploaded_video.as_deref(),
                settings.use_chrome_cookies,
                demo_mode,
            )
            .await?;

            source_video_path = Some(PathBuf::from(&ingested.source_video_path));
            source_duration_sec = ingested.duration_sec;
            run = self.update_and_emit(
                run_id,
                "ingested",
                &format!(
                    "Đã nhận video mẫu ({:.1}s). Bắt đầu chạy song song...",
                    source_duration_sec
                ),
                RunPatch {
                    source_video_path: Some(Some(ingested.source_video_path.clone())),
                    source_duration_sec: Some(source_duration_sec),
                    step: Some(2),
                    status: Some("running".to_string()),
                    ..Default::default()
                },
                serde_json::json!({
                    "duration_sec": source_duration_sec,
                    "origin": ingested.origin
                }),
            )?;
        } else if skip_ingest {
            run = self.update_and_emit(
                run_id,
                "ingested",
                "Dùng công thức đã ghim và ảnh sản phẩm tải lên — bỏ qua bước tải link.",
                RunPatch {
                    step: Some(2),
                    status: Some("running".to_string()),
                    ..Default::default()
                },
                serde_json::json!({ "skipped_ingest": true }),
            )?;
        }

        // Dual-Track: analyze source forensics once, then share with learner, product_lock, script_planner, and motion prompt compiler
        let mut source_forensics = run.source_forensics.clone();
        if source_forensics.is_none() {
            if let Some(ref src_path) = source_video_path {
                source_forensics = self
                    .compute_and_store_source_forensics(run_id, src_path, demo_mode, &settings.asr_mode)
                    .await;
            }
        }

        // Dual-Track: Track A (learner) || Track B1 (product_lock)
        let existing_learned = match run.learned_formula_id.as_deref() {
            Some(fid) if !run.lessons.is_empty() => self.db.get_trend_formula(fid)?,
            _ => None,
        };

        let track_a_handle = if let (Some(src_vid), None) = (source_video_path.clone(), existing_learned.clone()) {
            let orch_a = self.clone();
            let rid_a = run_id.to_string();
            let url_a = run.source_url.trim().to_string();
            let learn_dir = run_dir.join("learn");
            let src_forensics_a = source_forensics.clone();
            let asr_mode_a = settings.asr_mode.clone();
            Some(tokio::spawn(async move {
                match learner::analyze_reference_video(
                    &src_vid,
                    &url_a,
                    source_duration_sec,
                    &orch_a.agy,
                    &orch_a.db,
                    &learn_dir,
                    demo_mode,
                    src_forensics_a.as_ref(),
                    &asr_mode_a,
                )
                .await
                {
                    Ok(formula) => {
                        if let Ok(Some(curr)) = orch_a.db.get_run(&rid_a) {
                            if curr.status == "running" && curr.step <= 2 {
                                let sheet_path = learn_dir.join("contact_sheet.jpg");
                                let sheet_str = sheet_path
                                    .is_file()
                                    .then(|| sheet_path.to_string_lossy().to_string());
                                let _ = orch_a.db.update_run(
                                    &rid_a,
                                    RunPatch {
                                        learned_formula_id: Some(Some(formula.id.clone())),
                                        lessons: Some(formula.lessons.clone()),
                                        narrative_beats: Some(formula.beat_map.clone()),
                                        source_language: Some(formula.source_language.clone()),
                                        contact_sheet_path: Some(sheet_str.clone()),
                                        ..Default::default()
                                    },
                                );
                                orch_a.emit(
                                    &rid_a,
                                    "lessons_ready",
                                    &format!(
                                        "Luồng A đã học xong công thức '{}' ({} bài học).",
                                        formula.title,
                                        formula.lessons.len()
                                    ),
                                    Some(2),
                                    Some("running"),
                                    serde_json::json!({
                                        "formula_id": formula.id,
                                        "category": formula.category,
                                        "title": formula.title,
                                        "lesson_count": formula.lessons.len(),
                                        "contact_sheet_url": sheet_str.map(|_| format!("/api/runs/{rid_a}/media/learn/contact_sheet.jpg")),
                                    }),
                                );
                            }
                        }
                        Some(formula)
                    }
                    Err(err) => {
                        if let Ok(Some(curr)) = orch_a.db.get_run(&rid_a) {
                            if curr.status == "running" && curr.step <= 2 {
                                orch_a.emit(
                                    &rid_a,
                                    "learner_warning",
                                    &format!("Luồng A gặp trục trặc nhẹ ({err}), vẫn tiếp tục dựng video bình thường."),
                                    Some(2),
                                    Some("running"),
                                    serde_json::json!({}),
                                );
                            }
                        }
                        None
                    }
                }
            }))
        } else {
            None
        };

        // Track B1: Product Lock
        let prod_lock = if let Some(existing_lock) = run.product_lock.clone() {
            existing_lock
        } else {
            let lock = product_lock::build_product_lock(
                &run_dir,
                &self.agy,
                if custom_photo_paths.is_empty() {
                    source_video_path.as_deref()
                } else {
                    None
                },
                if custom_photo_paths.is_empty() {
                    None
                } else {
                    Some(&custom_photo_paths)
                },
                &run.custom_product_note,
                demo_mode,
                source_forensics.as_ref(),
            )
            .await?;

            self.db.update_run(
                run_id,
                RunPatch {
                    product_lock: Some(Some(lock.clone())),
                    ..Default::default()
                },
            )?;
            self.emit(
                run_id,
                "product_lock_ready",
                &format!("Đã khóa mẫu sản phẩm: {} ({}).", lock.product_name, lock.category),
                Some(2),
                Some("running"),
                serde_json::json!({
                    "product_name": lock.product_name,
                    "category": lock.category,
                    "source_origin": lock.source_origin,
                }),
            );
            lock
        };

        let mut source_formula = existing_learned;
        if let Some(mut handle) = track_a_handle {
            match tokio::time::timeout(Duration::from_secs(TRACK_A_TIMEOUT_SEC), &mut handle).await {
                Ok(Ok(res)) => source_formula = res,
                Ok(Err(_)) => {}
                Err(_) => {
                    handle.abort();
                    self.emit(
                        run_id,
                        "learner_warning",
                        "Luồng A phân tích quá thời gian chờ; tiếp tục lập kịch bản theo công thức dự phòng.",
                        Some(2),
                        Some("running"),
                        serde_json::json!({}),
                    );
                }
            }
        } else if source_formula.is_none() {
            if let Some(ref pf) = pinned_formula {
                self.db.update_run(
                    run_id,
                    RunPatch {
                        lessons: Some(pf.lessons.clone()),
                        narrative_beats: Some(pf.beat_map.clone()),
                        source_language: Some(if pf.source_language.is_empty() {
                            "vi".to_string()
                        } else {
                            pf.source_language.clone()
                        }),
                        ..Default::default()
                    },
                )?;
                self.emit(
                    run_id,
                    "lessons_ready",
                    &format!("Áp dụng công thức đã ghim: '{}'.", pf.title),
                    Some(2),
                    Some("running"),
                    serde_json::json!({
                        "formula_id": pf.id,
                        "category": pf.category,
                        "title": pf.title,
                        "lesson_count": pf.lessons.len(),
                    }),
                );
            }
        }

        run = self.db.get_run(run_id)?.unwrap_or(run);

        // Track B2: Script Planning
        let mut shots = self.db.get_shots(run_id)?;
        if shots.is_empty() {
            self.update_and_emit(
                run_id,
                "progress",
                "Đang lập kịch bản tiếng Việt & lọc chính sách TikTok Shop...",
                RunPatch {
                    step: Some(2),
                    status: Some("running".to_string()),
                    ..Default::default()
                },
                serde_json::json!({}),
            )?;
            let top_formulas = self.db.get_top_formulas(&prod_lock.category, 3)?;
            let user_note = if !run.extra_note.trim().is_empty() {
                &run.extra_note
            } else {
                &run.custom_product_note
            };
            let mut planned = script_planner::plan_script(
                &prod_lock,
                source_formula.as_ref(),
                pinned_formula.as_ref(),
                &top_formulas,
                &self.agy,
                &run.video_model,
                user_note,
                !custom_photo_paths.is_empty(),
                demo_mode,
                source_forensics.as_ref(),
            )
            .await?;

            for (idx, s) in planned.iter_mut().enumerate() {
                s.run_id = run_id.to_string();
                s.shot_index = idx;
                s.status = "pending".to_string();
            }
            self.db.upsert_shots(run_id, &planned)?;
            shots = self.db.get_shots(run_id)?;
            self.emit(
                run_id,
                "script_ready",
                &format!("Đã lập xong kịch bản {} cảnh an toàn chính sách.", shots.len()),
                Some(3),
                Some("running"),
                serde_json::json!({ "shot_count": shots.len() }),
            );
        }

        let flow_project_id = match run.flow_project_id.clone() {
            Some(pid) if !pid.is_empty() => pid,
            _ => {
                let pid = eff_gflow
                    .create_project(&format!("videolab-{run_id}"), &run.profile_name)
                    .await
                    .map_err(|e| self.format_gflow_err(&e))?;
                run = self.db.update_run(
                    run_id,
                    RunPatch {
                        flow_project_id: Some(Some(pid.clone())),
                        ..Default::default()
                    },
                )?;
                pid
            }
        };

        let (char_refs, _) = product_lock::resolve_character_refs(
            &run.character_mode,
            &run_dir.join("character"),
            &self.db,
            &eff_gflow,
            &flow_project_id,
            &run.profile_name,
            &run.extra_note,
            run.character_id.as_deref(),
        )
        .await?;

        let prod_refs: Vec<PathBuf> = prod_lock
            .reference_images
            .iter()
            .map(PathBuf::from)
            .filter(|p| p.is_file())
            .collect();
        let mut all_refs = prod_refs.clone();
        all_refs.extend(char_refs.clone());
        let qa_rules = self
            .db
            .list_qa_rules(Some(&prod_lock.category), true, 5)?;
        let voice_preset = self.resolve_voice_preset(&run);
        let has_speaking_lips = !char_refs.is_empty() && voice_preset != "asmr_no_voice";

        // Track B3: Step 3 Storyboard Frame Generation + Stage-1 QA
        self.update_and_emit(
            run_id,
            "step_changed",
            &format!("Bước 3: Đang dựng {} khung hình bằng Nano Banana 3...", shots.len()),
            RunPatch {
                step: Some(3),
                status: Some("running".to_string()),
                ..Default::default()
            },
            serde_json::json!({}),
        )?;

        let frames_dir = run_dir.join("frames");
        fs::create_dir_all(&frames_dir).map_err(|e| e.to_string())?;
        let mut any_failed_stage1 = false;

        for shot in &shots {
            let already_passed = shot
                .frame_path
                .as_deref()
                .map(|p| Path::new(p).is_file())
                .unwrap_or(false)
                && shot.qa1_result.as_ref().map(|q| q.passed).unwrap_or(false);
            if already_passed {
                continue;
            }

            let frame_out = frames_dir.join(format!("shot_{:02}.png", shot.shot_index));
            let mut current_prompt = prompt_compiler::compile_nano3_prompt(
                shot,
                &prod_lock,
                prod_refs.len(),
                char_refs.len(),
                &qa_rules,
                "",
                has_speaking_lips && !shot.script_vi.trim().is_empty(),
            );
            let motion_prompt = prompt_compiler::compile_motion_prompt(
                shot,
                &run.character_mode,
                &voice_preset,
                false,
                forensic_hint_for_shot(source_forensics.as_ref(), shot.shot_index),
            );

            self.db.update_shot(
                run_id,
                shot.shot_index,
                ShotPatch {
                    image_prompt_en: Some(current_prompt.clone()),
                    motion_prompt_en: Some(motion_prompt),
                    status: Some("generating_frame".to_string()),
                    ..Default::default()
                },
            )?;
            self.emit(
                run_id,
                "progress",
                &format!(
                    "Đang dựng frame Cảnh {}/{} bằng Nano Banana 3...",
                    shot.shot_index + 1,
                    shots.len()
                ),
                Some(3),
                Some("running"),
                serde_json::json!({ "shot_index": shot.shot_index }),
            );

            let mut last_failed_qa1: Option<QaStage1Result> = None;
            let mut passed_shot = false;

            for attempt_idx in 0..=MAX_STAGE1_RETRIES {
                eff_gflow
                    .generate_image_i2i(
                        &current_prompt,
                        &all_refs,
                        &frame_out,
                        &flow_project_id,
                        &run.profile_name,
                        "nano3",
                        "9:16",
                        &format!("Cảnh {}", shot.shot_index + 1),
                        &prod_lock.product_name,
                    )
                    .await
                    .map_err(|e| self.format_gflow_err(&e))?;

                let sim_fail = if demo_mode && shot.shot_index == 2 && attempt_idx == 0 {
                    1
                } else {
                    0
                };
                let qa1 = qa_auditor::audit_frame_stage1(
                    &frame_out,
                    &prod_lock,
                    shot,
                    &self.agy,
                    demo_mode,
                    sim_fail,
                )
                .await?;

                if qa1.passed {
                    passed_shot = true;
                    if attempt_idx > 0 {
                        if let Some(ref prev_fail) = last_failed_qa1 {
                            if !prev_fail.patch_instruction.trim().is_empty() {
                                if let Ok(learned_rule) = self.db.add_or_bump_qa_rule(&QaFixRule {
                                    id: new_id("rule"),
                                    category: prod_lock.category.clone(),
                                    failure_type: if prev_fail.failure_type.is_empty() {
                                        "qa1_retry".to_string()
                                    } else {
                                        prev_fail.failure_type.clone()
                                    },
                                    rule_en: prev_fail.patch_instruction.trim().to_string(),
                                    source_note: format!(
                                        "Tự sửa thành công ở lượt {run_id}, Cảnh {}",
                                        shot.shot_index + 1
                                    ),
                                    enabled: true,
                                    hit_count: 1,
                                    created_at: utc_now_iso(),
                                }) {
                                    self.emit(
                                        run_id,
                                        "qa_rule_learned",
                                        &format!(
                                            "Đã rút kinh nghiệm sửa lỗi QA ở Cảnh {}.",
                                            shot.shot_index + 1
                                        ),
                                        Some(3),
                                        Some("running"),
                                        serde_json::json!({
                                            "rule_id": learned_rule.id,
                                            "category": learned_rule.category
                                        }),
                                    );
                                }
                            }
                        }
                    }

                    let updated_shot = self.db.update_shot(
                        run_id,
                        shot.shot_index,
                        ShotPatch {
                            frame_path: Some(Some(frame_out.to_string_lossy().to_string())),
                            image_prompt_en: Some(current_prompt.clone()),
                            qa1_result: Some(Some(qa1)),
                            qa1_retries: Some(attempt_idx as i64),
                            status: Some("frame_ready".to_string()),
                            ..Default::default()
                        },
                    )?;
                    let suffix = if attempt_idx > 0 {
                        format!(" (tự sửa lần {}).", attempt_idx + 1)
                    } else {
                        ".".to_string()
                    };
                    self.emit(
                        run_id,
                        "shot_updated",
                        &format!("Cảnh {} đạt QA Chặng 1{suffix}", shot.shot_index + 1),
                        Some(3),
                        Some("running"),
                        serde_json::json!({
                            "shot_index": shot.shot_index,
                            "qa1_retries": updated_shot.qa1_retries,
                            "passed": true,
                            "frame_url": format!("/api/runs/{run_id}/media/frames/shot_{:02}.png", shot.shot_index),
                        }),
                    );
                    break;
                }

                last_failed_qa1 = Some(qa1.clone());
                if attempt_idx < MAX_STAGE1_RETRIES {
                    self.db.update_shot(
                        run_id,
                        shot.shot_index,
                        ShotPatch {
                            frame_path: Some(Some(frame_out.to_string_lossy().to_string())),
                            image_prompt_en: Some(current_prompt.clone()),
                            qa1_result: Some(Some(qa1.clone())),
                            qa1_retries: Some((attempt_idx + 1) as i64),
                            status: Some("retrying_frame".to_string()),
                            ..Default::default()
                        },
                    )?;
                    self.emit(
                        run_id,
                        "shot_qa_retry",
                        &format!(
                            "Cảnh {} chưa đạt QA Chặng 1 — tự vá prompt và dựng lại (lần {})...",
                            shot.shot_index + 1,
                            attempt_idx + 2
                        ),
                        Some(3),
                        Some("running"),
                        serde_json::json!({
                            "shot_index": shot.shot_index,
                            "attempt": attempt_idx + 1,
                            "failure_type": qa1.failure_type,
                            "notes_vi": qa1.notes_vi,
                        }),
                    );
                    current_prompt = prompt_compiler::compile_nano3_prompt(
                        shot,
                        &prod_lock,
                        prod_refs.len(),
                        char_refs.len(),
                        &qa_rules,
                        &qa1.patch_instruction,
                        has_speaking_lips && !shot.script_vi.trim().is_empty(),
                    );
                } else {
                    self.db.update_shot(
                        run_id,
                        shot.shot_index,
                        ShotPatch {
                            frame_path: Some(Some(frame_out.to_string_lossy().to_string())),
                            image_prompt_en: Some(current_prompt.clone()),
                            qa1_result: Some(Some(qa1.clone())),
                            qa1_retries: Some(MAX_STAGE1_RETRIES as i64),
                            status: Some("needs_frame_fix".to_string()),
                            ..Default::default()
                        },
                    )?;
                    self.emit(
                        run_id,
                        "shot_qa_failed",
                        &format!(
                            "Cảnh {} vẫn trượt QA Chặng 1 sau {} lần tự sửa.",
                            shot.shot_index + 1,
                            MAX_STAGE1_RETRIES
                        ),
                        Some(3),
                        Some("running"),
                        serde_json::json!({
                            "shot_index": shot.shot_index,
                            "failure_type": qa1.failure_type,
                            "notes_vi": qa1.notes_vi,
                        }),
                    );
                }
            }

            if !passed_shot {
                any_failed_stage1 = true;
            }
        }

        if any_failed_stage1 {
            self.update_and_emit(
                run_id,
                "needs_frame_fix",
                "Dừng cứng ở Bước 3: có khung hình chưa đạt QA Chặng 1 sau 2 lần tự sửa. Không gọi tạo video để bảo vệ credit.",
                RunPatch {
                    status: Some("needs_frame_fix".to_string()),
                    step: Some(3),
                    qa_status: Some("needs_frame_fix".to_string()),
                    ..Default::default()
                },
                serde_json::json!({}),
            )?;
            return Ok(());
        }

        let refreshed_run = self.db.get_run(run_id)?.unwrap_or(run);
        if refreshed_run.pause_at_step3 {
            self.update_and_emit(
                run_id,
                "paused_step3",
                "Đã tạo xong Storyboard & đạt QA Chặng 1. Mời bạn xem lại hoặc sửa cảnh lẻ rồi bấm Tiếp tục.",
                RunPatch {
                    status: Some("paused_step3".to_string()),
                    step: Some(3),
                    qa_status: Some("stage1_passed".to_string()),
                    ..Default::default()
                },
                serde_json::json!({}),
            )?;
            return Ok(());
        }

        self.run_stage4_and_qa2_locked(run_id, demo_mode, &eff_gflow)
            .await
    }

    async fn run_stage4_and_qa2_locked(
        &self,
        run_id: &str,
        demo_mode: bool,
        eff_gflow: &GflowRunner,
    ) -> Result<(), String> {
        let mut run = self
            .db
            .get_run(run_id)?
            .ok_or_else(|| format!("Run not found: {run_id}"))?;
        let prod_lock = run
            .product_lock
            .clone()
            .ok_or_else(|| "Thiếu thông số khóa sản phẩm (ProductLockSpec).".to_string())?;

        let run_dir = self.run_dir(run_id);
        let clips_dir = run_dir.join("clips");
        let out_dir = run_dir.join("output");
        fs::create_dir_all(&clips_dir).map_err(|e| e.to_string())?;
        fs::create_dir_all(&out_dir).map_err(|e| e.to_string())?;

        let flow_project_id = match run.flow_project_id.clone() {
            Some(pid) if !pid.is_empty() => pid,
            _ => {
                let pid = eff_gflow
                    .create_project(&format!("videolab-{run_id}"), &run.profile_name)
                    .await
                    .map_err(|e| self.format_gflow_err(&e))?;
                run = self.db.update_run(
                    run_id,
                    RunPatch {
                        flow_project_id: Some(Some(pid.clone())),
                        ..Default::default()
                    },
                )?;
                pid
            }
        };

        let voice_preset = self.resolve_voice_preset(&run);
        let (bgm_path, bgm_volume, burn_subtitles) = self.resolve_bgm_and_subtitles();

        self.update_and_emit(
            run_id,
            "step_changed",
            "Bước 4: Đang dựng clip video 9:16 có sẵn âm thanh gốc...",
            RunPatch {
                step: Some(4),
                status: Some("running".to_string()),
                ..Default::default()
            },
            serde_json::json!({}),
        )?;

        // 1) Native-Audio Video Clip Generation (no edge-tts!)
        let shots = self.db.get_shots(run_id)?;
        for shot in &shots {
            let clip_exists = shot
                .clip_path
                .as_deref()
                .map(|p| Path::new(p).is_file())
                .unwrap_or(false);
            if clip_exists {
                continue;
            }
            let frame_path = shot
                .frame_path
                .as_deref()
                .map(PathBuf::from)
                .filter(|p| p.is_file())
                .ok_or_else(|| format!("Thiếu frame ảnh cho Cảnh {}.", shot.shot_index + 1))?;

            let target_dur = script_planner::compute_target_clip_duration(
                &shot.script_vi,
                Some(shot.duration_sec),
                &run.video_model,
            );
            let dur_arg = if run.video_model == "veo-lite" {
                None
            } else {
                Some(target_dur)
            };

            let motion_prompt = if shot.motion_prompt_en.trim().is_empty() {
                prompt_compiler::compile_motion_prompt(
                    shot,
                    &run.character_mode,
                    &voice_preset,
                    false,
                    forensic_hint_for_shot(run.source_forensics.as_ref(), shot.shot_index),
                )
            } else {
                shot.motion_prompt_en.clone()
            };

            let clip_out = clips_dir.join(format!("shot_{:02}.mp4", shot.shot_index));
            self.emit(
                run_id,
                "progress",
                &format!(
                    "Đang dựng clip Cảnh {}/{} kèm âm thanh gốc ({})...",
                    shot.shot_index + 1,
                    shots.len(),
                    run.video_model
                ),
                Some(4),
                Some("running"),
                serde_json::json!({
                    "shot_index": shot.shot_index,
                    "video_model": run.video_model,
                }),
            );

            eff_gflow
                .generate_video_i2v(
                    &frame_path,
                    &motion_prompt,
                    &clip_out,
                    &flow_project_id,
                    &run.profile_name,
                    &run.video_model,
                    dur_arg,
                    "9:16",
                )
                .await
                .map_err(|e| self.format_gflow_err(&e))?;

            self.db.update_shot(
                run_id,
                shot.shot_index,
                ShotPatch {
                    duration_sec: Some(target_dur as f64),
                    clip_path: Some(Some(clip_out.to_string_lossy().to_string())),
                    motion_prompt_en: Some(motion_prompt),
                    status: Some("clip_ready".to_string()),
                    ..Default::default()
                },
            )?;
            self.emit(
                run_id,
                "shot_updated",
                &format!("Đã dựng xong clip Cảnh {} (có âm thanh gốc).", shot.shot_index + 1),
                Some(4),
                Some("running"),
                serde_json::json!({
                    "shot_index": shot.shot_index,
                    "clip_url": format!("/api/runs/{run_id}/media/clips/shot_{:02}.mp4", shot.shot_index),
                }),
            );
        }

        // 2) Single-pass FFmpeg Assembly
        let final_mp4 = out_dir.join("final.mp4");
        let final_srt = out_dir.join("subtitles.srt");
        let final_ass = out_dir.join("subtitles.ass");

        self.update_and_emit(
            run_id,
            "progress",
            "Đang ghép video 1080×1920 1-pass, giữ âm thanh gốc và đóng phụ đề an toàn TikTok...",
            RunPatch {
                step: Some(4),
                status: Some("running".to_string()),
                ..Default::default()
            },
            serde_json::json!({}),
        )?;

        let asm_info = self
            .assemble_current_shots(
                run_id,
                &final_mp4,
                &final_srt,
                &final_ass,
                bgm_path.as_deref(),
                bgm_volume,
                burn_subtitles,
            )
            .await?;

        self.db.update_run(
            run_id,
            RunPatch {
                output_mp4: Some(Some(final_mp4.to_string_lossy().to_string())),
                output_srt: Some(Some(final_srt.to_string_lossy().to_string())),
                output_ass: Some(Some(final_ass.to_string_lossy().to_string())),
                ..Default::default()
            },
        )?;
        self.emit(
            run_id,
            "assembled",
            &format!("Đã ghép xong video final.mp4 ({:.1}s).", asm_info.duration_sec),
            Some(4),
            Some("running"),
            serde_json::json!({
                "output_mp4_url": format!("/api/runs/{run_id}/media/output/final.mp4"),
                "duration_sec": asm_info.duration_sec,
            }),
        );

        // 3) Stage-2 QA + Max 1 Routed Retry + Mandatory Re-Audit
        self.update_and_emit(
            run_id,
            "progress",
            "Đang kiểm duyệt Chặng 2 (hình ảnh, âm thanh gốc, watermark & chính sách TikTok Shop)...",
            RunPatch {
                step: Some(4),
                status: Some("running".to_string()),
                ..Default::default()
            },
            serde_json::json!({}),
        )?;

        let pinned_formula = match run.pinned_formula_id.as_deref() {
            Some(fid) if !fid.is_empty() => self.db.get_trend_formula(fid).ok().flatten(),
            _ => None,
        };
        let skipped_ingest = is_skipped_ingest(&run);
        let assembled_shots = self.db.get_shots(run_id)?;
        let assembled_clip_paths: Vec<PathBuf> = assembled_shots
            .iter()
            .filter_map(|s| s.clip_path.as_deref().map(PathBuf::from))
            .collect();
        let comparison = self
            .compute_and_store_output_forensics(
                run_id,
                &final_mp4,
                &assembled_clip_paths,
                &asm_info.clip_durations,
                &assembled_shots,
                run.source_forensics.as_ref(),
                pinned_formula.as_ref(),
                &voice_preset,
                asm_info.bgm_applied,
                skipped_ingest,
                demo_mode,
            )
            .await;

        let srt_text = fs::read_to_string(&final_srt).unwrap_or_default();
        let mut qa2 = qa_auditor::audit_video_stage2(
            &final_mp4,
            &srt_text,
            &prod_lock,
            &self.agy,
            demo_mode,
            comparison.as_ref(),
        )
        .await?;

        let mut qa2_did_retry = false;
        if !qa2.passed && qa2.retry_route != "none" {
            qa2_did_retry = true;
            let current_shots = self.db.get_shots(run_id)?;
            let valid_indices: Vec<usize> = current_shots.iter().map(|s| s.shot_index).collect();
            let mut flagged: Vec<usize> = qa2
                .flagged_shot_indices
                .iter()
                .copied()
                .filter(|idx| valid_indices.contains(idx))
                .collect();
            if flagged.is_empty() {
                if matches!(qa2.retry_route.as_str(), "audio_policy" | "edge_watermark") {
                    flagged = valid_indices;
                } else if let Some(first) = current_shots.first() {
                    flagged.push(first.shot_index);
                }
            }

            self.emit(
                run_id,
                "qa2_retry",
                &format!(
                    "QA Chặng 2 phát hiện vấn đề ({}) — đang tự động sửa 1 lượt và kiểm duyệt lại...",
                    qa2.retry_route
                ),
                Some(4),
                Some("running"),
                serde_json::json!({
                    "retry_route": qa2.retry_route,
                    "flagged_shot_indices": flagged,
                }),
            );

            self.apply_stage2_retry_route(
                &run,
                &prod_lock,
                &qa2.retry_route,
                &flagged,
                eff_gflow,
                &voice_preset,
            )
            .await?;

            let retry_asm_info = self
                .assemble_current_shots(
                    run_id,
                    &final_mp4,
                    &final_srt,
                    &final_ass,
                    bgm_path.as_deref(),
                    bgm_volume,
                    burn_subtitles,
                )
                .await?;

            let retry_shots = self.db.get_shots(run_id)?;
            let retry_clip_paths: Vec<PathBuf> = retry_shots
                .iter()
                .filter_map(|s| s.clip_path.as_deref().map(PathBuf::from))
                .collect();
            let retry_comparison = self
                .compute_and_store_output_forensics(
                    run_id,
                    &final_mp4,
                    &retry_clip_paths,
                    &retry_asm_info.clip_durations,
                    &retry_shots,
                    run.source_forensics.as_ref(),
                    pinned_formula.as_ref(),
                    &voice_preset,
                    retry_asm_info.bgm_applied,
                    skipped_ingest,
                    demo_mode,
                )
                .await;

            let new_srt_text = fs::read_to_string(&final_srt).unwrap_or_default();
            qa2 = qa_auditor::audit_video_stage2(
                &final_mp4,
                &new_srt_text,
                &prod_lock,
                &self.agy,
                demo_mode,
                retry_comparison.as_ref(),
            )
            .await?;
        }

        self.finalize_run_after_qa2(run_id, qa2, qa2_did_retry)?;
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    async fn assemble_current_shots(
        &self,
        run_id: &str,
        final_mp4: &Path,
        final_srt: &Path,
        final_ass: &Path,
        bgm_path: Option<&Path>,
        bgm_volume: f64,
        burn_subtitles: bool,
    ) -> Result<assembler::AssembleResult, String> {
        let current_shots = self.db.get_shots(run_id)?;
        let mut clip_paths = Vec::with_capacity(current_shots.len());
        let mut scripts = Vec::with_capacity(current_shots.len());
        for s in &current_shots {
            let cp = s
                .clip_path
                .as_deref()
                .map(PathBuf::from)
                .filter(|p| p.is_file())
                .ok_or_else(|| format!("Thiếu file clip cho Cảnh {}.", s.shot_index + 1))?;
            clip_paths.push(cp);
            scripts.push(s.script_vi.clone());
        }
        let mp4 = final_mp4.to_path_buf();
        let srt = final_srt.to_path_buf();
        let ass = final_ass.to_path_buf();
        let bgm = bgm_path.map(Path::to_path_buf);
        tokio::task::spawn_blocking(move || {
            assembler::assemble_final_video_sync(
                &clip_paths,
                &scripts,
                &mp4,
                &srt,
                &ass,
                bgm.as_deref(),
                bgm_volume,
                burn_subtitles,
            )
        })
        .await
        .map_err(|e| e.to_string())?
    }

    async fn apply_stage2_retry_route(
        &self,
        run: &RunRecord,
        prod_lock: &crate::models::ProductLockSpec,
        route: &str,
        target_indices: &[usize],
        eff_gflow: &GflowRunner,
        voice_preset: &str,
    ) -> Result<(), String> {
        let shots = self.db.get_shots(&run.id)?;
        let shots_by_idx: HashMap<usize, _> =
            shots.into_iter().map(|s| (s.shot_index, s)).collect();
        let run_dir = self.run_dir(&run.id);
        let flow_project_id = run
            .flow_project_id
            .clone()
            .unwrap_or_else(|| format!("demo-{}", run.id));

        if route == "audio_policy" {
            // Native audio lives inside the video clip: sanitize script_vi and re-render flagged i2v clips from approved frames!
            for &idx in target_indices {
                let Some(shot) = shots_by_idx.get(&idx) else {
                    continue;
                };
                let sanitized = policy_filter::sanitize_text_deterministic(&shot.script_vi, None);
                let target_dur = script_planner::compute_target_clip_duration(
                    &sanitized,
                    Some(shot.duration_sec),
                    &run.video_model,
                );
                let mut patched_shot = shot.clone();
                patched_shot.script_vi = sanitized.clone();
                patched_shot.duration_sec = target_dur as f64;

                let clean_motion_prompt = prompt_compiler::compile_motion_prompt(
                    &patched_shot,
                    &run.character_mode,
                    voice_preset,
                    false,
                    forensic_hint_for_shot(run.source_forensics.as_ref(), idx),
                );

                let mut new_clip_path = shot.clip_path.clone();
                if let Some(ref fp) = shot.frame_path {
                    let frame_path = PathBuf::from(fp);
                    if frame_path.is_file() {
                        let clip_out = shot
                            .clip_path
                            .as_deref()
                            .map(PathBuf::from)
                            .unwrap_or_else(|| run_dir.join("clips").join(format!("shot_{idx:02}.mp4")));
                        let dur_arg = if run.video_model == "veo-lite" {
                            None
                        } else {
                            Some(target_dur)
                        };
                        eff_gflow
                            .generate_video_i2v(
                                &frame_path,
                                &clean_motion_prompt,
                                &clip_out,
                                &flow_project_id,
                                &run.profile_name,
                                &run.video_model,
                                dur_arg,
                                "9:16",
                            )
                            .await
                            .map_err(|e| self.format_gflow_err(&e))?;
                        new_clip_path = Some(clip_out.to_string_lossy().to_string());
                    }
                }

                self.db.update_shot(
                    &run.id,
                    idx,
                    ShotPatch {
                        script_vi: Some(sanitized),
                        duration_sec: Some(target_dur as f64),
                        motion_prompt_en: Some(clean_motion_prompt),
                        clip_path: Some(new_clip_path),
                        qa2_retries: Some(shot.qa2_retries + 1),
                        ..Default::default()
                    },
                )?;
            }
            return Ok(());
        }

        if route == "edge_watermark" {
            for &idx in target_indices {
                let Some(shot) = shots_by_idx.get(&idx) else {
                    continue;
                };
                if let Some(ref cp) = shot.clip_path {
                    let clip_path = PathBuf::from(cp);
                    if clip_path.is_file() {
                        let cp_clone = clip_path.clone();
                        tokio::task::spawn_blocking(move || {
                            assembler::crop_edge_watermark_sync(&cp_clone, &cp_clone)
                        })
                        .await
                        .map_err(|e| e.to_string())??;
                        self.db.update_shot(
                            &run.id,
                            idx,
                            ShotPatch {
                                qa2_retries: Some(shot.qa2_retries + 1),
                                ..Default::default()
                            },
                        )?;
                    }
                }
            }
            return Ok(());
        }

        if route == "frame_watermark" {
            let prod_refs: Vec<PathBuf> = prod_lock
                .reference_images
                .iter()
                .map(PathBuf::from)
                .filter(|p| p.is_file())
                .collect();
            let (char_refs, _) = product_lock::resolve_character_refs(
                &run.character_mode,
                &run_dir.join("character"),
                &self.db,
                eff_gflow,
                &flow_project_id,
                &run.profile_name,
                &run.extra_note,
                run.character_id.as_deref(),
            )
            .await?;
            let mut all_refs = prod_refs.clone();
            all_refs.extend(char_refs.clone());
            let qa_rules = self
                .db
                .list_qa_rules(Some(&prod_lock.category), true, 5)?;

            for &idx in target_indices {
                let Some(shot) = shots_by_idx.get(&idx) else {
                    continue;
                };
                let frame_out = shot
                    .frame_path
                    .as_deref()
                    .map(PathBuf::from)
                    .unwrap_or_else(|| run_dir.join("frames").join(format!("shot_{idx:02}.png")));
                let clip_out = shot
                    .clip_path
                    .as_deref()
                    .map(PathBuf::from)
                    .unwrap_or_else(|| run_dir.join("clips").join(format!("shot_{idx:02}.mp4")));
                let patched_prompt = prompt_compiler::compile_nano3_prompt(
                    shot,
                    prod_lock,
                    prod_refs.len(),
                    char_refs.len(),
                    &qa_rules,
                    "Completely remove any watermark, logo, stamp, or platform badge anywhere inside the frame.",
                    !char_refs.is_empty() && voice_preset != "asmr_no_voice",
                );
                eff_gflow
                    .generate_image_i2i(
                        &patched_prompt,
                        &all_refs,
                        &frame_out,
                        &flow_project_id,
                        &run.profile_name,
                        "nano3",
                        "9:16",
                        &format!("Cảnh {}", idx + 1),
                        &prod_lock.product_name,
                    )
                    .await
                    .map_err(|e| self.format_gflow_err(&e))?;

                let dur_arg = if run.video_model == "veo-lite" {
                    None
                } else {
                    Some((shot.duration_sec.round() as i64).clamp(3, 15))
                };
                let motion_prompt = if shot.motion_prompt_en.trim().is_empty() {
                    prompt_compiler::compile_motion_prompt(
                        shot,
                        &run.character_mode,
                        voice_preset,
                        false,
                        forensic_hint_for_shot(run.source_forensics.as_ref(), idx),
                    )
                } else {
                    shot.motion_prompt_en.clone()
                };
                eff_gflow
                    .generate_video_i2v(
                        &frame_out,
                        &motion_prompt,
                        &clip_out,
                        &flow_project_id,
                        &run.profile_name,
                        &run.video_model,
                        dur_arg,
                        "9:16",
                    )
                    .await
                    .map_err(|e| self.format_gflow_err(&e))?;

                self.db.update_shot(
                    &run.id,
                    idx,
                    ShotPatch {
                        frame_path: Some(Some(frame_out.to_string_lossy().to_string())),
                        clip_path: Some(Some(clip_out.to_string_lossy().to_string())),
                        image_prompt_en: Some(patched_prompt),
                        qa2_retries: Some(shot.qa2_retries + 1),
                        ..Default::default()
                    },
                )?;
            }
            return Ok(());
        }

        if route == "motion_morph" {
            for &idx in target_indices {
                let Some(shot) = shots_by_idx.get(&idx) else {
                    continue;
                };
                let Some(ref fp) = shot.frame_path else {
                    continue;
                };
                let frame_path = PathBuf::from(fp);
                if !frame_path.is_file() {
                    continue;
                }
                let clip_out = shot
                    .clip_path
                    .as_deref()
                    .map(PathBuf::from)
                    .unwrap_or_else(|| run_dir.join("clips").join(format!("shot_{idx:02}.mp4")));
                let low_motion_prompt = prompt_compiler::compile_motion_prompt(
                    shot,
                    &run.character_mode,
                    voice_preset,
                    true,
                    None,
                );
                let dur_arg = if run.video_model == "veo-lite" {
                    None
                } else {
                    Some((shot.duration_sec.round() as i64).clamp(3, 15))
                };
                eff_gflow
                    .generate_video_i2v(
                        &frame_path,
                        &low_motion_prompt,
                        &clip_out,
                        &flow_project_id,
                        &run.profile_name,
                        &run.video_model,
                        dur_arg,
                        "9:16",
                    )
                    .await
                    .map_err(|e| self.format_gflow_err(&e))?;
                self.db.update_shot(
                    &run.id,
                    idx,
                    ShotPatch {
                        clip_path: Some(Some(clip_out.to_string_lossy().to_string())),
                        motion_prompt_en: Some(low_motion_prompt),
                        qa2_retries: Some(shot.qa2_retries + 1),
                        ..Default::default()
                    },
                )?;
            }
        }
        Ok(())
    }

    fn finalize_run_after_qa2(
        &self,
        run_id: &str,
        qa2: QaStage2Result,
        qa2_did_retry: bool,
    ) -> Result<RunRecord, String> {
        let run = self
            .db
            .get_run(run_id)?
            .ok_or_else(|| format!("Run not found: {run_id}"))?;
        let shots = self.db.get_shots(run_id)?;
        let flagged = &qa2.flagged_shot_indices;
        let mut win_awarded = run.win_score_awarded;

        let (final_status, qa_status, msg) = if qa2.hard_blocked {
            for s in &shots {
                let blocked = flagged.is_empty() || flagged.contains(&s.shot_index);
                self.db.update_shot(
                    run_id,
                    s.shot_index,
                    ShotPatch {
                        qa2_status: Some(if blocked { "blocked" } else { "passed" }.to_string()),
                        status: Some(if blocked { "blocked" } else { "completed" }.to_string()),
                        ..Default::default()
                    },
                )?;
            }
            (
                "policy_blocked",
                "policy_blocked",
                if qa2.summary_vi.is_empty() {
                    "QA Chặng 2 chặn xuất cứng do vi phạm chính sách hoặc watermark.".to_string()
                } else {
                    qa2.summary_vi.clone()
                },
            )
        } else if qa2.has_soft_warnings {
            for s in &shots {
                let warn = flagged.contains(&s.shot_index);
                self.db.update_shot(
                    run_id,
                    s.shot_index,
                    ShotPatch {
                        qa2_status: Some(if warn { "warning" } else { "passed" }.to_string()),
                        status: Some(if warn { "warning" } else { "completed" }.to_string()),
                        ..Default::default()
                    },
                )?;
            }
            (
                "completed_with_warnings",
                "warnings",
                if qa2.summary_vi.is_empty() {
                    "Hoàn tất kèm cảnh báo mềm. Cần xác nhận nếu vẫn muốn xuất video.".to_string()
                } else {
                    qa2.summary_vi.clone()
                },
            )
        } else {
            for s in &shots {
                self.db.update_shot(
                    run_id,
                    s.shot_index,
                    ShotPatch {
                        qa2_status: Some("passed".to_string()),
                        status: Some("completed".to_string()),
                        ..Default::default()
                    },
                )?;
            }
            let first_try = !qa2_did_retry
                && shots.iter().all(|s| s.qa1_retries == 0)
                && shots.iter().all(|s| s.qa2_retries == 0);
            let target_fid = run
                .pinned_formula_id
                .as_deref()
                .or(run.learned_formula_id.as_deref());
            if first_try && run.win_score_awarded == 0 {
                if let Some(fid) = target_fid {
                    let _ = self.db.award_formula_score(fid, 1, true);
                    win_awarded = 1;
                }
            }
            (
                "completed",
                "passed",
                if qa2.summary_vi.is_empty() {
                    "Hoàn tất! Video có âm thanh gốc đạt kiểm duyệt Chặng 2 và sẵn sàng xuất.".to_string()
                } else {
                    qa2.summary_vi.clone()
                },
            )
        };

        let hard_b = qa2.hard_blocked;
        let soft_w = qa2.has_soft_warnings;
        self.update_and_emit(
            run_id,
            "run_completed",
            &msg,
            RunPatch {
                status: Some(final_status.to_string()),
                step: Some(4),
                qa_status: Some(qa_status.to_string()),
                qa2_result: Some(Some(qa2)),
                win_score_awarded: Some(win_awarded),
                error: Some(None),
                ..Default::default()
            },
            serde_json::json!({
                "qa_status": qa_status,
                "hard_blocked": hard_b,
                "has_soft_warnings": soft_w,
                "win_score_awarded": win_awarded,
            }),
        )
    }

    pub async fn regenerate_single_shot(
        &self,
        run_id: &str,
        shot_index: usize,
        script_vi: Option<&str>,
        background_vi: Option<&str>,
        image_prompt_en: Option<&str>,
        duration_sec: Option<f64>,
    ) -> Result<RunRecord, String> {
        let lock = self.get_run_lock(run_id);
        let _guard = lock.lock().await;

        let mut run = self
            .db
            .get_run(run_id)?
            .ok_or_else(|| format!("Run not found: {run_id}"))?;
        if matches!(run.status.as_str(), "queued" | "running") {
            return Err("Không thể sửa cảnh khi lượt chạy đang xử lý.".to_string());
        }
        let prod_lock = run
            .product_lock
            .clone()
            .ok_or_else(|| "Chưa có thông số khóa sản phẩm để dựng lại cảnh.".to_string())?;

        let shots = self.db.get_shots(run_id)?;
        let target = shots
            .iter()
            .find(|s| s.shot_index == shot_index)
            .cloned()
            .ok_or_else(|| format!("Shot not found: {shot_index}"))?;

        let demo_mode = run.run_mode == "demo";
        let eff_gflow = self.effective_gflow(demo_mode);
        let run_dir = self.run_dir(run_id);
        let flow_project_id = match run.flow_project_id.clone() {
            Some(pid) if !pid.is_empty() => pid,
            _ => {
                let pid = eff_gflow
                    .create_project(&format!("videolab-{run_id}"), &run.profile_name)
                    .await
                    .map_err(|e| self.format_gflow_err(&e))?;
                run = self.db.update_run(
                    run_id,
                    RunPatch {
                        flow_project_id: Some(Some(pid.clone())),
                        ..Default::default()
                    },
                )?;
                pid
            }
        };

        let new_script = script_vi
            .map(|s| s.trim().to_string())
            .unwrap_or_else(|| target.script_vi.clone());
        let new_bg = background_vi
            .map(|s| s.trim().to_string())
            .unwrap_or_else(|| target.background_vi.clone());
        let new_dur = duration_sec
            .map(|d| (d.clamp(2.0, 15.0) * 100.0).round() / 100.0)
            .unwrap_or(target.duration_sec);

        let mut draft = target.clone();
        draft.script_vi = new_script.clone();
        draft.background_vi = new_bg.clone();
        draft.duration_sec = new_dur;

        let prod_refs: Vec<PathBuf> = prod_lock
            .reference_images
            .iter()
            .map(PathBuf::from)
            .filter(|p| p.is_file())
            .collect();
        let (char_refs, _) = product_lock::resolve_character_refs(
            &run.character_mode,
            &run_dir.join("character"),
            &self.db,
            &eff_gflow,
            &flow_project_id,
            &run.profile_name,
            &run.extra_note,
            run.character_id.as_deref(),
        )
        .await?;
        let mut all_refs = prod_refs.clone();
        all_refs.extend(char_refs.clone());
        let qa_rules = self
            .db
            .list_qa_rules(Some(&prod_lock.category), true, 5)?;
        let voice_preset = self.resolve_voice_preset(&run);

        let bg_changed = new_bg != target.background_vi.trim();
        let prompt_override = image_prompt_en.unwrap_or("").trim();
        let use_override = !prompt_override.is_empty()
            && !(bg_changed && prompt_override == target.image_prompt_en.trim());

        let eff_prompt = if use_override {
            prompt_override.to_string()
        } else {
            prompt_compiler::compile_nano3_prompt(
                &draft,
                &prod_lock,
                prod_refs.len(),
                char_refs.len(),
                &qa_rules,
                "",
                !char_refs.is_empty() && voice_preset != "asmr_no_voice",
            )
        };
        let motion_prompt = prompt_compiler::compile_motion_prompt(
            &draft,
            &run.character_mode,
            &voice_preset,
            false,
            forensic_hint_for_shot(run.source_forensics.as_ref(), shot_index),
        );

        let frame_out = run_dir.join("frames").join(format!("shot_{shot_index:02}.png"));
        if let Some(p) = frame_out.parent() {
            fs::create_dir_all(p).map_err(|e| e.to_string())?;
        }

        let is_step4_rebuild = run.step == 4
            && run.output_mp4.is_some()
            && matches!(
                run.status.as_str(),
                "completed" | "completed_with_warnings" | "policy_blocked"
            );

        if is_step4_rebuild {
            for s in &shots {
                if s.shot_index == shot_index {
                    continue;
                }
                let has_clip = s
                    .clip_path
                    .as_deref()
                    .map(|p| Path::new(p).is_file())
                    .unwrap_or(false);
                if !has_clip {
                    return Err(format!(
                        "Thiếu file clip của Cảnh {}, không thể dựng lại video cuối.",
                        s.shot_index + 1
                    ));
                }
            }

            let tmp = tempfile::Builder::new()
                .prefix(&format!("regen_{shot_index}_"))
                .tempdir_in(&run_dir)
                .map_err(|e| e.to_string())?;
            let staged_frame = tmp.path().join(format!("shot_{shot_index:02}.png"));
            eff_gflow
                .generate_image_i2i(
                    &eff_prompt,
                    &all_refs,
                    &staged_frame,
                    &flow_project_id,
                    &run.profile_name,
                    "nano3",
                    "9:16",
                    &format!("Cảnh {}", shot_index + 1),
                    &prod_lock.product_name,
                )
                .await
                .map_err(|e| self.format_gflow_err(&e))?;

            let qa1 = qa_auditor::audit_frame_stage1(
                &staged_frame,
                &prod_lock,
                &draft,
                &self.agy,
                demo_mode,
                0,
            )
            .await?;

            if !qa1.passed {
                self.emit(
                    run_id,
                    "shot_qa_failed",
                    &format!(
                        "Bản sửa Cảnh {} chưa đạt QA Chặng 1; giữ nguyên video trước đó.",
                        shot_index + 1
                    ),
                    Some(run.step),
                    Some(&run.status),
                    serde_json::json!({
                        "shot_index": shot_index,
                        "passed": false,
                        "notes_vi": qa1.notes_vi,
                    }),
                );
                return Ok(self.db.get_run(run_id)?.unwrap_or(run));
            }

            let target_dur = script_planner::compute_target_clip_duration(
                &new_script,
                Some(new_dur),
                &run.video_model,
            );
            let dur_arg = if run.video_model == "veo-lite" {
                None
            } else {
                Some(target_dur)
            };
            let staged_clip = tmp.path().join(format!("shot_{shot_index:02}.mp4"));
            eff_gflow
                .generate_video_i2v(
                    &staged_frame,
                    &motion_prompt,
                    &staged_clip,
                    &flow_project_id,
                    &run.profile_name,
                    &run.video_model,
                    dur_arg,
                    "9:16",
                )
                .await
                .map_err(|e| self.format_gflow_err(&e))?;

            let mut asm_clips = Vec::with_capacity(shots.len());
            let mut asm_scripts = Vec::with_capacity(shots.len());
            for s in &shots {
                if s.shot_index == shot_index {
                    asm_clips.push(staged_clip.clone());
                    asm_scripts.push(new_script.clone());
                } else {
                    asm_clips.push(PathBuf::from(s.clip_path.as_deref().unwrap()));
                    asm_scripts.push(s.script_vi.clone());
                }
            }

            let staged_mp4 = tmp.path().join("final.mp4");
            let staged_srt = tmp.path().join("subtitles.srt");
            let staged_ass = tmp.path().join("subtitles.ass");
            let (bgm_path, bgm_volume, burn_subtitles) = self.resolve_bgm_and_subtitles();

            let s_mp4 = staged_mp4.clone();
            let s_srt = staged_srt.clone();
            let s_ass = staged_ass.clone();
            let bgm_c = bgm_path.clone();
            let asm_clips_for_forensics = asm_clips.clone();
            let asm_info = tokio::task::spawn_blocking(move || {
                assembler::assemble_final_video_sync(
                    &asm_clips,
                    &asm_scripts,
                    &s_mp4,
                    &s_srt,
                    &s_ass,
                    bgm_c.as_deref(),
                    bgm_volume,
                    burn_subtitles,
                )
            })
            .await
            .map_err(|e| e.to_string())??;

            let rebuilt_shots: Vec<crate::models::ShotSpec> = shots
                .iter()
                .map(|s| {
                    if s.shot_index == shot_index {
                        let mut updated = s.clone();
                        updated.script_vi = new_script.clone();
                        updated.duration_sec = target_dur as f64;
                        updated
                    } else {
                        s.clone()
                    }
                })
                .collect();
            let pinned_formula = match run.pinned_formula_id.as_deref() {
                Some(fid) if !fid.is_empty() => self.db.get_trend_formula(fid).ok().flatten(),
                _ => None,
            };
            let staged_forensics = self
                .compute_output_forensics(
                    run_id,
                    &staged_mp4,
                    &asm_clips_for_forensics,
                    &asm_info.clip_durations,
                    &rebuilt_shots,
                    run.source_forensics.as_ref(),
                    pinned_formula.as_ref(),
                    &voice_preset,
                    asm_info.bgm_applied,
                    is_skipped_ingest(&run),
                    demo_mode,
                )
                .await;

            let srt_text = fs::read_to_string(&staged_srt).unwrap_or_default();
            let qa2 = qa_auditor::audit_video_stage2(
                &staged_mp4,
                &srt_text,
                &prod_lock,
                &self.agy,
                demo_mode,
                staged_forensics.as_ref().map(|(_, cmp)| cmp),
            )
            .await?;

            let clip_dest = run_dir.join("clips").join(format!("shot_{shot_index:02}.mp4"));
            let out_dir = run_dir.join("output");
            fs::create_dir_all(&out_dir).map_err(|e| e.to_string())?;
            if let Some(p) = clip_dest.parent() {
                fs::create_dir_all(p).map_err(|e| e.to_string())?;
            }
            let final_mp4 = out_dir.join("final.mp4");
            let final_srt = out_dir.join("subtitles.srt");
            let final_ass = out_dir.join("subtitles.ass");

            fs::rename(&staged_frame, &frame_out).map_err(|e| e.to_string())?;
            fs::rename(&staged_clip, &clip_dest).map_err(|e| e.to_string())?;
            fs::rename(&staged_mp4, &final_mp4).map_err(|e| e.to_string())?;
            fs::rename(&staged_srt, &final_srt).map_err(|e| e.to_string())?;
            fs::rename(&staged_ass, &final_ass).map_err(|e| e.to_string())?;

            self.db.update_shot(
                run_id,
                shot_index,
                ShotPatch {
                    script_vi: Some(new_script),
                    background_vi: Some(new_bg),
                    duration_sec: Some(target_dur as f64),
                    image_prompt_en: Some(eff_prompt),
                    motion_prompt_en: Some(motion_prompt),
                    frame_path: Some(Some(frame_out.to_string_lossy().to_string())),
                    clip_path: Some(Some(clip_dest.to_string_lossy().to_string())),
                    qa1_result: Some(Some(qa1)),
                    status: Some("clip_ready".to_string()),
                    ..Default::default()
                },
            )?;
            self.db.update_run(
                run_id,
                RunPatch {
                    output_mp4: Some(Some(final_mp4.to_string_lossy().to_string())),
                    output_srt: Some(Some(final_srt.to_string_lossy().to_string())),
                    output_ass: Some(Some(final_ass.to_string_lossy().to_string())),
                    exported: Some(false),
                    output_forensics: if staged_forensics.is_none() {
                        Some(None)
                    } else {
                        None
                    },
                    forensics_comparison: if staged_forensics.is_none() {
                        Some(None)
                    } else {
                        None
                    },
                    ..Default::default()
                },
            )?;
            if let Some((ref out_report, ref cmp)) = staged_forensics {
                let updated_status = if qa2.hard_blocked {
                    "policy_blocked"
                } else if qa2.has_soft_warnings {
                    "completed_with_warnings"
                } else {
                    "completed"
                };
                self.store_and_emit_output_forensics(run_id, out_report, cmp, updated_status);
            }
            return self.finalize_run_after_qa2(run_id, qa2, true);
        }

        // Step 3 single-shot regenerate
        eff_gflow
            .generate_image_i2i(
                &eff_prompt,
                &all_refs,
                &frame_out,
                &flow_project_id,
                &run.profile_name,
                "nano3",
                "9:16",
                &format!("Cảnh {}", shot_index + 1),
                &prod_lock.product_name,
            )
            .await
            .map_err(|e| self.format_gflow_err(&e))?;

        let qa1 = qa_auditor::audit_frame_stage1(
            &frame_out,
            &prod_lock,
            &draft,
            &self.agy,
            demo_mode,
            0,
        )
        .await?;

        self.db.update_shot(
            run_id,
            shot_index,
            ShotPatch {
                script_vi: Some(new_script),
                background_vi: Some(new_bg),
                duration_sec: Some(new_dur),
                image_prompt_en: Some(eff_prompt),
                motion_prompt_en: Some(motion_prompt),
                frame_path: Some(Some(frame_out.to_string_lossy().to_string())),
                clip_path: Some(None),
                qa1_result: Some(Some(qa1.clone())),
                status: Some(
                    if qa1.passed {
                        "frame_ready"
                    } else {
                        "needs_frame_fix"
                    }
                    .to_string(),
                ),
                ..Default::default()
            },
        )?;
        if run.exported {
            self.db.update_run(
                run_id,
                RunPatch {
                    exported: Some(false),
                    ..Default::default()
                },
            )?;
        }

        let refreshed_shots = self.db.get_shots(run_id)?;
        let all_passed = refreshed_shots.iter().all(|s| {
            s.qa1_result.as_ref().map(|q| q.passed).unwrap_or(false)
                && s.frame_path
                    .as_deref()
                    .map(|p| Path::new(p).is_file())
                    .unwrap_or(false)
        });
        if run.status == "needs_frame_fix" && all_passed {
            return self.update_and_emit(
                run_id,
                "paused_step3",
                &format!(
                    "Đã sửa xong Cảnh {}. Toàn bộ frame đạt QA Chặng 1 — bấm Tiếp tục để dựng video.",
                    shot_index + 1
                ),
                RunPatch {
                    status: Some("paused_step3".to_string()),
                    step: Some(3),
                    qa_status: Some("stage1_passed".to_string()),
                    ..Default::default()
                },
                serde_json::json!({ "shot_index": shot_index }),
            );
        }

        self.emit(
            run_id,
            "shot_updated",
            &format!(
                "Đã tạo lại Cảnh {}{}",
                shot_index + 1,
                if qa1.passed {
                    " (đạt QA Chặng 1)."
                } else {
                    " (vẫn cần chỉnh thêm)."
                }
            ),
            Some(run.step),
            Some(&run.status),
            serde_json::json!({
                "shot_index": shot_index,
                "passed": qa1.passed,
                "frame_url": format!("/api/runs/{run_id}/media/frames/shot_{shot_index:02}.png"),
            }),
        );
        Ok(self.db.get_run(run_id)?.unwrap_or(run))
    }

    async fn compute_and_store_source_forensics(
        &self,
        run_id: &str,
        source_video_path: &Path,
        demo_mode: bool,
        asr_mode: &str,
    ) -> Option<VideoForensicsReport> {
        let sp = source_video_path.to_path_buf();
        let use_asr = !demo_mode && asr_mode != "off";
        let models_dir = self.config.models_dir.clone();
        let analyzed = tokio::time::timeout(
            Duration::from_secs(FORENSICS_TIMEOUT_SEC),
            tokio::task::spawn_blocking(move || {
                let opts = if use_asr {
                    ForensicsOptions {
                        asr: Some(AsrRunConfig {
                            models_dir: &models_dir,
                            preferred_languages: ASR_PRIORITY_LANGS,
                            fallback_language: None,
                        }),
                    }
                } else {
                    ForensicsOptions::default()
                };
                analyze_video_with_options(&sp, None, &opts)
            }),
        )
        .await;

        let report = match analyzed {
            Ok(Ok(Ok(report))) => report,
            Ok(Ok(Err(e))) => {
                tracing::warn!(run_id, "source_forensics analyze_video failed: {e}");
                return None;
            }
            Ok(Err(join_err)) => {
                tracing::warn!(run_id, "source_forensics task failed: {join_err}");
                return None;
            }
            Err(_) => {
                tracing::warn!(
                    run_id,
                    "source_forensics timed out after {FORENSICS_TIMEOUT_SEC}s"
                );
                return None;
            }
        };

        let transcript = report.audio.as_ref().and_then(|a| a.transcript.as_ref());
        let early_source_language = match self.db.get_run(run_id) {
            Ok(Some(curr)) if curr.source_language.trim().is_empty() => {
                learner::clear_detected_language(&report).map(str::to_string)
            }
            _ => None,
        };

        if let Err(e) = self.db.update_run(
            run_id,
            RunPatch {
                source_forensics: Some(Some(report.clone())),
                source_language: early_source_language,
                ..Default::default()
            },
        ) {
            tracing::warn!(run_id, "failed persisting source_forensics: {e}");
        }

        let detected_language = transcript.and_then(|t| t.detected_language.as_deref());
        let asr_status = transcript.map(|t| t.status);
        let transcript_preview = transcript
            .map(|t| t.full_text.trim())
            .filter(|s| !s.is_empty())
            .map(|s| s.chars().take(160).collect::<String>());

        self.emit(
            run_id,
            "source_forensics_ready",
            &format!(
                "Đã phân tích kỹ thuật video mẫu ({} cảnh, TB {:.1}s/cảnh).",
                report.shots.len(),
                report.avg_shot_sec
            ),
            Some(2),
            Some("running"),
            serde_json::json!({
                "shot_count": report.shots.len(),
                "avg_shot_sec": report.avg_shot_sec,
                "has_audio": report.has_audio,
                "analysis_ms": report.analysis_ms,
                "detected_language": detected_language,
                "asr_status": asr_status,
                "transcript_preview": transcript_preview,
            }),
        );
        Some(report)
    }

    #[allow(clippy::too_many_arguments)]
    async fn compute_output_forensics(
        &self,
        run_id: &str,
        final_mp4: &Path,
        clip_paths: &[PathBuf],
        clip_durations: &[f64],
        shots: &[crate::models::ShotSpec],
        source_forensics: Option<&VideoForensicsReport>,
        pinned_formula: Option<&crate::models::TrendFormula>,
        voice_preset: &str,
        bgm_enabled: bool,
        skipped_ingest: bool,
        demo_mode: bool,
    ) -> Option<(VideoForensicsReport, RemakeComparisonReport)> {
        let known_boundaries = build_known_boundaries(clip_durations);
        let mp4_clone = final_mp4.to_path_buf();
        let asr_mode = self.db.get_settings().unwrap_or_default().asr_mode;
        let use_asr = !demo_mode && asr_mode != "off" && voice_preset != "asmr_no_voice";
        let models_dir = self.config.models_dir.clone();
        let analyzed = tokio::time::timeout(
            Duration::from_secs(FORENSICS_TIMEOUT_SEC),
            tokio::task::spawn_blocking(move || {
                let opts = if use_asr {
                    ForensicsOptions {
                        asr: Some(AsrRunConfig {
                            models_dir: &models_dir,
                            preferred_languages: ASR_PRIORITY_LANGS,
                            fallback_language: Some("vi"),
                        }),
                    }
                } else {
                    ForensicsOptions::default()
                };
                analyze_video_with_options(&mp4_clone, Some(&known_boundaries), &opts)
            }),
        )
        .await;

        let output_report = match analyzed {
            Ok(Ok(Ok(report))) => report,
            Ok(Ok(Err(e))) => {
                tracing::warn!(run_id, "output_forensics analyze_video failed: {e}");
                return None;
            }
            Ok(Err(join_err)) => {
                tracing::warn!(run_id, "output_forensics task failed: {join_err}");
                return None;
            }
            Err(_) => {
                tracing::warn!(
                    run_id,
                    "output_forensics timed out after {FORENSICS_TIMEOUT_SEC}s"
                );
                return None;
            }
        };

        let raw_clip_rms_dbfs: Vec<Option<f64>> = if bgm_enabled {
            let clips_clone = clip_paths.to_vec();
            let rms_res = tokio::time::timeout(
                Duration::from_secs(FORENSICS_TIMEOUT_SEC),
                tokio::task::spawn_blocking(move || {
                    clips_clone
                        .iter()
                        .map(|p| match measure_clip_rms_dbfs_sync(p, Duration::from_secs(10)) {
                            Ok(v) => v,
                            Err(e) => {
                                tracing::warn!(
                                    path = %p.display(),
                                    "measure_clip_rms_dbfs_sync failed: {e}"
                                );
                                None
                            }
                        })
                        .collect::<Vec<_>>()
                }),
            )
            .await;
            match rms_res {
                Ok(Ok(values)) => values,
                Ok(Err(join_err)) => {
                    tracing::warn!(run_id, "raw clip RMS task failed: {join_err}");
                    vec![None; clip_paths.len()]
                }
                Err(_) => {
                    tracing::warn!(
                        run_id,
                        "raw clip RMS measurement timed out after {FORENSICS_TIMEOUT_SEC}s"
                    );
                    vec![None; clip_paths.len()]
                }
            }
        } else {
            Vec::new()
        };

        let planned_shots: Vec<PlannedShotRef> = shots
            .iter()
            .map(|s| PlannedShotRef {
                shot_index: s.shot_index,
                duration_sec: s.duration_sec,
                camera_angle: s.camera_angle.clone(),
                has_script: !s.script_vi.trim().is_empty(),
                script_vi: s.script_vi.clone(),
            })
            .collect();
        let target = if !skipped_ingest {
            if let Some(src) = source_forensics {
                ReferenceTarget::SourceVideo(src)
            } else if let Some(pf) = pinned_formula.and_then(|f| f.forensics.as_ref()) {
                ReferenceTarget::PinnedFormula(pf)
            } else {
                ReferenceTarget::PlannedShots(&planned_shots)
            }
        } else if let Some(pf) = pinned_formula.and_then(|f| f.forensics.as_ref()) {
            ReferenceTarget::PinnedFormula(pf)
        } else {
            ReferenceTarget::PlannedShots(&planned_shots)
        };

        let ctx = CompareContext {
            planned_shots: &planned_shots,
            voice_preset,
            bgm_enabled,
            raw_clip_rms_dbfs: &raw_clip_rms_dbfs,
        };
        let mut comparison = compare_remake(target, &output_report, &ctx);
        attach_spoken_policy_warnings(&mut comparison);
        Some((output_report, comparison))
    }

    fn store_and_emit_output_forensics(
        &self,
        run_id: &str,
        output_report: &VideoForensicsReport,
        comparison: &RemakeComparisonReport,
        emit_status: &str,
    ) {
        if let Err(e) = self.db.update_run(
            run_id,
            RunPatch {
                output_forensics: Some(Some(output_report.clone())),
                forensics_comparison: Some(Some(comparison.clone())),
                ..Default::default()
            },
        ) {
            tracing::warn!(run_id, "failed persisting output_forensics: {e}");
        }

        self.emit(
            run_id,
            "output_forensics_ready",
            &format!(
                "Đã đối chiếu kỹ thuật video đầu ra ({}/100, {} cảnh).",
                comparison.overall_match_score,
                output_report.shots.len()
            ),
            Some(4),
            Some(emit_status),
            serde_json::json!({
                "overall_match_score": comparison.overall_match_score,
                "compared_against": comparison.compared_against,
                "shot_count": output_report.shots.len(),
                "anomaly_count": comparison.anomalies.len(),
                "analysis_ms": output_report.analysis_ms,
            }),
        );
    }

    #[allow(clippy::too_many_arguments)]
    async fn compute_and_store_output_forensics(
        &self,
        run_id: &str,
        final_mp4: &Path,
        clip_paths: &[PathBuf],
        clip_durations: &[f64],
        shots: &[crate::models::ShotSpec],
        source_forensics: Option<&VideoForensicsReport>,
        pinned_formula: Option<&crate::models::TrendFormula>,
        voice_preset: &str,
        bgm_enabled: bool,
        skipped_ingest: bool,
        demo_mode: bool,
    ) -> Option<RemakeComparisonReport> {
        let Some((output_report, comparison)) = self
            .compute_output_forensics(
                run_id,
                final_mp4,
                clip_paths,
                clip_durations,
                shots,
                source_forensics,
                pinned_formula,
                voice_preset,
                bgm_enabled,
                skipped_ingest,
                demo_mode,
            )
            .await
        else {
            if let Err(e) = self.db.update_run(
                run_id,
                RunPatch {
                    output_forensics: Some(None),
                    forensics_comparison: Some(None),
                    ..Default::default()
                },
            ) {
                tracing::warn!(run_id, "failed clearing stale output_forensics: {e}");
            }
            return None;
        };
        self.store_and_emit_output_forensics(run_id, &output_report, &comparison, "running");
        Some(comparison)
    }

    fn format_gflow_err(&self, err: &crate::pipeline::gflow_runner::GflowError) -> String {
        if err.signed_out {
            "Phiên đăng nhập Google Flow đã hết hạn. Vui lòng mở mục 'Kết nối & Tín dụng' để đăng nhập lại Google Flow, sau đó bấm Tiếp tục (không mất các frame đã tạo)."
                .to_string()
        } else {
            err.message.clone()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::load_config;
    use crate::pipeline::ingestor::probe_video_sync;

    #[tokio::test]
    async fn test_full_dual_track_demo_pipeline_runs_end_to_end_with_native_audio() {
        let tmp = tempfile::tempdir().unwrap();
        let cfg = load_config(Some(tmp.path()));
        cfg.ensure_dirs().unwrap();
        let db = Database::open(&cfg.db_path, Some(cfg.characters_dir.clone()), true).unwrap();
        let agy = AgyClient::new(Some(cfg.cache_dir.join("agy")), "");
        let gflow = GflowRunner::new(false);
        let orch = PipelineOrchestrator::new(cfg.clone(), db.clone(), agy, gflow);

        let mut rec = RunRecord::default();
        rec.source_url = "https://www.tiktok.com/@beauty/video/74500001".to_string();
        rec.run_mode = "demo".to_string();
        db.create_run(&rec).unwrap();

        orch.start_run(&rec.id).await.unwrap();

        let finished = db.get_run(&rec.id).unwrap().unwrap();
        assert_eq!(finished.status, "completed");
        assert_eq!(finished.step, 4);
        assert_eq!(finished.lessons.len(), 4);

        let out_mp4 = PathBuf::from(finished.output_mp4.unwrap());
        assert!(out_mp4.is_file());
        let probe = probe_video_sync(&out_mp4).unwrap();
        assert_eq!(probe.width, 1080);
        assert_eq!(probe.height, 1920);
        assert!(probe.has_audio, "Final output MP4 must contain built-in audio");

        // Demo mode simulates 1 Stage-1 QA self-heal on Shot 2 -> teaches 1 QaFixRule!
        let rules = db.list_qa_rules(Some("Mỹ phẩm"), true, 10).unwrap();
        assert_eq!(rules.len(), 1);
    }

    #[tokio::test]
    async fn test_demo_e2e_populates_dual_end_forensics_without_blocking_qa2() {
        use axum::body::Body;
        use axum::http::{Request, StatusCode};
        use http_body_util::BodyExt;
        use tower::ServiceExt;

        let tmp = tempfile::tempdir().unwrap();
        let cfg = load_config(Some(tmp.path()));
        let state = crate::server::build_app_state(cfg).unwrap();
        let app = crate::server::create_router(state.clone());

        let create_resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/runs")
                    .header("content-type", "application/json")
                    .body(Body::from(
                        r#"{"source_url":"https://www.tiktok.com/@shop/video/11223344","run_mode":"demo"}"#,
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(create_resp.status(), StatusCode::CREATED);
        let cr_bytes = create_resp.into_body().collect().await.unwrap().to_bytes();
        let cr_json: serde_json::Value = serde_json::from_slice(&cr_bytes).unwrap();
        let run_id = cr_json["id"].as_str().unwrap().to_string();

        for _ in 0..300 {
            let r = state.db.get_run(&run_id).unwrap().unwrap();
            if r.status == "completed" {
                break;
            }
            assert_ne!(r.status, "failed", "Demo run failed: {:?}", r.error);
            tokio::time::sleep(Duration::from_millis(200)).await;
        }

        let detail_resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri(format!("/api/runs/{run_id}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(detail_resp.status(), StatusCode::OK);
        let detail_bytes = detail_resp.into_body().collect().await.unwrap().to_bytes();
        let detail: serde_json::Value = serde_json::from_slice(&detail_bytes).unwrap();

        assert_eq!(detail["status"], serde_json::json!("completed"));
        assert_eq!(detail["qa2_result"]["hard_blocked"], serde_json::json!(false));
        assert_eq!(
            detail["qa2_result"]["has_soft_warnings"],
            serde_json::json!(false)
        );
        assert!(detail["source_forensics"].is_object());
        assert!(
            detail["source_forensics"]["shots"]
                .as_array()
                .map(|a| !a.is_empty())
                .unwrap_or(false),
            "source_forensics.shots must be non-empty"
        );
        assert!(detail["output_forensics"].is_object());
        let expected_shots = detail["shots"].as_array().unwrap().len();
        assert_eq!(
            detail["output_forensics"]["shots"].as_array().unwrap().len(),
            expected_shots
        );
        assert!(detail["forensics_comparison"].is_object());
        assert_eq!(
            detail["forensics_comparison"]["compared_against"],
            serde_json::json!("source_video")
        );
        assert!(
            detail["forensics_comparison"]["overall_match_score"]
                .as_u64()
                .unwrap()
                <= 100
        );

        let events_before = state.orchestrator.get_event_history(&run_id);
        assert!(events_before
            .iter()
            .any(|e| e.event_type == "source_forensics_ready"));
        assert_eq!(
            events_before
                .iter()
                .filter(|e| e.event_type == "output_forensics_ready")
                .count(),
            1
        );

        let exp_resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri(format!("/api/runs/{run_id}/export"))
                    .header("content-type", "application/json")
                    .body(Body::from(r#"{"allow_warning":false}"#))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(exp_resp.status(), StatusCode::OK);
        let exp_bytes = exp_resp.into_body().collect().await.unwrap().to_bytes();
        let exp_json: serde_json::Value = serde_json::from_slice(&exp_bytes).unwrap();
        assert_eq!(exp_json["win_score_delta"], serde_json::json!(2));

        // Step 4 single-shot rebuild on Shot 0 must refresh output_forensics and forensics_comparison.
        let regen_run = state
            .orchestrator
            .regenerate_single_shot(&run_id, 0, None, None, None, Some(5.0))
            .await
            .expect("Step 4 regenerate_single_shot should succeed");
        assert_eq!(regen_run.status, "completed");
        assert!(regen_run.output_forensics.is_some());
        assert!(regen_run.forensics_comparison.is_some());

        let regen_out = regen_run.output_forensics.as_ref().unwrap();
        assert_eq!(regen_out.shots.len(), expected_shots);
        let regen_cmp = regen_run.forensics_comparison.as_ref().unwrap();
        assert_eq!(
            serde_json::to_value(regen_cmp.compared_against).unwrap(),
            serde_json::json!("source_video")
        );
        assert!(regen_cmp.overall_match_score <= 100);

        let events_after = state.orchestrator.get_event_history(&run_id);
        let out_events: Vec<_> = events_after
            .iter()
            .filter(|e| e.event_type == "output_forensics_ready")
            .collect();
        assert_eq!(out_events.len(), 2);
        assert_eq!(out_events[0].status.as_deref(), Some("running"));
        assert_eq!(out_events[1].status.as_deref(), Some("completed"));
        assert_ne!(out_events[1].status.as_deref(), Some("running"));
    }

    #[tokio::test]
    async fn test_compute_and_store_output_forensics_clears_stale_reports_on_failure() {
        let tmp = tempfile::tempdir().unwrap();
        let cfg = load_config(Some(tmp.path()));
        cfg.ensure_dirs().unwrap();
        let db = Database::open(&cfg.db_path, Some(cfg.characters_dir.clone()), true).unwrap();
        let agy = AgyClient::new(Some(cfg.cache_dir.join("agy")), "");
        let gflow = GflowRunner::new(false);
        let orch = PipelineOrchestrator::new(cfg.clone(), db.clone(), agy, gflow);

        let rec = RunRecord::default();
        db.create_run(&rec).unwrap();

        let stale_report = VideoForensicsReport {
            schema_version: 1,
            duration_sec: 3.0,
            width: 320,
            height: 568,
            fps: 12.0,
            has_audio: false,
            truncated: false,
            shots: Vec::new(),
            avg_shot_sec: 0.0,
            transition_counts: HashMap::new(),
            production_guess: videolab_forensics::ProductionGuess {
                kind: videolab_forensics::ProductionKind::LiveAction,
                confidence: 0.8,
                evidence_vi: Vec::new(),
            },
            audio: None,
            candidate_frames: Vec::new(),
            analysis_ms: 1,
            warnings: Vec::new(),
        };
        let stale_cmp = RemakeComparisonReport {
            compared_against: videolab_forensics::ComparedAgainst::SourceVideo,
            overall_match_score: 90,
            pacing_score: 90,
            camera_motion_score: 90,
            audio_score: None,
            source_avg_shot_sec: 1.5,
            output_avg_shot_sec: 1.5,
            source_bpm: None,
            output_bpm: None,
            source_speech_ratio: None,
            output_speech_ratio: None,
            shot_rows: Vec::new(),
            anomalies: Vec::new(),
            output_transcript: None,
        };
        db.update_run(
            &rec.id,
            RunPatch {
                output_forensics: Some(Some(stale_report)),
                forensics_comparison: Some(Some(stale_cmp)),
                ..Default::default()
            },
        )
        .unwrap();

        let missing_mp4 = tmp.path().join("does-not-exist.mp4");
        let res = orch
            .compute_and_store_output_forensics(
                &rec.id,
                &missing_mp4,
                &[],
                &[],
                &[],
                None,
                None,
                "vi_female_natural",
                false,
                false,
                false,
            )
            .await;
        assert!(res.is_none());

        let reloaded = db.get_run(&rec.id).unwrap().unwrap();
        assert!(reloaded.output_forensics.is_none());
        assert!(reloaded.forensics_comparison.is_none());
    }

    #[tokio::test]
    async fn test_demo_mode_skips_asr_even_when_models_dir_populated() {
        use axum::body::Body;
        use axum::http::{Request, StatusCode};
        use http_body_util::BodyExt;
        use tower::ServiceExt;

        let tmp = tempfile::tempdir().unwrap();
        let cfg = load_config(Some(tmp.path()));
        cfg.ensure_dirs().unwrap();
        // Fake non-empty files: if ASR ran in demo mode, loading them would fail/attach transcript.
        fs::write(cfg.models_dir.join("silero_vad.onnx"), b"fake-vad").unwrap();
        fs::write(cfg.models_dir.join("tinylid.bin"), b"fake-lid").unwrap();
        fs::write(cfg.models_dir.join("vi.tzf"), b"fake-vi").unwrap();

        let state = crate::server::build_app_state(cfg).unwrap();
        let app = crate::server::create_router(state.clone());

        let create_resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/runs")
                    .header("content-type", "application/json")
                    .body(Body::from(
                        r#"{"source_url":"https://www.tiktok.com/@shop/video/99887766","run_mode":"demo"}"#,
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(create_resp.status(), StatusCode::CREATED);
        let cr_bytes = create_resp.into_body().collect().await.unwrap().to_bytes();
        let cr_json: serde_json::Value = serde_json::from_slice(&cr_bytes).unwrap();
        let run_id = cr_json["id"].as_str().unwrap().to_string();

        for _ in 0..300 {
            let r = state.db.get_run(&run_id).unwrap().unwrap();
            if r.status == "completed" {
                break;
            }
            assert_ne!(r.status, "failed", "Demo run failed: {:?}", r.error);
            tokio::time::sleep(Duration::from_millis(200)).await;
        }

        let finished = state.db.get_run(&run_id).unwrap().unwrap();
        assert_eq!(finished.status, "completed");
        assert!(finished
            .source_forensics
            .as_ref()
            .and_then(|f| f.audio.as_ref())
            .and_then(|a| a.transcript.as_ref())
            .is_none());
        assert!(finished
            .output_forensics
            .as_ref()
            .and_then(|f| f.audio.as_ref())
            .and_then(|a| a.transcript.as_ref())
            .is_none());
        assert!(finished
            .forensics_comparison
            .as_ref()
            .and_then(|c| c.output_transcript.as_ref())
            .is_none());

        let exp_resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri(format!("/api/runs/{run_id}/export"))
                    .header("content-type", "application/json")
                    .body(Body::from(r#"{"allow_warning":false}"#))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(exp_resp.status(), StatusCode::OK);
        let exp_bytes = exp_resp.into_body().collect().await.unwrap().to_bytes();
        let exp_json: serde_json::Value = serde_json::from_slice(&exp_bytes).unwrap();
        assert_eq!(exp_json["win_score_delta"], serde_json::json!(2));
        assert_eq!(FORENSICS_TIMEOUT_SEC, 45);
    }

    #[test]
    fn test_attach_spoken_policy_warnings_populates_output_transcript() {
        use videolab_forensics::{AsrStatus, OutputTranscriptComparison};

        let mut cmp = RemakeComparisonReport {
            compared_against: videolab_forensics::ComparedAgainst::SourceVideo,
            overall_match_score: 70,
            pacing_score: 70,
            camera_motion_score: 70,
            audio_score: Some(70),
            source_avg_shot_sec: 3.0,
            output_avg_shot_sec: 3.0,
            source_bpm: None,
            output_bpm: None,
            source_speech_ratio: Some(0.5),
            output_speech_ratio: Some(0.5),
            shot_rows: Vec::new(),
            anomalies: Vec::new(),
            output_transcript: Some(OutputTranscriptComparison {
                status: AsrStatus::Ok,
                detected_language: Some("vi".to_string()),
                language_confidence: Some(0.95),
                full_text: "Serum này cam kết trị dứt điểm 100% nám".to_string(),
                script_coverage_ratio: Some(0.6),
                policy_warnings_vi: Vec::new(),
                note_vi: None,
            }),
        };

        attach_spoken_policy_warnings(&mut cmp);
        let warnings = &cmp.output_transcript.as_ref().unwrap().policy_warnings_vi;
        assert!(!warnings.is_empty(), "expected non-empty policy_warnings_vi");
        let joined = warnings.join(" | ").to_lowercase();
        assert!(
            joined.contains("trị dứt điểm") || joined.contains("100%"),
            "expected warnings to mention matched phrases, got: {joined}"
        );
    }

    #[tokio::test]
    async fn test_source_forensics_ready_event_includes_asr_fields_when_non_demo() {
        let tmp = tempfile::tempdir().unwrap();
        let cfg = load_config(Some(tmp.path()));
        cfg.ensure_dirs().unwrap();
        let db = Database::open(&cfg.db_path, Some(cfg.characters_dir.clone()), true).unwrap();
        let agy = AgyClient::new(Some(cfg.cache_dir.join("agy")), "");
        let gflow = GflowRunner::new(false);
        let orch = PipelineOrchestrator::new(cfg.clone(), db.clone(), agy, gflow);

        let rec = RunRecord::default();
        db.create_run(&rec).unwrap();

        let av_mp4 = tmp.path().join("src_av.mp4");
        let ffmpeg = crate::config::find_tool_binary("ffmpeg", None).unwrap();
        let status = std::process::Command::new(ffmpeg)
            .args([
                "-y",
                "-nostdin",
                "-hide_banner",
                "-loglevel",
                "error",
                "-f",
                "lavfi",
                "-i",
                "testsrc2=size=160x284:rate=8:duration=1.0",
                "-f",
                "lavfi",
                "-i",
                "sine=frequency=440:duration=1.0",
                "-c:v",
                "libx264",
                "-pix_fmt",
                "yuv420p",
                "-c:a",
                "aac",
                "-shortest",
            ])
            .arg(&av_mp4)
            .status()
            .unwrap();
        assert!(status.success());

        let rep = orch
            .compute_and_store_source_forensics(&rec.id, &av_mp4, false, "parallel")
            .await
            .expect("source forensics should succeed");
        assert_eq!(
            rep.audio
                .as_ref()
                .and_then(|a| a.transcript.as_ref())
                .map(|t| t.status),
            Some(videolab_forensics::AsrStatus::ModelNotInstalled)
        );
        let evs = orch.get_event_history(&rec.id);
        let ev = evs
            .iter()
            .find(|e| e.event_type == "source_forensics_ready")
            .expect("source_forensics_ready event emitted");
        assert!(ev.data.get("detected_language").is_some());
        assert_eq!(
            ev.data.get("asr_status"),
            Some(&serde_json::json!("model_not_installed"))
        );
        assert!(ev.data.get("transcript_preview").is_some());
    }
}


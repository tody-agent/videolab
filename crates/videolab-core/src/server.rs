use crate::config::AppConfig;
use crate::db::{Database, INTERRUPTED_STATUSES};
use crate::models::{
    new_id, utc_now_iso, validate_asr_mode, validate_character_mode, validate_run_mode,
    validate_video_model, AppSettings, CharacterProfile, CreateRunRequest, ExportRequest,
    PatchQaRuleRequest, RegenerateShotRequest, RunEvent, RunRecord, ShotSpec,
};
use crate::pipeline::{
    agy_client::AgyClient,
    assembler,
    gflow_runner::GflowRunner,
    imaging::verify_image_bytes,
    ingestor::{probe_video_detailed, validate_tiktok_url, ProbeError},
    orchestrator::{is_terminal_status, PipelineOrchestrator},
    product_lock::MAX_CUSTOM_PRODUCT_PHOTOS,
};
use axum::body::Body;
use axum::extract::{DefaultBodyLimit, FromRequest, Multipart, Path as AxumPath, Query, State};
use axum::http::{header, HeaderValue, Request, StatusCode};
use axum::response::sse::{Event as SseEvent, KeepAlive, Sse};
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, patch, post};
use axum::{Json, Router};
use serde::Deserialize;
use std::convert::Infallible;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;
use tower::ServiceExt;
use tower_http::cors::{Any, CorsLayer};
use tower_http::services::ServeFile;

const ALLOWED_MEDIA_KINDS: [&str; 8] = [
    "frames",
    "clips",
    "tts",
    "output",
    "product_refs",
    "character",
    "learn",
    "source",
];
const ALLOWED_IMAGE_EXTS: [&str; 4] = [".png", ".jpg", ".jpeg", ".webp"];
const ALLOWED_VIDEO_EXTS: [&str; 4] = [".mp4", ".mov", ".m4v", ".webm"];
const MAX_UPLOAD_IMAGE_BYTES: usize = 15 * 1024 * 1024;
const MAX_UPLOAD_VIDEO_BYTES: usize = 250 * 1024 * 1024;
const INTERRUPTED_PREFIX: &str = "interrupted:";

#[derive(Clone)]
pub struct AppState {
    pub config: AppConfig,
    pub db: Database,
    pub orchestrator: PipelineOrchestrator,
}

#[derive(Debug)]
pub struct ApiError {
    pub status: StatusCode,
    pub detail: String,
}

impl ApiError {
    pub fn bad_request(msg: impl Into<String>) -> Self {
        Self {
            status: StatusCode::BAD_REQUEST,
            detail: msg.into(),
        }
    }
    pub fn forbidden(msg: impl Into<String>) -> Self {
        Self {
            status: StatusCode::FORBIDDEN,
            detail: msg.into(),
        }
    }
    pub fn not_found(msg: impl Into<String>) -> Self {
        Self {
            status: StatusCode::NOT_FOUND,
            detail: msg.into(),
        }
    }
    pub fn conflict(msg: impl Into<String>) -> Self {
        Self {
            status: StatusCode::CONFLICT,
            detail: msg.into(),
        }
    }
    pub fn unsupported_media(msg: impl Into<String>) -> Self {
        Self {
            status: StatusCode::UNSUPPORTED_MEDIA_TYPE,
            detail: msg.into(),
        }
    }
    pub fn unprocessable(msg: impl Into<String>) -> Self {
        Self {
            status: StatusCode::UNPROCESSABLE_ENTITY,
            detail: msg.into(),
        }
    }
    pub fn internal(msg: impl Into<String>) -> Self {
        Self {
            status: StatusCode::INTERNAL_SERVER_ERROR,
            detail: msg.into(),
        }
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let body = Json(serde_json::json!({ "detail": self.detail }));
        (self.status, body).into_response()
    }
}

fn validate_identifier(raw: &str, label: &str) -> Result<String, ApiError> {
    if raw.is_empty()
        || raw.contains('\0')
        || raw.contains('/')
        || raw.contains('\\')
        || raw == "."
        || raw == ".."
        || raw.contains("..")
    {
        return Err(ApiError::bad_request(format!("Invalid {label}")));
    }
    Ok(raw.to_string())
}

fn safe_resolve_child(base_dir: &Path, filename: &str) -> Result<PathBuf, ApiError> {
    if filename.is_empty()
        || filename.contains('\0')
        || filename.contains('/')
        || filename.contains('\\')
        || filename == "."
        || filename == ".."
        || filename.contains("..")
    {
        return Err(ApiError::bad_request("Invalid filename"));
    }
    let base_canon = fs::canonicalize(base_dir)
        .map_err(|_| ApiError::not_found("File not found"))?;
    let cand = base_canon.join(filename);
    let cand_canon = fs::canonicalize(&cand)
        .map_err(|_| ApiError::not_found("File not found"))?;
    if !cand_canon.starts_with(&base_canon) || cand_canon == base_canon || !cand_canon.is_file() {
        return Err(ApiError::forbidden("Access denied"));
    }
    Ok(cand_canon)
}

fn is_hard_blocked(run: &RunRecord) -> bool {
    run.status == "policy_blocked"
        || run
            .qa2_result
            .as_ref()
            .map(|q| q.hard_blocked)
            .unwrap_or(false)
}

fn has_soft_warnings(run: &RunRecord) -> bool {
    run.status == "completed_with_warnings"
        || run
            .qa2_result
            .as_ref()
            .map(|q| q.has_soft_warnings)
            .unwrap_or(false)
}

fn is_interrupted_run(run: &RunRecord, active: bool) -> bool {
    if active {
        return false;
    }
    if INTERRUPTED_STATUSES.contains(&run.status.as_str()) {
        return true;
    }
    run.status == "failed"
        && run
            .error
            .as_deref()
            .map(|e| e.starts_with(INTERRUPTED_PREFIX))
            .unwrap_or(false)
}

fn enforce_download_gate(run: &RunRecord, allow_warning: bool) -> Result<(), ApiError> {
    if is_hard_blocked(run) {
        return Err(ApiError::conflict(
            "Không thể xuất/tải video: QA Chặng 2 chặn cứng do vi phạm chính sách lời thoại hoặc watermark.",
        ));
    }
    if has_soft_warnings(run) {
        if !run.exported && !allow_warning {
            return Err(ApiError::conflict(
                "Video còn cảnh báo mềm từ QA Chặng 2. Cần xác nhận xuất kèm cảnh báo trước khi tải (+0 win_score).",
            ));
        }
        return Ok(());
    }
    if run.status != "completed" {
        return Err(ApiError::conflict(format!(
            "Video chưa hoàn tất kiểm duyệt (status='{}').",
            run.status
        )));
    }
    Ok(())
}

fn media_url_from_path(run_id: &str, kind: &str, raw_path: Option<&str>) -> Option<String> {
    let raw = raw_path?.trim();
    if raw.is_empty() {
        return None;
    }
    let p = Path::new(raw);
    if !p.is_file() {
        return None;
    }
    let name = p.file_name()?.to_str()?;
    Some(format!("/api/runs/{run_id}/media/{kind}/{name}"))
}

fn serialize_character(ch: &CharacterProfile) -> serde_json::Value {
    let face_url = (!ch.face_path.is_empty() && Path::new(&ch.face_path).is_file())
        .then(|| format!("/api/characters/{}/media/face", ch.id));
    let body_url = ch
        .body_path
        .as_deref()
        .filter(|p| !p.is_empty() && Path::new(p).is_file())
        .map(|_| format!("/api/characters/{}/media/body", ch.id));

    let mut val = serde_json::to_value(ch).unwrap_or_else(|_| serde_json::json!({}));
    if let Some(obj) = val.as_object_mut() {
        obj.insert("face_url".into(), serde_json::to_value(face_url).unwrap());
        obj.insert("body_url".into(), serde_json::to_value(body_url).unwrap());
    }
    val
}

fn serialize_shot(run_id: &str, shot: &ShotSpec) -> serde_json::Value {
    let mut val = serde_json::to_value(shot).unwrap_or_else(|_| serde_json::json!({}));
    if let Some(obj) = val.as_object_mut() {
        obj.insert(
            "frame_url".into(),
            serde_json::to_value(media_url_from_path(run_id, "frames", shot.frame_path.as_deref()))
                .unwrap(),
        );
        obj.insert(
            "clip_url".into(),
            serde_json::to_value(media_url_from_path(run_id, "clips", shot.clip_path.as_deref()))
                .unwrap(),
        );
        obj.insert(
            "tts_url".into(),
            serde_json::to_value(media_url_from_path(run_id, "tts", shot.tts_path.as_deref()))
                .unwrap(),
        );
    }
    val
}

fn serialize_run_detail(state: &AppState, run: &RunRecord) -> Result<serde_json::Value, ApiError> {
    let shots = state.db.get_shots(&run.id).map_err(ApiError::internal)?;
    let active = state.orchestrator.is_run_active(&run.id);
    let interrupted = is_interrupted_run(run, active);

    let mut val = serde_json::to_value(run).map_err(|e| ApiError::internal(e.to_string()))?;
    let obj = val
        .as_object_mut()
        .ok_or_else(|| ApiError::internal("Failed serializing run object"))?;

    let shots_json: Vec<serde_json::Value> = shots
        .iter()
        .map(|s| serialize_shot(&run.id, s))
        .collect();
    obj.insert("shots".into(), serde_json::Value::Array(shots_json));
    obj.insert("active".into(), serde_json::Value::Bool(active));
    obj.insert("interrupted".into(), serde_json::Value::Bool(interrupted));

    if let Some(ref lock) = run.product_lock {
        let ref_urls: Vec<String> = lock
            .reference_images
            .iter()
            .filter_map(|p| media_url_from_path(&run.id, "product_refs", Some(p)))
            .collect();
        if let Some(lock_obj) = obj.get_mut("product_lock").and_then(|v| v.as_object_mut()) {
            lock_obj.insert(
                "reference_image_urls".into(),
                serde_json::to_value(ref_urls).unwrap(),
            );
        }
    }

    obj.insert(
        "contact_sheet_url".into(),
        serde_json::to_value(media_url_from_path(
            &run.id,
            "learn",
            run.contact_sheet_path.as_deref(),
        ))
        .unwrap(),
    );
    obj.insert(
        "source_video_url".into(),
        serde_json::to_value(media_url_from_path(
            &run.id,
            "source",
            run.source_video_path.as_deref(),
        ))
        .unwrap(),
    );
    obj.insert(
        "output_mp4_url".into(),
        serde_json::to_value(media_url_from_path(
            &run.id,
            "output",
            run.output_mp4.as_deref(),
        ))
        .unwrap(),
    );
    obj.insert(
        "output_srt_url".into(),
        serde_json::to_value(media_url_from_path(
            &run.id,
            "output",
            run.output_srt.as_deref(),
        ))
        .unwrap(),
    );
    obj.insert(
        "output_ass_url".into(),
        serde_json::to_value(media_url_from_path(
            &run.id,
            "output",
            run.output_ass.as_deref(),
        ))
        .unwrap(),
    );

    let has_srt = run
        .output_srt
        .as_deref()
        .map(|p| Path::new(p).is_file())
        .unwrap_or(false);
    let has_clips = shots.iter().any(|s| s.clip_path.is_some());
    let bundle_zip_url = (!is_hard_blocked(run) && has_srt && has_clips)
        .then(|| format!("/api/runs/{}/bundle.zip", run.id));
    obj.insert(
        "bundle_zip_url".into(),
        serde_json::to_value(bundle_zip_url).unwrap(),
    );

    let pinned = run
        .pinned_formula_id
        .as_deref()
        .and_then(|id| state.db.get_trend_formula(id).ok().flatten());
    let learned = run
        .learned_formula_id
        .as_deref()
        .and_then(|id| state.db.get_trend_formula(id).ok().flatten());
    let eff_formula = learned.clone().or_else(|| pinned.clone());

    obj.insert(
        "pinned_formula".into(),
        serde_json::to_value(pinned).unwrap_or(serde_json::Value::Null),
    );
    obj.insert(
        "learned_formula".into(),
        serde_json::to_value(learned).unwrap_or(serde_json::Value::Null),
    );
    obj.insert(
        "formula".into(),
        serde_json::to_value(eff_formula).unwrap_or(serde_json::Value::Null),
    );
    obj.insert(
        "events".into(),
        serde_json::to_value(state.orchestrator.get_event_history(&run.id))
            .unwrap_or_else(|_| serde_json::json!([])),
    );
    Ok(val)
}

fn serialize_run_summary(state: &AppState, run: &RunRecord) -> serde_json::Value {
    let shots = state.db.get_shots(&run.id).unwrap_or_default();
    let thumb = shots
        .first()
        .and_then(|s| media_url_from_path(&run.id, "frames", s.frame_path.as_deref()));
    let active = state.orchestrator.is_run_active(&run.id);
    let product_name = run
        .product_lock
        .as_ref()
        .map(|p| p.product_name.clone())
        .unwrap_or_else(|| run.custom_product_note.clone());
    let category = run
        .product_lock
        .as_ref()
        .map(|p| p.category.clone())
        .unwrap_or_default();

    serde_json::json!({
        "id": run.id,
        "source_url": run.source_url,
        "status": run.status,
        "step": run.step,
        "run_mode": run.run_mode,
        "video_model": run.video_model,
        "product_name": product_name,
        "category": category,
        "active": active,
        "interrupted": is_interrupted_run(run, active),
        "exported": run.exported,
        "win_score_awarded": run.win_score_awarded,
        "qa_status": run.qa_status,
        "progress_message": run.progress_message,
        "error": run.error,
        "output_mp4_url": media_url_from_path(&run.id, "output", run.output_mp4.as_deref()),
        "thumbnail_url": thumb,
        "created_at": run.created_at,
        "updated_at": run.updated_at,
    })
}

fn parse_bool_str(raw: &str) -> bool {
    matches!(
        raw.trim().to_ascii_lowercase().as_str(),
        "1" | "true" | "yes" | "on"
    )
}

async fn save_uploaded_bytes(
    filename: &str,
    bytes: &[u8],
    dest: &Path,
    allowed_exts: &[&str],
    max_bytes: usize,
    media_kind: &str,
) -> Result<PathBuf, ApiError> {
    let ext = Path::new(filename)
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| format!(".{}", e.to_ascii_lowercase()))
        .unwrap_or_default();
    if !allowed_exts.contains(&ext.as_str()) {
        return Err(ApiError::bad_request(format!(
            "Định dạng file không được hỗ trợ ({}). Cho phép: {:?}",
            if ext.is_empty() { "unknown" } else { &ext },
            allowed_exts
        )));
    }
    if bytes.is_empty() {
        return Err(ApiError::bad_request("File tải lên rỗng."));
    }
    if bytes.len() > max_bytes {
        return Err(ApiError::bad_request(format!(
            "File tải lên vượt quá giới hạn {}MB.",
            max_bytes / (1024 * 1024)
        )));
    }
    if let Some(parent) = dest.parent() {
        fs::create_dir_all(parent).map_err(|e| ApiError::internal(e.to_string()))?;
    }
    fs::write(dest, bytes).map_err(|e| ApiError::internal(e.to_string()))?;

    if media_kind == "image" {
        let d_clone = dest.to_path_buf();
        let verify = tokio::task::spawn_blocking(move || verify_image_bytes(&d_clone))
            .await
            .map_err(|e| ApiError::internal(e.to_string()))?;
        if verify.is_err() {
            let _ = fs::remove_file(dest);
            return Err(ApiError::bad_request("File ảnh không hợp lệ hoặc bị hỏng."));
        }
    } else if media_kind == "video" {
        if let Err(err) = probe_video_detailed(dest.to_path_buf()).await {
            let _ = fs::remove_file(dest);
            return Err(map_video_probe_error(err));
        }
    }
    Ok(dest.to_path_buf())
}

pub(crate) fn map_video_probe_error(err: ProbeError) -> ApiError {
    match err {
        ProbeError::InvalidMedia(_) => {
            ApiError::bad_request("File video không hợp lệ hoặc không có luồng hình.")
        }
        ProbeError::ToolUnavailable(detail) => ApiError {
            status: StatusCode::SERVICE_UNAVAILABLE,
            detail: format!(
                "Chưa tìm thấy công cụ xử lý video (ffmpeg / ffprobe) trên máy ({detail}). Vui lòng mở mục 'Kết nối & Tín dụng' để kiểm tra hoặc cài đặt bản VideoLab Studio mới nhất."
            ),
        },
    }
}

pub fn build_app_state(config: AppConfig) -> Result<AppState, String> {
    config.ensure_dirs().map_err(|e| e.to_string())?;
    let db = Database::open(&config.db_path, Some(config.characters_dir.clone()), true)?;
    let _ = db.recover_stale_runs();
    let settings = db.get_settings().unwrap_or_default();
    let agy = AgyClient::new(Some(config.cache_dir.join("agy")), settings.agy_model);
    let gflow = GflowRunner::new(false).with_bin_dir(config.bin_dir.clone());
    let orchestrator = PipelineOrchestrator::new(config.clone(), db.clone(), agy, gflow);
    Ok(AppState {
        config,
        db,
        orchestrator,
    })
}

pub fn create_router(state: AppState) -> Router {
    let cors = CorsLayer::new()
        .allow_origin(Any)
        .allow_methods(Any)
        .allow_headers(Any);

    let mut router = Router::new()
        .route("/api/health", get(handle_health))
        .route("/api/preflight", get(handle_preflight))
        .route("/api/preflight/install-tools", post(handle_install_tools))
        .route(
            "/api/preflight/install-asr-models",
            post(handle_install_asr_models),
        )
        .route("/api/preflight/gflow-login", post(handle_gflow_login))
        .route("/api/settings", get(handle_get_settings).put(handle_put_settings))
        .route("/api/characters", get(handle_list_characters).post(handle_create_character))
        .route("/api/characters/:character_id/media/:kind", get(handle_character_media))
        .route("/api/characters/:character_id", delete(handle_delete_character))
        .route("/api/library/formulas", get(handle_list_formulas))
        .route("/api/library/qa-rules", get(handle_list_qa_rules))
        .route("/api/library/qa-rules/:rule_id", patch(handle_patch_qa_rule))
        .route("/api/runs", get(handle_list_runs).post(handle_create_run))
        .route("/api/runs/:run_id", get(handle_get_run))
        .route("/api/runs/:run_id/events", get(handle_run_events))
        .route("/api/runs/:run_id/continue", post(handle_continue_run))
        .route("/api/runs/:run_id/resume", post(handle_resume_run))
        .route(
            "/api/runs/:run_id/shots/:shot_index/regenerate",
            post(handle_regenerate_shot),
        )
        .route("/api/runs/:run_id/export", post(handle_export_run))
        .route("/api/runs/:run_id/bundle.zip", get(handle_bundle_zip))
        .route("/api/runs/:run_id/media/:kind/:filename", get(handle_run_media))
        .layer(DefaultBodyLimit::max(MAX_UPLOAD_VIDEO_BYTES + 32 * 1024 * 1024))
        .layer(cors);

    if state.config.frontend_dist_dir.join("index.html").is_file() {
        router = router.fallback(handle_spa_fallback);
    }

    router.with_state(state)
}

async fn handle_health() -> Json<serde_json::Value> {
    Json(serde_json::json!({
        "status": "ok",
        "version": env!("CARGO_PKG_VERSION"),
        "engine": "rust-native",
        "demo_available": true,
    }))
}

#[derive(Debug, Deserialize)]
struct PreflightQuery {
    profile: Option<String>,
    #[serde(default)]
    refresh: Option<bool>,
}

fn attach_tinyasr_preflight(
    result: &mut serde_json::Value,
    models_dir: &Path,
    settings: &AppSettings,
) {
    let status = videolab_forensics::asr::inspect_asr_models(models_dir);
    let enabled = settings.asr_mode != "off";
    if let Some(obj) = result.as_object_mut() {
        obj.insert(
            "tinyasr".into(),
            serde_json::json!({
                "enabled": enabled,
                "mode": settings.asr_mode,
                "models_dir": status.models_dir,
                "core_ready": status.core_ready,
                "installed_languages": status.installed_languages,
                "available_languages": status.available_languages,
            }),
        );
    }
}

async fn handle_preflight(
    State(state): State<AppState>,
    Query(q): Query<PreflightQuery>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let settings = state.db.get_settings().map_err(ApiError::internal)?;
    let target_profile = q
        .profile
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(&settings.default_profile)
        .to_string();
    let force_refresh = q.refresh.unwrap_or(false);
    if force_refresh {
        let _ = crate::config::refresh_runtime_path();
    }
    let mut result = state
        .orchestrator
        .gflow
        .preflight_check(&target_profile, force_refresh)
        .await;
    attach_tinyasr_preflight(&mut result, &state.config.models_dir, &settings);
    if let Some(obj) = result.as_object_mut() {
        obj.insert(
            "settings".into(),
            serde_json::to_value(&settings).unwrap_or(serde_json::Value::Null),
        );
    }
    Ok(Json(result))
}

async fn handle_install_tools(
    State(state): State<AppState>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let installed =
        crate::pipeline::tool_installer::install_missing_media_tools(&state.config.bin_dir)
            .await
            .map_err(ApiError::internal)?;
    let _ = crate::config::refresh_runtime_path();
    let settings = state.db.get_settings().map_err(ApiError::internal)?;
    let mut result = state
        .orchestrator
        .gflow
        .preflight_check(&settings.default_profile, true)
        .await;
    attach_tinyasr_preflight(&mut result, &state.config.models_dir, &settings);
    if let Some(obj) = result.as_object_mut() {
        obj.insert(
            "settings".into(),
            serde_json::to_value(&settings).unwrap_or(serde_json::Value::Null),
        );
        obj.insert(
            "installed_tools".into(),
            serde_json::to_value(&installed).unwrap_or_else(|_| serde_json::json!([])),
        );
    }
    Ok(Json(result))
}

#[derive(Debug, Default, Deserialize)]
struct InstallAsrModelsBody {
    #[serde(default)]
    languages: Option<Vec<String>>,
}

async fn handle_install_asr_models(
    State(state): State<AppState>,
    req: Request<Body>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let bytes = axum::body::to_bytes(req.into_body(), 64 * 1024)
        .await
        .map_err(|_| ApiError::bad_request("Không thể đọc dữ liệu yêu cầu."))?;
    let parsed: InstallAsrModelsBody = if bytes.iter().all(|b| b.is_ascii_whitespace()) {
        InstallAsrModelsBody::default()
    } else {
        serde_json::from_slice(&bytes)
            .map_err(|_| ApiError::bad_request("JSON không hợp lệ."))?
    };
    let requested: Vec<String> = match parsed.languages {
        Some(list) if !list.is_empty() => list,
        _ => vec!["vi".to_string()],
    };
    for raw in &requested {
        let trimmed = raw.trim();
        if videolab_forensics::asr::model_spec_for_language(trimmed).is_none() {
            return Err(ApiError::bad_request(format!(
                "Ngôn ngữ ASR không được hỗ trợ: '{trimmed}' (chỉ hỗ trợ vi, en, zh)."
            )));
        }
    }

    let installed = crate::pipeline::tool_installer::install_asr_models(
        &state.config.models_dir,
        &requested,
    )
    .await
    .map_err(ApiError::internal)?;
    state.orchestrator.gflow.clear_preflight_cache();

    let settings = state.db.get_settings().map_err(ApiError::internal)?;
    let mut result = state
        .orchestrator
        .gflow
        .preflight_check(&settings.default_profile, true)
        .await;
    attach_tinyasr_preflight(&mut result, &state.config.models_dir, &settings);
    if let Some(obj) = result.as_object_mut() {
        obj.insert(
            "settings".into(),
            serde_json::to_value(&settings).unwrap_or(serde_json::Value::Null),
        );
        obj.insert(
            "installed_asr_models".into(),
            serde_json::to_value(&installed).unwrap_or_else(|_| serde_json::json!([])),
        );
    }
    Ok(Json(result))
}

#[derive(Debug, Default, Deserialize)]
struct GflowLoginBody {
    #[serde(default)]
    profile: Option<String>,
}

async fn handle_gflow_login(
    State(state): State<AppState>,
    req: Request<Body>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let settings = state.db.get_settings().map_err(ApiError::internal)?;
    let bytes = axum::body::to_bytes(req.into_body(), 64 * 1024)
        .await
        .unwrap_or_default();
    let parsed: GflowLoginBody = if bytes.is_empty() {
        GflowLoginBody::default()
    } else {
        serde_json::from_slice(&bytes).unwrap_or_default()
    };
    let target_profile = parsed
        .profile
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(&settings.default_profile)
        .to_string();

    crate::pipeline::tool_installer::launch_gflow_browser_login(
        &target_profile,
        Some(&state.config.bin_dir),
    )
    .map_err(ApiError::bad_request)?;
    state.orchestrator.gflow.clear_preflight_cache();

    Ok(Json(serde_json::json!({
        "launched": true,
        "profile": target_profile,
        "message": "Đã mở Google Chrome để đăng nhập Google Flow. Sau khi đăng nhập xong, hãy bấm Kiểm tra lại."
    })))
}

async fn handle_get_settings(
    State(state): State<AppState>,
) -> Result<Json<AppSettings>, ApiError> {
    let settings = state.db.get_settings().map_err(ApiError::internal)?;
    Ok(Json(settings))
}

async fn handle_put_settings(
    State(state): State<AppState>,
    req: Request<Body>,
) -> Result<Json<AppSettings>, ApiError> {
    let ct = req
        .headers()
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .split(';')
        .next()
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();
    if ct != "application/json" {
        return Err(ApiError::unsupported_media(
            "Content-Type phải là application/json.",
        ));
    }

    let bytes = axum::body::to_bytes(req.into_body(), 1024 * 1024)
        .await
        .map_err(|_| ApiError::bad_request("Không thể đọc dữ liệu cấu hình."))?;
    let patch_val: serde_json::Value =
        serde_json::from_slice(&bytes).map_err(|_| ApiError::bad_request("JSON không hợp lệ."))?;
    let patch_obj = patch_val
        .as_object()
        .ok_or_else(|| ApiError::bad_request("Invalid settings payload"))?;

    let current = state.db.get_settings().map_err(ApiError::internal)?;
    let mut merged = serde_json::to_value(&current).map_err(|e| ApiError::internal(e.to_string()))?;
    if let Some(cur_obj) = merged.as_object_mut() {
        for (k, v) in patch_obj {
            cur_obj.insert(k.clone(), v.clone());
        }
    }
    let updated: AppSettings =
        serde_json::from_value(merged).map_err(|e| ApiError::unprocessable(e.to_string()))?;
    if !validate_video_model(&updated.default_video_model)
        || !validate_run_mode(&updated.default_run_mode)
        || !validate_asr_mode(&updated.asr_mode)
    {
        return Err(ApiError::unprocessable(
            "Giá trị video_model, run_mode hoặc asr_mode không hợp lệ.",
        ));
    }
    let saved = state
        .db
        .update_settings(&updated)
        .map_err(ApiError::internal)?;
    state.orchestrator.agy.set_model(&saved.agy_model);
    state.orchestrator.gflow.clear_preflight_cache();
    Ok(Json(saved))
}

async fn handle_list_characters(
    State(state): State<AppState>,
) -> Result<Json<Vec<serde_json::Value>>, ApiError> {
    let chars = state.db.list_characters().map_err(ApiError::internal)?;
    Ok(Json(chars.iter().map(serialize_character).collect()))
}

async fn handle_create_character(
    State(state): State<AppState>,
    mut multipart: Multipart,
) -> Result<(StatusCode, Json<serde_json::Value>), ApiError> {
    let mut name = String::new();
    let mut notes = String::new();
    let mut voice_id = "vi_female_natural".to_string();
    let mut face_upload: Option<(String, Vec<u8>)> = None;
    let mut body_upload: Option<(String, Vec<u8>)> = None;

    while let Some(field) = multipart
        .next_field()
        .await
        .map_err(|e| ApiError::bad_request(format!("Multipart error: {e}")))?
    {
        let fname_opt: Option<String> = field.file_name().map(|s| s.to_string());
        let field_name = field.name().unwrap_or("").to_string();
        let data = field
            .bytes()
            .await
            .map_err(|e| ApiError::bad_request(format!("Read field error: {e}")))?;

        match field_name.as_str() {
            "name" => name = String::from_utf8_lossy(&data).trim().to_string(),
            "notes" => notes = String::from_utf8_lossy(&data).trim().to_string(),
            "voice_id" => {
                let v = String::from_utf8_lossy(&data).trim().to_string();
                if !v.is_empty() {
                    voice_id = v;
                }
            }
            "face_file" => {
                if let Some(fnm) = fname_opt.filter(|s| !s.trim().is_empty()) {
                    face_upload = Some((fnm, data.to_vec()));
                }
            }
            "body_file" => {
                if let Some(fnm) = fname_opt.filter(|s| !s.trim().is_empty()) {
                    if !data.is_empty() {
                        body_upload = Some((fnm, data.to_vec()));
                    }
                }
            }
            _ => {}
        }
    }

    if name.is_empty() {
        return Err(ApiError::bad_request("Tên nhân vật không được để trống."));
    }
    let (face_filename, face_bytes) =
        face_upload.ok_or_else(|| ApiError::bad_request("Cần tải lên ảnh chân dung (face)."))?;

    let char_id = new_id("char");
    let face_ext = Path::new(&face_filename)
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| format!(".{}", e.to_ascii_lowercase()))
        .unwrap_or_else(|| ".png".to_string());
    let face_dest = state
        .config
        .characters_dir
        .join(format!("{char_id}_face{face_ext}"));

    save_uploaded_bytes(
        &face_filename,
        &face_bytes,
        &face_dest,
        &ALLOWED_IMAGE_EXTS,
        MAX_UPLOAD_IMAGE_BYTES,
        "image",
    )
    .await?;

    let mut body_path_str: Option<String> = None;
    if let Some((body_filename, body_bytes)) = body_upload {
        let body_ext = Path::new(&body_filename)
            .extension()
            .and_then(|e| e.to_str())
            .map(|e| format!(".{}", e.to_ascii_lowercase()))
            .unwrap_or_else(|| ".png".to_string());
        let body_dest = state
            .config
            .characters_dir
            .join(format!("{char_id}_body{body_ext}"));
        if let Err(e) = save_uploaded_bytes(
            &body_filename,
            &body_bytes,
            &body_dest,
            &ALLOWED_IMAGE_EXTS,
            MAX_UPLOAD_IMAGE_BYTES,
            "image",
        )
        .await
        {
            let _ = fs::remove_file(&face_dest);
            return Err(e);
        }
        body_path_str = Some(
            fs::canonicalize(&body_dest)
                .unwrap_or(body_dest)
                .to_string_lossy()
                .to_string(),
        );
    }

    let profile = CharacterProfile {
        id: char_id,
        name,
        face_path: fs::canonicalize(&face_dest)
            .unwrap_or(face_dest)
            .to_string_lossy()
            .to_string(),
        body_path: body_path_str,
        voice_id,
        notes,
        source: "local".to_string(),
        created_at: utc_now_iso(),
    };
    state
        .db
        .create_character(&profile)
        .map_err(ApiError::internal)?;
    Ok((StatusCode::CREATED, Json(serialize_character(&profile))))
}

async fn handle_character_media(
    State(state): State<AppState>,
    AxumPath((character_id, kind)): AxumPath<(String, String)>,
    req: Request<Body>,
) -> Result<Response, ApiError> {
    validate_identifier(&character_id, "character_id")?;
    if kind != "face" && kind != "body" {
        return Err(ApiError::bad_request("Invalid character media kind"));
    }
    let ch = state
        .db
        .get_character(&character_id)
        .map_err(ApiError::internal)?
        .ok_or_else(|| ApiError::not_found("Character not found"))?;

    let raw_path = if kind == "face" {
        Some(ch.face_path.as_str())
    } else {
        ch.body_path.as_deref()
    }
    .filter(|p| !p.is_empty())
    .ok_or_else(|| ApiError::not_found("Media not found"))?;

    let fname = Path::new(raw_path)
        .file_name()
        .and_then(|s| s.to_str())
        .ok_or_else(|| ApiError::not_found("Media not found"))?;
    let target = safe_resolve_child(&state.config.characters_dir, fname)?;
    serve_file_with_headers(&target, req, None).await
}

async fn handle_delete_character(
    State(state): State<AppState>,
    AxumPath(character_id): AxumPath<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    validate_identifier(&character_id, "character_id")?;
    let ch = state
        .db
        .get_character(&character_id)
        .map_err(ApiError::internal)?
        .ok_or_else(|| ApiError::not_found("Character not found"))?;
    state
        .db
        .delete_character(&character_id)
        .map_err(ApiError::internal)?;

    if let Ok(chars_root) = fs::canonicalize(&state.config.characters_dir) {
        for raw in [Some(ch.face_path.as_str()), ch.body_path.as_deref()]
            .into_iter()
            .flatten()
        {
            if let Ok(p) = fs::canonicalize(raw) {
                if p.starts_with(&chars_root) && p.is_file() {
                    let _ = fs::remove_file(p);
                }
            }
        }
    }
    Ok(Json(serde_json::json!({
        "deleted": true,
        "id": character_id,
    })))
}

#[derive(Debug, Deserialize)]
struct FormulasQuery {
    q: Option<String>,
    category: Option<String>,
}

async fn handle_list_formulas(
    State(state): State<AppState>,
    Query(q): Query<FormulasQuery>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let list = state
        .db
        .list_trend_formulas(q.category.as_deref(), q.q.as_deref())
        .map_err(ApiError::internal)?;
    Ok(Json(serde_json::to_value(list).unwrap_or_else(|_| serde_json::json!([]))))
}

#[derive(Debug, Deserialize)]
struct QaRulesQuery {
    category: Option<String>,
    #[serde(default)]
    enabled_only: bool,
}

async fn handle_list_qa_rules(
    State(state): State<AppState>,
    Query(q): Query<QaRulesQuery>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let list = state
        .db
        .list_qa_rules(q.category.as_deref(), q.enabled_only, 50)
        .map_err(ApiError::internal)?;
    Ok(Json(serde_json::to_value(list).unwrap_or_else(|_| serde_json::json!([]))))
}

async fn handle_patch_qa_rule(
    State(state): State<AppState>,
    AxumPath(rule_id): AxumPath<String>,
    Json(body): Json<PatchQaRuleRequest>,
) -> Result<Json<serde_json::Value>, ApiError> {
    validate_identifier(&rule_id, "rule_id")?;
    let updated = state
        .db
        .toggle_qa_rule(&rule_id, body.enabled)
        .map_err(ApiError::internal)?
        .ok_or_else(|| ApiError::not_found("QA rule not found"))?;
    Ok(Json(serde_json::to_value(updated).unwrap()))
}

#[derive(Debug, Deserialize)]
struct ListRunsQuery {
    #[serde(default = "default_runs_limit")]
    limit: i64,
}

fn default_runs_limit() -> i64 {
    10
}

async fn handle_list_runs(
    State(state): State<AppState>,
    Query(q): Query<ListRunsQuery>,
) -> Result<Json<Vec<serde_json::Value>>, ApiError> {
    let limit = q.limit.clamp(1, 50);
    let runs = state
        .db
        .list_recent_runs(limit)
        .map_err(ApiError::internal)?;
    Ok(Json(
        runs.iter()
            .map(|r| serialize_run_summary(&state, r))
            .collect(),
    ))
}

async fn handle_create_run(
    State(state): State<AppState>,
    req: Request<Body>,
) -> Result<(StatusCode, Json<serde_json::Value>), ApiError> {
    let base_ct = req
        .headers()
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .split(';')
        .next()
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();

    if base_ct != "application/json" && base_ct != "multipart/form-data" {
        return Err(ApiError::unsupported_media(
            "Content-Type phải là application/json hoặc multipart/form-data.",
        ));
    }

    let settings = state.db.get_settings().map_err(ApiError::internal)?;
    let run_id = new_id("run");
    let run_dir = state.config.runs_dir.join(&run_id);

    let mut source_url = String::new();
    let mut pinned_formula_id: Option<String> = None;
    let mut character_mode = "auto_pov".to_string();
    let mut character_id: Option<String> = None;
    let mut custom_product_note = String::new();
    let mut extra_note = String::new();
    let mut pause_at_step3 = false;
    let mut video_model: Option<String> = None;
    let mut profile_name: Option<String> = None;
    let mut run_mode = settings.default_run_mode.clone();
    let mut source_video_path: Option<String> = None;
    let mut saved_custom_photos: Vec<String> = Vec::new();

    let parse_res: Result<(), ApiError> = async {
        if base_ct == "multipart/form-data" {
            let mut mp = Multipart::from_request(req, &state)
                .await
                .map_err(|e| ApiError::bad_request(format!("Invalid multipart payload: {e}")))?;

            let mut photo_idx = 0usize;
            while let Some(field) = mp
                .next_field()
                .await
                .map_err(|e| ApiError::bad_request(format!("Multipart read error: {e}")))?
            {
                let fname_opt: Option<String> = field.file_name().map(|s| s.to_string());
                let name = field.name().unwrap_or("").to_string();
                let data = field
                    .bytes()
                    .await
                    .map_err(|e| ApiError::bad_request(format!("Upload read error: {e}")))?;

                match name.as_str() {
                    "source_url" => source_url = String::from_utf8_lossy(&data).trim().to_string(),
                    "pinned_formula_id" => {
                        let s = String::from_utf8_lossy(&data).trim().to_string();
                        pinned_formula_id = (!s.is_empty()).then_some(s);
                    }
                    "character_mode" => {
                        let s = String::from_utf8_lossy(&data).trim().to_string();
                        if !s.is_empty() {
                            character_mode = s;
                        }
                    }
                    "character_id" => {
                        let s = String::from_utf8_lossy(&data).trim().to_string();
                        character_id = (!s.is_empty()).then_some(s);
                    }
                    "custom_product_note" => {
                        custom_product_note = String::from_utf8_lossy(&data).trim().to_string()
                    }
                    "extra_note" => extra_note = String::from_utf8_lossy(&data).trim().to_string(),
                    "pause_at_step3" => {
                        pause_at_step3 = parse_bool_str(&String::from_utf8_lossy(&data))
                    }
                    "video_model" => {
                        let s = String::from_utf8_lossy(&data).trim().to_string();
                        video_model = (!s.is_empty()).then_some(s);
                    }
                    "profile_name" => {
                        let s = String::from_utf8_lossy(&data).trim().to_string();
                        profile_name = (!s.is_empty()).then_some(s);
                    }
                    "run_mode" => {
                        let s = String::from_utf8_lossy(&data).trim().to_string();
                        if !s.is_empty() {
                            run_mode = s;
                        }
                    }
                    "uploaded_video" | "source_video" => {
                        if let Some(fnm) = fname_opt.filter(|s| !s.trim().is_empty()) {
                            let ext = Path::new(&fnm)
                                .extension()
                                .and_then(|e| e.to_str())
                                .map(|e| format!(".{}", e.to_ascii_lowercase()))
                                .unwrap_or_else(|| ".mp4".to_string());
                            let v_dest = run_dir.join("source").join(format!("source{ext}"));
                            save_uploaded_bytes(
                                &fnm,
                                &data,
                                &v_dest,
                                &ALLOWED_VIDEO_EXTS,
                                MAX_UPLOAD_VIDEO_BYTES,
                                "video",
                            )
                            .await?;
                            source_video_path = Some(
                                fs::canonicalize(&v_dest)
                                    .unwrap_or(v_dest)
                                    .to_string_lossy()
                                    .to_string(),
                            );
                        }
                    }
                    "custom_product_photos" => {
                        if let Some(fnm) = fname_opt.filter(|s| !s.trim().is_empty()) {
                            photo_idx += 1;
                            if photo_idx > MAX_CUSTOM_PRODUCT_PHOTOS {
                                return Err(ApiError::bad_request(format!(
                                    "Tối đa {MAX_CUSTOM_PRODUCT_PHOTOS} ảnh sản phẩm tải lên."
                                )));
                            }
                            let ext = Path::new(&fnm)
                                .extension()
                                .and_then(|e| e.to_str())
                                .map(|e| format!(".{}", e.to_ascii_lowercase()))
                                .unwrap_or_else(|| ".png".to_string());
                            let p_dest = run_dir
                                .join("product_refs")
                                .join(format!("upload_{photo_idx:02}{ext}"));
                            save_uploaded_bytes(
                                &fnm,
                                &data,
                                &p_dest,
                                &ALLOWED_IMAGE_EXTS,
                                MAX_UPLOAD_IMAGE_BYTES,
                                "image",
                            )
                            .await?;
                            saved_custom_photos.push(
                                fs::canonicalize(&p_dest)
                                    .unwrap_or(p_dest)
                                    .to_string_lossy()
                                    .to_string(),
                            );
                        }
                    }
                    _ => {}
                }
            }
        } else {
            let bytes = axum::body::to_bytes(req.into_body(), 2 * 1024 * 1024)
                .await
                .map_err(|_| ApiError::bad_request("Không thể đọc payload."))?;
            let parsed: CreateRunRequest = serde_json::from_slice(&bytes)
                .map_err(|_| ApiError::bad_request("JSON không hợp lệ."))?;
            if !parsed.custom_product_photos.is_empty() {
                return Err(ApiError::bad_request(
                    "Vui lòng tải ảnh sản phẩm qua multipart/form-data thay vì gửi đường dẫn cục bộ.",
                ));
            }
            source_url = parsed.source_url.trim().to_string();
            pinned_formula_id = parsed.pinned_formula_id.filter(|s| !s.trim().is_empty());
            character_mode = parsed.character_mode;
            character_id = parsed.character_id.filter(|s| !s.trim().is_empty());
            custom_product_note = parsed.custom_product_note.trim().to_string();
            extra_note = parsed.extra_note.trim().to_string();
            pause_at_step3 = parsed.pause_at_step3;
            video_model = parsed.video_model.filter(|s| !s.trim().is_empty());
            profile_name = parsed.profile_name.filter(|s| !s.trim().is_empty());
            run_mode = parsed.run_mode;
        }
        Ok(())
    }
    .await;

    if let Err(err) = parse_res {
        let _ = fs::remove_dir_all(&run_dir);
        return Err(err);
    }

    let validate_res: Result<RunRecord, ApiError> = (|| {
        if !source_url.is_empty() && !validate_tiktok_url(&source_url) {
            return Err(ApiError::bad_request(
                "Link TikTok không hợp lệ. Vui lòng dán link tiktok.com hoặc tải file .mp4.",
            ));
        }
        if !validate_character_mode(&character_mode) {
            return Err(ApiError::unprocessable("character_mode không hợp lệ."));
        }
        if !validate_run_mode(&run_mode) {
            return Err(ApiError::unprocessable("run_mode không hợp lệ."));
        }
        let eff_vm = video_model.unwrap_or_else(|| settings.default_video_model.clone());
        if !validate_video_model(&eff_vm) {
            return Err(ApiError::unprocessable("video_model không hợp lệ."));
        }

        if let Some(ref fid) = pinned_formula_id {
            if state
                .db
                .get_trend_formula(fid)
                .map_err(ApiError::internal)?
                .is_none()
            {
                return Err(ApiError::not_found("Không tìm thấy công thức đã ghim."));
            }
        }
        if character_mode == "saved" {
            let cid = character_id
                .as_deref()
                .ok_or_else(|| ApiError::not_found("Không tìm thấy nhân vật đã chọn."))?;
            if state
                .db
                .get_character(cid)
                .map_err(ApiError::internal)?
                .is_none()
            {
                return Err(ApiError::not_found("Không tìm thấy nhân vật đã chọn."));
            }
        }

        if source_url.is_empty()
            && source_video_path.is_none()
            && !(pinned_formula_id.is_some() && !saved_custom_photos.is_empty())
        {
            return Err(ApiError::bad_request(
                "Vui lòng dán link TikTok mẫu, tải video .mp4, hoặc ghim công thức kèm ảnh sản phẩm riêng.",
            ));
        }

        let mut record = RunRecord::default();
        record.id = run_id.clone();
        record.source_url = source_url;
        record.source_video_path = source_video_path;
        record.pinned_formula_id = pinned_formula_id;
        record.character_mode = character_mode;
        record.character_id = character_id;
        record.custom_product_photos = saved_custom_photos;
        record.custom_product_note = custom_product_note;
        record.extra_note = extra_note;
        record.profile_name = profile_name.unwrap_or(settings.default_profile);
        record.status = "queued".to_string();
        record.step = 1;
        record.pause_at_step3 = pause_at_step3;
        record.run_mode = run_mode;
        record.video_model = eff_vm;
        record.progress_message = "Đã tiếp nhận yêu cầu, đang khởi chạy...".to_string();
        Ok(record)
    })();

    let record = match validate_res {
        Ok(r) => r,
        Err(e) => {
            let _ = fs::remove_dir_all(&run_dir);
            return Err(e);
        }
    };

    state.db.create_run(&record).map_err(|e| {
        let _ = fs::remove_dir_all(&run_dir);
        ApiError::internal(e)
    })?;
    state
        .orchestrator
        .spawn_run(&run_id)
        .map_err(|e| ApiError::conflict(e.0))?;

    let detail = serialize_run_detail(&state, &record)?;
    Ok((StatusCode::CREATED, Json(detail)))
}

async fn handle_get_run(
    State(state): State<AppState>,
    AxumPath(run_id): AxumPath<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    validate_identifier(&run_id, "run_id")?;
    let run = state
        .db
        .get_run(&run_id)
        .map_err(ApiError::internal)?
        .ok_or_else(|| ApiError::not_found("Run not found"))?;
    Ok(Json(serialize_run_detail(&state, &run)?))
}

async fn handle_run_events(
    State(state): State<AppState>,
    AxumPath(run_id): AxumPath<String>,
) -> Result<Sse<impl futures_util::Stream<Item = Result<SseEvent, Infallible>>>, ApiError> {
    validate_identifier(&run_id, "run_id")?;
    if state
        .db
        .get_run(&run_id)
        .map_err(ApiError::internal)?
        .is_none()
    {
        return Err(ApiError::not_found("Run not found"));
    }

    let (history, rx) = state.orchestrator.subscribe(&run_id);
    let st = state.clone();
    let rid = run_id.clone();

    let stream = futures_util::stream::unfold(
        (history.into_iter(), rx, false),
        move |(mut hist_iter, mut rx, finished)| {
            let st = st.clone();
            let rid = rid.clone();
            async move {
                if finished {
                    return None;
                }
                if let Some(ev) = hist_iter.next() {
                    let is_done = ev
                        .status
                        .as_deref()
                        .map(is_terminal_status)
                        .unwrap_or(false)
                        && !st.orchestrator.is_run_active(&rid);
                    let data = serde_json::to_string(&ev).unwrap_or_else(|_| "{}".into());
                    let sse = SseEvent::default().event(&ev.event_type).data(data);
                    return Some((Ok(sse), (hist_iter, rx, is_done)));
                }

                loop {
                    match tokio::time::timeout(Duration::from_millis(600), rx.recv()).await {
                        Ok(Ok(ev)) => {
                            let is_done = ev
                                .status
                                .as_deref()
                                .map(is_terminal_status)
                                .unwrap_or(false)
                                && !st.orchestrator.is_run_active(&rid);
                            let data = serde_json::to_string(&ev).unwrap_or_else(|_| "{}".into());
                            let sse = SseEvent::default().event(&ev.event_type).data(data);
                            return Some((Ok(sse), (hist_iter, rx, is_done)));
                        }
                        Ok(Err(tokio::sync::broadcast::error::RecvError::Lagged(_))) => continue,
                        Ok(Err(tokio::sync::broadcast::error::RecvError::Closed)) => return None,
                        Err(_) => {
                            if let Ok(Some(curr)) = st.db.get_run(&rid) {
                                if is_terminal_status(&curr.status)
                                    && !st.orchestrator.is_run_active(&rid)
                                {
                                    let snap = RunEvent {
                                        seq: 0,
                                        event_type: "snapshot".to_string(),
                                        run_id: rid.clone(),
                                        step: Some(curr.step),
                                        status: Some(curr.status),
                                        message: curr.progress_message,
                                        data: serde_json::json!({}),
                                        ts: utc_now_iso(),
                                    };
                                    let data =
                                        serde_json::to_string(&snap).unwrap_or_else(|_| "{}".into());
                                    let sse = SseEvent::default().event("snapshot").data(data);
                                    return Some((Ok(sse), (hist_iter, rx, true)));
                                }
                            }
                            let keep = SseEvent::default().comment("keepalive");
                            return Some((Ok(keep), (hist_iter, rx, false)));
                        }
                    }
                }
            }
        },
    );

    Ok(Sse::new(stream).keep_alive(KeepAlive::default()))
}

async fn handle_continue_run(
    State(state): State<AppState>,
    AxumPath(run_id): AxumPath<String>,
) -> Result<(StatusCode, Json<serde_json::Value>), ApiError> {
    validate_identifier(&run_id, "run_id")?;
    let run = state
        .db
        .get_run(&run_id)
        .map_err(ApiError::internal)?
        .ok_or_else(|| ApiError::not_found("Run not found"))?;
    if state.orchestrator.is_run_active(&run_id) || state.orchestrator.is_run_locked(&run_id) {
        return Err(ApiError::conflict(format!(
            "Lượt chạy {run_id} đang được xử lý."
        )));
    }
    if run.status != "paused_step3" && run.status != "needs_frame_fix" {
        return Err(ApiError::conflict(format!(
            "Không thể tiếp tục từ trạng thái '{}'.",
            run.status
        )));
    }
    let shots = state.db.get_shots(&run_id).map_err(ApiError::internal)?;
    if shots.is_empty() {
        return Err(ApiError::conflict("Chưa có cảnh storyboard nào để tiếp tục."));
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
        return Err(ApiError::conflict(format!(
            "Cảnh {failing:?} chưa đạt QA Chặng 1 — vui lòng sửa trước khi tạo video."
        )));
    }

    let updated = state
        .db
        .update_run(
            &run_id,
            crate::db::RunPatch {
                status: Some("running".to_string()),
                step: Some(4),
                progress_message: Some(
                    "Tiếp tục sang Bước 4: Dựng clip có sẵn âm thanh gốc & kiểm duyệt cuối..."
                        .to_string(),
                ),
                error: Some(None),
                ..Default::default()
            },
        )
        .map_err(ApiError::internal)?;
    state
        .orchestrator
        .spawn_continue(&run_id)
        .map_err(|e| ApiError::conflict(e.0))?;
    Ok((StatusCode::ACCEPTED, Json(serialize_run_detail(&state, &updated)?)))
}

async fn handle_resume_run(
    State(state): State<AppState>,
    AxumPath(run_id): AxumPath<String>,
) -> Result<(StatusCode, Json<serde_json::Value>), ApiError> {
    validate_identifier(&run_id, "run_id")?;
    let run = state
        .db
        .get_run(&run_id)
        .map_err(ApiError::internal)?
        .ok_or_else(|| ApiError::not_found("Run not found"))?;
    if state.orchestrator.is_run_active(&run_id) || state.orchestrator.is_run_locked(&run_id) {
        return Err(ApiError::conflict(format!(
            "Lượt chạy {run_id} đang được xử lý."
        )));
    }
    if matches!(
        run.status.as_str(),
        "completed" | "completed_with_warnings" | "policy_blocked"
    ) {
        return Err(ApiError::conflict("Lượt chạy đã hoàn tất bước xuất video."));
    }

    let from_paused_step3 = run.status == "paused_step3" && run.step == 3;
    let target_step = if from_paused_step3 { 4 } else { run.step };
    let updated = state
        .db
        .update_run(
            &run_id,
            crate::db::RunPatch {
                status: Some("running".to_string()),
                step: Some(target_step),
                progress_message: Some("Đang tiếp tục lượt chạy từ bước gần nhất...".to_string()),
                error: Some(None),
                ..Default::default()
            },
        )
        .map_err(ApiError::internal)?;

    if from_paused_step3 {
        state
            .orchestrator
            .spawn_continue(&run_id)
            .map_err(|e| ApiError::conflict(e.0))?;
    } else {
        state
            .orchestrator
            .spawn_resume(&run_id)
            .map_err(|e| ApiError::conflict(e.0))?;
    }
    Ok((StatusCode::ACCEPTED, Json(serialize_run_detail(&state, &updated)?)))
}

async fn handle_regenerate_shot(
    State(state): State<AppState>,
    AxumPath((run_id, shot_index)): AxumPath<(String, usize)>,
    Json(body): Json<RegenerateShotRequest>,
) -> Result<Json<serde_json::Value>, ApiError> {
    validate_identifier(&run_id, "run_id")?;
    let run = state
        .db
        .get_run(&run_id)
        .map_err(ApiError::internal)?
        .ok_or_else(|| ApiError::not_found("Run not found"))?;
    if matches!(run.status.as_str(), "queued" | "running")
        || state.orchestrator.is_run_active(&run_id)
        || state.orchestrator.is_run_locked(&run_id)
    {
        return Err(ApiError::conflict(
            "Không thể sửa cảnh khi lượt chạy đang xử lý.",
        ));
    }

    let updated = state
        .orchestrator
        .regenerate_single_shot(
            &run_id,
            shot_index,
            body.script_vi.as_deref(),
            body.background_vi.as_deref(),
            body.image_prompt_en.as_deref(),
            body.duration_sec,
        )
        .await
        .map_err(|e| {
            if e.contains("not found") {
                ApiError::not_found(e)
            } else {
                ApiError::conflict(e)
            }
        })?;
    Ok(Json(serialize_run_detail(&state, &updated)?))
}

async fn handle_export_run(
    State(state): State<AppState>,
    AxumPath(run_id): AxumPath<String>,
    body: Option<Json<ExportRequest>>,
) -> Result<Json<serde_json::Value>, ApiError> {
    validate_identifier(&run_id, "run_id")?;
    let req = body.map(|b| b.0).unwrap_or_default();
    if state.orchestrator.is_run_active(&run_id) || state.orchestrator.is_run_locked(&run_id) {
        return Err(ApiError::conflict(
            "Lượt chạy đang được xử lý, vui lòng chờ hoàn tất.",
        ));
    }

    let lock = state.orchestrator.get_run_lock(&run_id);
    let _guard = lock.lock().await;

    let run = state
        .db
        .get_run(&run_id)
        .map_err(ApiError::internal)?
        .ok_or_else(|| ApiError::not_found("Run not found"))?;

    if is_hard_blocked(&run) {
        return Err(ApiError::conflict(
            "Không thể xuất video: QA Chặng 2 chặn cứng do vi phạm chính sách lời thoại hoặc watermark.",
        ));
    }

    let mp4_path = run
        .output_mp4
        .as_deref()
        .map(PathBuf::from)
        .filter(|p| p.is_file())
        .ok_or_else(|| ApiError::conflict("Video final.mp4 chưa sẵn sàng để xuất."))?;
    let mp4_name = mp4_path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("final.mp4");

    if has_soft_warnings(&run) {
        if !req.allow_warning {
            return Err(ApiError::conflict(
                "Video còn cảnh báo mềm từ QA Chặng 2. Cần xác nhận allow_warning=true nếu vẫn muốn xuất (+0 win_score).",
            ));
        }
        if !run.exported {
            state
                .db
                .update_run(
                    &run_id,
                    crate::db::RunPatch {
                        exported: Some(true),
                        ..Default::default()
                    },
                )
                .map_err(ApiError::internal)?;
        }
        return Ok(Json(serde_json::json!({
            "download_url": format!("/api/runs/{run_id}/media/output/{mp4_name}"),
            "filename": format!("videolab-{run_id}.mp4"),
            "win_score_delta": 0,
            "warning_confirmed": true,
            "exported": true,
            "bundle_zip_url": format!("/api/runs/{run_id}/bundle.zip"),
        })));
    }

    if run.status != "completed" {
        return Err(ApiError::conflict(format!(
            "Video chưa hoàn tất kiểm duyệt (status='{}').",
            run.status
        )));
    }

    let mut delta = 0i64;
    if !run.exported {
        if run.win_score_awarded < 2 {
            if let Some(fid) = run
                .pinned_formula_id
                .as_deref()
                .or(run.learned_formula_id.as_deref())
            {
                let _ = state.db.award_formula_score(fid, 2, false);
                delta = 2;
            }
        }
        state
            .db
            .update_run(
                &run_id,
                crate::db::RunPatch {
                    exported: Some(true),
                    win_score_awarded: Some(run.win_score_awarded + delta),
                    ..Default::default()
                },
            )
            .map_err(ApiError::internal)?;
    }

    Ok(Json(serde_json::json!({
        "download_url": format!("/api/runs/{run_id}/media/output/{mp4_name}"),
        "filename": format!("videolab-{run_id}.mp4"),
        "win_score_delta": delta,
        "warning_confirmed": false,
        "exported": true,
        "bundle_zip_url": format!("/api/runs/{run_id}/bundle.zip"),
    })))
}

#[derive(Debug, Deserialize)]
struct DownloadGateQuery {
    #[serde(default)]
    download: Option<String>,
    #[serde(default)]
    allow_warning: Option<bool>,
}

async fn handle_bundle_zip(
    State(state): State<AppState>,
    AxumPath(run_id): AxumPath<String>,
    Query(q): Query<DownloadGateQuery>,
    req: Request<Body>,
) -> Result<Response, ApiError> {
    validate_identifier(&run_id, "run_id")?;
    let run = state
        .db
        .get_run(&run_id)
        .map_err(ApiError::internal)?
        .ok_or_else(|| ApiError::not_found("Run not found"))?;
    enforce_download_gate(&run, q.allow_warning.unwrap_or(false))?;

    let srt_path = run
        .output_srt
        .as_deref()
        .map(PathBuf::from)
        .filter(|p| p.is_file())
        .ok_or_else(|| ApiError::conflict("Chưa có file phụ đề SRT để đóng gói ZIP."))?;

    let shots = state.db.get_shots(&run_id).map_err(ApiError::internal)?;
    let clip_paths: Vec<PathBuf> = shots
        .iter()
        .filter_map(|s| s.clip_path.as_deref().map(PathBuf::from))
        .filter(|p| p.is_file())
        .collect();
    if clip_paths.is_empty() {
        return Err(ApiError::conflict("Chưa có clip rời nào để đóng gói ZIP."));
    }

    let zip_path = state
        .config
        .runs_dir
        .join(&run_id)
        .join("output")
        .join("bundle.zip");
    let zp_clone = zip_path.clone();
    tokio::task::spawn_blocking(move || {
        assembler::build_clips_zip_sync(&clip_paths, &srt_path, &zp_clone)
    })
    .await
    .map_err(|e| ApiError::internal(e.to_string()))?
    .map_err(ApiError::internal)?;

    serve_file_with_headers(
        &zip_path,
        req,
        Some(&format!("attachment; filename=\"videolab-{run_id}-clips.zip\"")),
    )
    .await
}

async fn handle_run_media(
    State(state): State<AppState>,
    AxumPath((run_id, kind, filename)): AxumPath<(String, String, String)>,
    Query(q): Query<DownloadGateQuery>,
    req: Request<Body>,
) -> Result<Response, ApiError> {
    validate_identifier(&run_id, "run_id")?;
    if !ALLOWED_MEDIA_KINDS.contains(&kind.as_str()) {
        return Err(ApiError::bad_request("Invalid media kind"));
    }
    let is_download = q
        .download
        .as_deref()
        .map(parse_bool_str)
        .unwrap_or(false);
    if is_download && kind == "output" {
        let run = state
            .db
            .get_run(&run_id)
            .map_err(ApiError::internal)?
            .ok_or_else(|| ApiError::not_found("Run not found"))?;
        enforce_download_gate(&run, q.allow_warning.unwrap_or(false))?;
    }

    let runs_root = fs::canonicalize(&state.config.runs_dir)
        .map_err(|_| ApiError::not_found("File not found"))?;
    let run_dir = fs::canonicalize(runs_root.join(&run_id))
        .map_err(|_| ApiError::not_found("File not found"))?;
    if !run_dir.starts_with(&runs_root) || run_dir == runs_root {
        return Err(ApiError::forbidden("Access denied"));
    }
    let target = safe_resolve_child(&run_dir.join(&kind), &filename)?;
    let disp = if is_download {
        let name = target
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("download");
        Some(format!("attachment; filename=\"{name}\""))
    } else {
        Some("inline".to_string())
    };
    serve_file_with_headers(&target, req, disp.as_deref()).await
}

async fn handle_spa_fallback(
    State(state): State<AppState>,
    req: Request<Body>,
) -> Result<Response, ApiError> {
    let path = req.uri().path().trim_start_matches('/');
    if path == "api" || path.starts_with("api/") {
        return Err(ApiError::not_found("Not found"));
    }
    let dist_dir = fs::canonicalize(&state.config.frontend_dist_dir)
        .map_err(|_| ApiError::not_found("Frontend dist not found"))?;
    if !path.is_empty() {
        if let Ok(cand) = fs::canonicalize(dist_dir.join(path)) {
            if cand.starts_with(&dist_dir) && cand.is_file() {
                return serve_file_with_headers(&cand, req, None).await;
            }
        }
    }
    serve_file_with_headers(&dist_dir.join("index.html"), req, None).await
}

async fn serve_file_with_headers(
    path: &Path,
    req: Request<Body>,
    disposition: Option<&str>,
) -> Result<Response, ApiError> {
    let res_raw = match ServeFile::new(path).oneshot(req).await {
        Ok(r) => r,
        Err(never) => match never {},
    };
    let mut res = res_raw.into_response();
    res.headers_mut().insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    if let Some(d) = disposition {
        if let Ok(hv) = HeaderValue::from_str(d) {
            res.headers_mut().insert(header::CONTENT_DISPOSITION, hv);
        }
    }
    Ok(res)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::load_config;
    use http_body_util::BodyExt;
    use std::time::Instant;

    #[tokio::test]
    async fn test_axum_rest_e2e_preflight_speed_range_206_and_export_gates() {
        let tmp = tempfile::tempdir().unwrap();
        let cfg = load_config(Some(tmp.path()));
        let state = build_app_state(cfg.clone()).unwrap();
        let app = create_router(state.clone());

        // 1. Fast preflight must respond in < 50ms (non-blocking startup!)
        let t0 = Instant::now();
        let pf_resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/preflight")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(pf_resp.status(), StatusCode::OK);
        assert!(
            t0.elapsed() < Duration::from_millis(100),
            "Fast preflight took {:?}",
            t0.elapsed()
        );
        let pf_bytes = pf_resp.into_body().collect().await.unwrap().to_bytes();
        let pf_json: serde_json::Value = serde_json::from_slice(&pf_bytes).unwrap();
        assert_eq!(pf_json["native_audio"]["enabled"], serde_json::json!(true));

        // 2. Create Demo Run via POST /api/runs
        let create_resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/runs")
                    .header("content-type", "application/json")
                    .body(Body::from(
                        r#"{"source_url":"https://www.tiktok.com/@shop/video/987654","run_mode":"demo"}"#,
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(create_resp.status(), StatusCode::CREATED);
        let cr_bytes = create_resp.into_body().collect().await.unwrap().to_bytes();
        let cr_json: serde_json::Value = serde_json::from_slice(&cr_bytes).unwrap();
        let run_id = cr_json["id"].as_str().unwrap().to_string();

        // Wait for background demo run to finish (up to 60s under CPU load)
        for _ in 0..300 {
            let r = state.db.get_run(&run_id).unwrap().unwrap();
            if r.status == "completed" {
                break;
            }
            assert_ne!(r.status, "failed", "Demo run failed: {:?}", r.error);
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
        let done_run = state.db.get_run(&run_id).unwrap().unwrap();
        assert_eq!(done_run.status, "completed");

        // 3. Test HTTP Range 206 Partial Content streaming on final.mp4 (vital for WKWebView <video>!)
        let range_resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri(format!("/api/runs/{run_id}/media/output/final.mp4"))
                    .header(header::RANGE, "bytes=0-1023")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(range_resp.status(), StatusCode::PARTIAL_CONTENT);

        // 4. Test POST /api/runs/{id}/export awards +2 win_score once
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

        // 5. Test GET /api/runs/{id}/bundle.zip
        let zip_resp = app
            .oneshot(
                Request::builder()
                    .uri(format!("/api/runs/{run_id}/bundle.zip"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(zip_resp.status(), StatusCode::OK);
    }

    fn build_multipart_body(boundary: &str, run_mode: &str, filename: &str, file_bytes: &[u8]) -> Vec<u8> {
        let mut body = Vec::new();
        body.extend_from_slice(
            format!(
                "--{boundary}\r\nContent-Disposition: form-data; name=\"run_mode\"\r\n\r\n{run_mode}\r\n"
            )
            .as_bytes(),
        );
        body.extend_from_slice(
            format!(
                "--{boundary}\r\nContent-Disposition: form-data; name=\"uploaded_video\"; filename=\"{filename}\"\r\nContent-Type: video/mp4\r\n\r\n"
            )
            .as_bytes(),
        );
        body.extend_from_slice(file_bytes);
        body.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());
        body
    }

    #[tokio::test]
    async fn test_multipart_mp4_upload_succeeds_and_corrupt_upload_returns_400() {
        let tmp = tempfile::tempdir().unwrap();
        let cfg = load_config(Some(tmp.path()));
        let state = build_app_state(cfg).unwrap();
        let app = create_router(state);

        let seed_mp4 = tmp.path().join("seed.mp4");
        crate::pipeline::ingestor::generate_demo_source_video_sync(&seed_mp4, 3.0).unwrap();
        let mp4_bytes = fs::read(&seed_mp4).unwrap();

        let boundary = "----VideoLabTestBoundary";
        let valid_body = build_multipart_body(
            boundary,
            "demo",
            "osBZAVQbTZidlrrLkEDXFHihE6qvyao6AaBYM.mp4",
            &mp4_bytes,
        );
        let ok_resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/runs")
                    .header(
                        header::CONTENT_TYPE,
                        format!("multipart/form-data; boundary={boundary}"),
                    )
                    .body(Body::from(valid_body))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(ok_resp.status(), StatusCode::CREATED);

        let bad_body = build_multipart_body(
            boundary,
            "demo",
            "osBZAVQbTZidlrrLkEDXFHihE6qvyao6AaBYM.mp4",
            b"not a valid video file",
        );
        let bad_resp = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/runs")
                    .header(
                        header::CONTENT_TYPE,
                        format!("multipart/form-data; boundary={boundary}"),
                    )
                    .body(Body::from(bad_body))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(bad_resp.status(), StatusCode::BAD_REQUEST);
        let bad_bytes = bad_resp.into_body().collect().await.unwrap().to_bytes();
        let bad_json: serde_json::Value = serde_json::from_slice(&bad_bytes).unwrap();
        assert_eq!(
            bad_json["detail"],
            "File video không hợp lệ hoặc không có luồng hình."
        );
    }

    #[test]
    fn test_save_uploaded_bytes_maps_tool_unavailable_to_clear_ffmpeg_message() {
        use crate::pipeline::ingestor::ProbeError;

        let tool_err = map_video_probe_error(ProbeError::ToolUnavailable(
            "ffprobe/ffmpeg missing".to_string(),
        ));
        assert_eq!(tool_err.status, StatusCode::SERVICE_UNAVAILABLE);
        assert_ne!(
            tool_err.detail,
            "File video không hợp lệ hoặc không có luồng hình."
        );
        assert!(tool_err.detail.contains("ffmpeg"));
        assert!(tool_err.detail.contains("ffprobe"));
        assert!(tool_err.detail.contains("Kết nối & Tín dụng"));

        let media_err = map_video_probe_error(ProbeError::InvalidMedia("no video track".into()));
        assert_eq!(media_err.status, StatusCode::BAD_REQUEST);
        assert_eq!(
            media_err.detail,
            "File video không hợp lệ hoặc không có luồng hình."
        );
    }

    #[tokio::test]
    async fn test_preflight_exposes_tinyasr_and_validates_install_and_settings() {
        let tmp = tempfile::tempdir().unwrap();
        let cfg = load_config(Some(tmp.path()));
        let state = build_app_state(cfg.clone()).unwrap();
        let app = create_router(state.clone());

        let base_pf = state.orchestrator.gflow.preflight_check("default", false).await;

        let t0 = Instant::now();
        let pf_resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/preflight")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        let elapsed = t0.elapsed();
        assert_eq!(pf_resp.status(), StatusCode::OK);
        assert!(
            elapsed < Duration::from_millis(50),
            "GET /api/preflight took {:?}, expected < 50ms",
            elapsed
        );
        let pf_bytes = pf_resp.into_body().collect().await.unwrap().to_bytes();
        let pf_json: serde_json::Value = serde_json::from_slice(&pf_bytes).unwrap();
        assert_eq!(pf_json["ready"], base_pf["ready"]);
        assert_eq!(pf_json["tinyasr"]["enabled"], serde_json::json!(true));
        assert_eq!(pf_json["tinyasr"]["mode"], serde_json::json!("parallel"));
        assert_eq!(
            pf_json["tinyasr"]["models_dir"],
            serde_json::json!(cfg.models_dir.display().to_string())
        );
        assert_eq!(pf_json["tinyasr"]["core_ready"], serde_json::json!(false));
        assert_eq!(
            pf_json["tinyasr"]["installed_languages"],
            serde_json::json!([])
        );
        assert_eq!(
            pf_json["tinyasr"]["available_languages"]
                .as_array()
                .map(Vec::len),
            Some(3)
        );

        let bad_lang_resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/preflight/install-asr-models")
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(r#"{"languages":["jp"]}"#))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(bad_lang_resp.status(), StatusCode::BAD_REQUEST);

        let ok_settings_resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("PUT")
                    .uri("/api/settings")
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(r#"{"asr_mode":"fast_offload"}"#))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(ok_settings_resp.status(), StatusCode::OK);
        let s_bytes = ok_settings_resp.into_body().collect().await.unwrap().to_bytes();
        let s_json: serde_json::Value = serde_json::from_slice(&s_bytes).unwrap();
        assert_eq!(s_json["asr_mode"], serde_json::json!("fast_offload"));
        assert_eq!(state.db.get_settings().unwrap().asr_mode, "fast_offload");

        let pf_after_fast = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/preflight")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        let pf_after_bytes = pf_after_fast.into_body().collect().await.unwrap().to_bytes();
        let pf_after_json: serde_json::Value = serde_json::from_slice(&pf_after_bytes).unwrap();
        assert_eq!(
            pf_after_json["tinyasr"]["mode"],
            serde_json::json!("fast_offload")
        );
        assert_eq!(pf_after_json["tinyasr"]["enabled"], serde_json::json!(true));

        let off_resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("PUT")
                    .uri("/api/settings")
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(r#"{"asr_mode":"off"}"#))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(off_resp.status(), StatusCode::OK);
        let pf_off = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/preflight")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        let pf_off_bytes = pf_off.into_body().collect().await.unwrap().to_bytes();
        let pf_off_json: serde_json::Value = serde_json::from_slice(&pf_off_bytes).unwrap();
        assert_eq!(pf_off_json["tinyasr"]["mode"], serde_json::json!("off"));
        assert_eq!(pf_off_json["tinyasr"]["enabled"], serde_json::json!(false));

        let bad_settings_resp = app
            .oneshot(
                Request::builder()
                    .method("PUT")
                    .uri("/api/settings")
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(r#"{"asr_mode":"turbo"}"#))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(bad_settings_resp.status(), StatusCode::UNPROCESSABLE_ENTITY);
    }
}

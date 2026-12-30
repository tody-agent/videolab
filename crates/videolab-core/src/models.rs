use chrono::Utc;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use uuid::Uuid;

pub use videolab_forensics::{RemakeComparisonReport, VideoForensicsReport};

pub fn utc_now_iso() -> String {
    Utc::now().to_rfc3339()
}

pub fn new_id(prefix: &str) -> String {
    let raw = Uuid::new_v4().simple().to_string();
    format!("{prefix}_{}", &raw[..10])
}

pub const DEFAULT_VOICE_PRESET: &str = "vi_female_natural";

pub fn normalize_voice_preset(raw: &str) -> &'static str {
    let trimmed = raw.trim().to_ascii_lowercase();
    match trimmed.as_str() {
        "vi_male_natural" | "vi-vn-namminhneural" | "male" => "vi_male_natural",
        "asmr_no_voice" | "no_voice" | "silent" | "asmr" => "asmr_no_voice",
        _ => "vi_female_natural",
    }
}

fn default_true() -> bool {
    true
}

fn default_category_beauty() -> String {
    "Mỹ phẩm".to_string()
}

fn default_category_other() -> String {
    "Khác".to_string()
}

fn default_source_origin() -> String {
    "source_video".to_string()
}

fn default_pacing() -> f64 {
    4.0
}

fn default_vi_lang() -> String {
    "vi".to_string()
}

fn default_hit_count() -> i64 {
    1
}

fn default_retry_route() -> String {
    "none".to_string()
}

fn default_resolution() -> String {
    "2K".to_string()
}

fn default_pending() -> String {
    "pending".to_string()
}

fn default_voice_id() -> String {
    DEFAULT_VOICE_PRESET.to_string()
}

fn default_local_source() -> String {
    "local".to_string()
}

fn default_character_mode() -> String {
    "auto_pov".to_string()
}

fn default_profile_name() -> String {
    "default".to_string()
}

fn default_queued() -> String {
    "queued".to_string()
}

fn default_step_one() -> i64 {
    1
}

fn default_run_mode() -> String {
    "auto".to_string()
}

fn default_asr_mode() -> String {
    "parallel".to_string()
}

fn default_video_model() -> String {
    "omni-1.2".to_string()
}

fn default_profiles_vec() -> Vec<String> {
    vec!["default".to_string()]
}

fn default_bgm_volume() -> f64 {
    0.14
}

fn default_dimensions() -> HashMap<String, f64> {
    let mut m = HashMap::new();
    m.insert("height".to_string(), 0.0);
    m.insert("width".to_string(), 0.0);
    m.insert("depth".to_string(), 0.0);
    m
}

fn default_scale_anchors() -> serde_json::Value {
    serde_json::json!({
        "hand_height_ratio": 0.55,
        "prop_comparison": ""
    })
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ProductLockSpec {
    #[serde(default = "default_category_beauty")]
    pub category: String,
    #[serde(default)]
    pub product_name: String,
    #[serde(default)]
    pub reference_images: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reference_image_urls: Option<Vec<String>>,
    #[serde(default)]
    pub exact_label_text: Vec<String>,
    #[serde(default)]
    pub geometry: String,
    #[serde(default)]
    pub colors_materials: String,
    #[serde(default = "default_dimensions")]
    pub estimated_dimensions_cm: HashMap<String, f64>,
    #[serde(default = "default_scale_anchors")]
    pub scale_anchors: serde_json::Value,
    #[serde(default)]
    pub immutable_invariants: Vec<String>,
    #[serde(default = "default_source_origin")]
    pub source_origin: String,
}

impl Default for ProductLockSpec {
    fn default() -> Self {
        Self {
            category: default_category_beauty(),
            product_name: String::new(),
            reference_images: Vec::new(),
            reference_image_urls: None,
            exact_label_text: Vec::new(),
            geometry: String::new(),
            colors_materials: String::new(),
            estimated_dimensions_cm: default_dimensions(),
            scale_anchors: default_scale_anchors(),
            immutable_invariants: Vec::new(),
            source_origin: default_source_origin(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
pub struct NarrativeBeat {
    #[serde(default)]
    pub window_label: String,
    #[serde(default)]
    pub start_sec: f64,
    #[serde(default)]
    pub end_sec: f64,
    #[serde(default)]
    pub role: String,
    #[serde(default)]
    pub summary_vi: String,
    #[serde(default)]
    pub camera_note: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
pub struct LessonCard {
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub category: String,
    #[serde(default)]
    pub insight_vi: String,
    #[serde(default)]
    pub takeaway_vi: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct TrendFormula {
    #[serde(default = "default_formula_id")]
    pub id: String,
    #[serde(default)]
    pub source_url: String,
    #[serde(default = "default_category_other")]
    pub category: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub hook_pattern: String,
    #[serde(default = "default_pacing")]
    pub pacing_sec_per_cut: f64,
    #[serde(default)]
    pub beat_map: Vec<NarrativeBeat>,
    #[serde(default)]
    pub lessons: Vec<LessonCard>,
    #[serde(default)]
    pub why_it_works: String,
    #[serde(default = "default_vi_lang")]
    pub source_language: String,
    #[serde(default)]
    pub duration_sec: f64,
    #[serde(default)]
    pub win_score: i64,
    #[serde(default)]
    pub usage_count: i64,
    #[serde(default)]
    pub qa_pass_first_try_count: i64,
    #[serde(default = "utc_now_iso")]
    pub created_at: String,
    #[serde(default)]
    pub forensics: Option<VideoForensicsReport>,
}

fn default_formula_id() -> String {
    new_id("frm")
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct QaFixRule {
    #[serde(default = "default_rule_id")]
    pub id: String,
    #[serde(default = "default_category_beauty")]
    pub category: String,
    #[serde(default)]
    pub failure_type: String,
    #[serde(default)]
    pub rule_en: String,
    #[serde(default)]
    pub source_note: String,
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default = "default_hit_count")]
    pub hit_count: i64,
    #[serde(default = "utc_now_iso")]
    pub created_at: String,
}

fn default_rule_id() -> String {
    new_id("rule")
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct QaStage1Result {
    #[serde(default)]
    pub passed: bool,
    #[serde(default)]
    pub product_identity: f64,
    #[serde(default = "default_true")]
    pub label_visible: bool,
    #[serde(default)]
    pub label_text_legibility: Option<f64>,
    #[serde(default)]
    pub scale_accuracy: f64,
    #[serde(default = "default_true")]
    pub anatomy_and_artifacts: bool,
    #[serde(default = "default_true")]
    pub policy_visual_clean: bool,
    #[serde(default)]
    pub failure_type: String,
    #[serde(default)]
    pub notes_vi: String,
    #[serde(default)]
    pub patch_instruction: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct QaStage2Result {
    #[serde(default)]
    pub passed: bool,
    #[serde(default = "default_true")]
    pub temporal_product_consistency: bool,
    #[serde(default = "default_true")]
    pub audio_policy_clean: bool,
    #[serde(default = "default_true")]
    pub watermark_free: bool,
    #[serde(default = "default_true")]
    pub visual_flow_and_pacing: bool,
    #[serde(default = "default_retry_route")]
    pub retry_route: String,
    #[serde(default)]
    pub hard_blocked: bool,
    #[serde(default)]
    pub has_soft_warnings: bool,
    #[serde(default)]
    pub flagged_shot_indices: Vec<usize>,
    #[serde(default)]
    pub issues_vi: Vec<String>,
    #[serde(default)]
    pub summary_vi: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ShotSpec {
    #[serde(default)]
    pub id: Option<String>,
    #[serde(default)]
    pub run_id: String,
    pub shot_index: usize,
    #[serde(default = "default_pacing")]
    pub duration_sec: f64,
    #[serde(default = "default_pacing")]
    pub estimated_duration_sec: f64,
    #[serde(default)]
    pub beat_role: String,
    #[serde(default)]
    pub camera_angle: String,
    #[serde(default = "default_true")]
    pub label_visible: bool,
    #[serde(default)]
    pub script_vi: String,
    #[serde(default)]
    pub background_vi: String,
    #[serde(default)]
    pub image_prompt_en: String,
    #[serde(default)]
    pub motion_prompt_en: String,
    #[serde(default = "default_resolution")]
    pub resolution: String,
    #[serde(default)]
    pub frame_path: Option<String>,
    #[serde(default)]
    pub clip_path: Option<String>,
    #[serde(default)]
    pub tts_path: Option<String>,
    #[serde(default)]
    pub qa1_result: Option<QaStage1Result>,
    #[serde(default)]
    pub qa1_retries: i64,
    #[serde(default = "default_pending")]
    pub qa2_status: String,
    #[serde(default)]
    pub qa2_retries: i64,
    #[serde(default = "default_pending")]
    pub status: String,
}

impl ShotSpec {
    pub fn new(shot_index: usize) -> Self {
        Self {
            id: None,
            run_id: String::new(),
            shot_index,
            duration_sec: 4.0,
            estimated_duration_sec: 4.0,
            beat_role: String::new(),
            camera_angle: String::new(),
            label_visible: true,
            script_vi: String::new(),
            background_vi: String::new(),
            image_prompt_en: String::new(),
            motion_prompt_en: String::new(),
            resolution: default_resolution(),
            frame_path: None,
            clip_path: None,
            tts_path: None,
            qa1_result: None,
            qa1_retries: 0,
            qa2_status: default_pending(),
            qa2_retries: 0,
            status: default_pending(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct CharacterProfile {
    #[serde(default = "default_char_id")]
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub face_path: String,
    #[serde(default)]
    pub body_path: Option<String>,
    #[serde(default = "default_voice_id")]
    pub voice_id: String,
    #[serde(default)]
    pub notes: String,
    #[serde(default = "default_local_source")]
    pub source: String,
    #[serde(default = "utc_now_iso")]
    pub created_at: String,
}

fn default_char_id() -> String {
    new_id("char")
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct RunRecord {
    #[serde(default = "default_run_id")]
    pub id: String,
    #[serde(default)]
    pub source_url: String,
    #[serde(default)]
    pub source_video_path: Option<String>,
    #[serde(default)]
    pub source_duration_sec: f64,
    #[serde(default)]
    pub source_language: String,
    #[serde(default)]
    pub contact_sheet_path: Option<String>,
    #[serde(default)]
    pub pinned_formula_id: Option<String>,
    #[serde(default)]
    pub learned_formula_id: Option<String>,
    #[serde(default = "default_character_mode")]
    pub character_mode: String,
    #[serde(default)]
    pub character_id: Option<String>,
    #[serde(default)]
    pub custom_product_photos: Vec<String>,
    #[serde(default)]
    pub custom_product_note: String,
    #[serde(default)]
    pub extra_note: String,
    #[serde(default = "default_profile_name")]
    pub profile_name: String,
    #[serde(default)]
    pub flow_project_id: Option<String>,
    #[serde(default = "default_queued")]
    pub status: String,
    #[serde(default = "default_step_one")]
    pub step: i64,
    #[serde(default)]
    pub pause_at_step3: bool,
    #[serde(default = "default_run_mode")]
    pub run_mode: String,
    #[serde(default = "default_video_model")]
    pub video_model: String,
    #[serde(default)]
    pub output_mp4: Option<String>,
    #[serde(default)]
    pub output_srt: Option<String>,
    #[serde(default)]
    pub output_ass: Option<String>,
    #[serde(default)]
    pub product_lock: Option<ProductLockSpec>,
    #[serde(default)]
    pub source_forensics: Option<VideoForensicsReport>,
    #[serde(default)]
    pub output_forensics: Option<VideoForensicsReport>,
    #[serde(default)]
    pub forensics_comparison: Option<RemakeComparisonReport>,
    #[serde(default)]
    pub lessons: Vec<LessonCard>,
    #[serde(default)]
    pub narrative_beats: Vec<NarrativeBeat>,
    #[serde(default = "default_pending")]
    pub qa_status: String,
    #[serde(default)]
    pub qa2_result: Option<QaStage2Result>,
    #[serde(default)]
    pub progress_message: String,
    #[serde(default)]
    pub exported: bool,
    #[serde(default)]
    pub win_score_awarded: i64,
    #[serde(default)]
    pub error: Option<String>,
    #[serde(default = "utc_now_iso")]
    pub created_at: String,
    #[serde(default = "utc_now_iso")]
    pub updated_at: String,
}

fn default_run_id() -> String {
    new_id("run")
}

impl Default for RunRecord {
    fn default() -> Self {
        let now = utc_now_iso();
        Self {
            id: default_run_id(),
            source_url: String::new(),
            source_video_path: None,
            source_duration_sec: 0.0,
            source_language: String::new(),
            contact_sheet_path: None,
            pinned_formula_id: None,
            learned_formula_id: None,
            character_mode: default_character_mode(),
            character_id: None,
            custom_product_photos: Vec::new(),
            custom_product_note: String::new(),
            extra_note: String::new(),
            profile_name: default_profile_name(),
            flow_project_id: None,
            status: default_queued(),
            step: 1,
            pause_at_step3: false,
            run_mode: default_run_mode(),
            video_model: default_video_model(),
            output_mp4: None,
            output_srt: None,
            output_ass: None,
            product_lock: None,
            source_forensics: None,
            output_forensics: None,
            forensics_comparison: None,
            lessons: Vec::new(),
            narrative_beats: Vec::new(),
            qa_status: default_pending(),
            qa2_result: None,
            progress_message: String::new(),
            exported: false,
            win_score_awarded: 0,
            error: None,
            created_at: now.clone(),
            updated_at: now,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct AppSettings {
    #[serde(default = "default_profiles_vec")]
    pub profiles: Vec<String>,
    #[serde(default = "default_profile_name")]
    pub default_profile: String,
    #[serde(default = "default_video_model")]
    pub default_video_model: String,
    #[serde(default)]
    pub agy_model: String,
    #[serde(default = "default_voice_id")]
    pub default_voice_id: String,
    #[serde(default = "default_true")]
    pub burn_subtitles: bool,
    #[serde(default)]
    pub bgm_enabled: bool,
    #[serde(default)]
    pub bgm_filename: Option<String>,
    #[serde(default = "default_bgm_volume")]
    pub bgm_volume: f64,
    #[serde(default)]
    pub use_chrome_cookies: bool,
    #[serde(default = "default_run_mode")]
    pub default_run_mode: String,
    #[serde(default = "default_asr_mode")]
    pub asr_mode: String,
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            profiles: default_profiles_vec(),
            default_profile: default_profile_name(),
            default_video_model: default_video_model(),
            agy_model: String::new(),
            default_voice_id: default_voice_id(),
            burn_subtitles: true,
            bgm_enabled: false,
            bgm_filename: None,
            bgm_volume: default_bgm_volume(),
            use_chrome_cookies: false,
            default_run_mode: default_run_mode(),
            asr_mode: default_asr_mode(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CreateRunRequest {
    #[serde(default)]
    pub source_url: String,
    #[serde(default)]
    pub pinned_formula_id: Option<String>,
    #[serde(default = "default_character_mode")]
    pub character_mode: String,
    #[serde(default)]
    pub character_id: Option<String>,
    #[serde(default)]
    pub custom_product_photos: Vec<String>,
    #[serde(default)]
    pub custom_product_note: String,
    #[serde(default)]
    pub extra_note: String,
    #[serde(default)]
    pub pause_at_step3: bool,
    #[serde(default)]
    pub video_model: Option<String>,
    #[serde(default)]
    pub profile_name: Option<String>,
    #[serde(default = "default_run_mode")]
    pub run_mode: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct RegenerateShotRequest {
    #[serde(default)]
    pub script_vi: Option<String>,
    #[serde(default)]
    pub background_vi: Option<String>,
    #[serde(default)]
    pub image_prompt_en: Option<String>,
    #[serde(default)]
    pub duration_sec: Option<f64>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct ExportRequest {
    #[serde(default)]
    pub allow_warning: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PatchQaRuleRequest {
    pub enabled: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RunEvent {
    pub seq: u64,
    #[serde(rename = "type")]
    pub event_type: String,
    pub run_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub step: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub status: Option<String>,
    pub message: String,
    pub data: serde_json::Value,
    pub ts: String,
}

pub fn validate_character_mode(mode: &str) -> bool {
    matches!(mode, "auto_pov" | "auto_synth" | "saved")
}

pub fn validate_video_model(model: &str) -> bool {
    matches!(model, "omni-1.2" | "veo-lite")
}

pub fn validate_run_mode(mode: &str) -> bool {
    matches!(mode, "auto" | "demo")
}

pub fn validate_asr_mode(mode: &str) -> bool {
    matches!(mode, "parallel" | "fast_offload" | "off")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_legacy_voice_ids_map_cleanly_to_native_presets() {
        assert_eq!(normalize_voice_preset("vi-VN-HoaiMyNeural"), "vi_female_natural");
        assert_eq!(normalize_voice_preset("vi-VN-NamMinhNeural"), "vi_male_natural");
        assert_eq!(normalize_voice_preset("asmr_no_voice"), "asmr_no_voice");
    }

    #[test]
    fn test_app_settings_deserializes_legacy_json_with_burn_subtitles_default() {
        let raw = r#"{"default_profile":"default","default_voice_id":"vi-VN-HoaiMyNeural"}"#;
        let parsed: AppSettings = serde_json::from_str(raw).unwrap();
        assert!(parsed.burn_subtitles);
        assert_eq!(parsed.default_video_model, "omni-1.2");
    }

    #[test]
    fn test_app_settings_defaults_asr_mode_parallel_and_validates() {
        let raw = r#"{"default_profile":"default"}"#;
        let parsed: AppSettings = serde_json::from_str(raw).unwrap();
        assert_eq!(parsed.asr_mode, "parallel");
        assert_eq!(AppSettings::default().asr_mode, "parallel");

        assert!(validate_asr_mode("parallel"));
        assert!(validate_asr_mode("fast_offload"));
        assert!(validate_asr_mode("off"));
        assert!(!validate_asr_mode("invalid"));
        assert!(!validate_asr_mode("turbo"));
        assert!(!validate_asr_mode(""));
    }
}

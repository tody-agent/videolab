use std::collections::HashMap;

use serde::{Deserialize, Serialize};

fn default_schema_version() -> u32 {
    1
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct VideoForensicsReport {
    #[serde(default = "default_schema_version")]
    pub schema_version: u32,
    pub duration_sec: f64,
    pub width: u32,
    pub height: u32,
    pub fps: f64,
    pub has_audio: bool,
    pub truncated: bool,
    pub shots: Vec<ForensicShot>,
    pub avg_shot_sec: f64,
    pub transition_counts: HashMap<String, usize>,
    pub production_guess: ProductionGuess,
    pub audio: Option<AudioForensics>,
    pub candidate_frames: Vec<CandidateFrame>,
    pub analysis_ms: u64,
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ForensicShot {
    pub shot_index: usize,
    pub start_sec: f64,
    pub end_sec: f64,
    pub duration_sec: f64,
    pub transition_in: TransitionKind,
    pub camera: CameraTrajectory,
    pub motion_regime: MotionRegime,
    pub dup_frame_ratio: f64,
    pub spatial: SpatialMetrics,
    pub has_speech: bool,
    pub rms_dbfs: Option<f64>,
    pub peak_frame_sec: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub spoken_text: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TransitionKind {
    Start,
    HardCut,
    JumpCut,
    FadeBlack,
    FadeWhite,
    Flash,
    Dissolve,
    WipeSlide,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CameraMotionKind {
    Static,
    PushIn,
    PullOut,
    PanLeft,
    PanRight,
    TiltUp,
    TiltDown,
    Handheld,
    KenBurnsStill,
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CameraTrajectory {
    pub kind: CameraMotionKind,
    pub net_zoom_pct: f64,
    pub pan_x_pct: f64,
    pub pan_y_pct: f64,
    pub stability_score: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MotionRegime {
    StaticHold,
    AnchoredPose,
    ArticulatedAction,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SpatialMetrics {
    pub sharpness: f64,
    pub noise_sigma: f64,
    pub flat_ratio: f64,
    pub palette95: usize,
    pub saturation: f64,
    pub safe_zone_clean_score: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProductionKind {
    LiveAction,
    AiGenerated,
    CodeGraphic,
    StillMotion,
    Mixed,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ProductionGuess {
    pub kind: ProductionKind,
    pub confidence: f64,
    pub evidence_vi: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CandidateFrame {
    pub timestamp_sec: f64,
    pub shot_index: usize,
    pub sharpness: f64,
    pub safe_zone_score: f64,
    pub motion_blur_penalty: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AsrStatus {
    Ok,
    NoSpeech,
    ModelNotInstalled,
    UnsupportedLanguage,
    Disabled,
    Error,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TranscriptSegment {
    pub start_sec: f64,
    pub end_sec: f64,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SpeechTranscript {
    pub engine: String,
    pub status: AsrStatus,
    #[serde(default)]
    pub detected_language: Option<String>,
    #[serde(default)]
    pub language_confidence: Option<f64>,
    #[serde(default)]
    pub full_text: String,
    #[serde(default)]
    pub segments: Vec<TranscriptSegment>,
    #[serde(default)]
    pub word_count: usize,
    #[serde(default)]
    pub words_per_sec: Option<f64>,
    #[serde(default)]
    pub asr_ms: u64,
    #[serde(default)]
    pub note_vi: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OutputTranscriptComparison {
    pub status: AsrStatus,
    #[serde(default)]
    pub detected_language: Option<String>,
    #[serde(default)]
    pub language_confidence: Option<f64>,
    #[serde(default)]
    pub full_text: String,
    #[serde(default)]
    pub script_coverage_ratio: Option<f64>,
    #[serde(default)]
    pub policy_warnings_vi: Vec<String>,
    #[serde(default)]
    pub note_vi: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct AsrModelSpec {
    pub id: &'static str,
    pub lang_code: Option<&'static str>,
    pub tinyasr_lang: Option<&'static str>,
    pub label_vi: &'static str,
    pub filename: &'static str,
    pub archive_name: &'static str,
    pub download_mb: f64,
    pub decompressed_sha256: &'static str,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AsrLanguageStatus {
    pub code: String,
    pub label: String,
    pub installed: bool,
    pub size_mb: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AsrModelsStatus {
    pub models_dir: String,
    pub core_ready: bool,
    pub installed_languages: Vec<String>,
    pub available_languages: Vec<AsrLanguageStatus>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AudioForensics {
    pub duration_sec: f64,
    pub rms_dbfs: f64,
    pub peak_dbfs: f64,
    pub silent_ratio: f64,
    pub speech_ratio: f64,
    pub voice_segments: Vec<VoiceSegment>,
    pub music_present: bool,
    pub bpm: Option<f64>,
    pub beat_times_sec: Vec<f64>,
    pub beat_sync_ratio: Option<f64>,
    pub sfx_hits: Vec<SfxHit>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub transcript: Option<SpeechTranscript>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct VoiceSegment {
    pub start_sec: f64,
    pub end_sec: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SfxKind {
    Whoosh,
    Impact,
    Pop,
    Ding,
    Click,
    Hit,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SfxHit {
    pub t_sec: f64,
    pub kind: SfxKind,
    pub strength: f64,
    pub near_cut: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ComparedAgainst {
    SourceVideo,
    PinnedFormula,
    PlannedShots,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ShotMatchStatus {
    Match,
    Warn,
    Drift,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AnomalyCode {
    FrozenClip,
    SilentSpeechClip,
    PacingDrift,
    CameraMismatch,
    NoAudio,
    SpeechLanguageMismatch,
    ScriptDrift,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AnomalySeverity {
    Info,
    Warn,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RemakeComparisonReport {
    pub compared_against: ComparedAgainst,
    pub overall_match_score: u8,
    pub pacing_score: u8,
    pub camera_motion_score: u8,
    pub audio_score: Option<u8>,
    pub source_avg_shot_sec: f64,
    pub output_avg_shot_sec: f64,
    pub source_bpm: Option<f64>,
    pub output_bpm: Option<f64>,
    pub source_speech_ratio: Option<f64>,
    pub output_speech_ratio: Option<f64>,
    pub shot_rows: Vec<ShotComparisonRow>,
    pub anomalies: Vec<ForensicAnomaly>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output_transcript: Option<OutputTranscriptComparison>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ShotComparisonRow {
    pub shot_index: usize,
    pub source_camera: Option<CameraMotionKind>,
    pub output_camera: CameraMotionKind,
    pub source_duration_sec: Option<f64>,
    pub output_duration_sec: f64,
    pub dup_frame_ratio: f64,
    pub rms_dbfs: Option<f64>,
    pub status: ShotMatchStatus,
    pub note_vi: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub spoken_text: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub spoken_match_ratio: Option<f64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ForensicAnomaly {
    pub code: AnomalyCode,
    pub shot_index: Option<usize>,
    pub severity: AnomalySeverity,
    pub message_vi: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PlannedShotRef {
    pub shot_index: usize,
    pub duration_sec: f64,
    pub camera_angle: String,
    pub has_script: bool,
    #[serde(default)]
    pub script_vi: String,
}

// Borrowed-slice types intentionally omit `Deserialize` because serde cannot deserialize
// arbitrary slices `&'a [T]` without ownership.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct CompareContext<'a> {
    pub planned_shots: &'a [PlannedShotRef],
    pub voice_preset: &'a str,
    pub bgm_enabled: bool,
    pub raw_clip_rms_dbfs: &'a [Option<f64>],
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ReferenceTarget<'a> {
    SourceVideo(&'a VideoForensicsReport),
    PinnedFormula(&'a VideoForensicsReport),
    PlannedShots(&'a [PlannedShotRef]),
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_legacy_forensics_json_deserializes_with_none_transcript_fields() {
        let report_json = r#"{
            "duration_sec": 3.0,
            "width": 320,
            "height": 568,
            "fps": 12.0,
            "has_audio": true,
            "truncated": false,
            "shots": [{
                "shot_index": 0,
                "start_sec": 0.0,
                "end_sec": 3.0,
                "duration_sec": 3.0,
                "transition_in": "start",
                "camera": {
                    "kind": "static",
                    "net_zoom_pct": 0.0,
                    "pan_x_pct": 0.0,
                    "pan_y_pct": 0.0,
                    "stability_score": 0.9
                },
                "motion_regime": "anchored_pose",
                "dup_frame_ratio": 0.05,
                "spatial": {
                    "sharpness": 120.0,
                    "noise_sigma": 1.5,
                    "flat_ratio": 0.2,
                    "palette95": 64,
                    "saturation": 0.4,
                    "safe_zone_clean_score": 0.9
                },
                "has_speech": true,
                "rms_dbfs": -20.0,
                "peak_frame_sec": 1.5
            }],
            "avg_shot_sec": 3.0,
            "transition_counts": {"start": 1},
            "production_guess": {
                "kind": "live_action",
                "confidence": 0.8,
                "evidence_vi": []
            },
            "audio": {
                "duration_sec": 3.0,
                "rms_dbfs": -20.0,
                "peak_dbfs": -3.0,
                "silent_ratio": 0.1,
                "speech_ratio": 0.6,
                "voice_segments": [],
                "music_present": false,
                "bpm": null,
                "beat_times_sec": [],
                "beat_sync_ratio": null,
                "sfx_hits": []
            },
            "candidate_frames": [],
            "analysis_ms": 12,
            "warnings": []
        }"#;
        let report: VideoForensicsReport =
            serde_json::from_str(report_json).expect("legacy report JSON should deserialize");
        assert!(report.audio.as_ref().unwrap().transcript.is_none());
        assert!(report.shots[0].spoken_text.is_none());

        let cmp_json = r#"{
            "compared_against": "source_video",
            "overall_match_score": 88,
            "pacing_score": 90,
            "camera_motion_score": 85,
            "audio_score": 89,
            "source_avg_shot_sec": 3.0,
            "output_avg_shot_sec": 3.0,
            "source_bpm": null,
            "output_bpm": null,
            "source_speech_ratio": 0.6,
            "output_speech_ratio": 0.55,
            "shot_rows": [{
                "shot_index": 0,
                "source_camera": "static",
                "output_camera": "static",
                "source_duration_sec": 3.0,
                "output_duration_sec": 3.0,
                "dup_frame_ratio": 0.05,
                "rms_dbfs": -20.0,
                "status": "match",
                "note_vi": "Khớp tốt."
            }],
            "anomalies": []
        }"#;
        let cmp: RemakeComparisonReport =
            serde_json::from_str(cmp_json).expect("legacy comparison JSON should deserialize");
        assert!(cmp.output_transcript.is_none());
        assert!(cmp.shot_rows[0].spoken_text.is_none());
        assert!(cmp.shot_rows[0].spoken_match_ratio.is_none());

        let planned_json = r#"{
            "shot_index": 0,
            "duration_sec": 3.0,
            "camera_angle": "static",
            "has_script": true
        }"#;
        let planned: PlannedShotRef =
            serde_json::from_str(planned_json).expect("legacy planned shot JSON should deserialize");
        assert_eq!(planned.script_vi, "");
    }
}

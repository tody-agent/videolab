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

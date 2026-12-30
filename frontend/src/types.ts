export type RunStatus =
  | 'queued'
  | 'running'
  | 'needs_frame_fix'
  | 'paused_step3'
  | 'completed'
  | 'completed_with_warnings'
  | 'policy_blocked'
  | 'failed'
  | 'cancelled';

export type CharacterMode = 'auto_pov' | 'auto_synth' | 'saved';
export type VideoModel = 'omni-1.2' | 'veo-lite';
export type RunMode = 'auto' | 'demo';
export type RetryRoute =
  | 'none'
  | 'audio_policy'
  | 'edge_watermark'
  | 'frame_watermark'
  | 'motion_morph';

export type SidebarView = 'studio' | 'characters' | 'library' | 'connections';
export type StudioStep = 1 | 2 | 3 | 4;

export interface ProductLockSpec {
  category: string;
  product_name: string;
  reference_images: string[];
  reference_image_urls?: string[];
  exact_label_text: string[];
  geometry: string;
  colors_materials: string;
  estimated_dimensions_cm: {
    height?: number;
    width?: number;
    depth?: number;
    [key: string]: number | undefined;
  };
  scale_anchors: {
    hand_height_ratio?: number;
    prop_comparison?: string;
    [key: string]: unknown;
  };
  immutable_invariants: string[];
  source_origin: 'source_video' | 'custom_upload';
}

export interface NarrativeBeat {
  window_label: string;
  start_sec: number;
  end_sec: number;
  role: string;
  summary_vi: string;
  camera_note: string;
}

export interface LessonCard {
  title: string;
  category: string;
  insight_vi: string;
  takeaway_vi: string;
}

export type TransitionKind =
  | 'start'
  | 'hard_cut'
  | 'jump_cut'
  | 'fade_black'
  | 'fade_white'
  | 'flash'
  | 'dissolve'
  | 'wipe_slide';

export type CameraMotionKind =
  | 'static'
  | 'push_in'
  | 'pull_out'
  | 'pan_left'
  | 'pan_right'
  | 'tilt_up'
  | 'tilt_down'
  | 'handheld'
  | 'ken_burns_still'
  | 'unknown';

export interface CameraTrajectory {
  kind: CameraMotionKind;
  net_zoom_pct: number;
  pan_x_pct: number;
  pan_y_pct: number;
  stability_score: number;
}

export type MotionRegime = 'static_hold' | 'anchored_pose' | 'articulated_action';

export interface SpatialMetrics {
  sharpness: number;
  noise_sigma: number;
  flat_ratio: number;
  palette95: number;
  saturation: number;
  safe_zone_clean_score: number;
}

export type ProductionKind =
  | 'live_action'
  | 'ai_generated'
  | 'code_graphic'
  | 'still_motion'
  | 'mixed';

export interface ProductionGuess {
  kind: ProductionKind;
  confidence: number;
  evidence_vi: string[];
}

export interface CandidateFrame {
  timestamp_sec: number;
  shot_index: number;
  sharpness: number;
  safe_zone_score: number;
  motion_blur_penalty: number;
}

export interface VoiceSegment {
  start_sec: number;
  end_sec: number;
}

export type SfxKind = 'whoosh' | 'impact' | 'pop' | 'ding' | 'click' | 'hit';

export interface SfxHit {
  t_sec: number;
  kind: SfxKind;
  strength: number;
  near_cut: boolean;
}

export type AsrMode = 'parallel' | 'fast_offload' | 'off';

export type AsrStatus =
  | 'ok'
  | 'no_speech'
  | 'model_not_installed'
  | 'unsupported_language'
  | 'disabled'
  | 'error';

export interface TranscriptSegment {
  start_sec: number;
  end_sec: number;
  text: string;
}

export interface SpeechTranscript {
  engine: string;
  status: AsrStatus;
  detected_language: string | null;
  language_confidence: number | null;
  full_text: string;
  segments: TranscriptSegment[];
  word_count: number;
  words_per_sec: number | null;
  asr_ms: number;
  note_vi: string | null;
}

export interface OutputTranscriptComparison {
  status: AsrStatus;
  detected_language: string | null;
  language_confidence: number | null;
  full_text: string;
  script_coverage_ratio: number | null;
  policy_warnings_vi: string[];
  note_vi: string | null;
}

export interface TinyAsrLanguageStatus {
  code: string;
  label: string;
  installed: boolean;
  size_mb: number;
}

export interface TinyAsrPreflight {
  enabled: boolean;
  mode: AsrMode;
  models_dir: string;
  core_ready: boolean;
  installed_languages: string[];
  available_languages: TinyAsrLanguageStatus[];
}

export interface AudioForensics {
  duration_sec: number;
  rms_dbfs: number;
  peak_dbfs: number;
  silent_ratio: number;
  speech_ratio: number;
  voice_segments: VoiceSegment[];
  music_present: boolean;
  bpm: number | null;
  beat_times_sec: number[];
  beat_sync_ratio: number | null;
  sfx_hits: SfxHit[];
  transcript?: SpeechTranscript | null;
}

export interface ForensicShot {
  shot_index: number;
  start_sec: number;
  end_sec: number;
  duration_sec: number;
  transition_in: TransitionKind;
  camera: CameraTrajectory;
  motion_regime: MotionRegime;
  dup_frame_ratio: number;
  spatial: SpatialMetrics;
  has_speech: boolean;
  rms_dbfs: number | null;
  peak_frame_sec: number;
  spoken_text?: string | null;
}

export interface VideoForensicsReport {
  schema_version: number;
  duration_sec: number;
  width: number;
  height: number;
  fps: number;
  has_audio: boolean;
  truncated: boolean;
  shots: ForensicShot[];
  avg_shot_sec: number;
  transition_counts: Record<string, number>;
  production_guess: ProductionGuess;
  audio: AudioForensics | null;
  candidate_frames: CandidateFrame[];
  analysis_ms: number;
  warnings: string[];
}

export type ComparedAgainst = 'source_video' | 'pinned_formula' | 'planned_shots';
export type ShotMatchStatus = 'match' | 'warn' | 'drift';
export type AnomalyCode =
  | 'frozen_clip'
  | 'silent_speech_clip'
  | 'pacing_drift'
  | 'camera_mismatch'
  | 'no_audio'
  | 'speech_language_mismatch'
  | 'script_drift';
export type AnomalySeverity = 'info' | 'warn';

export interface ShotComparisonRow {
  shot_index: number;
  source_camera: CameraMotionKind | null;
  output_camera: CameraMotionKind;
  source_duration_sec: number | null;
  output_duration_sec: number;
  dup_frame_ratio: number;
  rms_dbfs: number | null;
  status: ShotMatchStatus;
  note_vi: string;
  spoken_text?: string | null;
  spoken_match_ratio?: number | null;
}

export interface ForensicAnomaly {
  code: AnomalyCode;
  shot_index: number | null;
  severity: AnomalySeverity;
  message_vi: string;
}

export interface RemakeComparisonReport {
  compared_against: ComparedAgainst;
  overall_match_score: number;
  pacing_score: number;
  camera_motion_score: number;
  audio_score: number | null;
  source_avg_shot_sec: number;
  output_avg_shot_sec: number;
  source_bpm: number | null;
  output_bpm: number | null;
  source_speech_ratio: number | null;
  output_speech_ratio: number | null;
  shot_rows: ShotComparisonRow[];
  anomalies: ForensicAnomaly[];
  output_transcript?: OutputTranscriptComparison | null;
}

export interface TrendFormula {
  id: string;
  source_url: string;
  category: string;
  title: string;
  hook_pattern: string;
  pacing_sec_per_cut: number;
  beat_map: NarrativeBeat[];
  lessons: LessonCard[];
  why_it_works: string;
  source_language: string;
  duration_sec: number;
  win_score: number;
  usage_count: number;
  qa_pass_first_try_count: number;
  forensics?: VideoForensicsReport | null;
  created_at: string;
}

export interface QaFixRule {
  id: string;
  category: string;
  failure_type: string;
  rule_en: string;
  source_note: string;
  enabled: boolean;
  hit_count: number;
  created_at: string;
}

export interface QaStage1Result {
  passed: boolean;
  product_identity: number;
  label_visible: boolean;
  label_text_legibility: number | null;
  scale_accuracy: number;
  anatomy_and_artifacts: boolean;
  policy_visual_clean: boolean;
  failure_type: string;
  notes_vi: string;
  patch_instruction: string;
}

export interface QaStage2Result {
  passed: boolean;
  temporal_product_consistency: boolean;
  audio_policy_clean: boolean;
  watermark_free: boolean;
  visual_flow_and_pacing: boolean;
  retry_route: RetryRoute;
  hard_blocked: boolean;
  has_soft_warnings: boolean;
  flagged_shot_indices: number[];
  issues_vi: string[];
  summary_vi: string;
}

export interface ShotSpec {
  id: string | null;
  run_id: string;
  shot_index: number; // 0-based from backend API
  duration_sec: number;
  estimated_duration_sec: number;
  beat_role: string;
  camera_angle: string;
  label_visible: boolean;
  script_vi: string;
  background_vi: string;
  image_prompt_en: string;
  motion_prompt_en: string;
  resolution: string;
  frame_path: string | null;
  frame_url?: string | null;
  clip_path: string | null;
  clip_url?: string | null;
  tts_path: string | null;
  tts_url?: string | null;
  qa1_result: QaStage1Result | null;
  qa1_retries: number;
  qa2_status: string;
  qa2_retries: number;
  status: string;
}

export interface CharacterProfile {
  id: string;
  name: string;
  face_path: string;
  body_path: string | null;
  face_url?: string | null;
  body_url?: string | null;
  voice_id: string;
  notes: string;
  source: string;
  created_at: string;
}

export interface RunEvent {
  seq: number;
  type: string;
  run_id: string;
  step: number | null;
  status: RunStatus | null;
  message: string;
  data: Record<string, unknown>;
  ts?: string;
}

export interface RunSummary {
  id: string;
  source_url: string;
  status: RunStatus;
  step: number;
  run_mode: RunMode;
  video_model: VideoModel;
  product_name: string;
  category: string;
  active: boolean;
  interrupted: boolean;
  exported: boolean;
  win_score_awarded: number;
  qa_status: string;
  progress_message: string;
  error: string | null;
  output_mp4_url: string | null;
  thumbnail_url: string | null;
  created_at: string;
  updated_at: string;
}

export interface RunDetail {
  id: string;
  source_url: string;
  source_video_path: string | null;
  source_video_url?: string | null;
  source_duration_sec: number;
  source_language: string;
  contact_sheet_path: string | null;
  contact_sheet_url?: string | null;
  pinned_formula_id: string | null;
  learned_formula_id: string | null;
  character_mode: CharacterMode;
  character_id: string | null;
  custom_product_photos: string[];
  custom_product_note: string;
  extra_note: string;
  profile_name: string;
  flow_project_id: string | null;
  status: RunStatus;
  step: number;
  pause_at_step3: boolean;
  run_mode: RunMode;
  video_model: VideoModel;
  output_mp4: string | null;
  output_mp4_url?: string | null;
  output_srt: string | null;
  output_srt_url?: string | null;
  output_ass: string | null;
  output_ass_url?: string | null;
  bundle_zip_url?: string | null;
  product_lock: ProductLockSpec | null;
  lessons: LessonCard[];
  narrative_beats: NarrativeBeat[];
  qa_status: string;
  qa2_result: QaStage2Result | null;
  progress_message: string;
  exported: boolean;
  win_score_awarded: number;
  error: string | null;
  created_at: string;
  updated_at: string;
  shots: ShotSpec[];
  active: boolean;
  interrupted: boolean;
  pinned_formula: TrendFormula | null;
  learned_formula: TrendFormula | null;
  formula: TrendFormula | null;
  source_forensics?: VideoForensicsReport | null;
  output_forensics?: VideoForensicsReport | null;
  forensics_comparison?: RemakeComparisonReport | null;
  events: RunEvent[];
}

export interface AppSettings {
  profiles: string[];
  default_profile: string;
  default_video_model: VideoModel;
  agy_model: string;
  default_voice_id: string;
  asr_mode?: AsrMode;
  burn_subtitles?: boolean;
  bgm_enabled: boolean;
  bgm_filename: string | null;
  bgm_volume: number;
  use_chrome_cookies: boolean;
  default_run_mode: RunMode;
}

export interface ToolCheck {
  installed: boolean;
  path?: string | null;
}

export interface PreflightResult {
  profile: string;
  demo_mode: boolean;
  ready: boolean;
  gflow: {
    installed: boolean;
    path: string | null;
    authenticated: boolean;
    credits: Record<string, unknown> | number | null;
    doctor: string | null;
    error: string | null;
  };
  agy: {
    installed: boolean;
    path: string | null;
    version: string | null;
    error: string | null;
  };
  ffmpeg: ToolCheck;
  ffprobe: ToolCheck;
  yt_dlp: ToolCheck;
  native_audio?: {
    enabled: boolean;
    provider?: string;
  };
  edge_tts?: { installed: boolean };
  forensics_engine?: { installed: boolean; mode?: string };
  tinyasr?: TinyAsrPreflight;
  rea_video: ToolCheck;
  installed_tools?: string[];
  installed_asr_models?: string[];
  settings: AppSettings;
}

export interface ExportResponse {
  download_url: string;
  filename: string;
  win_score_delta: number;
  warning_confirmed: boolean;
  exported: boolean;
  bundle_zip_url: string;
}

export interface RegenerateShotPayload {
  script_vi?: string;
  background_vi?: string;
  image_prompt_en?: string;
  duration_sec?: number;
}

export interface CreateRunPayload {
  source_url: string;
  uploaded_video: File | null;
  custom_product_photos: File[];
  custom_product_note: string;
  character_mode: CharacterMode;
  character_id: string | null;
  extra_note: string;
  pinned_formula_id: string | null;
  pause_at_step3: boolean;
  video_model?: VideoModel;
  profile_name?: string;
  run_mode: RunMode;
}

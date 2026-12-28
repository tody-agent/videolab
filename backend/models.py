from __future__ import annotations

import uuid
from datetime import datetime, timezone
from typing import Any, Literal

from pydantic import BaseModel, Field


def utc_now_iso() -> str:
    """Return current UTC timestamp in ISO-8601 format."""
    return datetime.now(timezone.utc).isoformat()


def _new_id(prefix: str) -> str:
    return f"{prefix}_{uuid.uuid4().hex[:10]}"


RunStatus = Literal[
    "queued",
    "running",
    "needs_frame_fix",
    "paused_step3",
    "completed",
    "completed_with_warnings",
    "policy_blocked",
    "failed",
    "cancelled",
]

CharacterMode = Literal["auto_pov", "auto_synth", "saved"]
VideoModel = Literal["omni-1.2", "veo-lite"]
RunMode = Literal["auto", "demo"]
RetryRoute = Literal[
    "none",
    "audio_policy",
    "edge_watermark",
    "frame_watermark",
    "motion_morph",
]


class ProductLockSpec(BaseModel):
    category: str = "Mỹ phẩm"
    product_name: str = ""
    reference_images: list[str] = Field(default_factory=list)
    exact_label_text: list[str] = Field(default_factory=list)
    geometry: str = ""
    colors_materials: str = ""
    estimated_dimensions_cm: dict[str, float] = Field(
        default_factory=lambda: {"height": 0.0, "width": 0.0, "depth": 0.0}
    )
    scale_anchors: dict[str, Any] = Field(
        default_factory=lambda: {"hand_height_ratio": 0.55, "prop_comparison": ""}
    )
    immutable_invariants: list[str] = Field(default_factory=list)
    source_origin: Literal["source_video", "custom_upload"] = "source_video"


class NarrativeBeat(BaseModel):
    window_label: str
    start_sec: float = 0.0
    end_sec: float = 0.0
    role: str = ""
    summary_vi: str = ""
    camera_note: str = ""


class LessonCard(BaseModel):
    title: str
    category: str = ""
    insight_vi: str = ""
    takeaway_vi: str = ""


class TrendFormula(BaseModel):
    id: str = Field(default_factory=lambda: _new_id("frm"))
    source_url: str = ""
    category: str = "Khác"
    title: str = ""
    hook_pattern: str = ""
    pacing_sec_per_cut: float = 4.0
    beat_map: list[NarrativeBeat] = Field(default_factory=list)
    lessons: list[LessonCard] = Field(default_factory=list)
    why_it_works: str = ""
    source_language: str = "vi"
    duration_sec: float = 0.0
    win_score: int = 0
    usage_count: int = 0
    qa_pass_first_try_count: int = 0
    created_at: str = Field(default_factory=utc_now_iso)


class QaFixRule(BaseModel):
    id: str = Field(default_factory=lambda: _new_id("rule"))
    category: str = "Mỹ phẩm"
    failure_type: str = ""
    rule_en: str = ""
    source_note: str = ""
    enabled: bool = True
    hit_count: int = 1
    created_at: str = Field(default_factory=utc_now_iso)


class QaStage1Result(BaseModel):
    passed: bool = False
    product_identity: float = 0.0
    label_visible: bool = True
    label_text_legibility: float | None = None
    scale_accuracy: float = 0.0
    anatomy_and_artifacts: bool = True
    policy_visual_clean: bool = True
    failure_type: str = ""
    notes_vi: str = ""
    patch_instruction: str = ""


class QaStage2Result(BaseModel):
    passed: bool = False
    temporal_product_consistency: bool = True
    audio_policy_clean: bool = True
    watermark_free: bool = True
    visual_flow_and_pacing: bool = True
    retry_route: RetryRoute = "none"
    hard_blocked: bool = False
    has_soft_warnings: bool = False
    flagged_shot_indices: list[int] = Field(default_factory=list)
    issues_vi: list[str] = Field(default_factory=list)
    summary_vi: str = ""


class ShotSpec(BaseModel):
    id: str | None = None
    run_id: str = ""
    shot_index: int
    duration_sec: float = 4.0
    estimated_duration_sec: float = 4.0
    beat_role: str = ""
    camera_angle: str = ""
    label_visible: bool = True
    script_vi: str = ""
    background_vi: str = ""
    image_prompt_en: str = ""
    motion_prompt_en: str = ""
    resolution: str = "2K"
    frame_path: str | None = None
    clip_path: str | None = None
    tts_path: str | None = None
    qa1_result: QaStage1Result | None = None
    qa1_retries: int = 0
    qa2_status: str = "pending"
    qa2_retries: int = 0
    status: str = "pending"


class CharacterProfile(BaseModel):
    id: str = Field(default_factory=lambda: _new_id("char"))
    name: str
    face_path: str = ""
    body_path: str | None = None
    voice_id: str = "vi-VN-HoaiMyNeural"
    notes: str = ""
    source: str = "local"
    created_at: str = Field(default_factory=utc_now_iso)


class RunRecord(BaseModel):
    id: str = Field(default_factory=lambda: _new_id("run"))
    source_url: str = ""
    source_video_path: str | None = None
    source_duration_sec: float = 0.0
    source_language: str = ""
    contact_sheet_path: str | None = None
    pinned_formula_id: str | None = None
    learned_formula_id: str | None = None
    character_mode: CharacterMode = "auto_pov"
    character_id: str | None = None
    custom_product_photos: list[str] = Field(default_factory=list)
    custom_product_note: str = ""
    extra_note: str = ""
    profile_name: str = "default"
    flow_project_id: str | None = None
    status: RunStatus = "queued"
    step: int = 1
    pause_at_step3: bool = False
    run_mode: RunMode = "auto"
    video_model: VideoModel = "omni-1.2"
    output_mp4: str | None = None
    output_srt: str | None = None
    output_ass: str | None = None
    product_lock: ProductLockSpec | None = None
    lessons: list[LessonCard] = Field(default_factory=list)
    narrative_beats: list[NarrativeBeat] = Field(default_factory=list)
    qa_status: str = "pending"
    qa2_result: QaStage2Result | None = None
    progress_message: str = ""
    exported: bool = False
    win_score_awarded: int = 0
    error: str | None = None
    created_at: str = Field(default_factory=utc_now_iso)
    updated_at: str = Field(default_factory=utc_now_iso)


class AppSettings(BaseModel):
    profiles: list[str] = Field(default_factory=lambda: ["default"])
    default_profile: str = "default"
    default_video_model: VideoModel = "omni-1.2"
    agy_model: str = ""
    default_voice_id: str = "vi-VN-HoaiMyNeural"
    bgm_enabled: bool = False
    bgm_filename: str | None = None
    bgm_volume: float = 0.14
    use_chrome_cookies: bool = False
    default_run_mode: RunMode = "auto"


class CreateRunRequest(BaseModel):
    source_url: str = ""
    pinned_formula_id: str | None = None
    character_mode: CharacterMode = "auto_pov"
    character_id: str | None = None
    custom_product_photos: list[str] = Field(default_factory=list)
    custom_product_note: str = ""
    extra_note: str = ""
    pause_at_step3: bool = False
    video_model: VideoModel | None = None
    profile_name: str | None = None
    run_mode: RunMode = "auto"


class RegenerateShotRequest(BaseModel):
    script_vi: str | None = None
    background_vi: str | None = None
    image_prompt_en: str | None = None
    duration_sec: float | None = None


class ExportRequest(BaseModel):
    allow_warning: bool = False

use crate::models::{normalize_voice_preset, ProductLockSpec, QaFixRule, ShotSpec};
use videolab_forensics::{CameraMotionKind, ForensicShot};

fn format_index_range(start: usize, count: usize) -> String {
    if count == 0 {
        String::new()
    } else if count == 1 {
        format!("Image {start}")
    } else if count == 2 {
        format!("Image {start} and Image {}", start + 1)
    } else {
        format!("Images {start} through {}", start + count - 1)
    }
}

fn build_reference_binding_block(product_ref_count: usize, char_ref_count: usize) -> String {
    let mut parts = Vec::new();
    if product_ref_count > 0 {
        let (noun, verb) = if product_ref_count == 1 {
            ("photo", "is")
        } else {
            ("photos", "are")
        };
        parts.push(format!(
            "{} {verb} the exact ground-truth product {noun}; match packaging silhouette, colors, and label faithfully.",
            format_index_range(1, product_ref_count)
        ));
    } else {
        parts.push(
            "No external product reference index provided; follow the verbatim specification strictly."
                .to_string(),
        );
    }

    if char_ref_count > 0 {
        let start_idx = product_ref_count + 1;
        let (noun, verb) = if char_ref_count == 1 {
            ("reference", "is")
        } else {
            ("references (face and body)", "are")
        };
        parts.push(format!(
            "{} {verb} the exact creator identity {noun}.",
            format_index_range(start_idx, char_ref_count)
        ));
    } else {
        parts.push("Hands-only POV framing; do not show any human face.".to_string());
    }
    parts.join(" ")
}

fn build_product_lock_block(shot: &ShotSpec, product_lock: &ProductLockSpec) -> String {
    let name = if product_lock.product_name.trim().is_empty() {
        "Exact referenced product"
    } else {
        product_lock.product_name.trim()
    };
    let mut lines = vec![format!("Product: {name} ({}).", product_lock.category)];
    if !product_lock.geometry.trim().is_empty() {
        lines.push(format!("Geometry: {}.", product_lock.geometry.trim()));
    }
    if !product_lock.colors_materials.trim().is_empty() {
        lines.push(format!(
            "Colors & materials: {}.",
            product_lock.colors_materials.trim()
        ));
    }
    if !product_lock.exact_label_text.is_empty() {
        let quoted: Vec<String> = product_lock
            .exact_label_text
            .iter()
            .map(|t| format!("\"{t}\""))
            .collect();
        lines.push(format!(
            "Verbatim front label text (exact spelling and layout): {}.",
            quoted.join(", ")
        ));
    }
    if shot.label_visible {
        lines.push(
            "Orient the front label cleanly toward the camera so all printed text stays crisp and legible."
                .to_string(),
        );
    } else {
        lines.push(
            "Angle/texture shot where front label may be oblique or partially obscured; do not invent garbled text."
                .to_string(),
        );
    }
    if !product_lock.immutable_invariants.is_empty() {
        lines.push(format!(
            "Immutable invariants: {}.",
            product_lock.immutable_invariants.join("; ")
        ));
    }
    lines.join(" ")
}

fn build_scale_lock_block(product_lock: &ProductLockSpec) -> String {
    let h = product_lock
        .estimated_dimensions_cm
        .get("height")
        .copied()
        .unwrap_or(0.0);
    let w = product_lock
        .estimated_dimensions_cm
        .get("width")
        .copied()
        .unwrap_or(0.0);
    let d = product_lock
        .estimated_dimensions_cm
        .get("depth")
        .copied()
        .unwrap_or(0.0);
    let hand_ratio = product_lock
        .scale_anchors
        .get("hand_height_ratio")
        .and_then(|v| v.as_f64())
        .unwrap_or(0.55);
    let prop_cmp = product_lock
        .scale_anchors
        .get("prop_comparison")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim();

    let mut parts = vec![
        format!("Physical dimensions: approximately {h}cm (H) x {w}cm (W) x {d}cm (D)."),
        format!(
            "Relative hand scale: product height equals {hand_ratio} ratio relative to an average adult palm and fingers."
        ),
    ];
    if !prop_cmp.is_empty() {
        parts.push(format!("Prop comparison: {prop_cmp}."));
    }
    parts.push("Do not oversize or shrink the product between shots.".to_string());
    parts.join(" ")
}

fn build_environment_block(shot: &ShotSpec, has_speaking_lips: bool) -> String {
    let env_desc = if shot.background_vi.trim().is_empty() {
        "Clean bright modern wooden tabletop by a sunlit window"
    } else {
        shot.background_vi.trim()
    };
    let angle = if shot.camera_angle.trim().is_empty() {
        "Natural eye-level close-up UGC POV"
    } else {
        shot.camera_angle.trim()
    };
    let beat = if shot.beat_role.trim().is_empty() {
        "Product showcase"
    } else {
        shot.beat_role.trim()
    };

    let framing_rule = if has_speaking_lips {
        "Natural talking-head UGC framing facing the lens with relaxed speaking expression."
    } else {
        "Hands-on product demonstration or calm creator B-roll framing without exaggerated mouth pose."
    };

    format!(
        "Completely fresh setting distinct from any reference video: {env_desc}. Shot role: {beat}. Camera angle: {angle}, 28mm-35mm smartphone lens look, authentic natural UGC daylight, crisp micro-contrast, soft realistic shadows. {framing_rule}"
    )
}

fn build_safe_zone_block() -> &'static str {
    "Vertical 9:16 composition (1080x1920) designed for TikTok Shop safe zones. Keep the hero product and focal action inside the upper-middle left-of-center safe region. Leave the bottom 22% completely clean and uncluttered for Vietnamese subtitles and the shopping cart button, and keep the right 15% free of critical product details for Like/Comment/Share icons."
}

fn build_negative_and_policy_block(qa_rules: &[QaFixRule], patch_instruction: &str) -> String {
    let mut parts = vec![
        "No watermarks, no TikTok/Douyin logos, no third-party platform branding, no AI-generated gibberish text.".to_string(),
        "Anatomically accurate hands with exactly 5 fingers per hand, natural nails and joints, no floating or clipping objects.".to_string(),
        "No exaggerated medical claims, no promotional discount badges, no price stickers, no before/after split gimmicks burned onto the frame.".to_string(),
    ];
    let active: Vec<String> = qa_rules
        .iter()
        .filter(|r| r.enabled && !r.rule_en.trim().is_empty())
        .map(|r| r.rule_en.trim().to_string())
        .collect();
    if !active.is_empty() {
        parts.push(format!("Active QA prevention rules: {}.", active.join("; ")));
    }
    let patch = patch_instruction.trim();
    if !patch.is_empty() {
        parts.push(format!("Mandatory QA Patch: {patch}."));
    }
    parts.join(" ")
}

pub fn compile_nano3_prompt(
    shot: &ShotSpec,
    product_lock: &ProductLockSpec,
    product_ref_count: usize,
    char_ref_count: usize,
    qa_rules: &[QaFixRule],
    patch_instruction: &str,
    has_speaking_lips: bool,
) -> String {
    [
        format!(
            "1. Reference Binding: {}",
            build_reference_binding_block(product_ref_count, char_ref_count)
        ),
        format!(
            "2. Product Verbatim Lock: {}",
            build_product_lock_block(shot, product_lock)
        ),
        format!(
            "3. Relative Scale Lock: {}",
            build_scale_lock_block(product_lock)
        ),
        format!(
            "4. New Environment & UGC Lighting: {}",
            build_environment_block(shot, has_speaking_lips)
        ),
        format!("5. TikTok 9:16 Safe-Zone Framing: {}", build_safe_zone_block()),
        format!(
            "6. Negative & Policy Constraints: {}",
            build_negative_and_policy_block(qa_rules, patch_instruction)
        ),
    ]
    .join("\n")
}

fn subtle_camera_motion_phrase(forensic_hint: Option<&ForensicShot>) -> &'static str {
    match forensic_hint.map(|s| s.camera.kind) {
        Some(CameraMotionKind::PushIn) => "smooth subtle micro push-in under 5% scale change",
        Some(CameraMotionKind::PullOut) => "smooth subtle micro pull-out under 5% scale change",
        Some(CameraMotionKind::PanLeft) => "gentle micro pan left under 5% frame shift",
        Some(CameraMotionKind::PanRight) => "gentle micro pan right under 5% frame shift",
        Some(CameraMotionKind::TiltUp) => "gentle micro tilt up under 5% frame shift",
        Some(CameraMotionKind::TiltDown) => "gentle micro tilt down under 5% frame shift",
        _ => "smooth subtle micro push-in under 5% scale change",
    }
}

pub fn compile_motion_prompt(
    shot: &ShotSpec,
    character_mode: &str,
    voice_preset: &str,
    lowered_motion: bool,
    forensic_hint: Option<&ForensicShot>,
) -> String {
    let angle = if shot.camera_angle.trim().is_empty() {
        "close-up UGC framing"
    } else {
        shot.camera_angle.trim()
    };
    let role = if shot.beat_role.trim().is_empty() {
        "product showcase"
    } else {
        shot.beat_role.trim()
    };

    let visual_motion = if lowered_motion {
        format!(
            "In a single unbroken continuous shot, locked-off static tripod camera, zero panning, zero zooming, zero spinning ({angle}, {role}). Minimal subtle motion limited to gentle ambient daylight shimmer and natural finger steadiness. Keep product geometry, dimensions, cap, and exact front label text completely static and rigid with zero morphing or flicker."
        )
    } else {
        let motion_phrase = subtle_camera_motion_phrase(forensic_hint);
        format!(
            "In a single unbroken continuous UGC shot ({angle}, {role}): {motion_phrase}, soft natural wrist tilt presenting the product cleanly while keeping front label steady and fully readable. Natural 5-finger hand movement, consistent daylight, rigid immutable product shape and colors with zero label warping or flicker."
        )
    };

    let normalized_voice = normalize_voice_preset(voice_preset);
    let script = shot.script_vi.trim();
    let audio_block = if script.is_empty() || normalized_voice == "asmr_no_voice" {
        "Audio & Sound Design: Generate rich native synchronized audio featuring crisp authentic UGC product foley (gentle container tap, cap touch, smooth surface handling) over quiet, clean natural room ambiance. No spoken dialogue, no loud distracting music."
            .to_string()
    } else {
        let tone = if normalized_voice == "vi_male_natural" {
            "clear, friendly young Vietnamese male reviewer voice"
        } else {
            "warm, natural young Vietnamese female creator voice"
        };
        let delivery = if character_mode == "auto_pov" {
            "off-camera voiceover (hands-only framing, no visible face)"
        } else {
            "synchronized natural creator voice"
        };
        format!(
            "Audio & Sound Design: Generate rich native synchronized audio with a {tone} ({delivery}) speaking clearly and verbatim in Vietnamese: \"{script}\". Layer subtle realistic product handling foley and quiet clean room ambiance underneath. Speak strictly the provided Vietnamese sentence without inventing extra sales claims or overpowering background music."
        )
    };

    format!(
        "{visual_motion} Keep hands anatomically accurate with 5 fingers and preserve uncluttered bottom 22% and right 15% TikTok safe zones. {audio_block}"
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use videolab_forensics::{CameraTrajectory, MotionRegime, SpatialMetrics, TransitionKind};

    fn sample_forensic_shot(kind: CameraMotionKind) -> ForensicShot {
        ForensicShot {
            shot_index: 0,
            start_sec: 0.0,
            end_sec: 3.0,
            duration_sec: 3.0,
            transition_in: TransitionKind::Start,
            camera: CameraTrajectory {
                kind,
                net_zoom_pct: 0.0,
                pan_x_pct: 0.0,
                pan_y_pct: 0.0,
                stability_score: 0.9,
            },
            motion_regime: MotionRegime::AnchoredPose,
            dup_frame_ratio: 0.05,
            spatial: SpatialMetrics {
                sharpness: 180.0,
                noise_sigma: 1.2,
                flat_ratio: 0.15,
                palette95: 72,
                saturation: 0.35,
                safe_zone_clean_score: 0.92,
            },
            has_speech: true,
            rms_dbfs: Some(-18.0),
            peak_frame_sec: 1.5,
            spoken_text: None,
        }
    }

    #[test]
    fn test_compile_motion_prompt_embeds_native_vietnamese_audio_and_asmr_mode() {
        let mut shot = ShotSpec::new(0);
        shot.beat_role = "Hook".to_string();
        shot.camera_angle = "POV tay cầm".to_string();
        shot.script_vi = "Xem nhanh em serum nhỏ gọn này nha.".to_string();

        let pov_prompt = compile_motion_prompt(&shot, "auto_pov", "vi_female_natural", false, None);
        assert!(pov_prompt.contains("Audio & Sound Design:"));
        assert!(pov_prompt.contains("off-camera voiceover"));
        assert!(pov_prompt.contains("Xem nhanh em serum nhỏ gọn này nha."));
        assert!(pov_prompt.contains("single unbroken continuous"));

        let pan_hint = sample_forensic_shot(CameraMotionKind::PanLeft);
        let pan_prompt =
            compile_motion_prompt(&shot, "auto_pov", "vi_female_natural", false, Some(&pan_hint));
        assert!(pan_prompt.contains("gentle micro pan left"));

        let pull_hint = sample_forensic_shot(CameraMotionKind::PullOut);
        let pull_prompt =
            compile_motion_prompt(&shot, "auto_pov", "vi_female_natural", false, Some(&pull_hint));
        assert!(pull_prompt.contains("micro pull-out"));

        let male_prompt = compile_motion_prompt(
            &shot,
            "saved",
            "vi-VN-NamMinhNeural",
            true,
            Some(&pan_hint),
        );
        assert!(male_prompt.contains("Vietnamese male reviewer voice"));
        assert!(male_prompt.contains("locked-off static tripod camera"));
        assert!(!male_prompt.contains("gentle micro pan left"));

        let asmr_prompt = compile_motion_prompt(&shot, "auto_pov", "asmr_no_voice", false, None);
        assert!(asmr_prompt.contains("No spoken dialogue"));
    }
}

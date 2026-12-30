use crate::models::{
    AnomalyCode, AnomalySeverity, CameraMotionKind, CompareContext, ComparedAgainst,
    ForensicAnomaly, ForensicShot, PlannedShotRef, ReferenceTarget, RemakeComparisonReport,
    ShotComparisonRow, ShotMatchStatus, VideoForensicsReport,
};

const WEIGHT_PACING: f64 = 35.0;
const WEIGHT_CAMERA: f64 = 35.0;
const WEIGHT_AUDIO: f64 = 30.0;
const FROZEN_DUP_RATIO_THRESHOLD: f64 = 0.92;
const SILENT_SPEECH_RMS_THRESHOLD: f64 = -52.0;
const ASMR_PRESET: &str = "asmr_no_voice";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum MotionFamily {
    Zoom,
    PanTilt,
    Static,
    Handheld,
    Unknown,
}

fn motion_family(kind: CameraMotionKind) -> MotionFamily {
    match kind {
        CameraMotionKind::PushIn | CameraMotionKind::PullOut | CameraMotionKind::KenBurnsStill => {
            MotionFamily::Zoom
        }
        CameraMotionKind::PanLeft
        | CameraMotionKind::PanRight
        | CameraMotionKind::TiltUp
        | CameraMotionKind::TiltDown => MotionFamily::PanTilt,
        CameraMotionKind::Static => MotionFamily::Static,
        CameraMotionKind::Handheld => MotionFamily::Handheld,
        CameraMotionKind::Unknown => MotionFamily::Unknown,
    }
}

fn camera_pair_score(src: CameraMotionKind, out: CameraMotionKind) -> f64 {
    if src == out {
        return 1.0;
    }
    if src == CameraMotionKind::Unknown || out == CameraMotionKind::Unknown {
        return 0.7;
    }
    let sf = motion_family(src);
    let of = motion_family(out);
    if sf == of {
        return match (src, out) {
            (CameraMotionKind::PushIn, CameraMotionKind::KenBurnsStill)
            | (CameraMotionKind::KenBurnsStill, CameraMotionKind::PushIn)
            | (CameraMotionKind::PullOut, CameraMotionKind::KenBurnsStill)
            | (CameraMotionKind::KenBurnsStill, CameraMotionKind::PullOut) => 0.85,
            _ => 0.70,
        };
    }
    match (sf, of) {
        (MotionFamily::Static, MotionFamily::Zoom)
            if out == CameraMotionKind::KenBurnsStill =>
        {
            0.55
        }
        (MotionFamily::Zoom, MotionFamily::Static)
            if src == CameraMotionKind::KenBurnsStill =>
        {
            0.55
        }
        _ => 0.20,
    }
}

fn camera_label_vi(kind: CameraMotionKind) -> &'static str {
    match kind {
        CameraMotionKind::Static => "Tĩnh",
        CameraMotionKind::PushIn => "Đẩy vào",
        CameraMotionKind::PullOut => "Kéo ra",
        CameraMotionKind::PanLeft => "Lia trái",
        CameraMotionKind::PanRight => "Lia phải",
        CameraMotionKind::TiltUp => "Ngước lên",
        CameraMotionKind::TiltDown => "Cúi xuống",
        CameraMotionKind::Handheld => "Cầm tay",
        CameraMotionKind::KenBurnsStill => "Zoom ảnh tĩnh",
        CameraMotionKind::Unknown => "Chưa rõ",
    }
}

fn map_camera_angle_keyword(angle: &str) -> Option<CameraMotionKind> {
    let lower = angle.trim().to_lowercase();
    if lower.is_empty() {
        return None;
    }
    if lower.contains("push")
        || lower.contains("zoom in")
        || lower.contains("dolly in")
        || lower.contains("ken burns")
        || lower.contains("đẩy vào")
        || lower.contains("tiến vào")
    {
        Some(CameraMotionKind::PushIn)
    } else if lower.contains("pull")
        || lower.contains("zoom out")
        || lower.contains("dolly out")
        || lower.contains("kéo ra")
        || lower.contains("lùi ra")
    {
        Some(CameraMotionKind::PullOut)
    } else if lower.contains("pan left") || lower.contains("lia trái") {
        Some(CameraMotionKind::PanLeft)
    } else if lower.contains("pan right") || lower.contains("lia phải") {
        Some(CameraMotionKind::PanRight)
    } else if lower.contains("tilt up") || lower.contains("hất lên") || lower.contains("lia lên") {
        Some(CameraMotionKind::TiltUp)
    } else if lower.contains("tilt down") || lower.contains("hạ xuống") || lower.contains("lia xuống")
    {
        Some(CameraMotionKind::TiltDown)
    } else if lower.contains("pan") || lower.contains("lia") {
        Some(CameraMotionKind::PanRight)
    } else if lower.contains("handheld")
        || lower.contains("cầm tay")
        || lower.contains("pov")
        || lower.contains("walk")
    {
        Some(CameraMotionKind::Handheld)
    } else if lower.contains("static")
        || lower.contains("fixed")
        || lower.contains("tripod")
        || lower.contains("flatlay")
        || lower.contains("overhead")
        || lower.contains("top-down")
        || lower.contains("tĩnh")
        || lower.contains("cố định")
    {
        Some(CameraMotionKind::Static)
    } else {
        None
    }
}

fn match_index(out_idx: usize, out_len: usize, ref_len: usize) -> usize {
    if ref_len == out_len {
        out_idx
    } else {
        let mapped = (((out_idx as f64 + 0.5) / out_len.max(1) as f64) * ref_len as f64).floor()
            as usize;
        mapped.min(ref_len.saturating_sub(1))
    }
}

fn effective_avg_shot_sec(report: &VideoForensicsReport) -> f64 {
    if report.avg_shot_sec.is_finite() && report.avg_shot_sec > 0.0 {
        report.avg_shot_sec
    } else if report.shots.is_empty() {
        0.0
    } else {
        report.shots.iter().map(|s| s.duration_sec.max(0.0)).sum::<f64>()
            / report.shots.len() as f64
    }
}

fn effective_shot_rms(
    out_idx: usize,
    out_shot: &ForensicShot,
    ctx: &CompareContext<'_>,
) -> Option<f64> {
    if ctx.bgm_enabled {
        // Never fall back to BGM-masked output shot RMS when BGM is enabled.
        ctx.raw_clip_rms_dbfs.get(out_idx).copied().flatten()
    } else {
        out_shot.rms_dbfs
    }
}

fn compute_pacing_score(
    src_avg: f64,
    out_avg: f64,
    ref_len: usize,
    out_len: usize,
    dur_scores: &[f64],
    anomalies: &mut Vec<ForensicAnomaly>,
) -> u8 {
    if out_len == 0 && ref_len == 0 {
        return 100;
    }
    if out_len == 0 || ref_len == 0 {
        if out_len == 0 && ref_len > 0 {
            anomalies.push(ForensicAnomaly {
                code: AnomalyCode::PacingDrift,
                shot_index: None,
                severity: AnomalySeverity::Warn,
                message_vi: "Video đầu ra không có cảnh nào để so sánh nhịp cắt.".to_string(),
            });
            return 0;
        }
        return 100;
    }

    let avg_rel = (out_avg - src_avg).abs() / src_avg.max(0.1);
    let count_rel = (out_len as f64 - ref_len as f64).abs() / ref_len.max(1) as f64;
    let avg_score = (1.0 - avg_rel.min(1.5) / 0.8).clamp(0.0, 1.0);
    let count_score = (1.0 - count_rel.min(1.5) / 0.8).clamp(0.0, 1.0);
    let per_shot_score = if dur_scores.is_empty() {
        1.0
    } else {
        dur_scores.iter().sum::<f64>() / dur_scores.len() as f64
    };

    if avg_rel > 0.35 || count_rel > 0.35 {
        anomalies.push(ForensicAnomaly {
            code: AnomalyCode::PacingDrift,
            shot_index: None,
            severity: AnomalySeverity::Warn,
            message_vi: format!(
                "Nhịp cắt lệch so với tham chiếu (TB {out_avg:.2}s / {src_avg:.2}s, số cảnh {out_len}/{ref_len})."
            ),
        });
    }

    ((0.40 * avg_score + 0.25 * count_score + 0.35 * per_shot_score) * 100.0)
        .round()
        .clamp(0.0, 100.0) as u8
}

fn evaluate_audio_vs_source(
    src: &VideoForensicsReport,
    output: &VideoForensicsReport,
    is_asmr: bool,
    silent_speech_count: usize,
    expected_speech_count: usize,
    anomalies: &mut Vec<ForensicAnomaly>,
) -> Option<u8> {
    if !output.has_audio || output.audio.is_none() {
        anomalies.push(ForensicAnomaly {
            code: AnomalyCode::NoAudio,
            shot_index: None,
            severity: AnomalySeverity::Info,
            message_vi: "Video đầu ra không có kênh âm thanh — chỉ chấm điểm nhịp cắt và chuyển động máy quay.".to_string(),
        });
        return None;
    }
    let (Some(src_audio), Some(out_audio)) = (&src.audio, &output.audio) else {
        return None;
    };
    if !src.has_audio {
        return None;
    }

    let mut weighted_sum = 0.0f64;
    let mut weight_total = 0.0f64;

    if !is_asmr {
        let speech_diff = (src_audio.speech_ratio - out_audio.speech_ratio).abs();
        let speech_score = (1.0 - speech_diff / 0.5).clamp(0.0, 1.0);
        weighted_sum += 0.45 * speech_score;
        weight_total += 0.45;
    }

    if src_audio.music_present && out_audio.music_present {
        if let (Some(src_sync), Some(out_sync)) =
            (src_audio.beat_sync_ratio, out_audio.beat_sync_ratio)
        {
            let sync_diff = (src_sync - out_sync).abs();
            let sync_score = (1.0 - sync_diff / 0.6).clamp(0.0, 1.0);
            weighted_sum += 0.35 * sync_score;
            weight_total += 0.35;
        }
        if let (Some(src_bpm), Some(out_bpm)) = (src_audio.bpm, out_audio.bpm) {
            let bpm_rel = (src_bpm - out_bpm).abs() / src_bpm.max(1.0);
            let bpm_score = (1.0 - bpm_rel / 0.25).clamp(0.0, 1.0);
            weighted_sum += 0.20 * bpm_score;
            weight_total += 0.20;
        }
    } else if src_audio.music_present != out_audio.music_present {
        weighted_sum += 0.25 * 0.35;
        weight_total += 0.25;
    }

    if !is_asmr && silent_speech_count > 0 && expected_speech_count > 0 {
        let ok_ratio = 1.0 - (silent_speech_count as f64 / expected_speech_count as f64);
        weighted_sum += 0.35 * ok_ratio.clamp(0.0, 1.0);
        weight_total += 0.35;
    }

    if weight_total <= 1e-9 {
        return Some(100);
    }
    Some(((weighted_sum / weight_total) * 100.0).round().clamp(0.0, 100.0) as u8)
}

fn evaluate_audio_vs_planned(
    output: &VideoForensicsReport,
    is_asmr: bool,
    silent_speech_count: usize,
    measured_speech_count: usize,
    anomalies: &mut Vec<ForensicAnomaly>,
) -> Option<u8> {
    if !output.has_audio || output.audio.is_none() {
        anomalies.push(ForensicAnomaly {
            code: AnomalyCode::NoAudio,
            shot_index: None,
            severity: AnomalySeverity::Info,
            message_vi: "Video đầu ra không có kênh âm thanh — chỉ chấm điểm nhịp cắt và chuyển động máy quay.".to_string(),
        });
        return None;
    }
    if is_asmr || measured_speech_count == 0 {
        return Some(100);
    }
    let ok = measured_speech_count.saturating_sub(silent_speech_count);
    Some(((ok as f64 / measured_speech_count as f64) * 100.0).round().clamp(0.0, 100.0) as u8)
}

fn compare_against_report(
    compared_against: ComparedAgainst,
    src: &VideoForensicsReport,
    output: &VideoForensicsReport,
    ctx: &CompareContext<'_>,
) -> RemakeComparisonReport {
    let is_asmr = ctx.voice_preset == ASMR_PRESET;
    let src_avg = effective_avg_shot_sec(src);
    let out_avg = effective_avg_shot_sec(output);
    let mut anomalies = Vec::new();
    let mut shot_rows = Vec::with_capacity(output.shots.len());
    let mut dur_scores = Vec::with_capacity(output.shots.len());
    let mut cam_scores = Vec::with_capacity(output.shots.len());
    let mut expected_speech_count = 0usize;
    let mut silent_speech_count = 0usize;

    for (out_idx, out_shot) in output.shots.iter().enumerate() {
        let rms = effective_shot_rms(out_idx, out_shot, ctx);
        let planned = ctx
            .planned_shots
            .iter()
            .find(|p| p.shot_index == out_shot.shot_index)
            .or_else(|| ctx.planned_shots.get(out_idx));

        let src_shot = if src.shots.is_empty() {
            None
        } else {
            Some(&src.shots[match_index(out_idx, output.shots.len(), src.shots.len())])
        };

        let mut notes: Vec<String> = Vec::new();
        let mut status = ShotMatchStatus::Match;

        let mut cam_score = 1.0;
        let src_cam = src_shot.map(|s| s.camera.kind);
        let mut is_frozen_drift = false;
        if let Some(sc) = src_cam {
            let is_non_static =
                sc != CameraMotionKind::Static && sc != CameraMotionKind::Unknown;
            if is_non_static && out_shot.dup_frame_ratio > FROZEN_DUP_RATIO_THRESHOLD {
                is_frozen_drift = true;
                cam_score = 0.0;
                status = ShotMatchStatus::Drift;
                let msg = format!(
                    "Cảnh {} gần như đứng hình (trùng khung {:.0}%) dù tham chiếu có chuyển động {}.",
                    out_shot.shot_index + 1,
                    out_shot.dup_frame_ratio * 100.0,
                    camera_label_vi(sc)
                );
                anomalies.push(ForensicAnomaly {
                    code: AnomalyCode::FrozenClip,
                    shot_index: Some(out_shot.shot_index),
                    severity: AnomalySeverity::Warn,
                    message_vi: msg.clone(),
                });
                notes.push(msg);
            } else {
                cam_score = camera_pair_score(sc, out_shot.camera.kind);
                if cam_score < 0.50 {
                    status = ShotMatchStatus::Drift;
                    let msg = format!(
                        "Chuyển động máy cảnh {} lệch ({} so với {}).",
                        out_shot.shot_index + 1,
                        camera_label_vi(out_shot.camera.kind),
                        camera_label_vi(sc)
                    );
                    anomalies.push(ForensicAnomaly {
                        code: AnomalyCode::CameraMismatch,
                        shot_index: Some(out_shot.shot_index),
                        severity: AnomalySeverity::Warn,
                        message_vi: msg.clone(),
                    });
                    notes.push(msg);
                } else if cam_score < 0.85 && status == ShotMatchStatus::Match {
                    status = ShotMatchStatus::Warn;
                    notes.push(format!(
                        "Máy quay gần cùng nhóm ({} / {}).",
                        camera_label_vi(out_shot.camera.kind),
                        camera_label_vi(sc)
                    ));
                }
            }
        }
        cam_scores.push(cam_score);

        let src_dur = src_shot.map(|s| s.duration_sec);
        if let Some(sd) = src_dur {
            let rel = (out_shot.duration_sec - sd).abs() / sd.max(0.1);
            dur_scores.push((1.0 - rel.min(1.5) / 0.8).clamp(0.0, 1.0));
            if rel > 0.60 {
                status = ShotMatchStatus::Drift;
                notes.push(format!(
                    "Thời lượng cảnh lệch mạnh ({:.2}s / {:.2}s).",
                    out_shot.duration_sec, sd
                ));
            } else if rel > 0.30 && status == ShotMatchStatus::Match {
                status = ShotMatchStatus::Warn;
                notes.push(format!(
                    "Thời lượng cảnh lệch nhẹ ({:.2}s / {:.2}s).",
                    out_shot.duration_sec, sd
                ));
            }
        }

        let expects_speech = !is_asmr
            && planned
                .map(|p| p.has_script)
                .unwrap_or_else(|| src_shot.is_some_and(|s| s.has_speech));
        if expects_speech {
            if let Some(db) = rms {
                expected_speech_count += 1;
                if db < SILENT_SPEECH_RMS_THRESHOLD {
                    silent_speech_count += 1;
                    status = ShotMatchStatus::Drift;
                    let msg = format!(
                        "Cảnh {} có thoại nhưng mức âm gốc quá nhỏ ({db:.1} dBFS).",
                        out_shot.shot_index + 1
                    );
                    anomalies.push(ForensicAnomaly {
                        code: AnomalyCode::SilentSpeechClip,
                        shot_index: Some(out_shot.shot_index),
                        severity: AnomalySeverity::Warn,
                        message_vi: msg.clone(),
                    });
                    notes.push(msg);
                }
            }
        }

        if notes.is_empty() && !is_frozen_drift {
            notes.push("Khớp tốt với tham chiếu.".to_string());
        }

        shot_rows.push(ShotComparisonRow {
            shot_index: out_shot.shot_index,
            source_camera: src_cam,
            output_camera: out_shot.camera.kind,
            source_duration_sec: src_dur,
            output_duration_sec: out_shot.duration_sec,
            dup_frame_ratio: out_shot.dup_frame_ratio,
            rms_dbfs: rms,
            status,
            note_vi: notes.join(" "),
            spoken_text: None,
            spoken_match_ratio: None,
        });
    }

    let pacing_score = compute_pacing_score(
        src_avg,
        out_avg,
        src.shots.len(),
        output.shots.len(),
        &dur_scores,
        &mut anomalies,
    );
    let camera_motion_score = if output.shots.is_empty() && !src.shots.is_empty() {
        0
    } else if cam_scores.is_empty() {
        100
    } else {
        ((cam_scores.iter().sum::<f64>() / cam_scores.len() as f64) * 100.0)
            .round()
            .clamp(0.0, 100.0) as u8
    };
    let audio_score = evaluate_audio_vs_source(
        src,
        output,
        is_asmr,
        silent_speech_count,
        expected_speech_count,
        &mut anomalies,
    );

    let overall_match_score = combine_scores(pacing_score, camera_motion_score, audio_score);

    RemakeComparisonReport {
        compared_against,
        overall_match_score,
        pacing_score,
        camera_motion_score,
        audio_score,
        source_avg_shot_sec: src_avg,
        output_avg_shot_sec: out_avg,
        source_bpm: src.audio.as_ref().and_then(|a| a.bpm),
        output_bpm: output.audio.as_ref().and_then(|a| a.bpm),
        source_speech_ratio: src.audio.as_ref().map(|a| a.speech_ratio),
        output_speech_ratio: output.audio.as_ref().map(|a| a.speech_ratio),
        shot_rows,
        anomalies,
        output_transcript: None,
    }
}

fn compare_against_planned(
    planned_shots: &[PlannedShotRef],
    output: &VideoForensicsReport,
    ctx: &CompareContext<'_>,
) -> RemakeComparisonReport {
    let is_asmr = ctx.voice_preset == ASMR_PRESET;
    let src_avg = if planned_shots.is_empty() {
        0.0
    } else {
        planned_shots
            .iter()
            .map(|p| p.duration_sec.max(0.0))
            .sum::<f64>()
            / planned_shots.len() as f64
    };
    let out_avg = effective_avg_shot_sec(output);
    let mut anomalies = Vec::new();
    let mut shot_rows = Vec::with_capacity(output.shots.len());
    let mut dur_scores = Vec::with_capacity(output.shots.len());
    let mut cam_scores = Vec::with_capacity(output.shots.len());
    let mut measured_speech_count = 0usize;
    let mut silent_speech_count = 0usize;

    for (out_idx, out_shot) in output.shots.iter().enumerate() {
        let rms = effective_shot_rms(out_idx, out_shot, ctx);
        let planned = if planned_shots.is_empty() {
            None
        } else {
            planned_shots
                .iter()
                .find(|p| p.shot_index == out_shot.shot_index)
                .or_else(|| {
                    Some(&planned_shots[match_index(
                        out_idx,
                        output.shots.len(),
                        planned_shots.len(),
                    )])
                })
        };

        let mut notes: Vec<String> = Vec::new();
        let mut status = ShotMatchStatus::Match;

        let src_cam = planned.and_then(|p| map_camera_angle_keyword(&p.camera_angle));
        let mut cam_score = 1.0;
        if let Some(sc) = src_cam {
            let is_non_static =
                sc != CameraMotionKind::Static && sc != CameraMotionKind::Unknown;
            if is_non_static && out_shot.dup_frame_ratio > FROZEN_DUP_RATIO_THRESHOLD {
                cam_score = 0.0;
                status = ShotMatchStatus::Drift;
                let msg = format!(
                    "Cảnh {} gần như đứng hình (trùng khung {:.0}%) dù kế hoạch yêu cầu {}.",
                    out_shot.shot_index + 1,
                    out_shot.dup_frame_ratio * 100.0,
                    camera_label_vi(sc)
                );
                anomalies.push(ForensicAnomaly {
                    code: AnomalyCode::FrozenClip,
                    shot_index: Some(out_shot.shot_index),
                    severity: AnomalySeverity::Warn,
                    message_vi: msg.clone(),
                });
                notes.push(msg);
            } else {
                cam_score = camera_pair_score(sc, out_shot.camera.kind);
                if cam_score < 0.50 {
                    status = ShotMatchStatus::Drift;
                    let msg = format!(
                        "Chuyển động máy cảnh {} lệch kế hoạch ({} so với {}).",
                        out_shot.shot_index + 1,
                        camera_label_vi(out_shot.camera.kind),
                        camera_label_vi(sc)
                    );
                    anomalies.push(ForensicAnomaly {
                        code: AnomalyCode::CameraMismatch,
                        shot_index: Some(out_shot.shot_index),
                        severity: AnomalySeverity::Warn,
                        message_vi: msg.clone(),
                    });
                    notes.push(msg);
                } else if cam_score < 0.85 && status == ShotMatchStatus::Match {
                    status = ShotMatchStatus::Warn;
                    notes.push(format!(
                        "Máy quay gần cùng nhóm ({} / {}).",
                        camera_label_vi(out_shot.camera.kind),
                        camera_label_vi(sc)
                    ));
                }
            }
        }
        cam_scores.push(cam_score);

        let src_dur = planned.map(|p| p.duration_sec);
        if let Some(sd) = src_dur {
            let rel = (out_shot.duration_sec - sd).abs() / sd.max(0.1);
            dur_scores.push((1.0 - rel.min(1.5) / 0.8).clamp(0.0, 1.0));
            if rel > 0.60 {
                status = ShotMatchStatus::Drift;
                notes.push(format!(
                    "Thời lượng cảnh lệch mạnh ({:.2}s / {:.2}s).",
                    out_shot.duration_sec, sd
                ));
            } else if rel > 0.30 && status == ShotMatchStatus::Match {
                status = ShotMatchStatus::Warn;
                notes.push(format!(
                    "Thời lượng cảnh lệch nhẹ ({:.2}s / {:.2}s).",
                    out_shot.duration_sec, sd
                ));
            }
        }

        if !is_asmr && planned.is_some_and(|p| p.has_script) {
            if let Some(db) = rms {
                measured_speech_count += 1;
                if db < SILENT_SPEECH_RMS_THRESHOLD {
                    silent_speech_count += 1;
                    status = ShotMatchStatus::Drift;
                    let msg = format!(
                        "Cảnh {} có thoại nhưng mức âm gốc quá nhỏ ({db:.1} dBFS).",
                        out_shot.shot_index + 1
                    );
                    anomalies.push(ForensicAnomaly {
                        code: AnomalyCode::SilentSpeechClip,
                        shot_index: Some(out_shot.shot_index),
                        severity: AnomalySeverity::Warn,
                        message_vi: msg.clone(),
                    });
                    notes.push(msg);
                }
            }
        }

        if notes.is_empty() {
            notes.push("Khớp kế hoạch.".to_string());
        }

        shot_rows.push(ShotComparisonRow {
            shot_index: out_shot.shot_index,
            source_camera: src_cam,
            output_camera: out_shot.camera.kind,
            source_duration_sec: src_dur,
            output_duration_sec: out_shot.duration_sec,
            dup_frame_ratio: out_shot.dup_frame_ratio,
            rms_dbfs: rms,
            status,
            note_vi: notes.join(" "),
            spoken_text: None,
            spoken_match_ratio: None,
        });
    }

    let pacing_score = compute_pacing_score(
        src_avg,
        out_avg,
        planned_shots.len(),
        output.shots.len(),
        &dur_scores,
        &mut anomalies,
    );
    let camera_motion_score = if output.shots.is_empty() && !planned_shots.is_empty() {
        0
    } else if cam_scores.is_empty() {
        100
    } else {
        ((cam_scores.iter().sum::<f64>() / cam_scores.len() as f64) * 100.0)
            .round()
            .clamp(0.0, 100.0) as u8
    };
    let audio_score = evaluate_audio_vs_planned(
        output,
        is_asmr,
        silent_speech_count,
        measured_speech_count,
        &mut anomalies,
    );

    let overall_match_score = combine_scores(pacing_score, camera_motion_score, audio_score);

    RemakeComparisonReport {
        compared_against: ComparedAgainst::PlannedShots,
        overall_match_score,
        pacing_score,
        camera_motion_score,
        audio_score,
        source_avg_shot_sec: src_avg,
        output_avg_shot_sec: out_avg,
        source_bpm: None,
        output_bpm: output.audio.as_ref().and_then(|a| a.bpm),
        source_speech_ratio: None,
        output_speech_ratio: output.audio.as_ref().map(|a| a.speech_ratio),
        shot_rows,
        anomalies,
        output_transcript: None,
    }
}

fn combine_scores(pacing_score: u8, camera_motion_score: u8, audio_score: Option<u8>) -> u8 {
    let (sum_w, weighted) = match audio_score {
        Some(a) => (
            WEIGHT_PACING + WEIGHT_CAMERA + WEIGHT_AUDIO,
            WEIGHT_PACING * pacing_score as f64
                + WEIGHT_CAMERA * camera_motion_score as f64
                + WEIGHT_AUDIO * a as f64,
        ),
        None => (
            WEIGHT_PACING + WEIGHT_CAMERA,
            WEIGHT_PACING * pacing_score as f64 + WEIGHT_CAMERA * camera_motion_score as f64,
        ),
    };
    (weighted / sum_w).round().clamp(0.0, 100.0) as u8
}

pub fn compare_remake(
    target: ReferenceTarget<'_>,
    output: &VideoForensicsReport,
    ctx: &CompareContext<'_>,
) -> RemakeComparisonReport {
    match target {
        ReferenceTarget::SourceVideo(src) => {
            compare_against_report(ComparedAgainst::SourceVideo, src, output, ctx)
        }
        ReferenceTarget::PinnedFormula(src) => {
            compare_against_report(ComparedAgainst::PinnedFormula, src, output, ctx)
        }
        ReferenceTarget::PlannedShots(planned) => compare_against_planned(planned, output, ctx),
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use super::*;
    use crate::models::{
        AudioForensics, CameraTrajectory, MotionRegime, ProductionGuess, ProductionKind,
        SpatialMetrics, TransitionKind,
    };

    fn make_shot(
        shot_index: usize,
        start_sec: f64,
        end_sec: f64,
        camera_kind: CameraMotionKind,
        dup_frame_ratio: f64,
        rms_dbfs: Option<f64>,
        has_speech: bool,
    ) -> ForensicShot {
        ForensicShot {
            shot_index,
            start_sec,
            end_sec,
            duration_sec: end_sec - start_sec,
            transition_in: if shot_index == 0 {
                TransitionKind::Start
            } else {
                TransitionKind::HardCut
            },
            camera: CameraTrajectory {
                kind: camera_kind,
                net_zoom_pct: if camera_kind == CameraMotionKind::PushIn {
                    12.0
                } else {
                    0.0
                },
                pan_x_pct: 0.0,
                pan_y_pct: 0.0,
                stability_score: 0.9,
            },
            motion_regime: MotionRegime::AnchoredPose,
            dup_frame_ratio,
            spatial: SpatialMetrics {
                sharpness: 120.0,
                noise_sigma: 1.5,
                flat_ratio: 0.25,
                palette95: 90,
                saturation: 0.4,
                safe_zone_clean_score: 0.9,
            },
            has_speech,
            rms_dbfs,
            peak_frame_sec: (start_sec + end_sec) * 0.5,
            spoken_text: None,
        }
    }

    fn make_report(
        shots: Vec<ForensicShot>,
        has_audio: bool,
        audio: Option<AudioForensics>,
    ) -> VideoForensicsReport {
        let duration_sec = shots.iter().map(|s| s.duration_sec).sum();
        let avg_shot_sec = if shots.is_empty() {
            0.0
        } else {
            duration_sec / shots.len() as f64
        };
        VideoForensicsReport {
            schema_version: 1,
            duration_sec,
            width: 320,
            height: 568,
            fps: 12.0,
            has_audio,
            truncated: false,
            shots,
            avg_shot_sec,
            transition_counts: HashMap::new(),
            production_guess: ProductionGuess {
                kind: ProductionKind::LiveAction,
                confidence: 0.8,
                evidence_vi: Vec::new(),
            },
            audio,
            candidate_frames: Vec::new(),
            analysis_ms: 10,
            warnings: Vec::new(),
        }
    }

    #[test]
    fn test_compare_remake_renormalizes_when_audio_missing() {
        let shots = vec![
            make_shot(0, 0.0, 1.5, CameraMotionKind::PushIn, 0.1, None, false),
            make_shot(1, 1.5, 3.0, CameraMotionKind::Static, 0.1, None, false),
        ];
        let src = make_report(shots.clone(), false, None);
        let out = make_report(shots, false, None);
        let ctx = CompareContext {
            planned_shots: &[],
            voice_preset: "vi_female_natural",
            bgm_enabled: false,
            raw_clip_rms_dbfs: &[],
        };

        let cmp = compare_remake(ReferenceTarget::SourceVideo(&src), &out, &ctx);
        assert_eq!(cmp.compared_against, ComparedAgainst::SourceVideo);
        assert_eq!(cmp.pacing_score, 100);
        assert_eq!(cmp.camera_motion_score, 100);
        assert!(cmp.audio_score.is_none());
        assert_eq!(cmp.overall_match_score, 100);
        assert!(cmp
            .anomalies
            .iter()
            .any(|a| a.code == AnomalyCode::NoAudio && a.severity == AnomalySeverity::Info));
    }

    #[test]
    fn test_compare_remake_asmr_and_bgm_raw_clip_rms() {
        let src_audio = AudioForensics {
            duration_sec: 3.0,
            rms_dbfs: -20.0,
            peak_dbfs: -3.0,
            silent_ratio: 0.1,
            speech_ratio: 0.75,
            voice_segments: Vec::new(),
            music_present: false,
            bpm: None,
            beat_times_sec: Vec::new(),
            beat_sync_ratio: None,
            sfx_hits: Vec::new(),
            transcript: None,
        };
        let out_audio = AudioForensics {
            duration_sec: 3.0,
            rms_dbfs: -24.0,
            peak_dbfs: -4.0,
            silent_ratio: 0.05,
            speech_ratio: 0.05,
            voice_segments: Vec::new(),
            music_present: false,
            bpm: None,
            beat_times_sec: Vec::new(),
            beat_sync_ratio: None,
            sfx_hits: Vec::new(),
            transcript: None,
        };
        let src = make_report(
            vec![
                make_shot(0, 0.0, 1.5, CameraMotionKind::PushIn, 0.1, Some(-20.0), true),
                make_shot(1, 1.5, 3.0, CameraMotionKind::Static, 0.1, Some(-20.0), true),
            ],
            true,
            Some(src_audio),
        );
        let out = make_report(
            vec![
                make_shot(0, 0.0, 1.5, CameraMotionKind::PushIn, 0.96, Some(-24.0), false),
                make_shot(1, 1.5, 3.0, CameraMotionKind::Static, 0.1, Some(-24.0), true),
            ],
            true,
            Some(out_audio),
        );
        let planned = [
            PlannedShotRef {
                shot_index: 0,
                duration_sec: 1.5,
                camera_angle: "push in".to_string(),
                has_script: true,
                script_vi: String::new(),
            },
            PlannedShotRef {
                shot_index: 1,
                duration_sec: 1.5,
                camera_angle: "static".to_string(),
                has_script: true,
                script_vi: String::new(),
            },
        ];
        let raw_rms = [Some(-58.0), Some(-22.0)];

        let voice_ctx = CompareContext {
            planned_shots: &planned,
            voice_preset: "vi_female_natural",
            bgm_enabled: true,
            raw_clip_rms_dbfs: &raw_rms,
        };
        let voice_cmp = compare_remake(ReferenceTarget::SourceVideo(&src), &out, &voice_ctx);
        assert!(voice_cmp.anomalies.iter().any(|a| {
            a.code == AnomalyCode::SilentSpeechClip && a.shot_index == Some(0)
        }));
        assert!(!voice_cmp.anomalies.iter().any(|a| {
            a.code == AnomalyCode::SilentSpeechClip && a.shot_index == Some(1)
        }));
        assert!(voice_cmp.anomalies.iter().any(|a| {
            a.code == AnomalyCode::FrozenClip && a.shot_index == Some(0)
        }));

        let asmr_ctx = CompareContext {
            planned_shots: &planned,
            voice_preset: "asmr_no_voice",
            bgm_enabled: true,
            raw_clip_rms_dbfs: &raw_rms,
        };
        let asmr_cmp = compare_remake(ReferenceTarget::SourceVideo(&src), &out, &asmr_ctx);
        assert!(
            !asmr_cmp
                .anomalies
                .iter()
                .any(|a| a.code == AnomalyCode::SilentSpeechClip)
        );
        assert_eq!(asmr_cmp.audio_score, Some(100));
    }

    #[test]
    fn test_compare_remake_planned_pinned_and_zero_shots() {
        let empty = make_report(Vec::new(), false, None);
        let ctx = CompareContext {
            planned_shots: &[],
            voice_preset: "vi_female_natural",
            bgm_enabled: false,
            raw_clip_rms_dbfs: &[],
        };
        let empty_cmp = compare_remake(ReferenceTarget::PinnedFormula(&empty), &empty, &ctx);
        assert_eq!(empty_cmp.compared_against, ComparedAgainst::PinnedFormula);
        assert_eq!(empty_cmp.overall_match_score, 100);
        assert!(empty_cmp.audio_score.is_none());

        let out_audio = AudioForensics {
            duration_sec: 3.0,
            rms_dbfs: -20.0,
            peak_dbfs: -2.0,
            silent_ratio: 0.1,
            speech_ratio: 0.5,
            voice_segments: Vec::new(),
            music_present: true,
            bpm: Some(120.0),
            beat_times_sec: vec![0.5, 1.0, 1.5],
            beat_sync_ratio: Some(0.8),
            sfx_hits: Vec::new(),
            transcript: None,
        };
        let out = make_report(
            vec![
                make_shot(0, 0.0, 1.5, CameraMotionKind::Static, 0.95, Some(-20.0), true),
                make_shot(1, 1.5, 3.0, CameraMotionKind::PanRight, 0.1, Some(-20.0), true),
            ],
            true,
            Some(out_audio),
        );
        let planned = [
            PlannedShotRef {
                shot_index: 0,
                duration_sec: 1.5,
                camera_angle: "đẩy vào chậm".to_string(),
                has_script: true,
                script_vi: String::new(),
            },
            PlannedShotRef {
                shot_index: 1,
                duration_sec: 1.5,
                camera_angle: "lia trái".to_string(),
                has_script: true,
                script_vi: String::new(),
            },
        ];
        // With bgm_enabled and missing raw RMS for shot 0, must NOT fall back to masked -20 dBFS.
        let planned_ctx = CompareContext {
            planned_shots: &planned,
            voice_preset: "vi_female_natural",
            bgm_enabled: true,
            raw_clip_rms_dbfs: &[None, Some(-58.0)],
        };
        let cmp = compare_remake(ReferenceTarget::PlannedShots(&planned), &out, &planned_ctx);
        assert_eq!(cmp.compared_against, ComparedAgainst::PlannedShots);
        assert!(cmp.shot_rows[0].rms_dbfs.is_none());
        assert!(cmp
            .anomalies
            .iter()
            .any(|a| a.code == AnomalyCode::FrozenClip && a.shot_index == Some(0)));
        assert!(cmp
            .anomalies
            .iter()
            .any(|a| a.code == AnomalyCode::SilentSpeechClip && a.shot_index == Some(1)));
        assert!(!cmp
            .anomalies
            .iter()
            .any(|a| a.code == AnomalyCode::SilentSpeechClip && a.shot_index == Some(0)));
    }

    #[test]
    fn test_compare_remake_vietnamese_labels_and_one_based_shot_index() {
        let audio = AudioForensics {
            duration_sec: 4.5,
            rms_dbfs: -20.0,
            peak_dbfs: -3.0,
            silent_ratio: 0.1,
            speech_ratio: 0.6,
            voice_segments: Vec::new(),
            music_present: false,
            bpm: None,
            beat_times_sec: Vec::new(),
            beat_sync_ratio: None,
            sfx_hits: Vec::new(),
            transcript: None,
        };
        let src = make_report(
            vec![
                make_shot(0, 0.0, 1.5, CameraMotionKind::PushIn, 0.1, Some(-20.0), true),
                make_shot(1, 1.5, 3.0, CameraMotionKind::PushIn, 0.1, Some(-20.0), false),
                make_shot(2, 3.0, 4.5, CameraMotionKind::PushIn, 0.1, Some(-20.0), false),
            ],
            true,
            Some(audio.clone()),
        );
        let out = make_report(
            vec![
                make_shot(0, 0.0, 1.5, CameraMotionKind::Static, 0.96, Some(-60.0), false),
                make_shot(1, 1.5, 3.0, CameraMotionKind::PanLeft, 0.1, Some(-20.0), false),
                make_shot(
                    2,
                    3.0,
                    4.5,
                    CameraMotionKind::KenBurnsStill,
                    0.1,
                    Some(-20.0),
                    false,
                ),
            ],
            true,
            Some(audio),
        );
        let ctx = CompareContext {
            planned_shots: &[],
            voice_preset: "vi_female_natural",
            bgm_enabled: false,
            raw_clip_rms_dbfs: &[],
        };
        let cmp = compare_remake(ReferenceTarget::SourceVideo(&src), &out, &ctx);
        let all_text: String = cmp
            .anomalies
            .iter()
            .map(|a| a.message_vi.as_str())
            .chain(cmp.shot_rows.iter().map(|r| r.note_vi.as_str()))
            .collect::<Vec<_>>()
            .join("\n");
        assert!(all_text.contains("Cảnh 1"), "missing Cảnh 1 in:\n{all_text}");
        assert!(
            all_text.contains("Đẩy vào"),
            "missing Đẩy vào in:\n{all_text}"
        );
        assert!(
            all_text.contains("Lia trái"),
            "missing Lia trái in:\n{all_text}"
        );
        assert!(
            !all_text.contains("Cảnh 0") && !all_text.contains("cảnh 0"),
            "found 0-based Cảnh 0 in:\n{all_text}"
        );
        for debug_name in ["PushIn", "PanLeft", "KenBurnsStill", "Static"] {
            assert!(
                !all_text.contains(debug_name),
                "found raw Debug enum {debug_name} in:\n{all_text}"
            );
        }

        // Also verify compare_against_planned emits 1-based Cảnh 1 and Vietnamese labels.
        let planned = [
            PlannedShotRef {
                shot_index: 0,
                duration_sec: 1.5,
                camera_angle: "push in".to_string(),
                has_script: true,
                script_vi: String::new(),
            },
            PlannedShotRef {
                shot_index: 1,
                duration_sec: 1.5,
                camera_angle: "push in".to_string(),
                has_script: false,
                script_vi: String::new(),
            },
        ];
        let planned_out = make_report(out.shots[..2].to_vec(), true, src.audio.clone());
        let planned_cmp = compare_remake(ReferenceTarget::PlannedShots(&planned), &planned_out, &ctx);
        let planned_text: String = planned_cmp
            .anomalies
            .iter()
            .map(|a| a.message_vi.as_str())
            .chain(planned_cmp.shot_rows.iter().map(|r| r.note_vi.as_str()))
            .collect::<Vec<_>>()
            .join("\n");
        assert!(
            planned_text.contains("Cảnh 1") && planned_text.contains("Đẩy vào"),
            "missing Vietnamese labels in planned comparison:\n{planned_text}"
        );
        assert!(
            !planned_text.contains("Cảnh 0")
                && !planned_text.contains("cảnh 0")
                && !planned_text.contains("PushIn")
                && !planned_text.contains("PanLeft"),
            "found raw index or Debug enum in planned comparison:\n{planned_text}"
        );
    }

    #[test]
    fn test_compare_remake_unmeasured_speech_does_not_dilute_silent_penalty() {
        let audio = AudioForensics {
            duration_sec: 3.0,
            rms_dbfs: -20.0,
            peak_dbfs: -3.0,
            silent_ratio: 0.1,
            speech_ratio: 0.6,
            voice_segments: Vec::new(),
            music_present: false,
            bpm: None,
            beat_times_sec: Vec::new(),
            beat_sync_ratio: None,
            sfx_hits: Vec::new(),
            transcript: None,
        };
        let two_src = make_report(
            vec![
                make_shot(0, 0.0, 1.5, CameraMotionKind::Static, 0.1, Some(-20.0), true),
                make_shot(1, 1.5, 3.0, CameraMotionKind::Static, 0.1, Some(-20.0), true),
            ],
            true,
            Some(audio.clone()),
        );
        let two_out = make_report(
            vec![
                make_shot(0, 0.0, 1.5, CameraMotionKind::Static, 0.1, Some(-20.0), true),
                make_shot(1, 1.5, 3.0, CameraMotionKind::Static, 0.1, Some(-20.0), true),
            ],
            true,
            Some(audio.clone()),
        );
        let planned_two = [
            PlannedShotRef {
                shot_index: 0,
                duration_sec: 1.5,
                camera_angle: "static".to_string(),
                has_script: true,
                script_vi: String::new(),
            },
            PlannedShotRef {
                shot_index: 1,
                duration_sec: 1.5,
                camera_angle: "static".to_string(),
                has_script: true,
                script_vi: String::new(),
            },
        ];

        // 1 silent + 1 unmeasured (None) must yield ok_ratio = 0.0 (same as 1 silent + 0 ok).
        let unmeasured_ctx = CompareContext {
            planned_shots: &planned_two,
            voice_preset: "vi_female_natural",
            bgm_enabled: true,
            raw_clip_rms_dbfs: &[Some(-58.0), None],
        };
        let unmeasured_cmp =
            compare_remake(ReferenceTarget::SourceVideo(&two_src), &two_out, &unmeasured_ctx);

        // Compare against 2 measured shots where 1 is silent and 1 is audible (ok_ratio = 0.5).
        let diluted_ctx = CompareContext {
            planned_shots: &planned_two,
            voice_preset: "vi_female_natural",
            bgm_enabled: true,
            raw_clip_rms_dbfs: &[Some(-58.0), Some(-22.0)],
        };
        let diluted_cmp =
            compare_remake(ReferenceTarget::SourceVideo(&two_src), &two_out, &diluted_ctx);

        // Expected: (0.45 * 1.0 + 0.35 * 0.0) / 0.80 = 0.5625 -> 56 (NOT (0.45 + 0.175) / 0.80 = 78).
        assert_eq!(unmeasured_cmp.audio_score, Some(56));
        assert_eq!(diluted_cmp.audio_score, Some(78));
    }
}

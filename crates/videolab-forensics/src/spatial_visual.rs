use std::collections::HashSet;

use crate::media_pipe::DecodedFrame320;
use crate::models::{
    CameraMotionKind, CandidateFrame, ForensicShot, ProductionGuess, ProductionKind,
    SpatialMetrics, VideoForensicsReport,
};

fn sanitize_nonneg(v: f64) -> f64 {
    if v.is_finite() && v > 0.0 {
        v
    } else {
        0.0
    }
}

pub fn compute_spatial_metrics(frame: &DecodedFrame320) -> SpatialMetrics {
    let w = frame.width;
    let h = frame.height;
    let expected = w.checked_mul(h).and_then(|px| px.checked_mul(3));
    if w == 0 || h == 0 || expected.is_none_or(|len| frame.rgb.len() < len) {
        return SpatialMetrics {
            sharpness: 0.0,
            noise_sigma: 0.0,
            flat_ratio: 1.0,
            palette95: 0,
            saturation: 0.0,
            safe_zone_clean_score: 1.0,
        };
    }

    let px_count = w * h;
    let mut gray = Vec::with_capacity(px_count);
    let mut color_bins = [0u32; 4096];
    let mut sat_sum = 0.0f64;

    for chunk in frame.rgb[..px_count * 3].as_chunks::<3>().0 {
        let r = chunk[0];
        let g = chunk[1];
        let b = chunk[2];
        gray.push(0.299 * r as f64 + 0.587 * g as f64 + 0.114 * b as f64);

        let bin = ((r >> 4) as usize) * 256 + ((g >> 4) as usize) * 16 + ((b >> 4) as usize);
        color_bins[bin] += 1;

        let max_c = r.max(g).max(b);
        let min_c = r.min(g).min(b);
        if max_c > 0 {
            sat_sum += (max_c - min_c) as f64 / max_c as f64;
        }
    }

    let saturation = (sat_sum / px_count as f64).clamp(0.0, 1.0);

    // 4-bit quantized palette covering 95% of pixels.
    let mut nonzero: Vec<u32> = color_bins.into_iter().filter(|&c| c > 0).collect();
    nonzero.sort_unstable_by(|a, b| b.cmp(a));
    let target_px = (px_count as f64 * 0.95).ceil() as u64;
    let mut covered = 0u64;
    let mut palette95 = 0usize;
    for cnt in nonzero {
        covered += cnt as u64;
        palette95 += 1;
        if covered >= target_px {
            break;
        }
    }

    // Flat ratio: fraction of 8x8 luminance blocks with variance < 4.0.
    let bx_count = w / 8;
    let by_count = h / 8;
    let flat_ratio = if bx_count > 0 && by_count > 0 {
        let total_blocks = bx_count * by_count;
        let mut flat_blocks = 0usize;
        for by in 0..by_count {
            for bx in 0..bx_count {
                let mut sum = 0.0f64;
                let mut sum_sq = 0.0f64;
                for dy in 0..8 {
                    let row_off = (by * 8 + dy) * w + bx * 8;
                    for dx in 0..8 {
                        let v = gray[row_off + dx];
                        sum += v;
                        sum_sq += v * v;
                    }
                }
                let mean = sum / 64.0;
                let var = (sum_sq / 64.0 - mean * mean).max(0.0);
                if var < 4.0 {
                    flat_blocks += 1;
                }
            }
        }
        flat_blocks as f64 / total_blocks as f64
    } else {
        let mut sum = 0.0f64;
        let mut sum_sq = 0.0f64;
        for &v in &gray {
            sum += v;
            sum_sq += v * v;
        }
        let mean = sum / px_count as f64;
        let var = (sum_sq / px_count as f64 - mean * mean).max(0.0);
        if var < 4.0 {
            1.0
        } else {
            0.0
        }
    };

    if w < 3 || h < 3 {
        return SpatialMetrics {
            sharpness: 0.0,
            noise_sigma: 0.0,
            flat_ratio,
            palette95,
            saturation,
            safe_zone_clean_score: 1.0,
        };
    }

    // TikTok/Reels overlay strips: top 12%, bottom 22%, right 15%.
    let top_end = (h as f64 * 0.12).round() as usize;
    let bottom_start = h.saturating_sub((h as f64 * 0.22).round() as usize);
    let right_start = w.saturating_sub((w as f64 * 0.15).round() as usize);

    let mut lap_sum = 0.0f64;
    let mut lap_sum_sq = 0.0f64;
    let mut lap_count = 0usize;
    let mut lap_all_sum = 0.0f64;
    let mut lap_all_sum_sq = 0.0f64;
    let mut lap_all_count = 0usize;

    let mut immerkaer_sum = 0.0f64;
    let mut overlay_edge_sum = 0.0f64;
    let mut overlay_edge_count = 0usize;
    let mut center_edge_sum = 0.0f64;
    let mut center_edge_count = 0usize;

    for y in 1..(h - 1) {
        let row_prev = (y - 1) * w;
        let row_curr = y * w;
        let row_next = (y + 1) * w;
        for x in 1..(w - 1) {
            let p00 = gray[row_prev + x - 1];
            let p01 = gray[row_prev + x];
            let p02 = gray[row_prev + x + 1];
            let p10 = gray[row_curr + x - 1];
            let p11 = gray[row_curr + x];
            let p12 = gray[row_curr + x + 1];
            let p20 = gray[row_next + x - 1];
            let p21 = gray[row_next + x];
            let p22 = gray[row_next + x + 1];

            // Discrete 3x3 Laplacian [0,1,0; 1,-4,1; 0,1,0].
            let lap = p01 + p10 - 4.0 * p11 + p12 + p21;
            lap_all_sum += lap;
            lap_all_sum_sq += lap * lap;
            lap_all_count += 1;

            // Immerkaer 3x3 fast noise mask [1,-2,1; -2,4,-2; 1,-2,1].
            let noise_resp = p00 - 2.0 * p01 + p02 - 2.0 * p10 + 4.0 * p11 - 2.0 * p12 + p20
                - 2.0 * p21
                + p22;
            immerkaer_sum += noise_resp.abs();

            // 3x3 Sobel gradient magnitude, guarded with 1-px forward difference so
            // Nyquist 1-px checkerboard overlays (which cancel in 3x3 Sobel) are still caught.
            let gx = -p00 + p02 - 2.0 * p10 + 2.0 * p12 - p20 + p22;
            let gy = -p00 - 2.0 * p01 - p02 + p20 + 2.0 * p21 + p22;
            let sobel_mag = (gx * gx + gy * gy).sqrt();
            let fwd_mag = (p12 - p11).hypot(p21 - p11);
            let mag = sobel_mag.max(fwd_mag);

            let in_overlay = y < top_end || y >= bottom_start || x >= right_start;
            if in_overlay {
                overlay_edge_sum += mag;
                overlay_edge_count += 1;
            } else {
                lap_sum += lap;
                lap_sum_sq += lap * lap;
                lap_count += 1;

                center_edge_sum += mag;
                center_edge_count += 1;
            }
        }
    }

    let sharpness = if lap_count > 0 {
        let mean = lap_sum / lap_count as f64;
        (lap_sum_sq / lap_count as f64 - mean * mean).max(0.0)
    } else if lap_all_count > 0 {
        let mean = lap_all_sum / lap_all_count as f64;
        (lap_all_sum_sq / lap_all_count as f64 - mean * mean).max(0.0)
    } else {
        0.0
    };

    let noise_denom = 6.0 * (w - 2) as f64 * (h - 2) as f64;
    let noise_sigma = if noise_denom > 0.0 {
        (std::f64::consts::FRAC_PI_2.sqrt() * immerkaer_sum / noise_denom).max(0.0)
    } else {
        0.0
    };

    let safe_zone_clean_score = if overlay_edge_count == 0 {
        1.0
    } else {
        let overlay_edge = overlay_edge_sum / overlay_edge_count as f64;
        let center_edge = if center_edge_count > 0 {
            center_edge_sum / center_edge_count as f64
        } else {
            0.0
        };
        let edge_ratio_penalty = (overlay_edge / (center_edge + 10.0) * 0.45).max(0.0);
        (1.0 - edge_ratio_penalty).clamp(0.05, 1.0)
    };

    SpatialMetrics {
        sharpness,
        noise_sigma,
        flat_ratio,
        palette95,
        saturation,
        safe_zone_clean_score,
    }
}

pub fn infer_production_guess(shots: &[ForensicShot]) -> ProductionGuess {
    if shots.is_empty() {
        return ProductionGuess {
            kind: ProductionKind::Mixed,
            confidence: 0.0,
            evidence_vi: vec!["Chưa có cảnh nào để phân loại nguồn sản xuất.".to_string()],
        };
    }

    let total_dur: f64 = shots.iter().map(|s| sanitize_nonneg(s.duration_sec)).sum();
    let use_dur_weights = total_dur > 1e-6;
    let denom = if use_dur_weights {
        total_dur
    } else {
        shots.len() as f64
    };

    let mut avg_flat = 0.0f64;
    let mut avg_palette = 0.0f64;
    let mut avg_noise = 0.0f64;
    let mut avg_dup = 0.0f64;
    let mut kb_weight = 0.0f64;
    let mut graphic_weight = 0.0f64;

    for s in shots {
        let w = if use_dur_weights {
            sanitize_nonneg(s.duration_sec)
        } else {
            1.0
        };
        let flat = sanitize_nonneg(s.spatial.flat_ratio).min(1.0);
        let pal = s.spatial.palette95 as f64;
        let noise = sanitize_nonneg(s.spatial.noise_sigma);
        let dup = sanitize_nonneg(s.dup_frame_ratio).min(1.0);

        avg_flat += flat * w;
        avg_palette += pal * w;
        avg_noise += noise * w;
        avg_dup += dup * w;

        if s.camera.kind == CameraMotionKind::KenBurnsStill {
            kb_weight += w;
        }
        if flat >= 0.55 && s.spatial.palette95 <= 64 {
            graphic_weight += w;
        }
    }

    avg_flat /= denom;
    avg_palette /= denom;
    avg_noise /= denom;
    avg_dup /= denom;
    let kb_ratio = kb_weight / denom;
    let graphic_ratio = graphic_weight / denom;

    if (avg_flat >= 0.55 && avg_palette <= 64.0 && avg_noise < 2.0) || graphic_ratio >= 0.65 {
        let conf = (0.58 + (avg_flat - 0.5).max(0.0) * 0.5 + (1.0 - (avg_palette / 100.0).min(1.0)) * 0.2)
            .clamp(0.45, 0.95);
        ProductionGuess {
            kind: ProductionKind::CodeGraphic,
            confidence: conf,
            evidence_vi: vec![
                format!("Tỷ lệ vùng phẳng cao ({:.0}%).", avg_flat * 100.0),
                format!("Bảng màu 95% gọn ({avg_palette:.0} màu), nhiễu thấp ({avg_noise:.2})."),
            ],
        }
    } else if kb_ratio >= 0.50 || (avg_dup >= 0.65 && avg_flat < 0.75) {
        let conf = (0.55 + kb_ratio * 0.25 + avg_dup * 0.15).clamp(0.45, 0.92);
        ProductionGuess {
            kind: ProductionKind::StillMotion,
            confidence: conf,
            evidence_vi: vec![
                format!("Tỷ lệ cảnh Ken Burns / ảnh tĩnh chuyển động: {:.0}%.", kb_ratio * 100.0),
                format!("Tỷ lệ khung hình trùng cao ({:.0}%).", avg_dup * 100.0),
            ],
        }
    } else if avg_noise < 1.2 && (0.22..0.65).contains(&avg_flat) && avg_palette > 40.0 {
        let conf = (0.50 + (1.2 - avg_noise).max(0.0) * 0.25).clamp(0.40, 0.85);
        ProductionGuess {
            kind: ProductionKind::AiGenerated,
            confidence: conf,
            evidence_vi: vec![
                format!("Nhiễu cảm biến rất thấp ({avg_noise:.2}) nhưng màu sắc đa dạng ({avg_palette:.0} màu)."),
                format!("Mức độ vùng mịn trung bình ({:.0}%), đặc trưng video tổng hợp AI.", avg_flat * 100.0),
            ],
        }
    } else if avg_noise >= 1.5 && avg_flat < 0.45 && avg_palette >= 80.0 {
        let conf = (0.55 + (avg_noise / 6.0).min(0.20) + (0.45 - avg_flat).max(0.0) * 0.35)
            .clamp(0.45, 0.92);
        ProductionGuess {
            kind: ProductionKind::LiveAction,
            confidence: conf,
            evidence_vi: vec![
                format!("Nhiễu cảm biến tự nhiên ({avg_noise:.2}) và bảng màu rộng ({avg_palette:.0} màu)."),
                format!("Tỷ lệ vùng phẳng thấp ({:.0}%), phù hợp cảnh quay thật.", avg_flat * 100.0),
            ],
        }
    } else {
        ProductionGuess {
            kind: ProductionKind::Mixed,
            confidence: 0.45,
            evidence_vi: vec![
                format!(
                    "Chỉ số pha trộn: vùng phẳng {:.0}%, bảng màu {:.0}, nhiễu {:.2}, trùng khung {:.0}%.",
                    avg_flat * 100.0,
                    avg_palette,
                    avg_noise,
                    avg_dup * 100.0
                ),
            ],
        }
    }
}

pub fn pick_best_product_frames(
    report: &VideoForensicsReport,
    max_count: usize,
) -> Vec<CandidateFrame> {
    if max_count == 0 || report.shots.is_empty() {
        return Vec::new();
    }

    let mut eligible: Vec<&ForensicShot> = report
        .shots
        .iter()
        .filter(|s| {
            s.duration_sec.is_finite()
                && s.duration_sec >= 0.2
                && s.dup_frame_ratio.is_finite()
                && s.dup_frame_ratio <= 0.92
        })
        .collect();

    if eligible.is_empty() {
        eligible = report
            .shots
            .iter()
            .filter(|s| s.duration_sec.is_finite() && s.duration_sec >= 0.2)
            .collect();
    }
    if eligible.is_empty() {
        eligible = report.shots.iter().collect();
    }

    eligible.sort_by(|a, b| {
        let score_a =
            sanitize_nonneg(a.spatial.sharpness) * sanitize_nonneg(a.spatial.safe_zone_clean_score);
        let score_b =
            sanitize_nonneg(b.spatial.sharpness) * sanitize_nonneg(b.spatial.safe_zone_clean_score);
        score_b
            .total_cmp(&score_a)
            .then_with(|| {
                sanitize_nonneg(b.spatial.safe_zone_clean_score)
                    .total_cmp(&sanitize_nonneg(a.spatial.safe_zone_clean_score))
            })
            .then_with(|| a.shot_index.cmp(&b.shot_index))
    });

    let mut seen = HashSet::new();
    let mut out = Vec::with_capacity(max_count.min(eligible.len()));
    for s in eligible {
        if !seen.insert(s.shot_index) {
            continue;
        }
        let timestamp_sec = if s.peak_frame_sec.is_finite() && s.peak_frame_sec >= 0.0 {
            s.peak_frame_sec
        } else {
            sanitize_nonneg(s.start_sec) + sanitize_nonneg(s.duration_sec) * 0.5
        };
        let pan_x = if s.camera.pan_x_pct.is_finite() {
            s.camera.pan_x_pct.abs()
        } else {
            0.0
        };
        let pan_y = if s.camera.pan_y_pct.is_finite() {
            s.camera.pan_y_pct.abs()
        } else {
            0.0
        };
        let zoom = if s.camera.net_zoom_pct.is_finite() {
            s.camera.net_zoom_pct.abs()
        } else {
            0.0
        };
        let stability = if s.camera.stability_score.is_finite() {
            s.camera.stability_score.clamp(0.0, 1.0)
        } else {
            0.5
        };
        let motion_mag = (pan_x + pan_y + zoom * 0.5) / 100.0;
        let motion_blur_penalty = (motion_mag * 0.5 + (1.0 - stability) * 0.5).clamp(0.0, 1.0);

        out.push(CandidateFrame {
            timestamp_sec,
            shot_index: s.shot_index,
            sharpness: sanitize_nonneg(s.spatial.sharpness),
            safe_zone_score: sanitize_nonneg(s.spatial.safe_zone_clean_score).min(1.0),
            motion_blur_penalty,
        });
        if out.len() >= max_count {
            break;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use super::*;
    use crate::models::{CameraTrajectory, MotionRegime, TransitionKind};

    fn make_base_frame(w: usize, h: usize, overlay_checker: bool) -> DecodedFrame320 {
        let mut rgb = vec![128u8; w * h * 3];
        let top_end = (h as f64 * 0.12).round() as usize;
        let bottom_start = h.saturating_sub((h as f64 * 0.22).round() as usize);
        let right_start = w.saturating_sub((w as f64 * 0.15).round() as usize);

        for y in 0..h {
            for x in 0..w {
                let in_overlay = y < top_end || y >= bottom_start || x >= right_start;
                let idx = (y * w + x) * 3;
                if in_overlay {
                    if overlay_checker {
                        let v = if (x + y) % 2 == 0 { 250u8 } else { 5u8 };
                        rgb[idx] = v;
                        rgb[idx + 1] = v;
                        rgb[idx + 2] = v;
                    } else {
                        rgb[idx] = 128;
                        rgb[idx + 1] = 128;
                        rgb[idx + 2] = 128;
                    }
                } else {
                    // Crisp product-like pattern in safe zone.
                    let grid = ((x / 8) + (y / 8)) % 2;
                    let c = if grid == 0 { 200u8 } else { 60u8 };
                    rgb[idx] = c;
                    rgb[idx + 1] = c.saturating_sub(20);
                    rgb[idx + 2] = c.saturating_sub(40);
                }
            }
        }
        DecodedFrame320 {
            index: 0,
            timestamp_sec: 0.0,
            width: w,
            height: h,
            rgb,
        }
    }

    fn make_shot(
        shot_index: usize,
        duration_sec: f64,
        dup_frame_ratio: f64,
        sharpness: f64,
        safe_zone_clean_score: f64,
    ) -> ForensicShot {
        let start = shot_index as f64 * 2.0;
        ForensicShot {
            shot_index,
            start_sec: start,
            end_sec: start + duration_sec,
            duration_sec,
            transition_in: if shot_index == 0 {
                TransitionKind::Start
            } else {
                TransitionKind::HardCut
            },
            camera: CameraTrajectory {
                kind: CameraMotionKind::Static,
                net_zoom_pct: 0.0,
                pan_x_pct: 0.0,
                pan_y_pct: 0.0,
                stability_score: 0.9,
            },
            motion_regime: MotionRegime::AnchoredPose,
            dup_frame_ratio,
            spatial: SpatialMetrics {
                sharpness,
                noise_sigma: 2.5,
                flat_ratio: 0.2,
                palette95: 120,
                saturation: 0.5,
                safe_zone_clean_score,
            },
            has_speech: false,
            rms_dbfs: None,
            peak_frame_sec: start + duration_sec * 0.5,
            spoken_text: None,
        }
    }

    #[test]
    fn test_safe_zone_clean_score_penalizes_tiktok_overlay_edges_and_picks_sharp_frames() {
        let clean_frame = make_base_frame(180, 320, false);
        let busy_frame = make_base_frame(180, 320, true);

        let clean = compute_spatial_metrics(&clean_frame);
        let busy = compute_spatial_metrics(&busy_frame);

        assert!(
            clean.safe_zone_clean_score > busy.safe_zone_clean_score + 0.15,
            "expected clean ({}) > busy ({}) + 0.15",
            clean.safe_zone_clean_score,
            busy.safe_zone_clean_score
        );
        assert!(clean.sharpness > 0.0);

        let report = VideoForensicsReport {
            schema_version: 1,
            duration_sec: 10.0,
            width: 180,
            height: 320,
            fps: 30.0,
            has_audio: false,
            truncated: false,
            shots: vec![
                make_shot(0, 1.5, 0.96, 999.0, 1.0), // skipped: dup > 0.92
                make_shot(1, 1.5, 0.10, 100.0, 0.9), // score = 90
                make_shot(2, 1.5, 0.10, 200.0, 0.8), // score = 160
                make_shot(3, 0.1, 0.10, 999.0, 1.0), // skipped: duration < 0.2
                make_shot(4, 1.5, 0.10, 150.0, 0.9), // score = 135
                make_shot(5, 1.5, 0.10, 80.0, 0.5),  // score = 40
            ],
            avg_shot_sec: 1.5,
            transition_counts: HashMap::new(),
            production_guess: ProductionGuess {
                kind: ProductionKind::LiveAction,
                confidence: 0.8,
                evidence_vi: Vec::new(),
            },
            audio: None,
            candidate_frames: Vec::new(),
            analysis_ms: 0,
            warnings: Vec::new(),
        };

        let picked = pick_best_product_frames(&report, 3);
        let ids: Vec<usize> = picked.iter().map(|c| c.shot_index).collect();
        assert_eq!(ids, vec![2, 4, 1]);
    }

    #[test]
    fn test_pick_best_product_frames_fallback_when_all_static() {
        let report = VideoForensicsReport {
            schema_version: 1,
            duration_sec: 4.0,
            width: 180,
            height: 320,
            fps: 30.0,
            has_audio: false,
            truncated: false,
            shots: vec![
                make_shot(0, 2.0, 0.98, 50.0, 0.9),
                make_shot(1, 2.0, 0.99, 200.0, 0.9),
            ],
            avg_shot_sec: 2.0,
            transition_counts: HashMap::new(),
            production_guess: ProductionGuess {
                kind: ProductionKind::StillMotion,
                confidence: 0.7,
                evidence_vi: Vec::new(),
            },
            audio: None,
            candidate_frames: Vec::new(),
            analysis_ms: 0,
            warnings: Vec::new(),
        };
        let picked = pick_best_product_frames(&report, 1);
        assert_eq!(picked.len(), 1);
        assert_eq!(picked[0].shot_index, 1);
    }

    #[test]
    fn test_infer_production_guess_categories() {
        let mut graphic = make_shot(0, 2.0, 0.1, 120.0, 0.9);
        graphic.spatial.flat_ratio = 0.8;
        graphic.spatial.palette95 = 12;
        graphic.spatial.noise_sigma = 0.2;
        assert_eq!(
            infer_production_guess(&[graphic]).kind,
            ProductionKind::CodeGraphic
        );

        let mut still = make_shot(0, 2.0, 0.85, 100.0, 0.9);
        still.camera.kind = CameraMotionKind::KenBurnsStill;
        assert_eq!(
            infer_production_guess(&[still]).kind,
            ProductionKind::StillMotion
        );

        let live = make_shot(0, 2.0, 0.05, 120.0, 0.8);
        assert_eq!(
            infer_production_guess(&[live]).kind,
            ProductionKind::LiveAction
        );
    }

    #[test]
    fn test_spatial_tiny_frame_and_empty_guess() {
        let tiny = DecodedFrame320 {
            index: 0,
            timestamp_sec: 0.0,
            width: 2,
            height: 2,
            rgb: vec![100; 12],
        };
        let m = compute_spatial_metrics(&tiny);
        assert!(m.sharpness.is_finite() && m.noise_sigma.is_finite());
        assert!(m.safe_zone_clean_score.is_finite());
        let guess = infer_production_guess(&[]);
        assert_eq!(guess.kind, ProductionKind::Mixed);
        assert!(!guess.evidence_vi.is_empty());
    }
}

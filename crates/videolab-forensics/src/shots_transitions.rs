use crate::media_pipe::DecodedFrame320;
use crate::models::TransitionKind;

const THUMB_MAX_DIM: usize = 96;
const MIN_SHOT_SEC: f64 = 0.35;
const LOCAL_MEDIAN_RADIUS: usize = 6;
const DARK_LUMA_THRESHOLD: f32 = 18.0;
const BRIGHT_LUMA_THRESHOLD: f32 = 238.0;
const CHANGED_PIXEL_DELTA: i32 = 24;
const LETTERBOX_VAR_THRESHOLD: f64 = 12.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CropBox {
    pub x: usize,
    pub y: usize,
    pub w: usize,
    pub h: usize,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Thumb96 {
    pub timestamp_sec: f64,
    pub width: usize,
    pub height: usize,
    pub gray: Vec<u8>,
    pub hist64: [f32; 64],
    pub mean_luma: f32,
}

#[derive(Debug, Clone, Copy)]
struct PairStats {
    bhat: f64,
    luma_mad: f64,
    changed_frac: f64,
    score: f64,
}

#[derive(Debug, Clone, Copy)]
struct SplitCandidate {
    ts: f64,
    kind: TransitionKind,
    strength: f64,
    priority: u8,
}

fn sanitize_ts(ts: f64) -> f64 {
    if ts.is_finite() && ts >= 0.0 {
        ts
    } else {
        0.0
    }
}

pub fn downscale_to_thumb96(frame: &DecodedFrame320) -> Thumb96 {
    let ts = sanitize_ts(frame.timestamp_sec);
    let expected_rgb = frame
        .width
        .checked_mul(frame.height)
        .and_then(|px| px.checked_mul(3));
    if frame.width == 0
        || frame.height == 0
        || expected_rgb.is_none_or(|len| frame.rgb.len() < len)
    {
        return Thumb96 {
            timestamp_sec: ts,
            width: 0,
            height: 0,
            gray: Vec::new(),
            hist64: [0.0; 64],
            mean_luma: 0.0,
        };
    }

    let (tw, th) = if frame.width >= frame.height {
        let tw = frame.width.clamp(1, THUMB_MAX_DIM);
        let th = ((frame.height as f64 * tw as f64 / frame.width as f64).round() as usize)
            .clamp(1, THUMB_MAX_DIM);
        (tw, th)
    } else {
        let th = frame.height.clamp(1, THUMB_MAX_DIM);
        let tw = ((frame.width as f64 * th as f64 / frame.height as f64).round() as usize)
            .clamp(1, THUMB_MAX_DIM);
        (tw, th)
    };

    let out_px = tw * th;
    let mut gray = Vec::with_capacity(out_px);
    let mut hist_counts = [0u32; 64];
    let mut luma_sum = 0.0f64;

    for oy in 0..th {
        let sy0 = oy * frame.height / th;
        let sy1 = ((oy + 1) * frame.height / th)
            .max(sy0 + 1)
            .min(frame.height);
        for ox in 0..tw {
            let sx0 = ox * frame.width / tw;
            let sx1 = ((ox + 1) * frame.width / tw)
                .max(sx0 + 1)
                .min(frame.width);

            let mut rs = 0u64;
            let mut gs = 0u64;
            let mut bs = 0u64;
            let mut count = 0u64;
            for sy in sy0..sy1 {
                let row_off = sy * frame.width * 3;
                for sx in sx0..sx1 {
                    let idx = row_off + sx * 3;
                    rs += frame.rgb[idx] as u64;
                    gs += frame.rgb[idx + 1] as u64;
                    bs += frame.rgb[idx + 2] as u64;
                    count += 1;
                }
            }
            let r = (rs / count.max(1)) as u8;
            let g = (gs / count.max(1)) as u8;
            let b = (bs / count.max(1)) as u8;
            let y = (0.299 * r as f32 + 0.587 * g as f32 + 0.114 * b as f32)
                .round()
                .clamp(0.0, 255.0) as u8;
            gray.push(y);
            luma_sum += y as f64;
            let bin = ((r >> 6) as usize) * 16 + ((g >> 6) as usize) * 4 + ((b >> 6) as usize);
            hist_counts[bin] += 1;
        }
    }

    let inv_n = 1.0 / (out_px as f32);
    let mut hist64 = [0.0f32; 64];
    for (dst, &cnt) in hist64.iter_mut().zip(hist_counts.iter()) {
        *dst = cnt as f32 * inv_n;
    }

    Thumb96 {
        timestamp_sec: ts,
        width: tw,
        height: th,
        gray,
        hist64,
        mean_luma: (luma_sum / out_px as f64) as f32,
    }
}

pub fn detect_active_crop_box(thumbs: &[Thumb96]) -> CropBox {
    let Some(first) = thumbs
        .iter()
        .find(|t| t.width > 0 && t.height > 0 && t.gray.len() >= t.width * t.height)
    else {
        return CropBox {
            x: 0,
            y: 0,
            w: 0,
            h: 0,
        };
    };

    let w = first.width;
    let h = first.height;
    let full = CropBox { x: 0, y: 0, w, h };
    if w < 8 || h < 8 {
        return full;
    }

    let valid: Vec<&Thumb96> = thumbs
        .iter()
        .filter(|t| t.width == w && t.height == h && t.gray.len() >= w * h)
        .collect();
    if valid.is_empty() {
        return full;
    }

    let max_samples = 24usize;
    let sampled: Vec<&Thumb96> = if valid.len() <= max_samples {
        valid
    } else {
        (0..max_samples)
            .map(|k| valid[k * (valid.len() - 1) / (max_samples - 1)])
            .collect()
    };
    let ns = sampled.len() as f64;

    let row_is_flat = |y: usize| -> bool {
        let count = ns * w as f64;
        let mut sum = 0.0f64;
        let mut sum_sq = 0.0f64;
        let row_off = y * w;
        for t in &sampled {
            for x in 0..w {
                let v = t.gray[row_off + x] as f64;
                sum += v;
                sum_sq += v * v;
            }
        }
        let mean = sum / count;
        let var = (sum_sq / count - mean * mean).max(0.0);
        var < LETTERBOX_VAR_THRESHOLD
    };

    let col_is_flat = |x: usize| -> bool {
        let count = ns * h as f64;
        let mut sum = 0.0f64;
        let mut sum_sq = 0.0f64;
        for t in &sampled {
            for y in 0..h {
                let v = t.gray[y * w + x] as f64;
                sum += v;
                sum_sq += v * v;
            }
        }
        let mean = sum / count;
        let var = (sum_sq / count - mean * mean).max(0.0);
        var < LETTERBOX_VAR_THRESHOLD
    };

    let max_trim_y = (h * 35) / 100;
    let max_trim_x = (w * 35) / 100;

    let mut top = 0usize;
    while top < max_trim_y && row_is_flat(top) {
        top += 1;
    }
    let mut bottom = h;
    while h - bottom < max_trim_y && bottom > top + 1 && row_is_flat(bottom - 1) {
        bottom -= 1;
    }

    let mut left = 0usize;
    while left < max_trim_x && col_is_flat(left) {
        left += 1;
    }
    let mut right = w;
    while w - right < max_trim_x && right > left + 1 && col_is_flat(right - 1) {
        right -= 1;
    }

    let crop_w = right.saturating_sub(left);
    let crop_h = bottom.saturating_sub(top);
    if crop_w < (w * 2) / 5 || crop_h < (h * 2) / 5 {
        return full;
    }

    CropBox {
        x: left,
        y: top,
        w: crop_w,
        h: crop_h,
    }
}

fn bhattacharyya_distance(p: &[f32; 64], q: &[f32; 64]) -> f64 {
    let sum_p: f64 = p
        .iter()
        .map(|&v| if v.is_finite() && v > 0.0 { v as f64 } else { 0.0 })
        .sum();
    let sum_q: f64 = q
        .iter()
        .map(|&v| if v.is_finite() && v > 0.0 { v as f64 } else { 0.0 })
        .sum();
    if sum_p <= 1e-9 || sum_q <= 1e-9 {
        return 0.0;
    }
    let mut bc = 0.0f64;
    for (&pi, &qi) in p.iter().zip(q.iter()) {
        let pn = if pi.is_finite() && pi > 0.0 {
            pi as f64 / sum_p
        } else {
            0.0
        };
        let qn = if qi.is_finite() && qi > 0.0 {
            qi as f64 / sum_q
        } else {
            0.0
        };
        bc += (pn * qn).sqrt();
    }
    (1.0 - bc).max(0.0).sqrt().clamp(0.0, 1.0)
}

fn compute_pair_stats(a: &Thumb96, b: &Thumb96, crop: CropBox) -> PairStats {
    let bhat = bhattacharyya_distance(&a.hist64, &b.hist64);
    let dims_ok = crop.w > 0
        && crop.h > 0
        && a.width == b.width
        && a.height == b.height
        && a.gray.len() >= a.width * a.height
        && b.gray.len() >= b.width * b.height
        && crop.x + crop.w <= a.width
        && crop.y + crop.h <= a.height;

    let (luma_mad, changed_frac) = if dims_ok {
        let mut diff_sum = 0u64;
        let mut changed = 0u64;
        let total = (crop.w * crop.h) as u64;
        for y in crop.y..(crop.y + crop.h) {
            let row_off = y * a.width;
            for x in crop.x..(crop.x + crop.w) {
                let d = (a.gray[row_off + x] as i32 - b.gray[row_off + x] as i32).abs();
                diff_sum += d as u64;
                if d > CHANGED_PIXEL_DELTA {
                    changed += 1;
                }
            }
        }
        (
            diff_sum as f64 / total.max(1) as f64,
            changed as f64 / total.max(1) as f64,
        )
    } else {
        let mad = (a.mean_luma - b.mean_luma).abs() as f64;
        let frac = if mad > CHANGED_PIXEL_DELTA as f64 {
            1.0
        } else {
            0.0
        };
        (mad, frac)
    };

    let score = 0.50 * bhat + 0.30 * (luma_mad / 255.0) + 0.20 * changed_frac;
    PairStats {
        bhat,
        luma_mad,
        changed_frac,
        score,
    }
}

fn median(values: &mut [f64]) -> f64 {
    if values.is_empty() {
        return 0.0;
    }
    values.sort_by(|a, b| a.total_cmp(b));
    let mid = values.len() / 2;
    if values.len() % 2 == 1 {
        values[mid]
    } else {
        0.5 * (values[mid - 1] + values[mid])
    }
}

fn detect_wipe_centroid(a: &Thumb96, b: &Thumb96, crop: CropBox, horizontal: bool) -> Option<f64> {
    if crop.w < 4
        || crop.h < 4
        || a.width != b.width
        || a.height != b.height
        || a.gray.len() < a.width * a.height
        || b.gray.len() < b.width * b.height
        || crop.x + crop.w > a.width
        || crop.y + crop.h > a.height
    {
        return None;
    }

    let mut weighted_pos = 0.0f64;
    let mut weight_sum = 0.0f64;

    if horizontal {
        for x in crop.x..(crop.x + crop.w) {
            let mut col_diff = 0u64;
            for y in crop.y..(crop.y + crop.h) {
                let idx = y * a.width + x;
                col_diff += (a.gray[idx] as i32 - b.gray[idx] as i32).unsigned_abs() as u64;
            }
            let mean_d = col_diff as f64 / crop.h as f64;
            if mean_d > 18.0 {
                weighted_pos += (x - crop.x) as f64 * mean_d;
                weight_sum += mean_d;
            }
        }
        if weight_sum <= 1e-6 {
            return None;
        }
        Some((weighted_pos / weight_sum) / crop.w as f64)
    } else {
        for y in crop.y..(crop.y + crop.h) {
            let mut row_diff = 0u64;
            let row_off = y * a.width;
            for x in crop.x..(crop.x + crop.w) {
                let idx = row_off + x;
                row_diff += (a.gray[idx] as i32 - b.gray[idx] as i32).unsigned_abs() as u64;
            }
            let mean_d = row_diff as f64 / crop.w as f64;
            if mean_d > 18.0 {
                weighted_pos += (y - crop.y) as f64 * mean_d;
                weight_sum += mean_d;
            }
        }
        if weight_sum <= 1e-6 {
            return None;
        }
        Some((weighted_pos / weight_sum) / crop.h as f64)
    }
}

fn is_monotonic_sweep(centroids: &[f64]) -> bool {
    if centroids.len() < 3 {
        return false;
    }
    let span = centroids[centroids.len() - 1] - centroids[0];
    if span.abs() < 0.35 {
        return false;
    }
    let dir = span.signum();
    let mut good_steps = 0usize;
    let total_steps = centroids.len() - 1;
    for w in centroids.windows(2) {
        let step = (w[1] - w[0]) * dir;
        if step >= 0.03 {
            good_steps += 1;
        }
    }
    good_steps * 5 >= total_steps * 4
}

fn detect_fade_or_flash_runs(
    thumbs: &[Thumb96],
    ts: &[f64],
    claimed: &mut [bool],
    candidates: &mut Vec<SplitCandidate>,
    is_dark: bool,
) {
    let n = thumbs.len();
    let mut i = 0usize;
    while i < n {
        let in_run = if is_dark {
            thumbs[i].mean_luma.is_finite() && thumbs[i].mean_luma < DARK_LUMA_THRESHOLD
        } else {
            thumbs[i].mean_luma.is_finite() && thumbs[i].mean_luma > BRIGHT_LUMA_THRESHOLD
        };
        if !in_run {
            i += 1;
            continue;
        }
        let r_start = i;
        while i < n {
            let still_in = if is_dark {
                thumbs[i].mean_luma.is_finite() && thumbs[i].mean_luma < DARK_LUMA_THRESHOLD
            } else {
                thumbs[i].mean_luma.is_finite() && thumbs[i].mean_luma > BRIGHT_LUMA_THRESHOLD
            };
            if still_in {
                i += 1;
            } else {
                break;
            }
        }
        let r_end = i - 1;

        // Ignore plateaus touching the very beginning or very end of the video.
        if r_start == 0 || r_end + 1 >= n {
            continue;
        }
        let core_dur = ts[r_end] - ts[r_start];
        if core_dur > 1.8 {
            continue;
        }

        let mut ramp_in_start = r_start;
        while ramp_in_start > 0 && ts[r_start] - ts[ramp_in_start - 1] <= 1.2 {
            let prev_l = thumbs[ramp_in_start - 1].mean_luma;
            let curr_l = thumbs[ramp_in_start].mean_luma;
            let continues = if is_dark {
                prev_l > curr_l + 1.0
            } else {
                prev_l + 1.0 < curr_l
            };
            if continues {
                ramp_in_start -= 1;
            } else {
                break;
            }
        }

        let mut ramp_out_end = r_end + 1;
        while ramp_out_end + 1 < n && ts[ramp_out_end + 1] - ts[r_end] <= 1.2 {
            let curr_l = thumbs[ramp_out_end].mean_luma;
            let next_l = thumbs[ramp_out_end + 1].mean_luma;
            let continues = if is_dark {
                next_l > curr_l + 1.0
            } else {
                next_l + 1.0 < curr_l
            };
            if continues {
                ramp_out_end += 1;
            } else {
                break;
            }
        }

        let pre_luma = thumbs[ramp_in_start].mean_luma;
        let post_luma = thumbs[ramp_out_end].mean_luma;
        let flanked = if is_dark {
            pre_luma >= 26.0 && post_luma >= 26.0
        } else {
            pre_luma <= 228.0 && post_luma <= 228.0
        };
        if !flanked {
            continue;
        }

        let claim_end = ramp_out_end.min(claimed.len());
        let claim_start = ramp_in_start.min(claim_end);
        for slot in &mut claimed[claim_start..claim_end] {
            *slot = true;
        }

        let split_frame = r_end + 1;
        let kind = if is_dark {
            TransitionKind::FadeBlack
        } else {
            let has_ramp =
                (r_start.saturating_sub(ramp_in_start)) >= 2 || (ramp_out_end - (r_end + 1)) >= 2;
            let span = ts[r_end + 1] - ts[r_start - 1];
            if !has_ramp && span <= 0.35 {
                TransitionKind::Flash
            } else {
                TransitionKind::FadeWhite
            }
        };

        if kind == TransitionKind::FadeWhite
            && bhattacharyya_distance(&thumbs[ramp_in_start].hist64, &thumbs[ramp_out_end].hist64)
                < 0.20
            && (pre_luma - post_luma).abs() < 20.0
        {
            continue;
        }

        candidates.push(SplitCandidate {
            ts: ts[split_frame],
            kind,
            strength: 1.0,
            priority: 4,
        });
    }
}

pub fn detect_shots_and_transitions(
    thumbs: &[Thumb96],
    duration_sec: f64,
    known_boundaries: Option<&[(f64, f64)]>,
) -> Vec<(usize, f64, f64, TransitionKind)> {
    let safe_dur = sanitize_ts(duration_sec);
    if let Some(bounds) = known_boundaries {
        if !bounds.is_empty() {
            return bounds
                .iter()
                .enumerate()
                .map(|(idx, &(raw_start, raw_end))| {
                    let mut start = sanitize_ts(raw_start);
                    let mut end = if raw_end.is_finite() {
                        raw_end.max(start)
                    } else {
                        start
                    };
                    if safe_dur > 0.0 {
                        start = start.min(safe_dur);
                        end = end.min(safe_dur).max(start);
                    }
                    let kind = if idx == 0 {
                        TransitionKind::Start
                    } else {
                        TransitionKind::HardCut
                    };
                    (idx, start, end, kind)
                })
                .collect();
        }
    }
    if thumbs.is_empty() {
        return if safe_dur > 0.0 {
            vec![(0, 0.0, safe_dur, TransitionKind::Start)]
        } else {
            Vec::new()
        };
    }

    let mut ts = Vec::with_capacity(thumbs.len());
    for (idx, t) in thumbs.iter().enumerate() {
        let cur = sanitize_ts(t.timestamp_sec);
        if idx == 0 {
            ts.push(cur);
        } else {
            ts.push(cur.max(ts[idx - 1]));
        }
    }
    let end_sec = safe_dur.max(*ts.last().unwrap_or(&0.0));
    let start_sec = ts[0].min(end_sec);

    if thumbs.len() == 1 {
        return vec![(0, start_sec, end_sec, TransitionKind::Start)];
    }

    let crop = detect_active_crop_box(thumbs);
    let pairs: Vec<PairStats> = thumbs
        .windows(2)
        .map(|w| compute_pair_stats(&w[0], &w[1], crop))
        .collect();
    let mut claimed = vec![false; pairs.len()];
    let mut candidates: Vec<SplitCandidate> = Vec::new();

    // Pass 1: FadeBlack, FadeWhite, Flash plateau/dip detection before hard-cut scoring so
    // quantized 4x4x4 histogram jumps during luminance ramps do not double-fire as HardCut.
    detect_fade_or_flash_runs(thumbs, &ts, &mut claimed, &mut candidates, true);
    detect_fade_or_flash_runs(thumbs, &ts, &mut claimed, &mut candidates, false);

    // Pass 2: HardCut / JumpCut using adaptive local median (±6 pairs).
    let mut scratch = Vec::with_capacity(LOCAL_MEDIAN_RADIUS * 2 + 1);
    for i in 0..pairs.len() {
        if claimed[i] {
            continue;
        }
        scratch.clear();
        let lo = i.saturating_sub(LOCAL_MEDIAN_RADIUS);
        let hi = (i + LOCAL_MEDIAN_RADIUS).min(pairs.len() - 1);
        for (j, p) in pairs[lo..=hi].iter().enumerate() {
            if lo + j != i {
                scratch.push(p.score);
            }
        }
        let local_med = median(&mut scratch);
        let thresh = (local_med * 3.0).max(0.28);
        let p = pairs[i];
        if p.score > thresh && (p.bhat >= 0.35 || (p.changed_frac >= 0.45 && p.luma_mad >= 22.0)) {
            let (kind, priority) = if p.bhat >= 0.55 || p.changed_frac >= 0.55 {
                (TransitionKind::HardCut, 3)
            } else {
                (TransitionKind::JumpCut, 1)
            };
            claimed[i] = true;
            candidates.push(SplitCandidate {
                ts: ts[i + 1],
                kind,
                strength: p.score,
                priority,
            });
        }
    }

    // Pass 3: WipeSlide (monotonic horizontal/vertical active-edge sweep).
    let mut idx = 0usize;
    while idx + 3 <= pairs.len() {
        if claimed[idx] || pairs[idx].luma_mad < 8.0 {
            idx += 1;
            continue;
        }
        let mut run_end = idx;
        while run_end < pairs.len()
            && !claimed[run_end]
            && pairs[run_end].luma_mad >= 8.0
            && run_end - idx < 8
        {
            run_end += 1;
        }
        let len = run_end - idx;
        if len >= 3 {
            let h_cents: Option<Vec<f64>> = (idx..run_end)
                .map(|k| detect_wipe_centroid(&thumbs[k], &thumbs[k + 1], crop, true))
                .collect();
            let v_cents: Option<Vec<f64>> = (idx..run_end)
                .map(|k| detect_wipe_centroid(&thumbs[k], &thumbs[k + 1], crop, false))
                .collect();
            let h_wipe = h_cents.as_deref().is_some_and(is_monotonic_sweep);
            let v_wipe = v_cents.as_deref().is_some_and(is_monotonic_sweep);
            let total_bhat = bhattacharyya_distance(&thumbs[idx].hist64, &thumbs[run_end].hist64);
            if (h_wipe || v_wipe) && total_bhat >= 0.35 {
                for slot in &mut claimed[idx..run_end] {
                    *slot = true;
                }
                candidates.push(SplitCandidate {
                    ts: ts[run_end],
                    kind: TransitionKind::WipeSlide,
                    strength: total_bhat,
                    priority: 2,
                });
                idx = run_end;
                continue;
            }
        }
        idx += 1;
    }

    // Pass 4: Dissolve (gradual cross-change across 3..=10 unclaimed pairs).
    let mut s = 0usize;
    while s + 3 <= pairs.len() {
        if claimed[s] || pairs[s].bhat < 0.04 || pairs[s].bhat > 0.50 || pairs[s].luma_mad < 2.0 {
            s += 1;
            continue;
        }
        let mut e = s;
        while e < pairs.len()
            && !claimed[e]
            && pairs[e].bhat >= 0.04
            && pairs[e].bhat <= 0.50
            && pairs[e].luma_mad >= 2.0
            && e - s < 10
        {
            e += 1;
        }
        let len = e - s;
        if len >= 3 {
            let total_bhat = bhattacharyya_distance(&thumbs[s].hist64, &thumbs[e].hist64);
            if total_bhat >= 0.40 {
                let mut inc_ok = 0usize;
                let mut dec_ok = 0usize;
                for k in 0..len {
                    let a0 = bhattacharyya_distance(&thumbs[s].hist64, &thumbs[s + k].hist64);
                    let a1 = bhattacharyya_distance(&thumbs[s].hist64, &thumbs[s + k + 1].hist64);
                    if a1 + 0.01 >= a0 {
                        inc_ok += 1;
                    }
                    let b0 = bhattacharyya_distance(&thumbs[s + k].hist64, &thumbs[e].hist64);
                    let b1 = bhattacharyya_distance(&thumbs[s + k + 1].hist64, &thumbs[e].hist64);
                    if b1 <= b0 + 0.01 {
                        dec_ok += 1;
                    }
                }
                if inc_ok * 4 >= len * 3 && dec_ok * 4 >= len * 3 {
                    for slot in &mut claimed[s..e] {
                        *slot = true;
                    }
                    candidates.push(SplitCandidate {
                        ts: ts[e],
                        kind: TransitionKind::Dissolve,
                        strength: total_bhat,
                        priority: 2,
                    });
                    s = e;
                    continue;
                }
            }
        }
        s += 1;
    }

    candidates.sort_by(|a, b| {
        a.ts.total_cmp(&b.ts)
            .then_with(|| b.priority.cmp(&a.priority))
            .then_with(|| b.strength.total_cmp(&a.strength))
    });

    let mut accepted: Vec<SplitCandidate> = Vec::new();
    for cand in candidates {
        if cand.ts - start_sec < MIN_SHOT_SEC || end_sec - cand.ts < MIN_SHOT_SEC {
            continue;
        }
        if let Some(last) = accepted.last_mut() {
            if cand.ts - last.ts < MIN_SHOT_SEC {
                if (cand.priority, cand.strength) > (last.priority, last.strength) {
                    *last = cand;
                }
                continue;
            }
        }
        accepted.push(cand);
    }

    let mut shots = Vec::with_capacity(accepted.len() + 1);
    let mut cur_start = start_sec;
    let mut cur_kind = TransitionKind::Start;
    for (idx, cut) in accepted.iter().enumerate() {
        shots.push((idx, cur_start, cut.ts, cur_kind));
        cur_start = cut.ts;
        cur_kind = cut.kind;
    }
    shots.push((accepted.len(), cur_start, end_sec, cur_kind));
    shots
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make_solid_thumb(ts: f64, w: usize, h: usize, r: u8, g: u8, b: u8) -> Thumb96 {
        let luma = (0.299 * r as f32 + 0.587 * g as f32 + 0.114 * b as f32)
            .round()
            .clamp(0.0, 255.0) as u8;
        let mut hist64 = [0.0f32; 64];
        let bin = ((r >> 6) as usize) * 16 + ((g >> 6) as usize) * 4 + ((b >> 6) as usize);
        hist64[bin] = 1.0;
        Thumb96 {
            timestamp_sec: ts,
            width: w,
            height: h,
            gray: vec![luma; w * h],
            hist64,
            mean_luma: luma as f32,
        }
    }

    fn make_blended_thumb(
        ts: f64,
        w: usize,
        h: usize,
        rgb_a: (u8, u8, u8),
        rgb_b: (u8, u8, u8),
        alpha: f32,
    ) -> Thumb96 {
        let a = alpha.clamp(0.0, 1.0);
        let r = ((rgb_a.0 as f32 * (1.0 - a)) + (rgb_b.0 as f32 * a)).round() as u8;
        let g = ((rgb_a.1 as f32 * (1.0 - a)) + (rgb_b.1 as f32 * a)).round() as u8;
        let b = ((rgb_a.2 as f32 * (1.0 - a)) + (rgb_b.2 as f32 * a)).round() as u8;
        let luma = (0.299 * r as f32 + 0.587 * g as f32 + 0.114 * b as f32)
            .round()
            .clamp(0.0, 255.0) as u8;
        let mut hist64 = [0.0f32; 64];
        let bin_a = ((rgb_a.0 >> 6) as usize) * 16
            + ((rgb_a.1 >> 6) as usize) * 4
            + ((rgb_a.2 >> 6) as usize);
        let bin_b = ((rgb_b.0 >> 6) as usize) * 16
            + ((rgb_b.1 >> 6) as usize) * 4
            + ((rgb_b.2 >> 6) as usize);
        hist64[bin_a] += 1.0 - a;
        hist64[bin_b] += a;
        Thumb96 {
            timestamp_sec: ts,
            width: w,
            height: h,
            gray: vec![luma; w * h],
            hist64,
            mean_luma: luma as f32,
        }
    }

    #[test]
    fn test_detect_hard_cut_and_fade_black() {
        let mut thumbs = Vec::new();
        let fps = 10.0;
        // 1.5s dark-red (15 frames: 0.0..1.4)
        for i in 0..15 {
            thumbs.push(make_solid_thumb(i as f64 / fps, 96, 54, 120, 12, 12));
        }
        // 1.5s bright-blue (15 frames: 1.5..2.9)
        for i in 15..30 {
            thumbs.push(make_solid_thumb(i as f64 / fps, 96, 54, 20, 70, 230));
        }
        // 0.5s ramp to black (5 frames: 3.0..3.4)
        let ramp = [(15, 52, 170), (10, 35, 115), (5, 18, 60), (2, 6, 20), (0, 0, 0)];
        for (k, &(r, g, b)) in ramp.iter().enumerate() {
            thumbs.push(make_solid_thumb((30 + k) as f64 / fps, 96, 54, r, g, b));
        }
        // 1.5s bright-green (15 frames: 3.5..4.9)
        for i in 35..50 {
            thumbs.push(make_solid_thumb(i as f64 / fps, 96, 54, 30, 210, 50));
        }

        let shots = detect_shots_and_transitions(&thumbs, 5.0, None);
        let kinds: Vec<TransitionKind> = shots.iter().map(|s| s.3).collect();
        assert_eq!(shots.len(), 3, "expected 3 shots, got {shots:?}");
        assert_eq!(
            kinds,
            vec![
                TransitionKind::Start,
                TransitionKind::HardCut,
                TransitionKind::FadeBlack
            ]
        );
        assert_eq!(shots[0].0, 0);
        assert_eq!(shots[1].0, 1);
        assert_eq!(shots[2].0, 2);
        assert!(shots[0].1 <= 0.01);
        assert!((shots[2].2 - 5.0).abs() < 0.01);
    }

    #[test]
    fn test_segment_shots_with_known_boundaries() {
        let mut thumbs = Vec::new();
        for i in 0..60 {
            thumbs.push(make_solid_thumb(i as f64 * 0.1, 64, 36, 128, 128, 128));
        }
        let bounds = [(0.0, 2.0), (2.0, 4.0), (4.0, 6.0)];
        let shots = detect_shots_and_transitions(&thumbs, 6.0, Some(&bounds));
        assert_eq!(shots.len(), 3);
        assert_eq!(shots[0], (0, 0.0, 2.0, TransitionKind::Start));
        assert_eq!(shots[1], (1, 2.0, 4.0, TransitionKind::HardCut));
        assert_eq!(shots[2], (2, 4.0, 6.0, TransitionKind::HardCut));
    }

    #[test]
    fn test_detect_active_crop_box_strips_letterbox() {
        let w = 64usize;
        let h = 48usize;
        let mut thumbs = Vec::new();
        for t in 0..6 {
            let mut gray = vec![0u8; w * h];
            for y in 8..(h - 8) {
                for x in 0..w {
                    gray[y * w + x] = ((x * 7 + y * 5 + t * 23) % 256) as u8;
                }
            }
            thumbs.push(Thumb96 {
                timestamp_sec: t as f64 * 0.2,
                width: w,
                height: h,
                gray,
                hist64: [1.0 / 64.0; 64],
                mean_luma: 80.0,
            });
        }
        let crop = detect_active_crop_box(&thumbs);
        assert_eq!(crop.y, 8);
        assert_eq!(crop.h, h - 16);
        assert_eq!(crop.x, 0);
        assert_eq!(crop.w, w);
    }

    #[test]
    fn test_detect_active_crop_box_samples_full_timeline() {
        let w = 64usize;
        let h = 48usize;
        let mut thumbs = Vec::with_capacity(36);
        for t in 0..36 {
            let mut gray = vec![0u8; w * h];
            let (y_start, y_end) = if t < 24 { (8, h - 8) } else { (0, h) };
            for y in y_start..y_end {
                for x in 0..w {
                    gray[y * w + x] = ((x * 7 + y * 11 + t * 29) % 256) as u8;
                }
            }
            thumbs.push(Thumb96 {
                timestamp_sec: t as f64 * 0.1,
                width: w,
                height: h,
                gray,
                hist64: [1.0 / 64.0; 64],
                mean_luma: 90.0,
            });
        }
        let crop = detect_active_crop_box(&thumbs);
        assert_eq!(crop, CropBox { x: 0, y: 0, w, h });
    }

    #[test]
    fn test_downscale_to_thumb96_and_dissolve() {
        let frame = DecodedFrame320 {
            index: 1,
            timestamp_sec: 1.5,
            width: 320,
            height: 180,
            rgb: vec![200u8; 320 * 180 * 3],
        };
        let thumb = downscale_to_thumb96(&frame);
        assert_eq!(thumb.width, 96);
        assert_eq!(thumb.height, 54);
        assert_eq!(thumb.gray.len(), 96 * 54);
        let hist_sum: f32 = thumb.hist64.iter().sum();
        assert!((hist_sum - 1.0).abs() < 1e-4);

        let empty_frame = DecodedFrame320 {
            index: 0,
            timestamp_sec: f64::NAN,
            width: 0,
            height: 0,
            rgb: Vec::new(),
        };
        assert_eq!(downscale_to_thumb96(&empty_frame).gray.len(), 0);

        let mut dissolve_thumbs = Vec::new();
        for i in 0..10 {
            dissolve_thumbs.push(make_solid_thumb(i as f64 * 0.1, 64, 36, 200, 20, 20));
        }
        for k in 1..=6 {
            let alpha = k as f32 / 7.0;
            dissolve_thumbs.push(make_blended_thumb(
                (9 + k) as f64 * 0.1,
                64,
                36,
                (200, 20, 20),
                (20, 20, 220),
                alpha,
            ));
        }
        for i in 16..28 {
            dissolve_thumbs.push(make_solid_thumb(i as f64 * 0.1, 64, 36, 20, 20, 220));
        }
        let shots = detect_shots_and_transitions(&dissolve_thumbs, 2.8, None);
        assert_eq!(shots.len(), 2, "expected dissolve split, got {shots:?}");
        assert_eq!(shots[1].3, TransitionKind::Dissolve);
    }

    #[test]
    fn test_edge_cases_empty_and_reversed_bounds() {
        assert!(detect_shots_and_transitions(&[], 0.0, None).is_empty());
        assert_eq!(
            detect_active_crop_box(&[]),
            CropBox {
                x: 0,
                y: 0,
                w: 0,
                h: 0
            }
        );
        let bounds = [(0.0, 0.0), (4.0, 2.0), (f64::NAN, 5.0)];
        let shots = detect_shots_and_transitions(&[], 5.0, Some(&bounds));
        assert_eq!(shots.len(), 3);
        for s in &shots {
            assert!(s.1.is_finite() && s.2.is_finite() && s.2 >= s.1 && s.1 >= 0.0);
        }
    }

    #[test]
    fn test_known_boundaries_clamped_to_duration_sec() {
        let bounds = [(2.0, 240.0), (200.0, 240.0)];
        let shots = detect_shots_and_transitions(&[], 180.0, Some(&bounds));
        assert_eq!(shots.len(), 2);
        assert_eq!(shots[0], (0, 2.0, 180.0, TransitionKind::Start));
        assert_eq!(shots[1], (1, 180.0, 180.0, TransitionKind::HardCut));

        // When duration_sec is 0.0, do not collapse known boundaries.
        let unclamped = detect_shots_and_transitions(&[], 0.0, Some(&[(2.0, 10.0)]));
        assert_eq!(unclamped, vec![(0, 2.0, 10.0, TransitionKind::Start)]);
    }
}

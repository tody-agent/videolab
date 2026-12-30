use crate::media_pipe::DecodedFrame320;
use crate::models::{CameraMotionKind, CameraTrajectory, MotionRegime};

const GRID_DIVS: usize = 6;
const MAX_CORNERS_PER_CELL: usize = 8;
const NMS_RADIUS: usize = 3;
const PATCH_RADIUS: isize = 3; // 7x7 patch
const COARSE_SEARCH_RADIUS: isize = 8;
const FINE_SEARCH_RADIUS: isize = 3;
const FB_MAX_ERROR_PX: f64 = 1.8;
const RANSAC_ITERS: usize = 48;
const RANSAC_INLIER_PX: f64 = 2.0;
const RANSAC_SEED: u64 = 0x5EED_CAFE_2026_1230;
const MIN_SCALE: f64 = 0.75;
const MAX_SCALE: f64 = 1.35;
const MAX_ROT_RAD: f64 = 0.35;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FramePairMotion {
    pub timestamp_sec: f64,
    pub dx_norm: f64,
    pub dy_norm: f64,
    pub scale: f64,
    pub rotation_rad: f64,
    pub inlier_ratio: f64,
    pub residual_norm: f64,
    pub mad_norm: f64,
    pub is_duplicate: bool,
}

#[derive(Debug, Clone, Copy)]
struct Corner {
    x: usize,
    y: usize,
    is_edge_ring: bool,
}

#[derive(Debug, Clone, Copy)]
struct MatchPair {
    ux: f64,
    uy: f64,
    vx: f64,
    vy: f64,
    weight: f64,
}

#[derive(Debug, Clone, Copy)]
struct Similarity {
    a: f64, // s * cos(theta)
    b: f64, // s * sin(theta)
    tx: f64,
    ty: f64,
}

struct XorShift64(u64);

impl XorShift64 {
    fn next_u64(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x
    }

    fn next_usize(&mut self, upper: usize) -> usize {
        if upper <= 1 {
            0
        } else {
            (self.next_u64() as usize) % upper
        }
    }
}

fn sanitize_ts(ts: f64) -> f64 {
    if ts.is_finite() && ts >= 0.0 {
        ts
    } else {
        0.0
    }
}

fn identity_motion(ts: f64, mad_norm: f64, inlier_ratio: f64, is_duplicate: bool) -> FramePairMotion {
    FramePairMotion {
        timestamp_sec: sanitize_ts(ts),
        dx_norm: 0.0,
        dy_norm: 0.0,
        scale: 1.0,
        rotation_rad: 0.0,
        inlier_ratio,
        residual_norm: 0.0,
        mad_norm: if mad_norm.is_finite() {
            mad_norm.max(0.0)
        } else {
            0.0
        },
        is_duplicate,
    }
}

pub fn rgb_to_gray_f32(frame: &DecodedFrame320) -> Vec<f32> {
    let Some(px_count) = frame.width.checked_mul(frame.height) else {
        return Vec::new();
    };
    let Some(rgb_len) = px_count.checked_mul(3) else {
        return Vec::new();
    };
    if px_count == 0 || frame.rgb.len() < rgb_len {
        return Vec::new();
    }
    let mut gray = Vec::with_capacity(px_count);
    for chunk in frame.rgb[..rgb_len].as_chunks::<3>().0 {
        gray.push(0.299 * chunk[0] as f32 + 0.587 * chunk[1] as f32 + 0.114 * chunk[2] as f32);
    }
    gray
}

fn downscale_half(src: &[f32], w: usize, h: usize) -> (Vec<f32>, usize, usize) {
    let hw = w / 2;
    let hh = h / 2;
    let mut out = vec![0.0f32; hw * hh];
    for y in 0..hh {
        let r0 = (y * 2) * w;
        let r1 = (y * 2 + 1) * w;
        for x in 0..hw {
            let sx = x * 2;
            out[y * hw + x] = 0.25 * (src[r0 + sx] + src[r0 + sx + 1] + src[r1 + sx] + src[r1 + sx + 1]);
        }
    }
    (out, hw, hh)
}

#[inline]
fn fill_grad_row(gray: &[f32], w: usize, y: usize, out: &mut [(f32, f32)]) {
    let row = y * w;
    let row_up = (y - 1) * w;
    let row_dn = (y + 1) * w;
    for x in 1..(w - 1) {
        let ix = 0.5 * (gray[row + x + 1] - gray[row + x - 1]);
        let iy = 0.5 * (gray[row_dn + x] - gray[row_up + x]);
        out[x] = (ix, iy);
    }
}

fn select_shi_tomasi_corners(gray: &[f32], w: usize, h: usize) -> Vec<Corner> {
    let margin = 5usize;
    if w <= margin * 2 + 2 || h <= margin * 2 + 2 {
        return Vec::new();
    }

    // Use a 3-row rolling gradient buffer (L1-resident) instead of two full-frame gx/gy vecs.
    let mut grad_rows = [vec![(0.0f32, 0.0f32); w], vec![(0.0f32, 0.0f32); w], vec![(0.0f32, 0.0f32); w]];
    fill_grad_row(gray, w, margin - 1, &mut grad_rows[0]);
    fill_grad_row(gray, w, margin, &mut grad_rows[1]);

    let mut min_eig = vec![0.0f32; w * h];
    let mut max_response = 0.0f32;
    for y in margin..(h - margin) {
        let slot_prev = (y - margin) % 3;
        let slot_curr = (y + 1 - margin) % 3;
        let slot_next = (y + 2 - margin) % 3;
        fill_grad_row(gray, w, y + 1, &mut grad_rows[slot_next]);

        for x in margin..(w - margin) {
            let mut sxx = 0.0f32;
            let mut syy = 0.0f32;
            let mut sxy = 0.0f32;
            for slot in [slot_prev, slot_curr, slot_next] {
                for &(ix, iy) in &grad_rows[slot][(x - 1)..=(x + 1)] {
                    sxx += ix * ix;
                    syy += iy * iy;
                    sxy += ix * iy;
                }
            }
            let trace = sxx + syy;
            let diff = sxx - syy;
            let disc = (diff * diff + 4.0 * sxy * sxy).sqrt();
            let eig = 0.5 * (trace - disc);
            if eig.is_finite() && eig > 0.0 {
                min_eig[y * w + x] = eig;
                if eig > max_response {
                    max_response = eig;
                }
            }
        }
    }

    let min_thresh = (max_response * 0.02).max(20.0);
    let mut corners = Vec::with_capacity(GRID_DIVS * GRID_DIVS * MAX_CORNERS_PER_CELL);
    let mut cell_candidates: Vec<(usize, usize, f32)> = Vec::new();

    for cy in 0..GRID_DIVS {
        let y0 = (cy * h / GRID_DIVS).max(margin);
        let y1 = ((cy + 1) * h / GRID_DIVS).min(h - margin);
        for cx in 0..GRID_DIVS {
            let x0 = (cx * w / GRID_DIVS).max(margin);
            let x1 = ((cx + 1) * w / GRID_DIVS).min(w - margin);
            if x0 >= x1 || y0 >= y1 {
                continue;
            }
            let is_edge_ring = cx == 0 || cx + 1 == GRID_DIVS || cy == 0 || cy + 1 == GRID_DIVS;
            cell_candidates.clear();
            for y in y0..y1 {
                for x in x0..x1 {
                    let s = min_eig[y * w + x];
                    if s < min_thresh {
                        continue;
                    }
                    let mut is_local_max = true;
                    let ny0 = y.saturating_sub(NMS_RADIUS).max(margin);
                    let ny1 = (y + NMS_RADIUS).min(h - margin - 1);
                    let nx0 = x.saturating_sub(NMS_RADIUS).max(margin);
                    let nx1 = (x + NMS_RADIUS).min(w - margin - 1);
                    'nms: for ny in ny0..=ny1 {
                        let nrow = ny * w;
                        for nx in nx0..=nx1 {
                            if (nx != x || ny != y) && min_eig[nrow + nx] > s {
                                is_local_max = false;
                                break 'nms;
                            }
                        }
                    }
                    if is_local_max {
                        cell_candidates.push((x, y, s));
                    }
                }
            }
            cell_candidates.sort_by(|a, b| {
                b.2.total_cmp(&a.2)
                    .then_with(|| a.1.cmp(&b.1))
                    .then_with(|| a.0.cmp(&b.0))
            });
            for &(x, y, _score) in cell_candidates.iter().take(MAX_CORNERS_PER_CELL) {
                corners.push(Corner {
                    x,
                    y,
                    is_edge_ring,
                });
            }
        }
    }

    corners
}

#[inline]
fn patch_sad_7x7(
    a: &[f32],
    b: &[f32],
    w: usize,
    a_xy: (usize, usize),
    b_xy: (usize, usize),
    max_sad: f32,
) -> f32 {
    let (ax, ay) = a_xy;
    let (bx, by) = b_xy;
    let mut sad = 0.0f32;
    for dy in -PATCH_RADIUS..=PATCH_RADIUS {
        let a_row = ((ay as isize + dy) as usize) * w;
        let b_row = ((by as isize + dy) as usize) * w;
        for dx in -PATCH_RADIUS..=PATCH_RADIUS {
            let av = a[a_row + (ax as isize + dx) as usize];
            let bv = b[b_row + (bx as isize + dx) as usize];
            sad += (av - bv).abs();
        }
        // Early-exit pruning per row keeps the inner 7-element loop vectorizable.
        if sad > max_sad {
            return sad;
        }
    }
    sad
}

#[derive(Debug, Clone, Copy)]
struct GrayView<'a> {
    data: &'a [f32],
    w: usize,
    h: usize,
}

fn search_patch(
    src: GrayView<'_>,
    dst: GrayView<'_>,
    s_xy: (usize, usize),
    center_xy: (usize, usize),
    radius: isize,
) -> Option<(usize, usize, f32)> {
    let (sx, sy) = s_xy;
    let (center_dx, center_dy) = center_xy;
    let r = PATCH_RADIUS;
    if (sx as isize) < r
        || (sy as isize) < r
        || sx + (r as usize) >= src.w
        || sy + (r as usize) >= src.h
    {
        return None;
    }

    let min_bx = (center_dx as isize - radius).max(r) as usize;
    let max_bx = (center_dx as isize + radius).min(dst.w as isize - 1 - r);
    let min_by = (center_dy as isize - radius).max(r) as usize;
    let max_by = (center_dy as isize + radius).min(dst.h as isize - 1 - r);
    if min_bx as isize > max_bx || min_by as isize > max_by {
        return None;
    }

    let mut best_sad = f32::INFINITY;
    let mut best_x = center_dx;
    let mut best_y = center_dy;
    let mut best_dist2 = isize::MAX;

    // Seed best_sad at center_xy first so stationary/small-motion patches prune early.
    if (min_bx..=(max_bx as usize)).contains(&center_dx)
        && (min_by..=(max_by as usize)).contains(&center_dy)
    {
        let init_sad = patch_sad_7x7(
            src.data,
            dst.data,
            src.w,
            (sx, sy),
            (center_dx, center_dy),
            f32::INFINITY,
        );
        if init_sad.is_finite() {
            best_sad = init_sad;
            best_x = center_dx;
            best_y = center_dy;
            best_dist2 = 0;
        }
    }

    for by in min_by..=(max_by as usize) {
        let ody = by as isize - center_dy as isize;
        for bx in min_bx..=(max_bx as usize) {
            if bx == center_dx && by == center_dy && best_dist2 == 0 {
                continue;
            }
            let odx = bx as isize - center_dx as isize;
            let dist2 = odx * odx + ody * ody;
            let limit = if best_sad.is_finite() {
                if dist2 < best_dist2 {
                    best_sad + 1e-4
                } else {
                    best_sad
                }
            } else {
                f32::INFINITY
            };
            let sad = patch_sad_7x7(src.data, dst.data, src.w, (sx, sy), (bx, by), limit);
            if sad < best_sad || ((sad - best_sad).abs() <= 1e-4 && dist2 < best_dist2) {
                best_sad = sad;
                best_x = bx;
                best_y = by;
                best_dist2 = dist2;
            }
        }
    }
    if best_sad.is_finite() {
        Some((best_x, best_y, best_sad))
    } else {
        None
    }
}

fn subpixel_offset(c_neg: f32, c_mid: f32, c_pos: f32) -> f64 {
    let denom = 2.0 * (c_neg - 2.0 * c_mid + c_pos);
    if !denom.is_finite() || denom.abs() < 1e-4 {
        return 0.0;
    }
    let off = (c_neg - c_pos) / denom;
    if off.is_finite() {
        (off as f64).clamp(-0.5, 0.5)
    } else {
        0.0
    }
}

fn coarse_to_fine_match(
    src: GrayView<'_>,
    dst: GrayView<'_>,
    src_half: GrayView<'_>,
    dst_half: GrayView<'_>,
    s_xy: (usize, usize),
) -> Option<(f64, f64)> {
    let (sx, sy) = s_xy;
    let hx = (sx / 2).clamp(
        PATCH_RADIUS as usize,
        src_half.w.saturating_sub(1 + PATCH_RADIUS as usize),
    );
    let hy = (sy / 2).clamp(
        PATCH_RADIUS as usize,
        src_half.h.saturating_sub(1 + PATCH_RADIUS as usize),
    );
    let (chx, chy, _) = search_patch(
        src_half,
        dst_half,
        (hx, hy),
        (hx, hy),
        COARSE_SEARCH_RADIUS,
    )?;

    let seed_x = (sx as isize + (chx as isize - hx as isize) * 2)
        .clamp(PATCH_RADIUS, src.w as isize - 1 - PATCH_RADIUS) as usize;
    let seed_y = (sy as isize + (chy as isize - hy as isize) * 2)
        .clamp(PATCH_RADIUS, src.h as isize - 1 - PATCH_RADIUS) as usize;

    let (bx, by, c_mid) = search_patch(src, dst, (sx, sy), (seed_x, seed_y), FINE_SEARCH_RADIUS)?;
    let r = PATCH_RADIUS as usize;
    let dx_sub = if bx > r && bx + r + 1 < dst.w {
        let cl = patch_sad_7x7(src.data, dst.data, src.w, (sx, sy), (bx - 1, by), f32::INFINITY);
        let cr = patch_sad_7x7(src.data, dst.data, src.w, (sx, sy), (bx + 1, by), f32::INFINITY);
        subpixel_offset(cl, c_mid, cr)
    } else {
        0.0
    };
    let dy_sub = if by > r && by + r + 1 < dst.h {
        let cu = patch_sad_7x7(src.data, dst.data, src.w, (sx, sy), (bx, by - 1), f32::INFINITY);
        let cd = patch_sad_7x7(src.data, dst.data, src.w, (sx, sy), (bx, by + 1), f32::INFINITY);
        subpixel_offset(cu, c_mid, cd)
    } else {
        0.0
    };

    Some((bx as f64 + dx_sub, by as f64 + dy_sub))
}

fn fit_two_point_similarity(p1: MatchPair, p2: MatchPair) -> Option<Similarity> {
    let dux = p2.ux - p1.ux;
    let duy = p2.uy - p1.uy;
    let du_len2 = dux * dux + duy * duy;
    if !du_len2.is_finite() || du_len2 < 100.0 {
        return None;
    }
    let dvx = p2.vx - p1.vx;
    let dvy = p2.vy - p1.vy;
    let a = (dux * dvx + duy * dvy) / du_len2;
    let b = (dux * dvy - duy * dvx) / du_len2;
    if !a.is_finite() || !b.is_finite() {
        return None;
    }
    let scale = (a * a + b * b).sqrt();
    let rot = b.atan2(a);
    if !(MIN_SCALE..=MAX_SCALE).contains(&scale) || rot.abs() > MAX_ROT_RAD {
        return None;
    }
    let tx1 = p1.vx - (a * p1.ux - b * p1.uy);
    let ty1 = p1.vy - (b * p1.ux + a * p1.uy);
    let tx2 = p2.vx - (a * p2.ux - b * p2.uy);
    let ty2 = p2.vy - (b * p2.ux + a * p2.uy);
    let tx = 0.5 * (tx1 + tx2);
    let ty = 0.5 * (ty1 + ty2);
    if !tx.is_finite() || !ty.is_finite() {
        return None;
    }
    Some(Similarity { a, b, tx, ty })
}

fn refit_weighted_similarity(matches: &[MatchPair], inliers: &[usize]) -> Option<Similarity> {
    if inliers.len() < 2 {
        return None;
    }
    let mut w_sum = 0.0f64;
    let mut ux_mean = 0.0f64;
    let mut uy_mean = 0.0f64;
    let mut vx_mean = 0.0f64;
    let mut vy_mean = 0.0f64;
    for &idx in inliers {
        let m = matches[idx];
        w_sum += m.weight;
        ux_mean += m.weight * m.ux;
        uy_mean += m.weight * m.uy;
        vx_mean += m.weight * m.vx;
        vy_mean += m.weight * m.vy;
    }
    if w_sum <= 1e-6 {
        return None;
    }
    ux_mean /= w_sum;
    uy_mean /= w_sum;
    vx_mean /= w_sum;
    vy_mean /= w_sum;

    let mut denom = 0.0f64;
    let mut num_a = 0.0f64;
    let mut num_b = 0.0f64;
    for &idx in inliers {
        let m = matches[idx];
        let dux = m.ux - ux_mean;
        let duy = m.uy - uy_mean;
        let dvx = m.vx - vx_mean;
        let dvy = m.vy - vy_mean;
        denom += m.weight * (dux * dux + duy * duy);
        num_a += m.weight * (dux * dvx + duy * dvy);
        num_b += m.weight * (dux * dvy - duy * dvx);
    }
    if !denom.is_finite() || denom <= 1e-6 {
        return None;
    }
    let a = num_a / denom;
    let b = num_b / denom;
    let tx = vx_mean - (a * ux_mean - b * uy_mean);
    let ty = vy_mean - (b * ux_mean + a * uy_mean);
    let scale = (a * a + b * b).sqrt();
    let rot = b.atan2(a);
    if !a.is_finite()
        || !b.is_finite()
        || !tx.is_finite()
        || !ty.is_finite()
        || !(MIN_SCALE..=MAX_SCALE).contains(&scale)
        || rot.abs() > MAX_ROT_RAD
    {
        return None;
    }
    Some(Similarity { a, b, tx, ty })
}

#[inline]
fn similarity_residual(model: Similarity, m: MatchPair) -> f64 {
    let rx = model.a * m.ux - model.b * m.uy + model.tx - m.vx;
    let ry = model.b * m.ux + model.a * m.uy + model.ty - m.vy;
    (rx * rx + ry * ry).sqrt()
}

pub fn estimate_pair_motion(
    prev_gray: &[f32],
    curr_gray: &[f32],
    width: usize,
    height: usize,
    timestamp_sec: f64,
) -> FramePairMotion {
    let Some(px_count) = width.checked_mul(height) else {
        return identity_motion(timestamp_sec, 0.0, 0.0, false);
    };
    if width == 0 || height == 0 || prev_gray.len() < px_count || curr_gray.len() < px_count {
        return identity_motion(timestamp_sec, 0.0, 0.0, false);
    }

    let mut diff_sum = 0.0f64;
    let mut valid_px = 0usize;
    for (&p, &c) in prev_gray[..px_count].iter().zip(curr_gray[..px_count].iter()) {
        if p.is_finite() && c.is_finite() {
            diff_sum += (c - p).abs() as f64;
            valid_px += 1;
        }
    }
    if valid_px == 0 {
        return identity_motion(timestamp_sec, 0.0, 0.0, false);
    }
    let mad_norm = (diff_sum / valid_px as f64) / 255.0;

    if mad_norm < 0.002 {
        return identity_motion(timestamp_sec, mad_norm, 1.0, mad_norm < 0.008);
    }
    if width < 24 || height < 24 {
        return identity_motion(timestamp_sec, mad_norm, 0.0, mad_norm < 0.008);
    }

    let corners = select_shi_tomasi_corners(&prev_gray[..px_count], width, height);
    if corners.len() < 2 {
        return identity_motion(timestamp_sec, mad_norm, 0.0, mad_norm < 0.008);
    }

    let (prev_half, hw, hh) = downscale_half(&prev_gray[..px_count], width, height);
    let (curr_half, _, _) = downscale_half(&curr_gray[..px_count], width, height);
    if hw <= (PATCH_RADIUS as usize) * 2 + 1 || hh <= (PATCH_RADIUS as usize) * 2 + 1 {
        return identity_motion(timestamp_sec, mad_norm, 0.0, mad_norm < 0.008);
    }

    let cx0 = (width - 1) as f64 * 0.5;
    let cy0 = (height - 1) as f64 * 0.5;
    let prev_view = GrayView {
        data: &prev_gray[..px_count],
        w: width,
        h: height,
    };
    let curr_view = GrayView {
        data: &curr_gray[..px_count],
        w: width,
        h: height,
    };
    let prev_half_view = GrayView {
        data: &prev_half,
        w: hw,
        h: hh,
    };
    let curr_half_view = GrayView {
        data: &curr_half,
        w: hw,
        h: hh,
    };
    let mut matches = Vec::with_capacity(corners.len());

    for c in corners {
        let Some((tx, ty)) = coarse_to_fine_match(
            prev_view,
            curr_view,
            prev_half_view,
            curr_half_view,
            (c.x, c.y),
        ) else {
            continue;
        };
        let tx_i = tx
            .round()
            .clamp(PATCH_RADIUS as f64, (width - 1 - PATCH_RADIUS as usize) as f64)
            as usize;
        let ty_i = ty
            .round()
            .clamp(PATCH_RADIUS as f64, (height - 1 - PATCH_RADIUS as usize) as f64)
            as usize;

        let Some((bx, by)) = coarse_to_fine_match(
            curr_view,
            prev_view,
            curr_half_view,
            prev_half_view,
            (tx_i, ty_i),
        ) else {
            continue;
        };

        let fb_err = ((bx - c.x as f64).powi(2) + (by - c.y as f64).powi(2)).sqrt();
        if fb_err.is_finite() && fb_err < FB_MAX_ERROR_PX {
            matches.push(MatchPair {
                ux: c.x as f64 - cx0,
                uy: c.y as f64 - cy0,
                vx: tx - cx0,
                vy: ty - cy0,
                weight: if c.is_edge_ring { 2.0 } else { 1.0 },
            });
        }
    }

    if matches.len() < 2 {
        return identity_motion(timestamp_sec, mad_norm, 0.0, mad_norm < 0.008);
    }

    let mut rng = XorShift64(RANSAC_SEED);
    let mut best_model = Similarity {
        a: 1.0,
        b: 0.0,
        tx: 0.0,
        ty: 0.0,
    };
    let mut best_weight_sum = -1.0f64;
    let mut best_mean_res = f64::INFINITY;
    let mut best_inliers: Vec<usize> = Vec::new();
    let mut cur_inliers: Vec<usize> = Vec::with_capacity(matches.len());

    for _ in 0..RANSAC_ITERS {
        let i = rng.next_usize(matches.len());
        let mut j = rng.next_usize(matches.len());
        if j == i {
            j = (j + 1) % matches.len();
        }
        let Some(model) = fit_two_point_similarity(matches[i], matches[j]) else {
            continue;
        };

        cur_inliers.clear();
        let mut w_sum = 0.0f64;
        let mut r_sum = 0.0f64;
        for (idx, &m) in matches.iter().enumerate() {
            let r = similarity_residual(model, m);
            if r <= RANSAC_INLIER_PX {
                cur_inliers.push(idx);
                w_sum += m.weight;
                r_sum += r;
            }
        }
        if cur_inliers.is_empty() {
            continue;
        }
        let mean_r = r_sum / cur_inliers.len() as f64;
        if w_sum > best_weight_sum + 1e-6
            || ((w_sum - best_weight_sum).abs() <= 1e-6 && mean_r < best_mean_res)
        {
            best_weight_sum = w_sum;
            best_mean_res = mean_r;
            best_model = model;
            best_inliers.clear();
            best_inliers.extend_from_slice(&cur_inliers);
        }
    }

    if best_inliers.len() < 2 {
        return identity_motion(timestamp_sec, mad_norm, 0.0, mad_norm < 0.008);
    }

    let final_model = refit_weighted_similarity(&matches, &best_inliers).unwrap_or(best_model);
    let mut inlier_count = 0usize;
    let mut res_sum = 0.0f64;
    for &m in &matches {
        let r = similarity_residual(final_model, m);
        if r <= RANSAC_INLIER_PX {
            inlier_count += 1;
            res_sum += r;
        }
    }

    let scale = (final_model.a * final_model.a + final_model.b * final_model.b).sqrt();
    let rotation_rad = final_model.b.atan2(final_model.a);
    let dx_norm = final_model.tx / width as f64;
    let dy_norm = final_model.ty / height as f64;
    let diag = ((width as f64).powi(2) + (height as f64).powi(2))
        .sqrt()
        .max(1.0);
    let residual_norm = if inlier_count > 0 {
        (res_sum / inlier_count as f64) / diag
    } else {
        0.0
    };
    let inlier_ratio = (inlier_count as f64 / matches.len() as f64).clamp(0.0, 1.0);
    let is_duplicate = mad_norm < 0.008 && dx_norm.abs() < 0.002 && (scale - 1.0).abs() < 0.002;

    FramePairMotion {
        timestamp_sec: sanitize_ts(timestamp_sec),
        dx_norm,
        dy_norm,
        scale,
        rotation_rad,
        inlier_ratio,
        residual_norm,
        mad_norm,
        is_duplicate,
    }
}

pub fn summarize_shot_motion(pairs: &[FramePairMotion]) -> (CameraTrajectory, MotionRegime, f64) {
    if pairs.is_empty() {
        return (
            CameraTrajectory {
                kind: CameraMotionKind::Static,
                net_zoom_pct: 0.0,
                pan_x_pct: 0.0,
                pan_y_pct: 0.0,
                stability_score: 1.0,
            },
            MotionRegime::StaticHold,
            0.0,
        );
    }

    let n = pairs.len() as f64;
    let mut dup_count = 0usize;
    let mut log_scale_sum = 0.0f64;
    let mut dx_sum = 0.0f64;
    let mut dy_sum = 0.0f64;
    let mut dx_sq_sum = 0.0f64;
    let mut dy_sq_sum = 0.0f64;
    let mut res_sum = 0.0f64;
    let mut inlier_sum = 0.0f64;
    let mut mad_sum = 0.0f64;

    for p in pairs {
        if p.is_duplicate {
            dup_count += 1;
        }
        let sc = if p.scale.is_finite() {
            p.scale.clamp(MIN_SCALE, MAX_SCALE)
        } else {
            1.0
        };
        log_scale_sum += sc.ln();

        let dx = if p.dx_norm.is_finite() { p.dx_norm } else { 0.0 };
        let dy = if p.dy_norm.is_finite() { p.dy_norm } else { 0.0 };
        dx_sum += dx;
        dy_sum += dy;
        dx_sq_sum += dx * dx;
        dy_sq_sum += dy * dy;

        res_sum += if p.residual_norm.is_finite() {
            p.residual_norm.max(0.0)
        } else {
            0.0
        };
        inlier_sum += if p.inlier_ratio.is_finite() {
            p.inlier_ratio.clamp(0.0, 1.0)
        } else {
            0.0
        };
        mad_sum += if p.mad_norm.is_finite() {
            p.mad_norm.max(0.0)
        } else {
            0.0
        };
    }

    let dup_frame_ratio = (dup_count as f64 / n).clamp(0.0, 1.0);
    let net_scale = log_scale_sum.clamp(-2.0, 2.0).exp();
    let net_zoom_pct = (net_scale - 1.0) * 100.0;
    let pan_x_pct = dx_sum * 100.0;
    let pan_y_pct = dy_sum * 100.0;

    let mean_dx = dx_sum / n;
    let mean_dy = dy_sum / n;
    let dx_std = (dx_sq_sum / n - mean_dx * mean_dx).max(0.0).sqrt();
    let dy_std = (dy_sq_sum / n - mean_dy * mean_dy).max(0.0).sqrt();
    let mean_residual = res_sum / n;
    let mean_inlier = inlier_sum / n;
    let mean_mad = mad_sum / n;

    let jitter = (dx_std + dy_std) * 15.0 + mean_residual * 20.0 + (1.0 - mean_inlier) * 0.3;
    let stability_score = (1.0 - jitter).clamp(0.0, 1.0);

    let kind = if dup_frame_ratio > 0.92
        || (net_zoom_pct.abs() < 2.0
            && pan_x_pct.abs() < 2.0
            && pan_y_pct.abs() < 2.0
            && jitter < 0.15)
    {
        CameraMotionKind::Static
    } else if mean_inlier < 0.45 {
        if jitter > 0.35 {
            CameraMotionKind::Handheld
        } else {
            CameraMotionKind::Unknown
        }
    } else if net_zoom_pct.abs() >= 4.0
        && net_zoom_pct.abs() >= pan_x_pct.abs().max(pan_y_pct.abs()) * 0.8
    {
        if net_zoom_pct > 0.0 {
            CameraMotionKind::PushIn
        } else {
            CameraMotionKind::PullOut
        }
    } else if pan_x_pct.abs() >= 3.0 && pan_x_pct.abs() >= pan_y_pct.abs() {
        if pan_x_pct > 0.0 {
            CameraMotionKind::PanRight
        } else {
            CameraMotionKind::PanLeft
        }
    } else if pan_y_pct.abs() >= 3.0 {
        if pan_y_pct > 0.0 {
            CameraMotionKind::TiltDown
        } else {
            CameraMotionKind::TiltUp
        }
    } else if stability_score < 0.65 {
        CameraMotionKind::Handheld
    } else {
        CameraMotionKind::Static
    };

    let regime = if dup_frame_ratio > 0.85
        || (net_zoom_pct.abs() < 1.5
            && pan_x_pct.abs() < 1.5
            && pan_y_pct.abs() < 1.5
            && mean_mad < 0.015)
    {
        MotionRegime::StaticHold
    } else if (mean_inlier < 0.65 && mean_mad > 0.03)
        || (mean_residual > 0.012 && mean_mad > 0.025)
    {
        MotionRegime::ArticulatedAction
    } else {
        MotionRegime::AnchoredPose
    };

    (
        CameraTrajectory {
            kind,
            net_zoom_pct,
            pan_x_pct,
            pan_y_pct,
            stability_score,
        },
        regime,
        dup_frame_ratio,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn textured_scene_value(x: f64, y: f64) -> f32 {
        // Multi-frequency rectangles and corners so every 6x6 cell has distinct Shi-Tomasi features.
        let r1 = ((x * 0.17).sin() * (y * 0.19).cos()) * 65.0;
        let r2 = ((x * 0.43 + 1.1).cos() * (y * 0.37 - 0.7).sin()) * 45.0;
        let box_x = (x.floor() as i64).div_euclid(18);
        let box_y = (y.floor() as i64).div_euclid(20);
        let hash = ((box_x * 73856093) ^ (box_y * 19349663)).rem_euclid(100) as f64;
        let rect = if hash > 45.0 { 40.0 } else { -30.0 };
        let sub = if (x.floor() as i64).rem_euclid(9) < 3 && (y.floor() as i64).rem_euclid(11) < 4 {
            28.0
        } else {
            -12.0
        };
        (128.0 + r1 + r2 + rect + sub).clamp(0.0, 255.0) as f32
    }

    fn render_warped_grid(w: usize, h: usize, scale: f64, shift_x: f64, shift_y: f64) -> Vec<f32> {
        let cx = (w - 1) as f64 * 0.5;
        let cy = (h - 1) as f64 * 0.5;
        let mut out = vec![0.0f32; w * h];
        for y in 0..h {
            for x in 0..w {
                // Inverse map target (x, y) back to source coords so foreground shifts by +shift_x, zooms by scale.
                let sx = (x as f64 - cx - shift_x) / scale + cx;
                let sy = (y as f64 - cy - shift_y) / scale + cy;
                out[y * w + x] = textured_scene_value(sx, sy);
            }
        }
        out
    }

    #[test]
    fn test_camera_motion_detects_push_in_pan_and_frozen_dup_frames() {
        let w = 180usize;
        let h = 320usize;

        // 1. Push-in: 1.03x per frame across 5 transitions (~15.9% net zoom).
        let mut zoom_pairs = Vec::new();
        let mut prev = render_warped_grid(w, h, 1.0, 0.0, 0.0);
        for i in 1..=5 {
            let curr = render_warped_grid(w, h, 1.03f64.powi(i), 0.0, 0.0);
            zoom_pairs.push(estimate_pair_motion(&prev, &curr, w, h, i as f64 * 0.1));
            prev = curr;
        }
        let (zoom_cam, _zoom_regime, zoom_dup) = summarize_shot_motion(&zoom_pairs);
        assert_eq!(
            zoom_cam.kind,
            CameraMotionKind::PushIn,
            "expected PushIn, got {zoom_cam:?}, pairs={zoom_pairs:?}"
        );
        assert!(
            zoom_cam.net_zoom_pct > 5.0,
            "expected net_zoom_pct > 5.0, got {}",
            zoom_cam.net_zoom_pct
        );
        assert!(zoom_dup < 0.2);

        // 2. Pan right: +4px/frame across 5 transitions (+20px / 180px = +11.1%).
        let mut pan_pairs = Vec::new();
        let mut prev = render_warped_grid(w, h, 1.0, 0.0, 0.0);
        for i in 1..=5 {
            let curr = render_warped_grid(w, h, 1.0, 4.0 * i as f64, 0.0);
            pan_pairs.push(estimate_pair_motion(&prev, &curr, w, h, i as f64 * 0.1));
            prev = curr;
        }
        let (pan_cam, _pan_regime, pan_dup) = summarize_shot_motion(&pan_pairs);
        assert_eq!(
            pan_cam.kind,
            CameraMotionKind::PanRight,
            "expected PanRight, got {pan_cam:?}, pairs={pan_pairs:?}"
        );
        assert!(
            pan_cam.pan_x_pct.abs() > 3.0,
            "expected pan_x_pct.abs() > 3.0, got {}",
            pan_cam.pan_x_pct
        );
        assert!(pan_dup < 0.2);

        // 3. Frozen: identical frames.
        let frozen = render_warped_grid(w, h, 1.0, 0.0, 0.0);
        let frozen_pairs: Vec<FramePairMotion> = (1..=5)
            .map(|i| estimate_pair_motion(&frozen, &frozen, w, h, i as f64 * 0.1))
            .collect();
        let (_frozen_cam, frozen_regime, frozen_dup) = summarize_shot_motion(&frozen_pairs);
        assert!(
            frozen_dup > 0.95,
            "expected dup_frame_ratio > 0.95, got {frozen_dup}"
        );
        assert_eq!(frozen_regime, MotionRegime::StaticHold);
    }

    #[test]
    fn test_rgb_to_gray_f32_and_nan_guards() {
        let frame = DecodedFrame320 {
            index: 0,
            timestamp_sec: 0.0,
            width: 2,
            height: 2,
            rgb: vec![255, 0, 0, 0, 255, 0, 0, 0, 255, 255, 255, 255],
        };
        let g = rgb_to_gray_f32(&frame);
        assert_eq!(g.len(), 4);
        assert!((g[0] - 76.245).abs() < 0.01);
        assert!((g[3] - 255.0).abs() < 0.01);

        let bad_frame = DecodedFrame320 {
            index: 0,
            timestamp_sec: 0.0,
            width: 10,
            height: 10,
            rgb: vec![0; 3],
        };
        assert!(rgb_to_gray_f32(&bad_frame).is_empty());

        let nan_pair = FramePairMotion {
            timestamp_sec: f64::NAN,
            dx_norm: f64::NAN,
            dy_norm: f64::INFINITY,
            scale: f64::NAN,
            rotation_rad: f64::NAN,
            inlier_ratio: f64::NAN,
            residual_norm: f64::INFINITY,
            mad_norm: f64::NAN,
            is_duplicate: false,
        };
        let (cam, _regime, dup) = summarize_shot_motion(&[nan_pair]);
        assert!(cam.net_zoom_pct.is_finite());
        assert!(cam.pan_x_pct.is_finite() && cam.pan_y_pct.is_finite());
        assert!(cam.stability_score.is_finite());
        assert!(dup.is_finite());
    }

    #[test]
    fn test_motion_edge_cases_empty_and_tiny() {
        let p = estimate_pair_motion(&[], &[], 0, 0, f64::NAN);
        assert!(p.dx_norm.is_finite() && p.scale.is_finite());
        let p_tiny = estimate_pair_motion(&[10.0; 16], &[10.0; 16], 4, 4, 0.1);
        assert!(p_tiny.is_duplicate);
        let (cam, regime, dup) = summarize_shot_motion(&[]);
        assert!(cam.stability_score.is_finite());
        assert_eq!(regime, MotionRegime::StaticHold);
        assert_eq!(dup, 0.0);
    }
}

use std::f32::consts::TAU;
use std::sync::Arc;

use rustfft::num_complex::Complex;
use rustfft::{Fft, FftPlanner};

use crate::models::{AudioForensics, SfxHit, SfxKind, VoiceSegment};

const N_FFT: usize = 1024;
const HOP: usize = 256;
const HPSS_RADIUS: usize = 8; // 17-element median kernel (2*8 + 1)
const EPS: f32 = 1e-12;
const SILENCE_FRAME_RMS: f64 = 0.005_623_413_25; // -45 dBFS
const ABS_SPEECH_RMS_FLOOR: f64 = 0.003_981_071_71; // -48 dBFS
const MIN_VOICE_SEG_SEC: f64 = 0.25;
const VOICE_GAP_BRIDGE_SEC: f64 = 0.25;
const MIN_BPM: f64 = 60.0;
const MAX_BPM: f64 = 180.0;
const BEAT_SYNC_TOLERANCE_SEC: f64 = 0.090;
const SFX_BEAT_EXCLUSION_SEC: f64 = 0.065;
const SFX_CUT_NEAR_SEC: f64 = 0.25;
const SFX_REFRACTORY_SEC: f64 = 0.12;
const MOD_FFT_SIZE: usize = 256;

#[inline]
fn sanitize_sample(s: f32) -> f32 {
    if s.is_finite() {
        s.clamp(-1.0, 1.0)
    } else {
        0.0
    }
}

#[inline]
fn amp_to_dbfs(amp: f64) -> f64 {
    (20.0 * amp.max(1e-6).log10()).clamp(-120.0, 0.0)
}

#[inline]
fn median_in_place(buf: &mut [f32]) -> f32 {
    let len = buf.len();
    if len == 0 {
        return 0.0;
    }
    let mid = len / 2;
    buf.select_nth_unstable_by(mid, f32::total_cmp);
    if len % 2 == 1 {
        buf[mid]
    } else {
        let hi = buf[mid];
        let lo = buf[..mid].iter().copied().fold(f32::NEG_INFINITY, f32::max);
        0.5 * (lo + hi)
    }
}

fn percentile(vals: &[f64], p: f64) -> f64 {
    if vals.is_empty() {
        return 0.0;
    }
    let mut sorted: Vec<f64> = vals.iter().copied().filter(|v| v.is_finite()).collect();
    if sorted.is_empty() {
        return 0.0;
    }
    sorted.sort_by(f64::total_cmp);
    let idx = ((sorted.len() - 1) as f64 * p.clamp(0.0, 1.0)).round() as usize;
    sorted[idx.min(sorted.len() - 1)]
}

fn hann_window(len: usize) -> Vec<f32> {
    if len <= 1 {
        return vec![1.0; len];
    }
    let denom = (len - 1) as f32;
    (0..len)
        .map(|i| 0.5 * (1.0 - (TAU * i as f32 / denom).cos()))
        .collect()
}

struct FrameFeatures {
    times_sec: Vec<f64>,
    speech_band_rms: Vec<f64>,
    speech_band_ratio: Vec<f64>,
    harm_ratio: Vec<f64>,
    perc_rms: Vec<f64>,
    perc_flux: Vec<f64>,
    onset_flux: Vec<f64>,
    perc_centroid_hz: Vec<f64>,
    frame_rms: Vec<f64>,
}

fn compute_stft_hpss_features(
    samples: &[f32],
    sample_rate: u32,
    fft: &Arc<dyn Fft<f32>>,
) -> FrameFeatures {
    const RING_LEN: usize = HPSS_RADIUS * 2 + 1;

    let n_frames = (samples.len() - N_FFT) / HOP + 1;
    let n_bins = N_FFT / 2 + 1;
    let sr = sample_rate as f64;
    let win = hann_window(N_FFT);
    let sum_w_sq: f64 = win.iter().map(|&w| (w as f64) * (w as f64)).sum();
    let mag_norm = 1.0 / ((N_FFT as f32) * 0.25).max(1.0);
    let energy_scale = 1.0 / (N_FFT as f64 * sum_w_sq).max(1e-12);
    let freq_step = sr / N_FFT as f64;

    let speech_lo = ((300.0 / freq_step).ceil() as usize).clamp(1, n_bins - 1);
    let speech_hi = ((3400.0 / freq_step).floor() as usize).clamp(speech_lo, n_bins - 1);

    // Rolling 17-row magnitude ring buffer (~35 KB) instead of storing all n_frames rows.
    let mut ring = vec![0.0f32; RING_LEN * n_bins];
    let mut frame_rms = Vec::with_capacity(n_frames);
    let mut times_sec = Vec::with_capacity(n_frames);
    let mut fft_buf = vec![Complex::new(0.0f32, 0.0f32); N_FFT];
    let mut next_to_compute = 0usize;

    let mut speech_band_rms = Vec::with_capacity(n_frames);
    let mut speech_band_ratio = Vec::with_capacity(n_frames);
    let mut harm_ratio = Vec::with_capacity(n_frames);
    let mut perc_rms = Vec::with_capacity(n_frames);
    let mut perc_flux = Vec::with_capacity(n_frames);
    let mut onset_flux = Vec::with_capacity(n_frames);
    let mut perc_centroid_hz = Vec::with_capacity(n_frames);

    let mut prev_p_mag = vec![0.0f32; n_bins];
    let mut prev_raw_mag = vec![0.0f32; n_bins];
    let mut curr_p_mag = vec![0.0f32; n_bins];
    let mut med_buf = [0.0f32; RING_LEN];

    for t in 0..n_frames {
        let t_lo = t.saturating_sub(HPSS_RADIUS);
        let t_hi = (t + HPSS_RADIUS).min(n_frames - 1);

        // Compute only new frames needed for [t_lo..=t_hi]; distance is <= RING_LEN - 1.
        while next_to_compute <= t_hi {
            let start = next_to_compute * HOP;
            let slice = &samples[start..start + N_FFT];
            let mut sq = 0.0f64;
            for (i, (&raw, &w)) in slice.iter().zip(win.iter()).enumerate() {
                let x = sanitize_sample(raw);
                let xf = x as f64;
                sq += xf * xf;
                fft_buf[i] = Complex::new(x * w, 0.0);
            }
            frame_rms.push((sq / N_FFT as f64).sqrt());
            times_sec.push((start + N_FFT / 2) as f64 / sr);

            fft.process(&mut fft_buf);
            let slot = next_to_compute % RING_LEN;
            let row = &mut ring[slot * n_bins..(slot + 1) * n_bins];
            for (dst, c) in row.iter_mut().zip(fft_buf.iter().take(n_bins)) {
                *dst = c.norm();
            }
            next_to_compute += 1;
        }

        let row_off = (t % RING_LEN) * n_bins;

        let mut total_e = 0.0f64;
        let mut speech_e = 0.0f64;
        let mut harm_e = 0.0f64;
        let mut perc_e = 0.0f64;
        let mut p_flux_sum = 0.0f64;
        let mut raw_flux_sum = 0.0f64;
        let mut p_mag_sum = 0.0f64;
        let mut p_freq_sum = 0.0f64;

        for k in 0..n_bins {
            let mag = ring[row_off + k];
            let weight = if k == 0 || k + 1 == n_bins { 1.0 } else { 2.0 };
            let m_sq = (mag as f64) * (mag as f64) * weight;
            total_e += m_sq;
            if k >= speech_lo && k <= speech_hi {
                speech_e += m_sq;
            }

            let p_mag = if mag > 0.0 {
                let k_lo = k.saturating_sub(HPSS_RADIUS);
                let k_hi = (k + HPSS_RADIUS).min(n_bins - 1);
                let mut f_len = 0usize;
                for src_k in k_lo..=k_hi {
                    med_buf[f_len] = ring[row_off + src_k];
                    f_len += 1;
                }
                let p_med = median_in_place(&mut med_buf[..f_len]);

                let mut t_len = 0usize;
                for src_t in t_lo..=t_hi {
                    med_buf[t_len] = ring[(src_t % RING_LEN) * n_bins + k];
                    t_len += 1;
                }
                let h_med = median_in_place(&mut med_buf[..t_len]);

                let h2 = h_med * h_med;
                let p2 = p_med * p_med;
                let denom = h2 + p2 + EPS;
                let h_m = mag * (h2 / denom);
                let p_m = mag * (p2 / denom);
                harm_e += (h_m as f64) * (h_m as f64) * weight;
                perc_e += (p_m as f64) * (p_m as f64) * weight;
                p_m
            } else {
                0.0
            };

            curr_p_mag[k] = p_mag;
            let p_mag_scaled = (p_mag * mag_norm) as f64;
            p_mag_sum += p_mag_scaled;
            p_freq_sum += p_mag_scaled * (k as f64 * freq_step);

            if t > 0 {
                let dp = p_mag - prev_p_mag[k];
                if dp > 0.0 {
                    p_flux_sum += (dp * mag_norm) as f64;
                }
                let dr = mag - prev_raw_mag[k];
                if dr > 0.0 {
                    raw_flux_sum += (dr * mag_norm) as f64;
                }
            }
            prev_raw_mag[k] = mag;
        }
        std::mem::swap(&mut prev_p_mag, &mut curr_p_mag);

        speech_band_rms.push((speech_e * energy_scale).sqrt());
        speech_band_ratio.push(if total_e > 1e-18 {
            (speech_e / total_e).clamp(0.0, 1.0)
        } else {
            0.0
        });
        let hp_total = harm_e + perc_e;
        harm_ratio.push(if hp_total > 1e-18 {
            (harm_e / hp_total).clamp(0.0, 1.0)
        } else {
            0.0
        });
        perc_rms.push((perc_e * energy_scale).sqrt());
        perc_flux.push(p_flux_sum);
        onset_flux.push(p_flux_sum + 0.20 * raw_flux_sum);
        perc_centroid_hz.push(if p_mag_sum > 1e-12 {
            p_freq_sum / p_mag_sum
        } else {
            0.0
        });
    }

    FrameFeatures {
        times_sec,
        speech_band_rms,
        speech_band_ratio,
        harm_ratio,
        perc_rms,
        perc_flux,
        onset_flux,
        perc_centroid_hz,
        frame_rms,
    }
}

fn detect_voice_segments(
    feat: &FrameFeatures,
    sample_rate: u32,
    duration_sec: f64,
    planner: &mut FftPlanner<f32>,
) -> (Vec<VoiceSegment>, f64) {
    let n = feat.times_sec.len();
    if n < 8 || duration_sec <= 0.0 {
        return (Vec::new(), 0.0);
    }

    let max_rms = feat
        .speech_band_rms
        .iter()
        .copied()
        .fold(0.0f64, f64::max);
    if max_rms < ABS_SPEECH_RMS_FLOOR {
        return (Vec::new(), 0.0);
    }

    let p10 = percentile(&feat.speech_band_rms, 0.10);
    let noise_floor = p10.min(max_rms * 0.25);
    let speech_thresh = (noise_floor * 2.0).max(ABS_SPEECH_RMS_FLOOR);

    let hop_sec = HOP as f64 / sample_rate as f64;
    let frame_rate = 1.0 / hop_sec;
    let win_hops = ((1.0 * frame_rate).round() as usize).clamp(16, 128).min(n);
    let half_win = win_hops / 2;
    let mod_fft = planner.plan_fft_forward(MOD_FFT_SIZE);
    let mod_win = hann_window(win_hops);
    let mod_bin_hz = frame_rate / MOD_FFT_SIZE as f64;
    let mod_lo = ((3.0 / mod_bin_hz).floor() as usize).clamp(1, MOD_FFT_SIZE / 2);
    let mod_hi = ((8.0 / mod_bin_hz).ceil() as usize).clamp(mod_lo, MOD_FFT_SIZE / 2);

    let mut active = vec![false; n];
    let mut fft_buf = vec![Complex::new(0.0f32, 0.0f32); MOD_FFT_SIZE];
    let step = 4usize;

    let mut center = 0usize;
    while center < n {
        let lo = if center + half_win >= n {
            n - win_hops
        } else {
            center.saturating_sub(half_win)
        };
        let hi = lo + win_hops;

        let mut env_sum = 0.0f64;
        let mut band_ratio_sum = 0.0f64;
        let mut duty_count = 0usize;
        for i in lo..hi {
            let v = feat.speech_band_rms[i];
            env_sum += v;
            band_ratio_sum += feat.speech_band_ratio[i];
            if v >= speech_thresh && feat.speech_band_ratio[i] >= 0.45 {
                duty_count += 1;
            }
        }
        let mean = env_sum / win_hops as f64;
        let duty_cycle = duty_count as f64 / win_hops as f64;
        let mean_band_ratio = band_ratio_sum / win_hops as f64;

        if mean >= ABS_SPEECH_RMS_FLOOR && duty_cycle >= 0.20 && mean_band_ratio >= 0.45 {
            let mut var_sum = 0.0f64;
            for (k, i) in (lo..hi).enumerate() {
                let d = feat.speech_band_rms[i] - mean;
                var_sum += d * d;
                fft_buf[k] = Complex::new((d as f32) * mod_win[k], 0.0);
            }
            for slot in &mut fft_buf[win_hops..] {
                *slot = Complex::new(0.0, 0.0);
            }
            let cv = (var_sum / win_hops as f64).sqrt() / mean.max(1e-12);
            if cv >= 0.12 {
                mod_fft.process(&mut fft_buf);
                let mut total_ac = 0.0f64;
                let mut band_ac = 0.0f64;
                for (k, c) in fft_buf.iter().enumerate().take(MOD_FFT_SIZE / 2 + 1).skip(1) {
                    let p = (c.norm_sqr()) as f64;
                    total_ac += p;
                    if k >= mod_lo && k <= mod_hi {
                        band_ac += p;
                    }
                }
                if total_ac > 1e-18 && (band_ac / total_ac) >= 0.22 {
                    let mark_lo = center.saturating_sub(step / 2);
                    let mark_hi = (center + step).min(n);
                    for flag in &mut active[mark_lo..mark_hi] {
                        *flag = true;
                    }
                }
            }
        }
        center += step;
    }

    // Build segments from active frames, bridging short syllable dips and dropping tiny blips.
    let mut raw_segs: Vec<VoiceSegment> = Vec::new();
    let mut seg_start: Option<f64> = None;
    let mut seg_end = 0.0f64;
    for (i, &is_act) in active.iter().enumerate() {
        let t0 = (feat.times_sec[i] - hop_sec * 0.5).max(0.0);
        let t1 = (feat.times_sec[i] + hop_sec * 0.5).min(duration_sec);
        if is_act {
            match seg_start {
                None => {
                    seg_start = Some(t0);
                    seg_end = t1;
                }
                Some(_) => {
                    if t0 - seg_end <= VOICE_GAP_BRIDGE_SEC {
                        seg_end = t1;
                    } else {
                        let start = seg_start.unwrap();
                        if seg_end - start >= MIN_VOICE_SEG_SEC {
                            raw_segs.push(VoiceSegment {
                                start_sec: start,
                                end_sec: seg_end,
                            });
                        }
                        seg_start = Some(t0);
                        seg_end = t1;
                    }
                }
            }
        }
    }
    if let Some(start) = seg_start {
        if seg_end - start >= MIN_VOICE_SEG_SEC {
            raw_segs.push(VoiceSegment {
                start_sec: start,
                end_sec: seg_end,
            });
        }
    }

    let speech_dur: f64 = raw_segs
        .iter()
        .map(|s| (s.end_sec - s.start_sec).max(0.0))
        .sum();
    let speech_ratio = (speech_dur / duration_sec).clamp(0.0, 1.0);
    (raw_segs, speech_ratio)
}

fn is_in_voice_segment(t_sec: f64, voice_segments: &[VoiceSegment]) -> bool {
    voice_segments
        .iter()
        .any(|s| t_sec >= s.start_sec && t_sec <= s.end_sec)
}

fn detect_music_and_beats(
    feat: &FrameFeatures,
    sample_rate: u32,
    duration_sec: f64,
    voice_segments: &[VoiceSegment],
    cut_times_sec: &[f64],
) -> (bool, Option<f64>, Vec<f64>, Option<f64>) {
    let n = feat.onset_flux.len();
    if n < 16 || duration_sec <= 0.0 {
        return (false, None, Vec::new(), None);
    }

    // Harmonic persistence outside voice segments catches ambient/pad BGM without strong drums.
    let mut non_voice_active = 0usize;
    let mut harm_outside_speech = 0usize;
    for i in 0..n {
        if feat.frame_rms[i] >= SILENCE_FRAME_RMS
            && !is_in_voice_segment(feat.times_sec[i], voice_segments)
        {
            non_voice_active += 1;
            if feat.harm_ratio[i] >= 0.55 {
                harm_outside_speech += 1;
            }
        }
    }
    let harmonic_music =
        non_voice_active >= 16 && (harm_outside_speech as f64 / non_voice_active as f64) >= 0.25;

    let max_onset = feat.onset_flux.iter().copied().fold(0.0f64, f64::max);
    if max_onset < 1e-4 {
        return (harmonic_music, None, Vec::new(), None);
    }

    // Lightly smooth onset envelope with [0.25, 0.5, 0.25] for fractional-hop lag robustness.
    let mut smooth = vec![0.0f64; n];
    for i in 0..n {
        let prev = if i > 0 { feat.onset_flux[i - 1] } else { feat.onset_flux[i] };
        let next = if i + 1 < n {
            feat.onset_flux[i + 1]
        } else {
            feat.onset_flux[i]
        };
        smooth[i] = 0.25 * prev + 0.5 * feat.onset_flux[i] + 0.25 * next;
    }

    let mean_onset = smooth.iter().sum::<f64>() / n as f64;
    let centered: Vec<f64> = smooth.iter().map(|&v| v - mean_onset).collect();

    let hop_sec = HOP as f64 / sample_rate as f64;
    let min_lag = (60.0 / (MAX_BPM * hop_sec)).floor().max(1.0) as usize;
    let max_lag = (60.0 / (MIN_BPM * hop_sec)).ceil() as usize;
    if max_lag >= n.saturating_sub(4) || min_lag >= max_lag {
        return (harmonic_music, None, Vec::new(), None);
    }

    let autocorr_at = |lag: usize| -> f64 {
        if lag == 0 || lag >= n || n - lag < 16 {
            return 0.0;
        }
        let m = n - lag;
        let mut dot = 0.0f64;
        let mut e0 = 0.0f64;
        let mut e1 = 0.0f64;
        for t in 0..m {
            let a = centered[t];
            let b = centered[t + lag];
            dot += a * b;
            e0 += a * a;
            e1 += b * b;
        }
        let denom = (e0 * e1).sqrt();
        if denom > 1e-18 {
            dot / denom
        } else {
            0.0
        }
    };

    let mut raw_ac = vec![0.0f64; max_lag + 1];
    for (lag, slot) in raw_ac
        .iter_mut()
        .enumerate()
        .take(max_lag + 1)
        .skip(min_lag)
    {
        *slot = autocorr_at(lag).max(0.0);
    }

    let mut best_lag = min_lag;
    let mut best_score = 0.0f64;
    let mut best_raw_corr = 0.0f64;

    for lag in min_lag..=max_lag {
        let bpm = 60.0 / (lag as f64 * hop_sec);
        let prior = (-0.5 * ((bpm / 120.0).log2() / 0.9).powi(2)).exp();
        let double_lag = lag * 2;
        let half_lag = lag / 2;
        let r_main = raw_ac[lag];
        let r_double = if double_lag <= max_lag {
            raw_ac[double_lag]
        } else {
            autocorr_at(double_lag).max(0.0)
        };
        let r_half = if half_lag >= min_lag {
            raw_ac[half_lag]
        } else {
            0.0
        };
        let weighted = (0.72 * r_main + 0.18 * r_double + 0.10 * r_half) * prior;
        if weighted > best_score {
            best_score = weighted;
            best_lag = lag;
            best_raw_corr = r_main;
        }
    }

    // Require clear periodic onset correlation (avoid random noise or speech-only drift).
    let onset_cv = {
        let var = centered.iter().map(|&x| x * x).sum::<f64>() / n as f64;
        var.sqrt() / mean_onset.max(1e-9)
    };
    if best_raw_corr < 0.25 || best_score < 0.18 || onset_cv < 0.35 {
        return (harmonic_music, None, Vec::new(), None);
    }

    // Parabolic refinement around the winning lag.
    let refined_lag = if best_lag > min_lag && best_lag < max_lag {
        let y0 = raw_ac[best_lag - 1];
        let y1 = raw_ac[best_lag];
        let y2 = raw_ac[best_lag + 1];
        let denom = y0 - 2.0 * y1 + y2;
        if denom.abs() > 1e-12 {
            let delta = (0.5 * (y0 - y2) / denom).clamp(-0.5, 0.5);
            best_lag as f64 + delta
        } else {
            best_lag as f64
        }
    } else {
        best_lag as f64
    };

    let bpm = (60.0 / (refined_lag * hop_sec)).clamp(MIN_BPM, MAX_BPM);
    let period_sec = 60.0 / bpm;

    // Align beat grid phase to strongest cumulative onset energy.
    let max_phase = refined_lag.ceil().max(1.0) as usize;
    let mut best_phase = 0usize;
    let mut best_phase_score = f64::NEG_INFINITY;
    for phase in 0..max_phase {
        let mut score = 0.0f64;
        let mut k = 0usize;
        loop {
            let pos = phase as f64 + k as f64 * refined_lag;
            let idx = pos.round() as usize;
            if idx >= n {
                break;
            }
            score += smooth[idx];
            k += 1;
        }
        if score > best_phase_score {
            best_phase_score = score;
            best_phase = phase;
        }
    }

    let anchor_sec = feat.times_sec[best_phase.min(n - 1)];
    let mut first_beat = anchor_sec;
    while first_beat - period_sec >= -0.025 {
        first_beat -= period_sec;
    }
    let mut beat_times_sec = Vec::new();
    let mut t = first_beat;
    while t <= duration_sec + 0.025 {
        if t >= -0.025 {
            beat_times_sec.push(t.clamp(0.0, duration_sec));
        }
        t += period_sec;
    }

    let eligible_cuts: Vec<f64> = cut_times_sec
        .iter()
        .copied()
        .filter(|&c| c.is_finite() && c > 0.1)
        .collect();
    let beat_sync_ratio = if eligible_cuts.is_empty() || beat_times_sec.is_empty() {
        None
    } else {
        let matched = eligible_cuts
            .iter()
            .filter(|&&cut| {
                beat_times_sec
                    .iter()
                    .any(|&b| (cut - b).abs() <= BEAT_SYNC_TOLERANCE_SEC)
            })
            .count();
        Some(matched as f64 / eligible_cuts.len() as f64)
    };

    (true, Some(bpm), beat_times_sec, beat_sync_ratio)
}

fn classify_sfx(centroid_hz: f64, dur_sec: f64) -> SfxKind {
    if centroid_hz < 350.0 {
        SfxKind::Impact
    } else if dur_sec >= 0.14 && (350.0..=3200.0).contains(&centroid_hz) {
        SfxKind::Whoosh
    } else if centroid_hz >= 3500.0 && dur_sec < 0.08 {
        SfxKind::Click
    } else if centroid_hz >= 2800.0 && dur_sec >= 0.08 {
        SfxKind::Ding
    } else if (700.0..2800.0).contains(&centroid_hz) && dur_sec < 0.09 {
        SfxKind::Pop
    } else {
        SfxKind::Hit
    }
}

fn detect_sfx_hits(
    feat: &FrameFeatures,
    sample_rate: u32,
    beat_times_sec: &[f64],
    voice_segments: &[VoiceSegment],
    cut_times_sec: &[f64],
) -> Vec<SfxHit> {
    let n = feat.perc_flux.len();
    if n < 5 {
        return Vec::new();
    }
    let max_flux = feat.perc_flux.iter().copied().fold(0.0f64, f64::max);
    if max_flux < 1e-4 {
        return Vec::new();
    }

    let hop_sec = HOP as f64 / sample_rate as f64;
    let abs_floor = (max_flux * 0.08).max(1e-3);
    let local_radius = 20usize;
    let exclude_radius = 2usize;
    let refractory_hops = (SFX_REFRACTORY_SEC / hop_sec).round().max(1.0) as usize;
    let mut med_scratch = Vec::with_capacity(local_radius * 2 + 1);

    let mut raw_hits: Vec<(usize, f64, SfxHit)> = Vec::new();
    for i in 1..(n - 1) {
        let v = feat.perc_flux[i];
        if v < abs_floor || v < feat.perc_flux[i - 1] || v <= feat.perc_flux[i + 1] {
            continue;
        }
        med_scratch.clear();
        let lo = i.saturating_sub(local_radius);
        let hi = (i + local_radius).min(n - 1);
        for (j, &val) in feat.perc_flux[lo..=hi].iter().enumerate() {
            let idx = lo + j;
            if idx.abs_diff(i) > exclude_radius {
                med_scratch.push(val as f32);
            }
        }
        let local_med = if med_scratch.is_empty() {
            0.0
        } else {
            median_in_place(&mut med_scratch) as f64
        };
        let threshold = (local_med * 3.0).max(abs_floor);
        if v <= threshold {
            continue;
        }

        let t_sec = feat.times_sec[i];
        if beat_times_sec
            .iter()
            .any(|&b| (t_sec - b).abs() <= SFX_BEAT_EXCLUSION_SEC)
        {
            continue;
        }
        if is_in_voice_segment(t_sec, voice_segments)
            && feat.speech_band_ratio[i] >= 0.70
            && feat.harm_ratio[i] > 0.60
        {
            continue;
        }

        // Measure duration from contiguous percussive RMS above 25% of peak.
        let peak_rms = feat.perc_rms[i];
        let dur_floor = peak_rms * 0.25;
        let mut left = i;
        while left > 0 && feat.perc_rms[left - 1] >= dur_floor {
            left -= 1;
        }
        let mut right = i;
        while right + 1 < n && feat.perc_rms[right + 1] >= dur_floor {
            right += 1;
        }
        let hit_dur_sec = (right - left + 1) as f64 * hop_sec;

        // Weight spectral centroid across ±2 hops around peak.
        let c_lo = i.saturating_sub(2);
        let c_hi = (i + 2).min(n - 1);
        let mut w_sum = 0.0f64;
        let mut fc_sum = 0.0f64;
        for j in c_lo..=c_hi {
            let w = feat.perc_rms[j].max(0.0);
            w_sum += w;
            fc_sum += w * feat.perc_centroid_hz[j];
        }
        let centroid_hz = if w_sum > 1e-12 {
            fc_sum / w_sum
        } else {
            feat.perc_centroid_hz[i]
        };

        let ratio = v / local_med.max(abs_floor * 0.25);
        let strength = (ratio / 10.0).clamp(0.1, 1.0);
        let near_cut = cut_times_sec
            .iter()
            .any(|&c| c.is_finite() && (t_sec - c).abs() <= SFX_CUT_NEAR_SEC);

        raw_hits.push((
            i,
            v,
            SfxHit {
                t_sec,
                kind: classify_sfx(centroid_hz, hit_dur_sec),
                strength,
                near_cut,
            },
        ));
    }

    // Apply refractory suppression keeping the strongest peak within each window.
    let mut hits: Vec<(usize, f64, SfxHit)> = Vec::new();
    for cand in raw_hits {
        if let Some(last) = hits.last_mut() {
            if cand.0.saturating_sub(last.0) < refractory_hops {
                if cand.1 > last.1 {
                    *last = cand;
                }
                continue;
            }
        }
        hits.push(cand);
    }
    hits.into_iter().map(|(_, _, h)| h).collect()
}

pub fn analyze_audio_pcm(
    samples: &[f32],
    sample_rate: u32,
    cut_times_sec: &[f64],
) -> AudioForensics {
    if samples.is_empty() || sample_rate == 0 {
        return AudioForensics {
            duration_sec: 0.0,
            rms_dbfs: -120.0,
            peak_dbfs: -120.0,
            silent_ratio: 1.0,
            speech_ratio: 0.0,
            voice_segments: Vec::new(),
            music_present: false,
            bpm: None,
            beat_times_sec: Vec::new(),
            beat_sync_ratio: None,
            sfx_hits: Vec::new(),
            transcript: None,
        };
    }

    let duration_sec = samples.len() as f64 / sample_rate as f64;

    let mut sum_sq = 0.0f64;
    let mut peak = 0.0f64;
    for &raw in samples {
        let v = sanitize_sample(raw) as f64;
        sum_sq += v * v;
        let a = v.abs();
        if a > peak {
            peak = a;
        }
    }
    let rms = (sum_sq / samples.len() as f64).sqrt();
    let rms_dbfs = amp_to_dbfs(rms);
    let peak_dbfs = amp_to_dbfs(peak);

    // Compute silent_ratio across non-overlapping HOP chunks so short clips are exact.
    let mut silent_chunks = 0usize;
    let mut total_chunks = 0usize;
    for chunk in samples.chunks(HOP) {
        let c_sq: f64 = chunk
            .iter()
            .map(|&raw| {
                let v = sanitize_sample(raw) as f64;
                v * v
            })
            .sum();
        let c_rms = (c_sq / chunk.len() as f64).sqrt();
        if c_rms < SILENCE_FRAME_RMS {
            silent_chunks += 1;
        }
        total_chunks += 1;
    }
    let silent_ratio = if total_chunks > 0 {
        (silent_chunks as f64 / total_chunks as f64).clamp(0.0, 1.0)
    } else {
        1.0
    };

    if samples.len() < N_FFT || peak < 1e-5 {
        return AudioForensics {
            duration_sec,
            rms_dbfs,
            peak_dbfs,
            silent_ratio,
            speech_ratio: 0.0,
            voice_segments: Vec::new(),
            music_present: false,
            bpm: None,
            beat_times_sec: Vec::new(),
            beat_sync_ratio: None,
            sfx_hits: Vec::new(),
            transcript: None,
        };
    }

    let mut planner = FftPlanner::<f32>::new();
    let stft_fft = planner.plan_fft_forward(N_FFT);
    let feat = compute_stft_hpss_features(samples, sample_rate, &stft_fft);
    let (voice_segments, speech_ratio) =
        detect_voice_segments(&feat, sample_rate, duration_sec, &mut planner);
    let (music_present, bpm, beat_times_sec, beat_sync_ratio) =
        detect_music_and_beats(&feat, sample_rate, duration_sec, &voice_segments, cut_times_sec);
    let sfx_hits = detect_sfx_hits(&feat, sample_rate, &beat_times_sec, &voice_segments, cut_times_sec);

    AudioForensics {
        duration_sec,
        rms_dbfs,
        peak_dbfs,
        silent_ratio,
        speech_ratio,
        voice_segments,
        music_present,
        bpm,
        beat_times_sec,
        beat_sync_ratio,
        sfx_hits,
        transcript: None,
    }
}

pub fn shot_speech_and_rms(
    samples: &[f32],
    sample_rate: u32,
    start_sec: f64,
    end_sec: f64,
    voice_segments: &[VoiceSegment],
) -> (bool, Option<f64>) {
    if !start_sec.is_finite() || !end_sec.is_finite() || end_sec <= start_sec {
        return (false, None);
    }

    let shot_dur = end_sec - start_sec;
    let min_overlap = (shot_dur * 0.25).min(0.05);
    let has_speech = voice_segments.iter().any(|seg| {
        if !seg.start_sec.is_finite() || !seg.end_sec.is_finite() {
            return false;
        }
        let overlap = seg.end_sec.min(end_sec) - seg.start_sec.max(start_sec);
        overlap >= min_overlap && overlap > 0.0
    });

    if samples.is_empty() || sample_rate == 0 {
        return (has_speech, None);
    }

    let sr = sample_rate as f64;
    let i0 = ((start_sec.max(0.0) * sr).floor() as usize).min(samples.len());
    let i1 = ((end_sec.max(0.0) * sr).ceil() as usize).min(samples.len());
    if i0 >= i1 {
        return (has_speech, None);
    }

    let sum_sq: f64 = samples[i0..i1]
        .iter()
        .map(|&s| {
            let v = sanitize_sample(s) as f64;
            v * v
        })
        .sum();
    let rms = (sum_sq / (i1 - i0) as f64).sqrt();
    (has_speech, Some(amp_to_dbfs(rms)))
}

#[cfg(test)]
mod tests {
    use std::f32::consts::TAU;

    use super::*;

    const SR: u32 = 22_050;

    fn gen_clicks_120bpm(duration_sec: f64) -> Vec<f32> {
        let len = (duration_sec * SR as f64).round() as usize;
        let mut out = vec![0.0f32; len];
        let mut t = 0.0;
        while t < duration_sec {
            let start = (t * SR as f64).round() as usize;
            let click_len = (0.015 * SR as f64).round() as usize;
            for i in 0..click_len {
                if start + i >= len {
                    break;
                }
                let dt = i as f32 / SR as f32;
                let env = (-dt * 280.0).exp();
                let noise = (((i as u32).wrapping_mul(1_664_525).wrapping_add(1_013_904_223)) as f32
                    / u32::MAX as f32)
                    * 2.0
                    - 1.0;
                let tone = (TAU * 1800.0 * dt).sin();
                out[start + i] = env * (0.6 * tone + 0.4 * noise) * 0.9;
            }
            t += 0.5;
        }
        out
    }

    fn gen_modulated_speech_tone(duration_sec: f64) -> Vec<f32> {
        let len = (duration_sec * SR as f64).round() as usize;
        (0..len)
            .map(|i| {
                let t = i as f32 / SR as f32;
                let env = 0.5 * (1.0 + (TAU * 5.0 * t).sin());
                let carrier = 0.6 * (TAU * 520.0 * t).sin()
                    + 0.3 * (TAU * 1150.0 * t).sin()
                    + 0.1 * (TAU * 2200.0 * t).sin();
                env * carrier * 0.5
            })
            .collect()
    }

    #[test]
    fn test_audio_dsp_detects_120bpm_beat_sync_and_speech_vs_silence() {
        let clicks = gen_clicks_120bpm(4.0);
        let click_report = analyze_audio_pcm(&clicks, SR, &[1.0, 2.0, 3.0]);
        assert!(
            click_report.music_present,
            "expected music_present for 120 BPM clicks, got {click_report:?}"
        );
        let bpm = click_report.bpm.expect("expected BPM to be detected");
        assert!(
            (114.0..=126.0).contains(&bpm),
            "expected BPM in 114..=126, got {bpm}"
        );
        let beat_sync = click_report
            .beat_sync_ratio
            .expect("expected beat_sync_ratio");
        assert!(
            beat_sync >= 0.66,
            "expected beat_sync_ratio >= 0.66, got {beat_sync} (beats: {:?})",
            click_report.beat_times_sec
        );

        let speech = gen_modulated_speech_tone(4.0);
        let speech_report = analyze_audio_pcm(&speech, SR, &[]);
        assert!(
            speech_report.speech_ratio > 0.35,
            "expected speech_ratio > 0.35 for 5 Hz AM tone, got {}",
            speech_report.speech_ratio
        );
        assert!(!speech_report.voice_segments.is_empty());

        let (has_speech, rms) =
            shot_speech_and_rms(&speech, SR, 0.5, 2.0, &speech_report.voice_segments);
        assert!(has_speech);
        assert!(rms.is_some_and(|v| v > -30.0));

        let silence = vec![0.0f32; (4.0 * SR as f64) as usize];
        let silence_report = analyze_audio_pcm(&silence, SR, &[1.0, 2.0]);
        assert!(
            silence_report.silent_ratio > 0.99,
            "expected silent_ratio > 0.99, got {}",
            silence_report.silent_ratio
        );
        assert_eq!(silence_report.speech_ratio, 0.0);
        assert!(!silence_report.music_present);
        assert!(silence_report.bpm.is_none());
        assert!(silence_report.sfx_hits.is_empty());
    }

    #[test]
    fn test_audio_dsp_handles_empty_short_nan_and_sfx_near_cut() {
        let empty = analyze_audio_pcm(&[], SR, &[1.0]);
        assert_eq!(empty.duration_sec, 0.0);
        assert_eq!(empty.silent_ratio, 1.0);
        assert!(!empty.music_present);

        let short = vec![f32::NAN, f32::INFINITY, 0.0, 0.2, -0.2];
        let short_report = analyze_audio_pcm(&short, SR, &[]);
        assert!(short_report.rms_dbfs.is_finite());
        assert!(short_report.peak_dbfs.is_finite());
        assert!(shot_speech_and_rms(&short, SR, 2.0, 1.0, &[]).1.is_none());

        // Single broadband impact at 1.2s near cut at 1.25s.
        let mut sfx_pcm = vec![0.0f32; (3.0 * SR as f64) as usize];
        let start = (1.2 * SR as f64) as usize;
        for i in 0..((0.06 * SR as f64) as usize) {
            let dt = i as f32 / SR as f32;
            sfx_pcm[start + i] = (-dt * 60.0).exp() * (TAU * 160.0 * dt).sin() * 0.9;
        }
        let sfx_report = analyze_audio_pcm(&sfx_pcm, SR, &[1.25]);
        assert!(
            sfx_report
                .sfx_hits
                .iter()
                .any(|h| (h.t_sec - 1.2).abs() < 0.15 && h.near_cut),
            "expected near-cut SFX hit around 1.2s, got {:?}",
            sfx_report.sfx_hits
        );
    }
}

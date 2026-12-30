use std::collections::HashMap;
use std::path::Path;
use std::time::{Duration, Instant};

pub mod audio_dsp;
pub mod compare;
pub mod media_pipe;
pub mod models;
pub mod motion_camera;
pub mod shots_transitions;
pub mod spatial_visual;

use audio_dsp::{analyze_audio_pcm, shot_speech_and_rms};
pub use compare::compare_remake;
pub use media_pipe::{
    decode_audio_mono_22k_sync, measure_clip_rms_dbfs_sync, probe_media_sync,
    stream_video_frames_320_sync, validate_local_media_path, DecodedFrame320, MediaProbe,
    AUDIO_SAMPLE_RATE, MAX_ANALYSIS_SEC, MAX_STREAM_FPS, MAX_STREAM_WIDTH,
};
pub use models::*;
use motion_camera::{estimate_pair_motion, rgb_to_gray_f32, summarize_shot_motion, FramePairMotion};
use shots_transitions::{detect_shots_and_transitions, downscale_to_thumb96, Thumb96};
pub use spatial_visual::pick_best_product_frames;
use spatial_visual::{compute_spatial_metrics, infer_production_guess};

const DEFAULT_PIPELINE_TIMEOUT: Duration = Duration::from_secs(20);
const WARNING_NO_AUDIO: &str =
    "Video không có kênh âm thanh — chỉ phân tích hình ảnh và nhịp cắt.";
const WARNING_TRUNCATED: &str = "Video dài hơn 180s — chỉ phân tích 180s đầu.";

fn transition_key(kind: TransitionKind) -> &'static str {
    match kind {
        TransitionKind::Start => "start",
        TransitionKind::HardCut => "hard_cut",
        TransitionKind::JumpCut => "jump_cut",
        TransitionKind::FadeBlack => "fade_black",
        TransitionKind::FadeWhite => "fade_white",
        TransitionKind::Flash => "flash",
        TransitionKind::Dissolve => "dissolve",
        TransitionKind::WipeSlide => "wipe_slide",
    }
}

fn aggregate_spatial_and_peak(
    samples: &[(f64, SpatialMetrics)],
    start_sec: f64,
    end_sec: f64,
) -> (SpatialMetrics, f64) {
    let mid_sec = (start_sec + end_sec) * 0.5;
    let in_shot: Vec<&(f64, SpatialMetrics)> = samples
        .iter()
        .filter(|(t, _)| *t >= start_sec - 1e-4 && *t < end_sec - 1e-4)
        .collect();

    let chosen: Vec<&(f64, SpatialMetrics)> = if !in_shot.is_empty() {
        in_shot
    } else if let Some(nearest) = samples
        .iter()
        .min_by(|a, b| (a.0 - mid_sec).abs().total_cmp(&(b.0 - mid_sec).abs()))
    {
        vec![nearest]
    } else {
        return (
            SpatialMetrics {
                sharpness: 0.0,
                noise_sigma: 0.0,
                flat_ratio: 1.0,
                palette95: 0,
                saturation: 0.0,
                safe_zone_clean_score: 1.0,
            },
            mid_sec,
        );
    };

    let n = chosen.len() as f64;
    let mut sharpness = 0.0;
    let mut noise_sigma = 0.0;
    let mut flat_ratio = 0.0;
    let mut palette95 = 0.0;
    let mut saturation = 0.0;
    let mut safe_zone_clean_score = 0.0;

    let mut best_ts = mid_sec;
    let mut best_score = f64::NEG_INFINITY;
    let mut best_sharp = f64::NEG_INFINITY;
    let mut best_dist = f64::INFINITY;

    for &(t, ref m) in &chosen {
        sharpness += m.sharpness;
        noise_sigma += m.noise_sigma;
        flat_ratio += m.flat_ratio;
        palette95 += m.palette95 as f64;
        saturation += m.saturation;
        safe_zone_clean_score += m.safe_zone_clean_score;

        let score = m.sharpness.max(0.0) * m.safe_zone_clean_score.max(0.0);
        let dist = (t - mid_sec).abs();
        let is_better = score > best_score + 1e-9
            || ((score - best_score).abs() <= 1e-9
                && (m.sharpness > best_sharp + 1e-9
                    || ((m.sharpness - best_sharp).abs() <= 1e-9 && dist < best_dist)));
        if is_better {
            best_score = score;
            best_sharp = m.sharpness;
            best_dist = dist;
            best_ts = *t;
        }
    }

    (
        SpatialMetrics {
            sharpness: sharpness / n,
            noise_sigma: noise_sigma / n,
            flat_ratio: (flat_ratio / n).clamp(0.0, 1.0),
            palette95: (palette95 / n).round().max(0.0) as usize,
            saturation: (saturation / n).clamp(0.0, 1.0),
            safe_zone_clean_score: (safe_zone_clean_score / n).clamp(0.0, 1.0),
        },
        best_ts,
    )
}

pub fn analyze_video(
    path: &Path,
    known_boundaries: Option<&[(f64, f64)]>,
) -> Result<VideoForensicsReport, String> {
    let started = Instant::now();
    let probe = probe_media_sync(path)?;

    let mut warnings = Vec::new();
    if probe.truncated {
        warnings.push(WARNING_TRUNCATED.to_string());
    }

    let mut prev_gray: Option<Vec<f32>> = None;
    let mut prev_dims: Option<(usize, usize)> = None;
    let mut thumbs: Vec<Thumb96> = Vec::new();
    let mut pair_motions: Vec<FramePairMotion> = Vec::new();
    let mut spatial_samples: Vec<(f64, SpatialMetrics)> = Vec::new();
    let spatial_stride = if probe.fps > 10.0 && probe.duration_sec > 30.0 {
        2usize
    } else {
        1usize
    };

    // Single streaming pass: keep only prev_gray (<= 409 KB) plus compact per-frame metrics.
    stream_video_frames_320_sync(path, &probe, DEFAULT_PIPELINE_TIMEOUT, |frame| {
        let curr_gray = rgb_to_gray_f32(&frame);
        let dims = (frame.width, frame.height);
        if let Some(ref pg) = prev_gray {
            if prev_dims == Some(dims) {
                pair_motions.push(estimate_pair_motion(
                    pg,
                    &curr_gray,
                    frame.width,
                    frame.height,
                    frame.timestamp_sec,
                ));
            }
        }
        prev_gray = Some(curr_gray);
        prev_dims = Some(dims);

        thumbs.push(downscale_to_thumb96(&frame));
        if frame.index % spatial_stride == 0 {
            spatial_samples.push((frame.timestamp_sec, compute_spatial_metrics(&frame)));
        }
        Ok(())
    })?;

    let shot_bounds =
        detect_shots_and_transitions(&thumbs, probe.duration_sec, known_boundaries);
    let cut_times_sec: Vec<f64> = shot_bounds
        .iter()
        .filter(|s| s.0 > 0 && s.1.is_finite() && s.1 > 0.0)
        .map(|s| s.1)
        .collect();

    let (has_audio, pcm_opt, audio) = if probe.has_audio {
        let pcm = decode_audio_mono_22k_sync(path, &probe, DEFAULT_PIPELINE_TIMEOUT)?;
        if pcm.is_empty() {
            warnings.push(WARNING_NO_AUDIO.to_string());
            (false, None, None)
        } else {
            let report = analyze_audio_pcm(&pcm, AUDIO_SAMPLE_RATE, &cut_times_sec);
            (true, Some(pcm), Some(report))
        }
    } else {
        warnings.push(WARNING_NO_AUDIO.to_string());
        (false, None, None)
    };

    let mut transition_counts: HashMap<String, usize> = HashMap::new();
    let mut shots = Vec::with_capacity(shot_bounds.len());
    for (shot_index, start_sec, end_sec, transition_in) in shot_bounds {
        let duration_sec = (end_sec - start_sec).max(0.0);
        // Exclude inter-shot frame pairs located directly on shot boundary timestamps.
        let shot_pairs: Vec<FramePairMotion> = pair_motions
            .iter()
            .copied()
            .filter(|pm| pm.timestamp_sec > start_sec + 1e-4 && pm.timestamp_sec < end_sec - 1e-4)
            .collect();
        let (camera, motion_regime, dup_frame_ratio) = summarize_shot_motion(&shot_pairs);
        let (spatial, peak_frame_sec) =
            aggregate_spatial_and_peak(&spatial_samples, start_sec, end_sec);

        let (has_speech, rms_dbfs) = match (&pcm_opt, &audio) {
            (Some(pcm), Some(a)) => {
                shot_speech_and_rms(pcm, AUDIO_SAMPLE_RATE, start_sec, end_sec, &a.voice_segments)
            }
            _ => (false, None),
        };

        *transition_counts
            .entry(transition_key(transition_in).to_string())
            .or_insert(0) += 1;

        shots.push(ForensicShot {
            shot_index,
            start_sec,
            end_sec,
            duration_sec,
            transition_in,
            camera,
            motion_regime,
            dup_frame_ratio,
            spatial,
            has_speech,
            rms_dbfs,
            peak_frame_sec,
        });
    }

    let avg_shot_sec = if shots.is_empty() {
        0.0
    } else {
        shots.iter().map(|s| s.duration_sec).sum::<f64>() / shots.len() as f64
    };
    let production_guess = infer_production_guess(&shots);

    let mut report = VideoForensicsReport {
        schema_version: 1,
        duration_sec: probe.duration_sec,
        width: probe.width,
        height: probe.height,
        fps: probe.fps,
        has_audio,
        truncated: probe.truncated,
        shots,
        avg_shot_sec,
        transition_counts,
        production_guess,
        audio,
        candidate_frames: Vec::new(),
        analysis_ms: 0,
        warnings,
    };
    report.candidate_frames = pick_best_product_frames(&report, 3);
    report.analysis_ms = started.elapsed().as_millis() as u64;
    Ok(report)
}

#[cfg(test)]
mod tests {
    use std::process::Command;

    use super::*;

    fn gen_concat_textured_mp4(path: &Path) {
        let ffmpeg = which::which("ffmpeg").expect("ffmpeg must be installed for tests");
        let tmp = path.parent().expect("parent dir");
        let seg = tmp.join("seg.mp4");
        let s1 = Command::new(&ffmpeg)
            .args([
                "-y",
                "-nostdin",
                "-hide_banner",
                "-loglevel",
                "error",
                "-f",
                "lavfi",
                "-i",
                "testsrc2=size=320x180:rate=12:duration=1.5",
                "-c:v",
                "libx264",
                "-pix_fmt",
                "yuv420p",
                "-an",
            ])
            .arg(&seg)
            .status()
            .expect("failed to generate segment");
        assert!(s1.success(), "ffmpeg segment generation failed");

        let s2 = Command::new(&ffmpeg)
            .args([
                "-y",
                "-nostdin",
                "-hide_banner",
                "-loglevel",
                "error",
                "-i",
            ])
            .arg(&seg)
            .arg("-i")
            .arg(&seg)
            .args([
                "-filter_complex",
                "[0:v][1:v]concat=n=2:v=1:a=0[v]",
                "-map",
                "[v]",
                "-c:v",
                "libx264",
                "-pix_fmt",
                "yuv420p",
                "-an",
            ])
            .arg(path)
            .status()
            .expect("failed to concat segments");
        assert!(s2.success(), "ffmpeg concat failed");
    }

    fn gen_video_with_audio_mp4(path: &Path) {
        let ffmpeg = which::which("ffmpeg").expect("ffmpeg must be installed for tests");
        let status = Command::new(&ffmpeg)
            .args([
                "-y",
                "-nostdin",
                "-hide_banner",
                "-loglevel",
                "error",
                "-f",
                "lavfi",
                "-i",
                "testsrc2=size=320x180:rate=12:duration=2.0",
                "-f",
                "lavfi",
                "-i",
                "sine=frequency=440:duration=2.0",
                "-c:v",
                "libx264",
                "-pix_fmt",
                "yuv420p",
                "-c:a",
                "aac",
                "-shortest",
            ])
            .arg(path)
            .status()
            .expect("failed to generate av mp4");
        assert!(status.success(), "ffmpeg av generation failed");
    }

    #[test]
    fn test_analyze_video_end_to_end_and_known_boundaries() {
        let tmp = tempfile::tempdir().unwrap();
        let final_mp4 = tmp.path().join("final.mp4");
        gen_concat_textured_mp4(&final_mp4);

        let report =
            analyze_video(&final_mp4, Some(&[(0.0, 1.5), (1.5, 3.0)])).expect("analyze_video ok");
        assert_eq!(report.shots.len(), 2);
        assert_eq!(report.shots[0].shot_index, 0);
        assert_eq!(report.shots[1].shot_index, 1);
        assert!(report.candidate_frames.len() <= 3);
        assert!(!report.has_audio);
        assert!(report.audio.is_none());
        assert!(
            report
                .warnings
                .iter()
                .all(|w| w.to_lowercase().contains("âm thanh"))
                && !report.warnings.is_empty()
        );
        assert_eq!(report.transition_counts.get("start"), Some(&1));
        assert_eq!(report.transition_counts.get("hard_cut"), Some(&1));

        // Verify re-export of compare_remake works on the real report.
        let ctx = CompareContext {
            planned_shots: &[],
            voice_preset: "vi_female_natural",
            bgm_enabled: false,
            raw_clip_rms_dbfs: &[],
        };
        let cmp = compare_remake(ReferenceTarget::SourceVideo(&report), &report, &ctx);
        assert!(cmp.audio_score.is_none());
        assert_eq!(cmp.overall_match_score, 100);
    }

    #[test]
    fn test_analyze_video_with_audio_populates_audio_and_shot_rms() {
        let tmp = tempfile::tempdir().unwrap();
        let av_mp4 = tmp.path().join("av.mp4");
        gen_video_with_audio_mp4(&av_mp4);

        let report = analyze_video(&av_mp4, None).expect("analyze_video av ok");
        assert!(report.has_audio);
        assert!(report.audio.is_some());
        assert!(!report.shots.is_empty());
        assert!(report.shots[0].rms_dbfs.is_some_and(|v| v > -40.0));
        assert!(report.warnings.is_empty());
    }
}


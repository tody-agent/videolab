use crate::pipeline::ingestor::{probe_video_sync, VideoProbeInfo};
use serde::{Deserialize, Serialize};
use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use zip::write::SimpleFileOptions;
use zip::CompressionMethod;

pub const TARGET_WIDTH: u32 = 1080;
pub const TARGET_HEIGHT: u32 = 1920;
pub const TARGET_FPS: u32 = 30;
pub const TARGET_SAMPLE_RATE: u32 = 44100;
pub const TARGET_CHANNELS: u32 = 2;

pub const SAFE_MARGIN_L: u32 = 70;
pub const SAFE_MARGIN_R: u32 = 170;
pub const SAFE_MARGIN_V: u32 = 440;
const ASS_FONT_NAME: &str = "DejaVu Sans";
const ASS_FONT_SIZE: u32 = 52;
const ASS_WRAP_CHARS: usize = 28;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AssembleResult {
    pub output_mp4: String,
    pub output_srt: String,
    pub output_ass: String,
    pub width: u32,
    pub height: u32,
    pub fps: f64,
    pub video_codec: String,
    pub audio_codec: String,
    pub audio_sample_rate: u32,
    pub audio_channels: u32,
    pub has_audio: bool,
    pub duration_sec: f64,
    pub clip_durations: Vec<f64>,
    pub bgm_applied: bool,
    pub subtitles_burned: bool,
}

fn detect_best_h264_encoder_args() -> &'static [&'static str] {
    static ENCODER: OnceLock<&'static [&'static str]> = OnceLock::new();
    ENCODER.get_or_init(|| {
        let Some(ffmpeg) = crate::config::find_tool_binary("ffmpeg", None) else {
            return &["-c:v", "libx264", "-preset", "veryfast", "-crf", "21"];
        };

        let candidates: &[(&str, &[&str])] = if cfg!(target_os = "macos") {
            &[(
                "h264_videotoolbox",
                &["-c:v", "h264_videotoolbox", "-b:v", "6M", "-allow_sw", "1"],
            )]
        } else {
            &[(
                "h264_nvenc",
                &["-c:v", "h264_nvenc", "-preset", "p4", "-cq", "22"],
            )]
        };

        for (_name, args) in candidates {
            let mut cmd = std::process::Command::new(&ffmpeg);
            cmd.args([
                "-hide_banner",
                "-loglevel",
                "error",
                "-f",
                "lavfi",
                "-i",
                "color=c=black:s=128x128:d=0.1",
                "-frames:v",
                "1",
            ]);
            cmd.args(*args);
            cmd.args(["-f", "null", "-"]);
            if let Ok(out) = cmd.output() {
                if out.status.success() {
                    return *args;
                }
            }
        }
        &["-c:v", "libx264", "-preset", "veryfast", "-crf", "21"]
    })
}

fn format_srt_timestamp(seconds: f64) -> String {
    let total_ms = (seconds.max(0.0) * 1000.0).round() as u64;
    let hours = total_ms / 3_600_000;
    let rem = total_ms % 3_600_000;
    let minutes = rem / 60_000;
    let rem = rem % 60_000;
    let secs = rem / 1000;
    let ms = rem % 1000;
    format!("{hours:02}:{minutes:02}:{secs:02},{ms:03}")
}

fn format_ass_timestamp(seconds: f64) -> String {
    let total_cs = (seconds.max(0.0) * 100.0).round() as u64;
    let hours = total_cs / 360_000;
    let rem = total_cs % 360_000;
    let minutes = rem / 6_000;
    let rem = rem % 6_000;
    let secs = rem / 100;
    let cs = rem % 100;
    format!("{hours}:{minutes:02}:{secs:02}.{cs:02}")
}

fn wrap_caption_lines(text: &str, max_chars: usize) -> Vec<String> {
    let mut lines = Vec::new();
    for raw_line in text.lines() {
        let words: Vec<&str> = raw_line.split_whitespace().collect();
        if words.is_empty() {
            continue;
        }
        let mut current = String::new();
        for w in words {
            let add_len = if current.is_empty() {
                w.chars().count()
            } else {
                current.chars().count() + 1 + w.chars().count()
            };
            if !current.is_empty() && add_len > max_chars {
                lines.push(current);
                current = w.to_string();
            } else {
                if !current.is_empty() {
                    current.push(' ');
                }
                current.push_str(w);
            }
        }
        if !current.is_empty() {
            lines.push(current);
        }
    }
    lines
}

fn escape_ass_text(text: &str) -> String {
    wrap_caption_lines(text, ASS_WRAP_CHARS)
        .into_iter()
        .map(|line| {
            line.replace('\\', "⧵")
                .replace('{', "｛")
                .replace('}', "｝")
        })
        .collect::<Vec<_>>()
        .join(r"\N")
}

pub fn format_srt(segments: &[(f64, f64, String)]) -> String {
    let mut blocks = Vec::new();
    let mut cue_idx = 1usize;
    for (start_sec, end_sec, text) in segments {
        let cleaned = text.trim();
        if cleaned.is_empty() {
            continue;
        }
        let start = start_sec.max(0.0);
        let end = end_sec.max(start + 0.05);
        blocks.push(format!(
            "{cue_idx}\n{} --> {}\n{cleaned}",
            format_srt_timestamp(start),
            format_srt_timestamp(end)
        ));
        cue_idx += 1;
    }
    if blocks.is_empty() {
        String::new()
    } else {
        format!("{}\n", blocks.join("\n\n"))
    }
}

pub fn format_ass(segments: &[(f64, f64, String)]) -> String {
    let header = format!(
        "[Script Info]\n\
         ScriptType: v4.00+\n\
         PlayResX: {TARGET_WIDTH}\n\
         PlayResY: {TARGET_HEIGHT}\n\
         WrapStyle: 0\n\
         ScaledBorderAndShadow: yes\n\n\
         [V4+ Styles]\n\
         Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding\n\
         Style: Default,{ASS_FONT_NAME},{ASS_FONT_SIZE},&H00FFFFFF,&H0000FFFF,&H80000000,&H80000000,-1,0,0,0,100,100,0,0,3,16,0,2,{SAFE_MARGIN_L},{SAFE_MARGIN_R},{SAFE_MARGIN_V},1\n\n\
         [Events]\n\
         Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n"
    );

    let mut events = Vec::new();
    for (start_sec, end_sec, text) in segments {
        let cleaned = text.trim();
        if cleaned.is_empty() {
            continue;
        }
        let start = start_sec.max(0.0);
        let end = end_sec.max(start + 0.05);
        events.push(format!(
            "Dialogue: 0,{},{},Default,,0,0,0,,{}",
            format_ass_timestamp(start),
            format_ass_timestamp(end),
            escape_ass_text(cleaned)
        ));
    }
    if events.is_empty() {
        header
    } else {
        format!("{header}{}\n", events.join("\n"))
    }
}

pub fn escape_subtitles_filter_path(path: &Path) -> String {
    let abs = fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let raw = abs.to_string_lossy();
    let opt_escaped = raw
        .replace('\\', "\\\\")
        .replace(':', "\\:")
        .replace('\'', "\\'");
    opt_escaped
        .replace('\\', "\\\\")
        .replace(':', "\\:")
        .replace('\'', "\\'")
        .replace('[', "\\[")
        .replace(']', "\\]")
        .replace(',', "\\,")
        .replace(';', "\\;")
        .replace(' ', "\\ ")
}

const SOFTWARE_H264_ARGS: &[&str] = &["-c:v", "libx264", "-preset", "veryfast", "-crf", "21"];

#[allow(clippy::too_many_arguments)]
fn run_assemble_ffmpeg_cmd(
    ffmpeg: &Path,
    clips: &[PathBuf],
    probes: &[VideoProbeInfo],
    clip_durations: &[f64],
    total_dur: f64,
    out_mp4: &Path,
    out_ass: &Path,
    bgm_path: Option<&Path>,
    bgm_volume: f64,
    do_burn_subs: bool,
    encoder_args: &[&str],
) -> Result<(), String> {
    let any_missing_audio = probes.iter().any(|p| !p.has_audio);
    let mut cmd = std::process::Command::new(ffmpeg);
    cmd.args(["-y", "-hide_banner", "-loglevel", "error"]);
    for clip in clips {
        cmd.arg("-i").arg(clip);
    }

    let mut next_input_idx = clips.len();
    let null_audio_idx = if any_missing_audio {
        cmd.args([
            "-f",
            "lavfi",
            "-i",
            "anullsrc=channel_layout=stereo:sample_rate=44100",
        ]);
        let idx = next_input_idx;
        next_input_idx += 1;
        Some(idx)
    } else {
        None
    };

    let bgm_input_idx = if let Some(bgm) = bgm_path {
        cmd.args(["-stream_loop", "-1", "-i"]).arg(bgm);
        Some(next_input_idx)
    } else {
        None
    };

    let mut fc_parts: Vec<String> = Vec::new();
    let mut concat_inputs = String::new();

    for (i, (probe, &dur)) in probes.iter().zip(clip_durations.iter()).enumerate() {
        fc_parts.push(format!(
            "[{i}:v]scale={TARGET_WIDTH}:{TARGET_HEIGHT}:force_original_aspect_ratio=decrease,\
             pad={TARGET_WIDTH}:{TARGET_HEIGHT}:(ow-iw)/2:(oh-ih)/2:color=black,\
             setsar=1,fps={TARGET_FPS},trim=duration={dur:.3},setpts=PTS-STARTPTS,format=yuv420p[v{i}]"
        ));

        if probe.has_audio {
            fc_parts.push(format!(
                "[{i}:a]aresample={TARGET_SAMPLE_RATE},\
                 aformat=sample_fmts=fltp:channel_layouts=stereo,\
                 apad=whole_dur={:.3},atrim=duration={dur:.3},asetpts=PTS-STARTPTS[a{i}]",
                dur + 0.05
            ));
        } else if let Some(na_idx) = null_audio_idx {
            fc_parts.push(format!(
                "[{na_idx}:a]atrim=duration={dur:.3},asetpts=PTS-STARTPTS,\
                 aformat=sample_fmts=fltp:channel_layouts=stereo[a{i}]"
            ));
        }
        concat_inputs.push_str(&format!("[v{i}][a{i}]"));
    }

    let n = clips.len();
    fc_parts.push(format!("{concat_inputs}concat=n={n}:v=1:a=1[vcat][acat]"));

    if do_burn_subs {
        let escaped_ass = escape_subtitles_filter_path(out_ass);
        fc_parts.push(format!(
            "[vcat]subtitles=filename={escaped_ass},format=yuv420p[vout]"
        ));
    } else {
        fc_parts.push("[vcat]format=yuv420p[vout]".to_string());
    }

    let audio_map = if let Some(bgm_idx) = bgm_input_idx {
        let vol = if bgm_volume.is_finite() {
            bgm_volume.clamp(0.0, 1.0)
        } else {
            0.14
        };
        fc_parts.push(format!(
            "[{bgm_idx}:a]aresample={TARGET_SAMPLE_RATE},\
             aformat=sample_fmts=fltp:channel_layouts=stereo,\
             volume={vol:.3},atrim=duration={total_dur:.3},asetpts=PTS-STARTPTS[bgm_a]"
        ));
        fc_parts.push(
            "[acat][bgm_a]amix=inputs=2:duration=first:dropout_transition=0:normalize=0[aout]"
                .to_string(),
        );
        "[aout]"
    } else {
        "[acat]"
    };

    cmd.args([
        "-filter_complex",
        &fc_parts.join(";"),
        "-map",
        "[vout]",
        "-map",
        audio_map,
    ]);
    cmd.args(encoder_args);
    cmd.args([
        "-pix_fmt",
        "yuv420p",
        "-r",
        &TARGET_FPS.to_string(),
        "-c:a",
        "aac",
        "-ar",
        &TARGET_SAMPLE_RATE.to_string(),
        "-ac",
        &TARGET_CHANNELS.to_string(),
        "-b:a",
        "128k",
        "-movflags",
        "+faststart",
    ])
    .arg(out_mp4);

    let output = cmd
        .output()
        .map_err(|e| format!("ffmpeg assemble failed to start: {e}"))?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(format!(
            "ffmpeg assemble final video failed (exit {:?}): {}",
            output.status.code(),
            stderr.trim().chars().take(500).collect::<String>()
        ));
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn assemble_final_video_with_bins(
    clips: &[PathBuf],
    scripts: &[String],
    out_mp4: &Path,
    out_srt: &Path,
    out_ass: &Path,
    bgm_path: Option<&Path>,
    bgm_volume: f64,
    burn_subtitles: bool,
    ffmpeg_bin: &Path,
    primary_encoder_args: &[&str],
) -> Result<AssembleResult, String> {
    if clips.is_empty() {
        return Err("At least one clip is required to assemble the final video".to_string());
    }
    if clips.len() != scripts.len() {
        return Err("clips and scripts must have identical lengths".to_string());
    }
    for p in clips {
        if !p.is_file() {
            return Err(format!("Clip file not found: {}", p.display()));
        }
    }
    if let Some(bgm) = bgm_path {
        if !bgm.is_file() {
            return Err(format!("BGM file not found: {}", bgm.display()));
        }
    }

    for target in [out_mp4, out_srt, out_ass] {
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
    }

    // Probe all clips upfront to build exact timeline & detect whether any clip lacks native audio
    let mut probes: Vec<VideoProbeInfo> = Vec::with_capacity(clips.len());
    let mut clip_durations: Vec<f64> = Vec::with_capacity(clips.len());
    let mut segment_timings: Vec<(f64, f64, String)> = Vec::with_capacity(clips.len());
    let mut cursor = 0.0f64;

    for (clip, script) in clips.iter().zip(scripts.iter()) {
        let info = probe_video_sync(clip)?;
        let dur = (info.duration_sec.max(0.5) * 1000.0).round() / 1000.0;
        let start = (cursor * 1000.0).round() / 1000.0;
        let end = ((cursor + dur) * 1000.0).round() / 1000.0;
        cursor = end;
        clip_durations.push(dur);
        segment_timings.push((start, end, script.clone()));
        probes.push(info);
    }

    let srt_text = format_srt(&segment_timings);
    let ass_text = format_ass(&segment_timings);
    fs::write(out_srt, &srt_text).map_err(|e| e.to_string())?;
    fs::write(out_ass, &ass_text).map_err(|e| e.to_string())?;

    let has_non_empty_captions = segment_timings.iter().any(|(_, _, t)| !t.trim().is_empty());
    let want_subs = burn_subtitles && has_non_empty_captions;
    let mut actual_burned = want_subs;

    let mut last_err = run_assemble_ffmpeg_cmd(
        ffmpeg_bin,
        clips,
        &probes,
        &clip_durations,
        cursor,
        out_mp4,
        out_ass,
        bgm_path,
        bgm_volume,
        want_subs,
        primary_encoder_args,
    );

    if last_err.is_err() && primary_encoder_args != SOFTWARE_H264_ARGS {
        last_err = run_assemble_ffmpeg_cmd(
            ffmpeg_bin,
            clips,
            &probes,
            &clip_durations,
            cursor,
            out_mp4,
            out_ass,
            bgm_path,
            bgm_volume,
            want_subs,
            SOFTWARE_H264_ARGS,
        );
    }

    if last_err.is_err() && want_subs {
        actual_burned = false;
        last_err = run_assemble_ffmpeg_cmd(
            ffmpeg_bin,
            clips,
            &probes,
            &clip_durations,
            cursor,
            out_mp4,
            out_ass,
            bgm_path,
            bgm_volume,
            false,
            SOFTWARE_H264_ARGS,
        );
    }

    last_err?;

    let final_info = probe_video_sync(out_mp4)?;
    Ok(AssembleResult {
        output_mp4: out_mp4.to_string_lossy().to_string(),
        output_srt: out_srt.to_string_lossy().to_string(),
        output_ass: out_ass.to_string_lossy().to_string(),
        width: final_info.width,
        height: final_info.height,
        fps: final_info.fps,
        video_codec: final_info.video_codec,
        audio_codec: final_info.audio_codec,
        audio_sample_rate: final_info.audio_sample_rate,
        audio_channels: final_info.audio_channels,
        has_audio: final_info.has_audio,
        duration_sec: final_info.duration_sec,
        clip_durations,
        bgm_applied: bgm_path.is_some(),
        subtitles_burned: actual_burned,
    })
}

#[allow(clippy::too_many_arguments)]
pub fn assemble_final_video_sync(
    clips: &[PathBuf],
    scripts: &[String],
    out_mp4: &Path,
    out_srt: &Path,
    out_ass: &Path,
    bgm_path: Option<&Path>,
    bgm_volume: f64,
    burn_subtitles: bool,
) -> Result<AssembleResult, String> {
    let ffmpeg = crate::config::find_tool_binary("ffmpeg", None)
        .ok_or_else(|| "ffmpeg is not installed or not on PATH".to_string())?;
    assemble_final_video_with_bins(
        clips,
        scripts,
        out_mp4,
        out_srt,
        out_ass,
        bgm_path,
        bgm_volume,
        burn_subtitles,
        &ffmpeg,
        detect_best_h264_encoder_args(),
    )
}

pub fn crop_edge_watermark_sync(clip_in: &Path, clip_out: &Path) -> Result<PathBuf, String> {
    if !clip_in.is_file() {
        return Err(format!("Input clip not found: {}", clip_in.display()));
    }
    if let Some(parent) = clip_out.parent() {
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let ffmpeg = crate::config::find_tool_binary("ffmpeg", None)
        .ok_or_else(|| "ffmpeg is not installed or not on PATH".to_string())?;
    let info = probe_video_sync(clip_in)?;

    let vf = format!(
        "crop=iw*0.92:ih*0.92:iw*0.04:ih*0.04,scale={TARGET_WIDTH}:{TARGET_HEIGHT}:flags=lanczos,setsar=1,format=yuv420p"
    );

    let tmp = tempfile::Builder::new()
        .prefix("videolab_crop_")
        .tempdir()
        .map_err(|e| e.to_string())?;
    let staged = tmp.path().join("cropped.mp4");

    let mut cmd = std::process::Command::new(ffmpeg);
    cmd.args(["-y", "-hide_banner", "-loglevel", "error", "-i"])
        .arg(clip_in)
        .args(["-vf", &vf]);
    cmd.args(detect_best_h264_encoder_args());
    cmd.args(["-pix_fmt", "yuv420p"]);
    if info.has_audio {
        cmd.args([
            "-c:a",
            "aac",
            "-ar",
            &TARGET_SAMPLE_RATE.to_string(),
            "-ac",
            &TARGET_CHANNELS.to_string(),
            "-b:a",
            "128k",
        ]);
    } else {
        cmd.arg("-an");
    }
    cmd.args(["-movflags", "+faststart"]).arg(&staged);

    let out = cmd
        .output()
        .map_err(|e| format!("ffmpeg crop failed: {e}"))?;
    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr);
        return Err(format!("ffmpeg crop edge watermark failed: {}", stderr.trim()));
    }
    fs::copy(&staged, clip_out).map_err(|e| e.to_string())?;
    Ok(clip_out.to_path_buf())
}

pub fn build_clips_zip_sync(
    clips: &[PathBuf],
    srt_path: &Path,
    zip_out: &Path,
) -> Result<PathBuf, String> {
    if clips.is_empty() {
        return Err("At least one clip is required to build the clips ZIP".to_string());
    }
    if !srt_path.is_file() {
        return Err(format!("SRT file not found: {}", srt_path.display()));
    }
    for c in clips {
        if !c.is_file() {
            return Err(format!("Clip file not found: {}", c.display()));
        }
    }
    if let Some(parent) = zip_out.parent() {
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }

    let file = File::create(zip_out).map_err(|e| e.to_string())?;
    let mut zip = zip::ZipWriter::new(file);
    let options = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);

    let mut buf = Vec::new();
    for (idx, clip_file) in clips.iter().enumerate() {
        let ext = clip_file
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("mp4");
        zip.start_file(format!("shot_{:02}.{ext}", idx + 1), options)
            .map_err(|e| e.to_string())?;
        buf.clear();
        File::open(clip_file)
            .and_then(|mut f| f.read_to_end(&mut buf))
            .map_err(|e| e.to_string())?;
        zip.write_all(&buf).map_err(|e| e.to_string())?;
    }

    zip.start_file("subtitles.srt", options)
        .map_err(|e| e.to_string())?;
    buf.clear();
    File::open(srt_path)
        .and_then(|mut f| f.read_to_end(&mut buf))
        .map_err(|e| e.to_string())?;
    zip.write_all(&buf).map_err(|e| e.to_string())?;
    zip.finish().map_err(|e| e.to_string())?;
    Ok(zip_out.to_path_buf())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pipeline::gflow_runner::GflowRunner;

    #[tokio::test]
    async fn test_single_pass_assembler_preserves_native_clip_audio_and_builds_zip() {
        let tmp = tempfile::tempdir().unwrap();
        let runner = GflowRunner::new(true);

        let f0 = tmp.path().join("f0.png");
        let f1 = tmp.path().join("f1.png");
        let c0 = tmp.path().join("c0.mp4");
        let c1 = tmp.path().join("c1.mp4");

        runner
            .generate_image_i2i("p0", &[], &f0, "p", "default", "nano3", "9:16", "Cảnh 1", "Serum")
            .await
            .unwrap();
        runner
            .generate_image_i2i("p1", &[], &f1, "p", "default", "nano3", "9:16", "Cảnh 2", "Serum")
            .await
            .unwrap();
        runner
            .generate_video_i2v(&f0, "m0", &c0, "p", "default", "omni-1.2", Some(3), "9:16")
            .await
            .unwrap();
        runner
            .generate_video_i2v(&f1, "m1", &c1, "p", "default", "omni-1.2", Some(3), "9:16")
            .await
            .unwrap();

        let out_mp4 = tmp.path().join("final.mp4");
        let out_srt = tmp.path().join("subtitles.srt");
        let out_ass = tmp.path().join("subtitles.ass");

        let res = assemble_final_video_sync(
            &[c0.clone(), c1.clone()],
            &[
                "Câu thoại tiếng Việt cảnh 1".to_string(),
                "Câu thoại tiếng Việt cảnh 2".to_string(),
            ],
            &out_mp4,
            &out_srt,
            &out_ass,
            None,
            0.14,
            true,
        )
        .unwrap();

        assert_eq!(res.width, 1080);
        assert_eq!(res.height, 1920);
        assert!(res.has_audio, "Assembled final.mp4 must carry native stereo audio");
        assert_eq!(res.audio_channels, 2);
        assert!(res.duration_sec >= 5.5);

        let zip_path = tmp.path().join("bundle.zip");
        build_clips_zip_sync(&[c0, c1], &out_srt, &zip_path).unwrap();
        assert!(zip_path.is_file());
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn test_assembler_falls_back_to_software_libx264_and_no_subtitles_when_primary_encoder_or_filter_fails() {
        use std::os::unix::fs::PermissionsExt;

        let tmp = tempfile::tempdir().unwrap();
        let runner = GflowRunner::new(true);
        let f0 = tmp.path().join("f0.png");
        let c0 = tmp.path().join("c0.mp4");
        runner
            .generate_image_i2i("p0", &[], &f0, "p", "default", "nano3", "9:16", "Cảnh 1", "Serum")
            .await
            .unwrap();
        runner
            .generate_video_i2v(&f0, "m0", &c0, "p", "default", "omni-1.2", Some(3), "9:16")
            .await
            .unwrap();

        let real_ffmpeg = which::which("ffmpeg").expect("ffmpeg must be installed");
        let wrapper = tmp.path().join("ffmpeg_no_libass.sh");
        let script = format!(
            "#!/usr/bin/env sh\nfor arg in \"$@\"; do\n  case \"$arg\" in\n    *subtitles=*) echo \"No such filter: 'subtitles'\" >&2; exit 1 ;;\n    h264_fake_hw) echo \"Unknown encoder 'h264_fake_hw'\" >&2; exit 1 ;;\n  esac\ndone\nexec \"{}\" \"$@\"\n",
            real_ffmpeg.display()
        );
        fs::write(&wrapper, script).unwrap();
        let mut perms = fs::metadata(&wrapper).unwrap().permissions();
        perms.set_mode(0o755);
        fs::set_permissions(&wrapper, perms).unwrap();

        let out_mp4 = tmp.path().join("final.mp4");
        let out_srt = tmp.path().join("subtitles.srt");
        let out_ass = tmp.path().join("subtitles.ass");

        let res = assemble_final_video_with_bins(
            &[c0],
            &["Câu thoại test fallback phụ đề".to_string()],
            &out_mp4,
            &out_srt,
            &out_ass,
            None,
            0.14,
            true,
            &wrapper,
            &["-c:v", "h264_fake_hw"],
        )
        .expect("assembler should fall back to libx264 without subtitles filter");

        assert_eq!(res.width, 1080);
        assert_eq!(res.height, 1920);
        assert!(res.has_audio);
        assert_eq!(res.audio_channels, 2);
        assert!(!res.subtitles_burned);
        assert!(out_mp4.is_file());
        assert!(out_srt.is_file());
        assert!(out_ass.is_file());
    }
}

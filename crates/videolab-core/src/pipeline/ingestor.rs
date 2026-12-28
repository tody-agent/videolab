use crate::pipeline::imaging::render_scene_card;
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;
use tokio::process::Command;
use url::Url;

const ALLOWED_TIKTOK_HOSTS: [&str; 5] = [
    "tiktok.com",
    "www.tiktok.com",
    "m.tiktok.com",
    "vt.tiktok.com",
    "vm.tiktok.com",
];

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VideoProbeInfo {
    pub path: String,
    pub width: u32,
    pub height: u32,
    pub duration_sec: f64,
    pub fps: f64,
    pub video_codec: String,
    pub audio_codec: String,
    pub has_audio: bool,
    pub audio_sample_rate: u32,
    pub audio_channels: u32,
    pub size_bytes: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct IngestResult {
    pub source_video_path: String,
    pub origin: String,
    pub source_url: String,
    pub width: u32,
    pub height: u32,
    pub duration_sec: f64,
    pub fps: f64,
    pub video_codec: String,
    pub audio_codec: String,
    pub has_audio: bool,
    pub size_bytes: u64,
    pub probe: VideoProbeInfo,
}

pub fn validate_tiktok_url(raw_url: &str) -> bool {
    let trimmed = raw_url.trim();
    if trimmed.is_empty() {
        return false;
    }
    if trimmed.chars().any(|c| (c as u32) < 32 || (c as u32) == 127) {
        return false;
    }
    // Reject embedded userinfo before Url::parse normalizes anything
    if let Some(after_scheme) = trimmed
        .strip_prefix("https://")
        .or_else(|| trimmed.strip_prefix("http://"))
        .or_else(|| trimmed.strip_prefix("HTTPS://"))
        .or_else(|| trimmed.strip_prefix("HTTP://"))
    {
        let authority = after_scheme.split('/').next().unwrap_or("");
        if authority.contains('@') {
            return false;
        }
    }

    let parsed = match Url::parse(trimmed) {
        Ok(u) => u,
        Err(_) => return false,
    };
    if !matches!(parsed.scheme(), "http" | "https") {
        return false;
    }
    if !parsed.username().is_empty() || parsed.password().is_some() {
        return false;
    }
    let host = parsed
        .host_str()
        .unwrap_or("")
        .trim_end_matches('.')
        .to_ascii_lowercase();
    ALLOWED_TIKTOK_HOSTS.contains(&host.as_str())
}

fn parse_fps(rate_str: Option<&str>) -> f64 {
    let s = match rate_str {
        Some(v) if !v.trim().is_empty() => v.trim(),
        _ => return 0.0,
    };
    if let Some((num_s, den_s)) = s.split_once('/') {
        let num: f64 = num_s.parse().unwrap_or(0.0);
        let den: f64 = den_s.parse().unwrap_or(0.0);
        if den > 0.0 {
            return num / den;
        }
        return 0.0;
    }
    s.parse().unwrap_or(0.0)
}

pub fn probe_video_sync(video_path: &Path) -> Result<VideoProbeInfo, String> {
    if !video_path.is_file() {
        return Err(format!("Video file not found: {}", video_path.display()));
    }
    let ffprobe = which::which("ffprobe")
        .map_err(|_| "ffprobe is not installed or not on PATH".to_string())?;

    let output = std::process::Command::new(ffprobe)
        .args([
            "-v",
            "error",
            "-print_format",
            "json",
            "-show_format",
            "-show_streams",
        ])
        .arg(video_path)
        .output()
        .map_err(|e| format!("ffprobe execution failed: {e}"))?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(format!(
            "ffprobe failed for {}: {}",
            video_path.display(),
            stderr.trim().chars().take(300).collect::<String>()
        ));
    }

    let data: serde_json::Value = serde_json::from_slice(&output.stdout)
        .map_err(|e| format!("Could not parse ffprobe JSON: {e}"))?;

    let streams = data
        .get("streams")
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();
    let fmt = data.get("format");

    let video_stream = streams
        .iter()
        .find(|s| s.get("codec_type").and_then(|v| v.as_str()) == Some("video"))
        .ok_or_else(|| format!("No video stream found in {}", video_path.display()))?;

    let audio_stream = streams
        .iter()
        .find(|s| s.get("codec_type").and_then(|v| v.as_str()) == Some("audio"));

    let mut duration_sec = 0.0f64;
    for cand in [
        fmt.and_then(|f| f.get("duration")).and_then(|v| v.as_str()),
        video_stream.get("duration").and_then(|v| v.as_str()),
    ]
    .into_iter()
    .flatten()
    {
        if let Ok(d) = cand.parse::<f64>() {
            if d.is_finite() && d >= 0.0 {
                duration_sec = d;
                break;
            }
        }
    }

    let fps = parse_fps(
        video_stream
            .get("avg_frame_rate")
            .and_then(|v| v.as_str())
            .or_else(|| video_stream.get("r_frame_rate").and_then(|v| v.as_str())),
    );

    let width = video_stream
        .get("width")
        .and_then(|v| v.as_u64())
        .unwrap_or(0) as u32;
    let height = video_stream
        .get("height")
        .and_then(|v| v.as_u64())
        .unwrap_or(0) as u32;
    let video_codec = video_stream
        .get("codec_name")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();

    let (has_audio, audio_codec, audio_sample_rate, audio_channels) = if let Some(a) = audio_stream {
        let codec = a
            .get("codec_name")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        let sr = a
            .get("sample_rate")
            .and_then(|v| {
                v.as_str()
                    .and_then(|s| s.parse::<u32>().ok())
                    .or_else(|| v.as_u64().map(|n| n as u32))
            })
            .unwrap_or(0);
        let ch = a
            .get("channels")
            .and_then(|v| v.as_u64())
            .unwrap_or(0) as u32;
        (true, codec, sr, ch)
    } else {
        (false, String::new(), 0, 0)
    };

    let size_bytes = fs::metadata(video_path).map(|m| m.len()).unwrap_or(0);

    Ok(VideoProbeInfo {
        path: video_path.to_string_lossy().to_string(),
        width,
        height,
        duration_sec: (duration_sec * 1000.0).round() / 1000.0,
        fps: (fps * 1000.0).round() / 1000.0,
        video_codec,
        audio_codec,
        has_audio,
        audio_sample_rate,
        audio_channels,
        size_bytes,
    })
}

pub async fn probe_video(video_path: PathBuf) -> Result<VideoProbeInfo, String> {
    tokio::task::spawn_blocking(move || probe_video_sync(&video_path))
        .await
        .map_err(|e| format!("probe_video join error: {e}"))?
}

pub fn generate_demo_source_video_sync(out_path: &Path, duration_sec: f64) -> Result<PathBuf, String> {
    let ffmpeg = which::which("ffmpeg")
        .map_err(|_| "ffmpeg is not installed or not on PATH".to_string())?;
    if let Some(parent) = out_path.parent() {
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }

    let total_dur = duration_sec.max(3.0);
    let seg1 = (total_dur * 0.35 * 1000.0).round() / 1000.0;
    let seg2 = (total_dur * 0.325 * 1000.0).round() / 1000.0;
    let seg3 = ((total_dur - seg1 - seg2) * 1000.0).round() / 1000.0;

    let tmp = tempfile::Builder::new()
        .prefix("videolab_demo_src_")
        .tempdir()
        .map_err(|e| e.to_string())?;
    let s1 = tmp.path().join("scene_1.png");
    let s2 = tmp.path().join("scene_2.png");
    let s3 = tmp.path().join("scene_3.png");

    render_scene_card(
        &s1,
        [245, 224, 200],
        [196, 128, 76],
        [255, 246, 234],
        "HOOK",
        "Scene 1",
        [255, 250, 242],
    )?;
    render_scene_card(
        &s2,
        [26, 72, 68],
        [16, 48, 46],
        [64, 134, 122],
        "DEMO",
        "Scene 2",
        [228, 246, 242],
    )?;
    render_scene_card(
        &s3,
        [232, 240, 252],
        [42, 74, 136],
        [255, 255, 255],
        "CTA",
        "Scene 3",
        [240, 246, 255],
    )?;

    // Pleasant soft ambient stereo tone so demo source video always carries real stereo audio
    let audio_expr = "aevalsrc='0.04*sin(2*PI*392*t)*exp(-2.0*mod(t,1.3))+0.03*sin(2*PI*523.25*t)*exp(-2.2*mod(t,1.3))|0.04*sin(2*PI*392*t)*exp(-2.0*mod(t,1.3))+0.03*sin(2*PI*659.25*t)*exp(-2.2*mod(t,1.3))':s=44100";

    let output = std::process::Command::new(ffmpeg)
        .args([
            "-y",
            "-hide_banner",
            "-loglevel",
            "error",
            "-loop",
            "1",
            "-t",
            &format!("{seg1:.3}"),
            "-i",
        ])
        .arg(&s1)
        .args(["-loop", "1", "-t", &format!("{seg2:.3}"), "-i"])
        .arg(&s2)
        .args(["-loop", "1", "-t", &format!("{seg3:.3}"), "-i"])
        .arg(&s3)
        .args(["-f", "lavfi", "-i", audio_expr])
        .args([
            "-filter_complex",
            "[0:v]fps=30,format=yuv420p[v0];[1:v]fps=30,format=yuv420p[v1];[2:v]fps=30,format=yuv420p[v2];[v0][v1][v2]concat=n=3:v=1:a=0[vout]",
            "-map",
            "[vout]",
            "-map",
            "3:a",
            "-c:v",
            "libx264",
            "-preset",
            "veryfast",
            "-crf",
            "23",
            "-pix_fmt",
            "yuv420p",
            "-c:a",
            "aac",
            "-b:a",
            "128k",
            "-t",
            &format!("{total_dur:.3}"),
            "-shortest",
            "-movflags",
            "+faststart",
        ])
        .arg(out_path)
        .output()
        .map_err(|e| format!("ffmpeg demo source failed to run: {e}"))?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(format!(
            "ffmpeg demo source generation failed: {}",
            stderr.trim().chars().take(400).collect::<String>()
        ));
    }
    Ok(out_path.to_path_buf())
}

async fn download_with_ytdlp(
    url: &str,
    out_dir: &Path,
    use_chrome_cookies: bool,
) -> Result<PathBuf, String> {
    let ytdlp = which::which("yt-dlp")
        .map_err(|_| "Chưa cài đặt yt-dlp trên PATH.".to_string())?;

    let template = out_dir.join("source.%(ext)s");
    let mut cmd = Command::new(ytdlp);
    cmd.args([
        "--no-playlist",
        "--no-warnings",
        "--merge-output-format",
        "mp4",
        "-f",
        "bv*[ext=mp4]+ba[ext=m4a]/b[ext=mp4]/b",
        "-o",
    ])
    .arg(&template);

    if use_chrome_cookies {
        cmd.args(["--cookies-from-browser", "chrome"]);
    }
    cmd.args(["--", url]);

    let output = tokio::time::timeout(Duration::from_secs(180), cmd.output())
        .await
        .map_err(|_| "yt-dlp timed out after 180s".to_string())?
        .map_err(|e| format!("yt-dlp failed to execute: {e}"))?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let stdout = String::from_utf8_lossy(&output.stdout);
        let detail = if !stderr.trim().is_empty() {
            stderr.trim()
        } else {
            stdout.trim()
        };
        return Err(format!(
            "yt-dlp download failed (exit {:?}): {}",
            output.status.code(),
            detail.chars().take(400).collect::<String>()
        ));
    }

    let expected = out_dir.join("source.mp4");
    if expected.is_file() {
        return Ok(expected);
    }

    let allowed_exts = ["mp4", "mov", "m4v", "webm", "mkv"];
    let mut candidates: Vec<PathBuf> = fs::read_dir(out_dir)
        .map_err(|e| e.to_string())?
        .filter_map(|e| e.ok().map(|x| x.path()))
        .filter(|p| {
            p.is_file()
                && p.file_stem().and_then(|s| s.to_str()) == Some("source")
                && p.extension()
                    .and_then(|e| e.to_str())
                    .map(|ext| allowed_exts.contains(&ext.to_ascii_lowercase().as_str()))
                    .unwrap_or(false)
        })
        .collect();
    candidates.sort();

    let found = candidates
        .into_iter()
        .next()
        .ok_or_else(|| "yt-dlp exited successfully but no source video file was saved".to_string())?;

    if let Ok(ffmpeg) = which::which("ffmpeg") {
        let remux = Command::new(ffmpeg)
            .args(["-y", "-hide_banner", "-loglevel", "error", "-i"])
            .arg(&found)
            .args(["-c", "copy"])
            .arg(&expected)
            .output()
            .await;
        if let Ok(out) = remux {
            if out.status.success() && expected.is_file() {
                let _ = fs::remove_file(&found);
                return Ok(expected);
            }
        }
    }

    fs::rename(&found, &expected).map_err(|e| e.to_string())?;
    Ok(expected)
}

pub async fn ingest_source(
    out_dir: &Path,
    source_url: Option<&str>,
    uploaded_file: Option<&Path>,
    use_chrome_cookies: bool,
    demo_mode: bool,
) -> Result<IngestResult, String> {
    fs::create_dir_all(out_dir).map_err(|e| e.to_string())?;
    let dest = out_dir.join("source.mp4");
    let cleaned_url = source_url.unwrap_or("").trim().to_string();

    if !cleaned_url.is_empty() && !validate_tiktok_url(&cleaned_url) {
        return Err(format!("Invalid or unsupported TikTok URL: {cleaned_url}"));
    }

    if let Some(src) = uploaded_file {
        if !src.is_file() {
            return Err(format!("Uploaded video file not found: {}", src.display()));
        }
        let src_canon = fs::canonicalize(src).unwrap_or_else(|_| src.to_path_buf());
        let dest_canon = fs::canonicalize(&dest).unwrap_or_else(|_| dest.clone());
        if src_canon != dest_canon {
            fs::copy(src, &dest).map_err(|e| e.to_string())?;
        }
        let info = probe_video(dest.clone()).await?;
        return Ok(build_ingest_result(&dest, "upload", &cleaned_url, info));
    }

    if demo_mode {
        let dest_clone = dest.clone();
        tokio::task::spawn_blocking(move || generate_demo_source_video_sync(&dest_clone, 4.0))
            .await
            .map_err(|e| e.to_string())??;
        let info = probe_video(dest.clone()).await?;
        return Ok(build_ingest_result(&dest, "demo", &cleaned_url, info));
    }

    if cleaned_url.is_empty() {
        return Err("Provide either a valid TikTok source_url or an uploaded_file".to_string());
    }

    let downloaded = match download_with_ytdlp(&cleaned_url, out_dir, false).await {
        Ok(p) => p,
        Err(e) => {
            if !use_chrome_cookies {
                return Err(e);
            }
            download_with_ytdlp(&cleaned_url, out_dir, true).await?
        }
    };

    let info = probe_video(downloaded.clone()).await?;
    Ok(build_ingest_result(&downloaded, "tiktok_url", &cleaned_url, info))
}

fn build_ingest_result(dest: &Path, origin: &str, source_url: &str, info: VideoProbeInfo) -> IngestResult {
    IngestResult {
        source_video_path: dest.to_string_lossy().to_string(),
        origin: origin.to_string(),
        source_url: source_url.to_string(),
        width: info.width,
        height: info.height,
        duration_sec: info.duration_sec,
        fps: info.fps,
        video_codec: info.video_codec.clone(),
        audio_codec: info.audio_codec.clone(),
        has_audio: info.has_audio,
        size_bytes: info.size_bytes,
        probe: info,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_validate_tiktok_url_allowlist_and_security() {
        assert!(validate_tiktok_url("https://www.tiktok.com/@shop/video/123456"));
        assert!(validate_tiktok_url("https://vt.tiktok.com/ZSN12345/"));
        assert!(!validate_tiktok_url("https://evil.com/@www.tiktok.com/video/1"));
        assert!(!validate_tiktok_url("https://user:pass@www.tiktok.com/video/1"));
        assert!(!validate_tiktok_url("file:///etc/passwd"));
        assert!(!validate_tiktok_url("javascript:alert(1)"));
    }

    #[tokio::test]
    async fn test_demo_ingest_generates_1080x1920_mp4_with_stereo_audio() {
        let tmp = tempfile::tempdir().unwrap();
        let res = ingest_source(
            tmp.path(),
            Some("https://www.tiktok.com/@demo/video/1"),
            None,
            false,
            true,
        )
        .await
        .unwrap();
        assert_eq!(res.width, 1080);
        assert_eq!(res.height, 1920);
        assert!(res.has_audio, "Demo source video must include audio stream");
        assert!(res.duration_sec >= 3.8);
    }
}

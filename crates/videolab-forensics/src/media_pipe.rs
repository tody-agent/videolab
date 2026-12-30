use std::fs;
use std::io::{self, BufReader, Read};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdout, Command, ExitStatus, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use serde_json::Value;

pub const MAX_ANALYSIS_SEC: f64 = 180.0;
pub const MAX_STREAM_WIDTH: u32 = 320;
pub const MAX_STREAM_HEIGHT: u32 = 640;
pub const MAX_STREAM_FPS: f64 = 12.0;
pub const AUDIO_SAMPLE_RATE: u32 = 22_050;

const MAX_FFPROBE_STDOUT_BYTES: usize = 1024 * 1024;
const MAX_STDERR_BYTES: usize = 64 * 1024;
const MAX_STREAM_FRAMES: usize = (MAX_ANALYSIS_SEC * MAX_STREAM_FPS) as usize;
const MAX_AUDIO_PCM_BYTES: usize = (MAX_ANALYSIS_SEC as usize) * (AUDIO_SAMPLE_RATE as usize) * 4;
const CLIP_RMS_MAX_SEC: f64 = 30.0;
const DEFAULT_PROBE_TIMEOUT: Duration = Duration::from_secs(15);
const READ_CHUNK_BYTES: usize = 16 * 1024;

const FORBIDDEN_PROTOCOL_PREFIXES: &[&str] = &[
    "concat:", "subfile:", "file:", "pipe:", "data:", "http:", "https:",
];

#[derive(Debug, Clone, PartialEq)]
pub struct MediaProbe {
    pub duration_sec: f64,
    pub width: u32,
    pub height: u32,
    pub fps: f64,
    pub has_audio: bool,
    pub truncated: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct DecodedFrame320 {
    pub index: usize,
    pub timestamp_sec: f64,
    pub width: usize,
    pub height: usize,
    pub rgb: Vec<u8>,
}

struct WatchedChild {
    label: &'static str,
    timeout: Duration,
    child_slot: Arc<Mutex<Option<Child>>>,
    timed_out: Arc<AtomicBool>,
    stdout: Option<ChildStdout>,
    cancel_tx: Option<mpsc::Sender<()>>,
    watchdog: Option<JoinHandle<()>>,
    stderr_thread: Option<JoinHandle<String>>,
    reaped: bool,
}

impl WatchedChild {
    fn spawn(label: &'static str, cmd: &mut Command, timeout: Duration) -> Result<Self, String> {
        if timeout.is_zero() {
            return Err(format!("{label} timeout must be greater than zero"));
        }

        cmd.stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());

        let mut child = cmd
            .spawn()
            .map_err(|e| format!("failed to spawn {label}: {e}"))?;
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| format!("failed to capture stdout for {label}"))?;
        let mut stderr = child
            .stderr
            .take()
            .ok_or_else(|| format!("failed to capture stderr for {label}"))?;

        let stderr_thread = thread::spawn(move || {
            let mut captured = Vec::new();
            let mut scratch = [0u8; 4096];
            loop {
                match stderr.read(&mut scratch) {
                    Ok(0) => break,
                    Ok(n) => {
                        if captured.len() < MAX_STDERR_BYTES {
                            let remaining = MAX_STDERR_BYTES - captured.len();
                            captured.extend_from_slice(&scratch[..n.min(remaining)]);
                        }
                    }
                    Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                    Err(_) => break,
                }
            }
            String::from_utf8_lossy(&captured).trim().to_string()
        });

        let child_slot = Arc::new(Mutex::new(Some(child)));
        let timed_out = Arc::new(AtomicBool::new(false));
        let (cancel_tx, cancel_rx) = mpsc::channel::<()>();

        let wd_slot = Arc::clone(&child_slot);
        let wd_timed_out = Arc::clone(&timed_out);
        let watchdog = thread::spawn(move || {
            if matches!(
                cancel_rx.recv_timeout(timeout),
                Err(mpsc::RecvTimeoutError::Timeout)
            ) {
                wd_timed_out.store(true, Ordering::SeqCst);
                if let Ok(mut guard) = wd_slot.lock() {
                    if let Some(child) = guard.as_mut() {
                        let _ = child.kill();
                    }
                }
            }
        });

        Ok(Self {
            label,
            timeout,
            child_slot,
            timed_out,
            stdout: Some(stdout),
            cancel_tx: Some(cancel_tx),
            watchdog: Some(watchdog),
            stderr_thread: Some(stderr_thread),
            reaped: false,
        })
    }

    fn is_timed_out(&self) -> bool {
        self.timed_out.load(Ordering::SeqCst)
    }

    fn kill_now(&self) {
        if let Ok(mut guard) = self.child_slot.lock() {
            if let Some(child) = guard.as_mut() {
                let _ = child.kill();
            }
        }
    }

    fn timeout_err(&self) -> String {
        format!(
            "{} timed out after {}ms",
            self.label,
            self.timeout.as_millis()
        )
    }

    fn take_stdout(&mut self) -> Result<ChildStdout, String> {
        self.stdout
            .take()
            .ok_or_else(|| format!("stdout already taken for {}", self.label))
    }

    fn cleanup(&mut self, kill: bool) -> Result<(ExitStatus, String), String> {
        self.stdout.take();
        if kill {
            self.kill_now();
        }

        // Keep the watchdog armed until the child has actually exited and stderr has drained,
        // so a process that hits stdout EOF and then hangs cannot bypass the timeout in finish().
        let mut wait_err: Option<String> = None;
        let status = loop {
            let step = (|| -> Result<Option<ExitStatus>, String> {
                let mut guard = self
                    .child_slot
                    .lock()
                    .map_err(|_| format!("child mutex poisoned for {}", self.label))?;
                let child = guard
                    .as_mut()
                    .ok_or_else(|| format!("child process missing for {}", self.label))?;
                let st = child
                    .try_wait()
                    .map_err(|e| format!("failed to poll {}: {e}", self.label))?;
                if st.is_some() {
                    // Remove the reaped Child so the watchdog cannot interact with it further.
                    let _ = guard.take();
                }
                Ok(st)
            })();
            match step {
                Ok(Some(st)) => break Some(st),
                Ok(None) => thread::sleep(Duration::from_millis(10)),
                Err(err) => {
                    wait_err = Some(err);
                    break None;
                }
            }
        };

        let stderr_text = self
            .stderr_thread
            .take()
            .and_then(|h| h.join().ok())
            .unwrap_or_default();

        self.cancel_tx.take();
        if let Some(handle) = self.watchdog.take() {
            let _ = handle.join();
        }
        self.reaped = true;

        match (status, wait_err) {
            (Some(st), _) => Ok((st, stderr_text)),
            (None, Some(err)) => Err(err),
            (None, None) => Err(format!("failed to reap {}", self.label)),
        }
    }

    fn finish(mut self) -> Result<(ExitStatus, String), String> {
        let result = self.cleanup(false)?;
        if self.is_timed_out() {
            return Err(self.timeout_err());
        }
        Ok(result)
    }

    fn abort(mut self) {
        let _ = self.cleanup(true);
    }
}

impl Drop for WatchedChild {
    fn drop(&mut self) {
        if !self.reaped {
            let _ = self.cleanup(true);
        }
    }
}

pub fn validate_local_media_path(path: &Path) -> Result<PathBuf, String> {
    let raw = path
        .to_str()
        .ok_or_else(|| "media path must be valid UTF-8".to_string())?;
    if raw.is_empty() {
        return Err("media path must not be empty".to_string());
    }
    if raw.bytes().any(|b| b < 0x20 || b == 0x7f) {
        return Err("media path must not contain control characters".to_string());
    }
    if raw.contains("://") {
        return Err("media path must not contain a URI scheme".to_string());
    }
    let lower = raw.trim_start().to_ascii_lowercase();
    if FORBIDDEN_PROTOCOL_PREFIXES
        .iter()
        .any(|prefix| lower.starts_with(prefix))
    {
        return Err("media path must not use a forbidden protocol prefix".to_string());
    }

    let meta = fs::symlink_metadata(path)
        .map_err(|e| format!("media path is not accessible: {e}"))?;
    if meta.file_type().is_symlink() {
        return Err("media path must not be a symlink".to_string());
    }
    if !meta.is_file() {
        return Err("media path must be a regular file".to_string());
    }

    let canonical = fs::canonicalize(path)
        .map_err(|e| format!("failed to canonicalize media path: {e}"))?;
    let canon_meta = fs::symlink_metadata(&canonical)
        .map_err(|e| format!("canonical media path is not accessible: {e}"))?;
    if canon_meta.file_type().is_symlink() || !canon_meta.is_file() {
        return Err("canonical media path must be a regular file".to_string());
    }
    let canon_str = canonical
        .to_str()
        .ok_or_else(|| "canonical media path must be valid UTF-8".to_string())?;
    if canon_str.bytes().any(|b| b < 0x20 || b == 0x7f) {
        return Err("canonical media path must not contain control characters".to_string());
    }
    Ok(canonical)
}

fn parse_fps_token(raw: Option<&str>) -> Option<f64> {
    let text = raw?.trim();
    if text.is_empty() || text == "0/0" {
        return None;
    }
    let fps = if let Some((num_s, den_s)) = text.split_once('/') {
        let num: f64 = num_s.trim().parse().ok()?;
        let den: f64 = den_s.trim().parse().ok()?;
        if !den.is_finite() || den <= 0.0 {
            return None;
        }
        num / den
    } else {
        text.parse::<f64>().ok()?
    };
    if fps.is_finite() && fps > 0.0 && fps <= 240.0 {
        Some(fps)
    } else {
        None
    }
}

fn parse_duration_value(val: Option<&Value>) -> Result<f64, String> {
    match val {
        None | Some(Value::Null) => Ok(0.0),
        Some(Value::Number(n)) => {
            let d = n
                .as_f64()
                .ok_or_else(|| "invalid numeric duration from ffprobe".to_string())?;
            if !d.is_finite() || d < 0.0 {
                return Err("non-finite or negative duration from ffprobe".to_string());
            }
            Ok(d)
        }
        Some(Value::String(s)) => {
            let trimmed = s.trim();
            if trimmed.is_empty() || trimmed.eq_ignore_ascii_case("n/a") {
                return Ok(0.0);
            }
            let d = trimmed
                .parse::<f64>()
                .map_err(|_| format!("invalid duration string from ffprobe: {trimmed}"))?;
            if !d.is_finite() || d < 0.0 {
                return Err("non-finite or negative duration from ffprobe".to_string());
            }
            Ok(d)
        }
        Some(_) => Err("unexpected duration type from ffprobe".to_string()),
    }
}

fn parse_ffprobe_json(bytes: &[u8]) -> Result<MediaProbe, String> {
    let root: Value =
        serde_json::from_slice(bytes).map_err(|e| format!("failed to parse ffprobe JSON: {e}"))?;
    let duration_sec = parse_duration_value(root.pointer("/format/duration"))?;

    let streams = root
        .get("streams")
        .and_then(Value::as_array)
        .ok_or_else(|| "ffprobe JSON missing streams array".to_string())?;

    let video_stream = streams
        .iter()
        .find(|s| s.get("codec_type").and_then(Value::as_str) == Some("video"))
        .ok_or_else(|| "no video stream found in media file".to_string())?;

    let width = video_stream
        .get("width")
        .and_then(Value::as_u64)
        .and_then(|v| u32::try_from(v).ok())
        .filter(|&v| v > 0)
        .ok_or_else(|| "video stream missing valid width".to_string())?;
    let height = video_stream
        .get("height")
        .and_then(Value::as_u64)
        .and_then(|v| u32::try_from(v).ok())
        .filter(|&v| v > 0)
        .ok_or_else(|| "video stream missing valid height".to_string())?;

    let fps = parse_fps_token(video_stream.get("avg_frame_rate").and_then(Value::as_str))
        .or_else(|| parse_fps_token(video_stream.get("r_frame_rate").and_then(Value::as_str)))
        .unwrap_or(30.0);

    let has_audio = streams
        .iter()
        .any(|s| s.get("codec_type").and_then(Value::as_str) == Some("audio"));

    Ok(MediaProbe {
        duration_sec,
        width,
        height,
        fps,
        has_audio,
        truncated: duration_sec > MAX_ANALYSIS_SEC,
    })
}

fn compute_stream_dimensions(width: u32, height: u32) -> Result<(u32, u32), String> {
    if width == 0 || height == 0 {
        return Err("video dimensions must be non-zero".to_string());
    }
    let mut target_w = (width.min(MAX_STREAM_WIDTH) / 2 * 2).max(2);
    let scaled_h_f64 = (height as f64) * (target_w as f64) / (width as f64);
    let target_h = if scaled_h_f64 > MAX_STREAM_HEIGHT as f64 {
        let scale = (MAX_STREAM_HEIGHT as f64) / scaled_h_f64;
        target_w = (((target_w as f64) * scale).round() as u32 / 2 * 2).max(2);
        MAX_STREAM_HEIGHT / 2 * 2
    } else {
        ((scaled_h_f64.round() as u32) / 2 * 2).max(2)
    };
    debug_assert!(target_w <= MAX_STREAM_WIDTH && target_h <= MAX_STREAM_HEIGHT);
    Ok((target_w, target_h))
}

fn probe_media_with_timeout(path: &Path, timeout: Duration) -> Result<MediaProbe, String> {
    let canonical = validate_local_media_path(path)?;
    let ffprobe =
        which::which("ffprobe").map_err(|e| format!("ffprobe not found on PATH: {e}"))?;

    let mut cmd = Command::new(ffprobe);
    cmd.args([
        "-v",
        "error",
        "-protocol_whitelist",
        "file,pipe",
        "-show_entries",
        "format=duration:stream=codec_type,width,height,r_frame_rate,avg_frame_rate",
        "-of",
        "json",
    ])
    .arg(&canonical);

    let mut watched = WatchedChild::spawn("ffprobe", &mut cmd, timeout)?;
    let mut stdout = watched.take_stdout()?;
    let mut buf = Vec::new();
    let mut chunk = [0u8; READ_CHUNK_BYTES];
    loop {
        if watched.is_timed_out() {
            let err = watched.timeout_err();
            watched.abort();
            return Err(err);
        }
        match stdout.read(&mut chunk) {
            Ok(0) => break,
            Ok(n) => {
                if buf.len() + n > MAX_FFPROBE_STDOUT_BYTES {
                    watched.abort();
                    return Err("ffprobe output exceeded 1 MiB limit".to_string());
                }
                buf.extend_from_slice(&chunk[..n]);
            }
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => {
                if watched.is_timed_out() {
                    let err = watched.timeout_err();
                    watched.abort();
                    return Err(err);
                }
                watched.abort();
                return Err(format!("failed reading ffprobe stdout: {e}"));
            }
        }
    }
    drop(stdout);

    let (status, stderr) = watched.finish()?;
    if !status.success() {
        return Err(if stderr.is_empty() {
            format!("ffprobe exited with status {status}")
        } else {
            format!("ffprobe failed: {stderr}")
        });
    }

    parse_ffprobe_json(&buf)
}

pub fn probe_media_sync(path: &Path) -> Result<MediaProbe, String> {
    probe_media_with_timeout(path, DEFAULT_PROBE_TIMEOUT)
}

enum ReadFrameOutcome {
    Complete,
    Eof,
    Partial(usize),
}

fn read_frame_or_eof(reader: &mut impl Read, buf: &mut [u8]) -> io::Result<ReadFrameOutcome> {
    let mut offset = 0usize;
    while offset < buf.len() {
        match reader.read(&mut buf[offset..]) {
            Ok(0) => {
                return if offset == 0 {
                    Ok(ReadFrameOutcome::Eof)
                } else {
                    Ok(ReadFrameOutcome::Partial(offset))
                };
            }
            Ok(n) => offset += n,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e),
        }
    }
    Ok(ReadFrameOutcome::Complete)
}

fn compute_max_frames(stream_fps: f64) -> usize {
    if !stream_fps.is_finite() || stream_fps <= 0.0 {
        return 1;
    }
    ((MAX_ANALYSIS_SEC * stream_fps).ceil() as usize).clamp(1, MAX_STREAM_FRAMES)
}

pub fn stream_video_frames_320_sync<F>(
    path: &Path,
    probe: &MediaProbe,
    timeout: Duration,
    mut on_frame: F,
) -> Result<usize, String>
where
    F: FnMut(DecodedFrame320) -> Result<(), String>,
{
    let canonical = validate_local_media_path(path)?;
    let ffmpeg = which::which("ffmpeg").map_err(|e| format!("ffmpeg not found on PATH: {e}"))?;
    let (target_w, target_h) = compute_stream_dimensions(probe.width, probe.height)?;
    let stream_fps = if probe.fps.is_finite() {
        probe.fps.clamp(1.0, MAX_STREAM_FPS)
    } else {
        MAX_STREAM_FPS
    };
    let max_frames = compute_max_frames(stream_fps);
    let frame_len = (target_w as usize)
        .checked_mul(target_h as usize)
        .and_then(|px| px.checked_mul(3))
        .ok_or_else(|| "frame buffer size overflow".to_string())?;

    let vf = format!("fps={stream_fps:.3},scale={target_w}:{target_h}:flags=bilinear");
    let t_arg = format!("{MAX_ANALYSIS_SEC:.0}");
    let mut cmd = Command::new(ffmpeg);
    cmd.args([
        "-nostdin",
        "-hide_banner",
        "-loglevel",
        "error",
        "-protocol_whitelist",
        "file,pipe",
        "-t",
        &t_arg,
        "-i",
    ])
    .arg(&canonical)
    .args([
        "-an", "-vf", &vf, "-pix_fmt", "rgb24", "-f", "rawvideo", "pipe:1",
    ]);

    let mut watched = WatchedChild::spawn("ffmpeg video stream", &mut cmd, timeout)?;
    let stdout = watched.take_stdout()?;
    let mut reader = BufReader::with_capacity(frame_len.min(64 * 1024), stdout);
    let mut frame_buf = vec![0u8; frame_len];
    let mut frame_index = 0usize;
    let mut hit_frame_cap = false;

    loop {
        if watched.is_timed_out() {
            let err = watched.timeout_err();
            watched.abort();
            return Err(err);
        }
        if frame_index >= max_frames {
            hit_frame_cap = true;
            break;
        }
        match read_frame_or_eof(&mut reader, &mut frame_buf) {
            Ok(ReadFrameOutcome::Complete) => {}
            Ok(ReadFrameOutcome::Eof) => break,
            Ok(ReadFrameOutcome::Partial(n)) => {
                if watched.is_timed_out() {
                    let err = watched.timeout_err();
                    watched.abort();
                    return Err(err);
                }
                watched.abort();
                return Err(format!(
                    "truncated raw video frame from ffmpeg ({n}/{frame_len} bytes)"
                ));
            }
            Err(e) => {
                if watched.is_timed_out() {
                    let err = watched.timeout_err();
                    watched.abort();
                    return Err(err);
                }
                watched.abort();
                return Err(format!("failed reading ffmpeg video stream: {e}"));
            }
        }

        let frame = DecodedFrame320 {
            index: frame_index,
            timestamp_sec: (frame_index as f64) / stream_fps,
            width: target_w as usize,
            height: target_h as usize,
            rgb: frame_buf.clone(),
        };
        if let Err(err) = on_frame(frame) {
            watched.abort();
            return Err(err);
        }
        frame_index += 1;
    }

    drop(reader);
    if hit_frame_cap {
        if watched.is_timed_out() {
            let err = watched.timeout_err();
            watched.abort();
            return Err(err);
        }
        watched.abort();
        return Ok(frame_index);
    }

    let (status, stderr) = watched.finish()?;
    if !status.success() {
        return Err(if stderr.is_empty() {
            format!("ffmpeg video stream exited with status {status}")
        } else {
            format!("ffmpeg video stream failed: {stderr}")
        });
    }

    Ok(frame_index)
}

fn decode_audio_mono_22k_capped_sync(
    path: &Path,
    max_sec: f64,
    timeout: Duration,
) -> Result<Vec<f32>, String> {
    let canonical = validate_local_media_path(path)?;
    let ffmpeg = which::which("ffmpeg").map_err(|e| format!("ffmpeg not found on PATH: {e}"))?;

    let clamped_sec = max_sec.clamp(1.0, MAX_ANALYSIS_SEC);
    let max_bytes = ((clamped_sec.ceil() as usize) * (AUDIO_SAMPLE_RATE as usize) * 4)
        .min(MAX_AUDIO_PCM_BYTES);
    let t_arg = format!("{clamped_sec:.0}");
    let ar_arg = AUDIO_SAMPLE_RATE.to_string();

    let mut cmd = Command::new(ffmpeg);
    cmd.args([
        "-nostdin",
        "-hide_banner",
        "-loglevel",
        "error",
        "-protocol_whitelist",
        "file,pipe",
        "-t",
        &t_arg,
        "-i",
    ])
    .arg(&canonical)
    .args(["-vn", "-ac", "1", "-ar", &ar_arg, "-f", "f32le", "pipe:1"]);

    let mut watched = WatchedChild::spawn("ffmpeg audio decode", &mut cmd, timeout)?;
    let mut stdout = watched.take_stdout()?;
    let mut buf = Vec::new();
    let mut chunk = [0u8; READ_CHUNK_BYTES];
    let mut hit_cap = false;

    loop {
        if watched.is_timed_out() {
            let err = watched.timeout_err();
            watched.abort();
            return Err(err);
        }
        let remaining = max_bytes.saturating_sub(buf.len());
        if remaining == 0 {
            hit_cap = true;
            break;
        }
        let read_len = chunk.len().min(remaining);
        match stdout.read(&mut chunk[..read_len]) {
            Ok(0) => break,
            Ok(n) => buf.extend_from_slice(&chunk[..n]),
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => {
                if watched.is_timed_out() {
                    let err = watched.timeout_err();
                    watched.abort();
                    return Err(err);
                }
                watched.abort();
                return Err(format!("failed reading ffmpeg audio stream: {e}"));
            }
        }
    }

    drop(stdout);
    if hit_cap {
        if watched.is_timed_out() {
            let err = watched.timeout_err();
            watched.abort();
            return Err(err);
        }
        watched.abort();
    } else {
        let (status, stderr) = watched.finish()?;
        if !status.success() {
            return Err(if stderr.is_empty() {
                format!("ffmpeg audio decode exited with status {status}")
            } else {
                format!("ffmpeg audio decode failed: {stderr}")
            });
        }
    }

    let samples = buf
        .as_chunks::<4>()
        .0
        .iter()
        .map(|&b| f32::from_le_bytes(b))
        .collect();
    Ok(samples)
}

pub fn decode_audio_mono_22k_sync(
    path: &Path,
    probe: &MediaProbe,
    timeout: Duration,
) -> Result<Vec<f32>, String> {
    if !probe.has_audio {
        return Ok(Vec::new());
    }
    decode_audio_mono_22k_capped_sync(path, MAX_ANALYSIS_SEC, timeout)
}

pub fn measure_clip_rms_dbfs_sync(path: &Path, timeout: Duration) -> Result<Option<f64>, String> {
    if timeout.is_zero() {
        return Err("measure_clip_rms_dbfs timeout must be greater than zero".to_string());
    }
    let start = std::time::Instant::now();
    let probe = probe_media_with_timeout(path, DEFAULT_PROBE_TIMEOUT.min(timeout))?;
    if !probe.has_audio {
        return Ok(None);
    }
    let remaining = timeout.saturating_sub(start.elapsed());
    if remaining.is_zero() {
        return Err(format!(
            "measure_clip_rms_dbfs timed out after {}ms",
            timeout.as_millis()
        ));
    }
    let samples = decode_audio_mono_22k_capped_sync(path, CLIP_RMS_MAX_SEC, remaining)?;
    if samples.is_empty() {
        return Ok(None);
    }
    let sum_sq: f64 = samples
        .iter()
        .map(|&s| {
            let v = if s.is_finite() { s as f64 } else { 0.0 };
            v * v
        })
        .sum();
    let rms = (sum_sq / samples.len() as f64).sqrt();
    let dbfs = (20.0 * rms.max(1e-6).log10()).clamp(-120.0, 0.0);
    Ok(Some(dbfs))
}

#[cfg(test)]
mod tests {
    use std::process::Command;

    use super::*;

    fn gen_silent_color_mp4(path: &Path, color: &str, width: u32, height: u32, duration_sec: f64) {
        let ffmpeg = which::which("ffmpeg").expect("ffmpeg must be installed for tests");
        let status = Command::new(ffmpeg)
            .args([
                "-y",
                "-nostdin",
                "-hide_banner",
                "-loglevel",
                "error",
                "-f",
                "lavfi",
                "-i",
                &format!("color=c={color}:s={width}x{height}:d={duration_sec}:r=24"),
                "-c:v",
                "libx264",
                "-pix_fmt",
                "yuv420p",
                "-an",
            ])
            .arg(path)
            .status()
            .expect("failed to execute ffmpeg");
        assert!(status.success(), "ffmpeg color fixture generation failed");
    }

    fn gen_tone_mp4(path: &Path, freq_hz: u32, volume: f64, duration_sec: f64) {
        let ffmpeg = which::which("ffmpeg").expect("ffmpeg must be installed for tests");
        let status = Command::new(ffmpeg)
            .args([
                "-y",
                "-nostdin",
                "-hide_banner",
                "-loglevel",
                "error",
                "-f",
                "lavfi",
                "-i",
                &format!("color=c=black:s=160x120:d={duration_sec}:r=12"),
                "-f",
                "lavfi",
                "-i",
                &format!("sine=frequency={freq_hz}:duration={duration_sec}"),
                "-filter:a",
                &format!("volume={}", volume * 8.0),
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
            .expect("failed to execute ffmpeg");
        assert!(status.success(), "ffmpeg tone fixture generation failed");
    }

    #[test]
    fn test_validate_local_media_path_rejects_symlinks_and_protocols() {
        let tmp = tempfile::tempdir().unwrap();
        let real = tmp.path().join("real.mp4");
        std::fs::write(&real, b"data").unwrap();
        assert!(validate_local_media_path(&real).is_ok());

        assert!(validate_local_media_path(Path::new("")).is_err());
        assert!(validate_local_media_path(Path::new("https://evil.example/v.mp4")).is_err());
        assert!(validate_local_media_path(Path::new("http://evil.example/v.mp4")).is_err());
        assert!(validate_local_media_path(Path::new("concat:a.mp4|b.mp4")).is_err());
        assert!(validate_local_media_path(Path::new("CONCAT:a.mp4|b.mp4")).is_err());
        assert!(validate_local_media_path(Path::new("subfile::a.mp4")).is_err());
        assert!(validate_local_media_path(Path::new("file:/etc/passwd")).is_err());
        assert!(validate_local_media_path(Path::new("pipe:0")).is_err());
        assert!(validate_local_media_path(Path::new("data:video/mp4;base64,AA==")).is_err());
        assert!(validate_local_media_path(Path::new("bad\npath.mp4")).is_err());
        assert!(validate_local_media_path(Path::new("bad\x7fpath.mp4")).is_err());
        assert!(validate_local_media_path(&tmp.path().join("missing.mp4")).is_err());
        assert!(validate_local_media_path(tmp.path()).is_err());

        #[cfg(unix)]
        {
            let link = tmp.path().join("link.mp4");
            std::os::unix::fs::symlink(&real, &link).unwrap();
            assert!(validate_local_media_path(&link).is_err());
        }
    }

    #[test]
    fn test_probe_and_stream_video_without_audio() {
        let tmp = tempfile::tempdir().unwrap();
        let mp4 = tmp.path().join("silent.mp4");
        gen_silent_color_mp4(&mp4, "red", 180, 320, 1.5);
        let probe = probe_media_sync(&mp4).unwrap();
        assert!(!probe.has_audio);
        assert!(!probe.truncated);
        assert!(probe.duration_sec > 1.2 && probe.duration_sec < 1.8);

        let mut count = 0usize;
        let mut dims = (0usize, 0usize);
        let streamed = stream_video_frames_320_sync(&mp4, &probe, Duration::from_secs(10), |f| {
            count += 1;
            dims = (f.width, f.height);
            assert_eq!(f.rgb.len(), f.width * f.height * 3);
            Ok(())
        })
        .unwrap();
        assert_eq!(streamed, count);
        assert!(count >= 10 && dims.0 == 180 && dims.1.is_multiple_of(2));

        let pcm = decode_audio_mono_22k_sync(&mp4, &probe, Duration::from_secs(10)).unwrap();
        assert!(pcm.is_empty());
        assert!(measure_clip_rms_dbfs_sync(&mp4, Duration::from_secs(10))
            .unwrap()
            .is_none());
    }

    #[test]
    fn test_stream_truncates_and_measures_clip_rms_dbfs() {
        let tmp = tempfile::tempdir().unwrap();
        let loud = tmp.path().join("loud.mp4");
        let mute = tmp.path().join("mute.mp4");
        gen_tone_mp4(&loud, 440, 0.5, 1.2);
        gen_tone_mp4(&mute, 440, 0.0, 1.2);

        let loud_probe = probe_media_sync(&loud).unwrap();
        assert!(loud_probe.has_audio);
        let pcm = decode_audio_mono_22k_sync(&loud, &loud_probe, Duration::from_secs(10)).unwrap();
        assert!(
            pcm.len() > (AUDIO_SAMPLE_RATE as usize) / 2,
            "expected non-trivial decoded PCM, got {} samples",
            pcm.len()
        );

        let loud_db = measure_clip_rms_dbfs_sync(&loud, Duration::from_secs(10))
            .unwrap()
            .unwrap();
        let mute_db = measure_clip_rms_dbfs_sync(&mute, Duration::from_secs(10))
            .unwrap()
            .unwrap();
        assert!(
            loud_db > -20.0,
            "expected loud tone > -20 dBFS, got {loud_db}"
        );
        assert!(
            mute_db < -60.0,
            "expected mute tone < -60 dBFS, got {mute_db}"
        );
    }

    #[test]
    fn test_probe_json_truncation_and_even_dimensions() {
        let long_json = br#"{
            "format": { "duration": "245.5" },
            "streams": [
                {
                    "codec_type": "video",
                    "width": 1080,
                    "height": 1920,
                    "r_frame_rate": "30000/1001",
                    "avg_frame_rate": "30/1"
                },
                { "codec_type": "audio" }
            ]
        }"#;
        let probe = parse_ffprobe_json(long_json).unwrap();
        assert!((probe.duration_sec - 245.5).abs() < 1e-6);
        assert!(probe.truncated);
        assert!(probe.has_audio);
        assert_eq!(probe.width, 1080);
        assert_eq!(probe.height, 1920);
        assert!((probe.fps - 30.0).abs() < 1e-6);

        assert_eq!(compute_stream_dimensions(1080, 1920).unwrap(), (320, 568));
        assert_eq!(compute_stream_dimensions(181, 321).unwrap(), (180, 318));
        assert_eq!(compute_stream_dimensions(1, 1).unwrap(), (2, 2));
        for (w, h) in [(1, 65_536), (320, 1_000), (65_536, 1), (1, u32::MAX)] {
            let (tw, th) = compute_stream_dimensions(w, h).unwrap();
            assert!(
                (2..=MAX_STREAM_WIDTH).contains(&tw) && (2..=MAX_STREAM_HEIGHT).contains(&th),
                "dimensions out of bounds for {w}x{h}: ({tw}, {th})"
            );
            assert!(
                tw.is_multiple_of(2) && th.is_multiple_of(2),
                "dimensions must be even for {w}x{h}: ({tw}, {th})"
            );
        }
        assert_eq!(compute_stream_dimensions(1, 65_536).unwrap(), (2, 640));
        assert!(compute_stream_dimensions(0, 100).is_err());
    }

    #[test]
    fn test_models_default_schema_version_and_snake_case() {
        let json = r#"{
            "duration_sec": 1.0,
            "width": 320,
            "height": 568,
            "fps": 12.0,
            "has_audio": false,
            "truncated": false,
            "shots": [],
            "avg_shot_sec": 1.0,
            "transition_counts": {},
            "production_guess": {
                "kind": "code_graphic",
                "confidence": 0.9,
                "evidence_vi": []
            },
            "audio": null,
            "candidate_frames": [],
            "analysis_ms": 12,
            "warnings": []
        }"#;
        let report: crate::models::VideoForensicsReport = serde_json::from_str(json).unwrap();
        assert_eq!(report.schema_version, 1);
        assert_eq!(
            report.production_guess.kind,
            crate::models::ProductionKind::CodeGraphic
        );
    }

    #[test]
    fn test_compute_max_frames_enforces_2160_cap() {
        assert_eq!(MAX_STREAM_FRAMES, 2_160);
        assert_eq!(compute_max_frames(12.0), 2_160);
        assert_eq!(compute_max_frames(24.0), 2_160);
        assert_eq!(compute_max_frames(1.0), 180);
        assert_eq!(compute_max_frames(0.0), 1);
        assert_eq!(compute_max_frames(f64::NAN), 1);
        assert_eq!(compute_max_frames(f64::INFINITY), 1);
        assert!(compute_max_frames(11.99) <= 2_160);
    }

    #[cfg(unix)]
    #[test]
    fn test_watched_child_finish_kills_process_hanging_after_stdout_eof() {
        // Close stdout immediately (simulating EOF), keep stderr open via exec, and sleep past timeout.
        let mut cmd = Command::new("sh");
        cmd.args(["-c", "exec 1>&-; exec sleep 10"]);
        let mut watched =
            WatchedChild::spawn("sh-hang", &mut cmd, Duration::from_millis(150)).unwrap();
        let mut stdout = watched.take_stdout().unwrap();
        let mut out = Vec::new();
        stdout.read_to_end(&mut out).unwrap();
        assert!(out.is_empty());
        drop(stdout);

        let start = std::time::Instant::now();
        let res = watched.finish();
        let elapsed = start.elapsed();

        let err = res.expect_err("expected finish() to time out and kill hanging child");
        assert!(
            err.contains("timed out"),
            "expected timeout error message, got: {err}"
        );
        assert!(
            elapsed < Duration::from_secs(2),
            "finish() blocked past timeout: {elapsed:?}"
        );
    }
}

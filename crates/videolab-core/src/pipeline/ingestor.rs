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

use regex::Regex;
use std::io::{Read, Seek, SeekFrom};
use std::sync::OnceLock;

#[derive(Debug, Clone)]
pub enum ProbeError {
    InvalidMedia(String),
    ToolUnavailable(String),
}

impl std::fmt::Display for ProbeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ProbeError::InvalidMedia(msg) | ProbeError::ToolUnavailable(msg) => write!(f, "{msg}"),
        }
    }
}

impl std::error::Error for ProbeError {}

fn probe_with_ffprobe(ffprobe: &Path, video_path: &Path) -> Result<Option<VideoProbeInfo>, ProbeError> {
    let output = match std::process::Command::new(ffprobe)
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
    {
        Ok(out) => out,
        Err(_) => return Ok(None),
    };

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(ProbeError::InvalidMedia(format!(
            "ffprobe failed for {}: {}",
            video_path.display(),
            stderr.trim().chars().take(300).collect::<String>()
        )));
    }

    let data: serde_json::Value = serde_json::from_slice(&output.stdout)
        .map_err(|e| ProbeError::InvalidMedia(format!("Could not parse ffprobe JSON: {e}")))?;

    let streams = data
        .get("streams")
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();
    let fmt = data.get("format");

    let video_stream = streams
        .iter()
        .find(|s| s.get("codec_type").and_then(|v| v.as_str()) == Some("video"))
        .ok_or_else(|| {
            ProbeError::InvalidMedia(format!("No video stream found in {}", video_path.display()))
        })?;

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

    Ok(Some(VideoProbeInfo {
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
    }))
}

fn probe_with_ffmpeg(ffmpeg: &Path, video_path: &Path) -> Result<Option<VideoProbeInfo>, ProbeError> {
    let output = match std::process::Command::new(ffmpeg)
        .args(["-hide_banner", "-i"])
        .arg(video_path)
        .output()
    {
        Ok(out) => out,
        Err(_) => return Ok(None),
    };

    let text = format!(
        "{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );

    static DUR_RE: OnceLock<Regex> = OnceLock::new();
    static VIDEO_RE: OnceLock<Regex> = OnceLock::new();
    static DIM_RE: OnceLock<Regex> = OnceLock::new();
    static FPS_RE: OnceLock<Regex> = OnceLock::new();
    static AUDIO_RE: OnceLock<Regex> = OnceLock::new();
    static SR_RE: OnceLock<Regex> = OnceLock::new();
    static CH_RE: OnceLock<Regex> = OnceLock::new();

    let dur_re = DUR_RE.get_or_init(|| Regex::new(r"Duration:\s*(\d+):(\d+):(\d+(?:\.\d+)?)").unwrap());
    let video_re = VIDEO_RE.get_or_init(|| Regex::new(r"Stream\s+#\d+:\d+[^:\n]*:\s*Video:\s*([a-zA-Z0-9_]+)(.*)").unwrap());
    let dim_re = DIM_RE.get_or_init(|| Regex::new(r"\b(\d{2,5})x(\d{2,5})\b").unwrap());
    let fps_re = FPS_RE.get_or_init(|| Regex::new(r"([0-9]+(?:\.[0-9]+)?)\s*(?:fps|tbr)").unwrap());
    let audio_re = AUDIO_RE.get_or_init(|| Regex::new(r"Stream\s+#\d+:\d+[^:\n]*:\s*Audio:\s*([a-zA-Z0-9_]+)(.*)").unwrap());
    let sr_re = SR_RE.get_or_init(|| Regex::new(r"(\d+)\s*Hz").unwrap());
    let ch_re = CH_RE.get_or_init(|| Regex::new(r"\b(\d+)\s*channels\b").unwrap());

    let Some(v_cap) = video_re.captures(&text) else {
        let preview: String = text.trim().chars().take(300).collect();
        return Err(ProbeError::InvalidMedia(format!(
            "No video stream found in {}: {}",
            video_path.display(),
            preview
        )));
    };

    let video_codec = v_cap.get(1).map(|m| m.as_str()).unwrap_or("").to_string();
    let video_rest = v_cap.get(2).map(|m| m.as_str()).unwrap_or("");
    let (width, height) = dim_re
        .captures(video_rest)
        .map(|c| {
            (
                c.get(1).and_then(|m| m.as_str().parse::<u32>().ok()).unwrap_or(0),
                c.get(2).and_then(|m| m.as_str().parse::<u32>().ok()).unwrap_or(0),
            )
        })
        .unwrap_or((0, 0));
    let fps = fps_re
        .captures(video_rest)
        .and_then(|c| c.get(1))
        .and_then(|m| m.as_str().parse::<f64>().ok())
        .unwrap_or(0.0);

    let duration_sec = dur_re
        .captures(&text)
        .map(|c| {
            let h: f64 = c.get(1).and_then(|m| m.as_str().parse().ok()).unwrap_or(0.0);
            let m: f64 = c.get(2).and_then(|m| m.as_str().parse().ok()).unwrap_or(0.0);
            let s: f64 = c.get(3).and_then(|m| m.as_str().parse().ok()).unwrap_or(0.0);
            h * 3600.0 + m * 60.0 + s
        })
        .unwrap_or(0.0);

    let (has_audio, audio_codec, audio_sample_rate, audio_channels) = if let Some(a_cap) = audio_re.captures(&text) {
        let codec = a_cap.get(1).map(|m| m.as_str()).unwrap_or("").to_string();
        let rest = a_cap.get(2).map(|m| m.as_str()).unwrap_or("");
        let sr = sr_re
            .captures(rest)
            .and_then(|c| c.get(1))
            .and_then(|m| m.as_str().parse::<u32>().ok())
            .unwrap_or(0);
        let ch = if rest.contains("stereo") {
            2
        } else if rest.contains("mono") {
            1
        } else if rest.contains("5.1") {
            6
        } else if let Some(cc) = ch_re.captures(rest) {
            cc.get(1).and_then(|m| m.as_str().parse::<u32>().ok()).unwrap_or(0)
        } else {
            0
        };
        (true, codec, sr, ch)
    } else {
        (false, String::new(), 0, 0)
    };

    let size_bytes = fs::metadata(video_path).map(|m| m.len()).unwrap_or(0);

    Ok(Some(VideoProbeInfo {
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
    }))
}

fn read_be_u16(bytes: &[u8], off: usize) -> Option<u16> {
    let slice = bytes.get(off..off.checked_add(2)?)?;
    Some(u16::from_be_bytes([slice[0], slice[1]]))
}

fn read_be_u32(bytes: &[u8], off: usize) -> Option<u32> {
    let slice = bytes.get(off..off.checked_add(4)?)?;
    Some(u32::from_be_bytes([slice[0], slice[1], slice[2], slice[3]]))
}

fn read_be_u64(bytes: &[u8], off: usize) -> Option<u64> {
    let slice = bytes.get(off..off.checked_add(8)?)?;
    Some(u64::from_be_bytes([
        slice[0], slice[1], slice[2], slice[3], slice[4], slice[5], slice[6], slice[7],
    ]))
}

fn read_bmff_box_header(file: &mut fs::File, offset: u64, end: u64) -> Option<([u8; 4], u64, u64)> {
    if offset.checked_add(8)? > end {
        return None;
    }
    file.seek(SeekFrom::Start(offset)).ok()?;
    let mut hdr = [0u8; 8];
    file.read_exact(&mut hdr).ok()?;
    let size32 = u32::from_be_bytes([hdr[0], hdr[1], hdr[2], hdr[3]]) as u64;
    let box_type = [hdr[4], hdr[5], hdr[6], hdr[7]];
    let (header_size, box_size) = if size32 == 1 {
        if offset.checked_add(16)? > end {
            return None;
        }
        let mut ext = [0u8; 8];
        file.read_exact(&mut ext).ok()?;
        let sz = u64::from_be_bytes(ext);
        if sz < 16 {
            return None;
        }
        (16u64, sz)
    } else if size32 == 0 {
        (8u64, end.checked_sub(offset)?)
    } else {
        if size32 < 8 {
            return None;
        }
        (8u64, size32)
    };
    let box_end = offset.checked_add(box_size)?;
    if box_end > end || box_size < header_size {
        return None;
    }
    Some((box_type, offset + header_size, box_end))
}

fn map_video_fourcc(fourcc: &[u8]) -> String {
    match fourcc {
        b"avc1" | b"avc3" => "h264".to_string(),
        b"hvc1" | b"hev1" => "hevc".to_string(),
        b"vp09" => "vp9".to_string(),
        b"vp08" => "vp8".to_string(),
        b"av01" => "av1".to_string(),
        b"mp4v" => "mpeg4".to_string(),
        _ => String::from_utf8_lossy(fourcc).trim().to_ascii_lowercase(),
    }
}

fn map_audio_fourcc(fourcc: &[u8]) -> String {
    match fourcc {
        b"mp4a" => "aac".to_string(),
        b"Opus" | b"opus" => "opus".to_string(),
        b"ac-3" => "ac3".to_string(),
        b"ec-3" => "eac3".to_string(),
        b"fLaC" => "flac".to_string(),
        _ => String::from_utf8_lossy(fourcc).trim().to_ascii_lowercase(),
    }
}

#[derive(Default)]
struct BmffMeta {
    saw_ftyp: bool,
    saw_moov: bool,
    duration_sec: f64,
    has_video: bool,
    width: u32,
    height: u32,
    video_codec: String,
    has_audio: bool,
    audio_codec: String,
    audio_sample_rate: u32,
    audio_channels: u32,
}

fn parse_bmff_box_slice<'a>(
    bytes: &'a [u8],
    start: usize,
    end: usize,
    mut f: impl FnMut([u8; 4], &'a [u8]),
) {
    let mut off = start;
    let mut guard = 0usize;
    while off + 8 <= end && guard < 4096 {
        guard += 1;
        let Some(size32) = read_be_u32(bytes, off).map(|v| v as usize) else {
            break;
        };
        let btype = [bytes[off + 4], bytes[off + 5], bytes[off + 6], bytes[off + 7]];
        let (hdr_len, box_len) = if size32 == 1 {
            let Some(sz64) = read_be_u64(bytes, off + 8) else {
                break;
            };
            let Ok(sz) = usize::try_from(sz64) else {
                break;
            };
            if sz < 16 {
                break;
            }
            (16usize, sz)
        } else if size32 == 0 {
            (8usize, end - off)
        } else {
            if size32 < 8 {
                break;
            }
            (8usize, size32)
        };
        let Some(box_end) = off.checked_add(box_len) else {
            break;
        };
        if box_end > end || box_len < hdr_len {
            break;
        }
        f(btype, &bytes[off + hdr_len..box_end]);
        off = box_end;
    }
}

fn parse_trak_bytes(trak: &[u8], meta: &mut BmffMeta) {
    let mut tkhd_w = 0u32;
    let mut tkhd_h = 0u32;
    let mut track_dur = 0.0f64;
    let mut handler = [0u8; 4];
    let mut stsd_codec = [0u8; 4];
    let mut stsd_w = 0u32;
    let mut stsd_h = 0u32;
    let mut stsd_sr = 0u32;
    let mut stsd_ch = 0u32;

    parse_bmff_box_slice(trak, 0, trak.len(), |btype, payload| {
        if &btype == b"tkhd" && !payload.is_empty() {
            let ver = payload[0];
            if ver == 0 && payload.len() >= 84 {
                tkhd_w = read_be_u32(payload, 76).unwrap_or(0) >> 16;
                tkhd_h = read_be_u32(payload, 80).unwrap_or(0) >> 16;
            } else if ver == 1 && payload.len() >= 96 {
                tkhd_w = read_be_u32(payload, 88).unwrap_or(0) >> 16;
                tkhd_h = read_be_u32(payload, 92).unwrap_or(0) >> 16;
            }
        } else if &btype == b"mdia" {
            parse_bmff_box_slice(payload, 0, payload.len(), |mtype, mpayload| {
                if &mtype == b"mdhd" && !mpayload.is_empty() {
                    let ver = mpayload[0];
                    if ver == 0 && mpayload.len() >= 20 {
                        let ts = read_be_u32(mpayload, 12).unwrap_or(0);
                        let dur = read_be_u32(mpayload, 16).unwrap_or(0);
                        if ts > 0 {
                            track_dur = dur as f64 / ts as f64;
                        }
                    } else if ver == 1 && mpayload.len() >= 32 {
                        let ts = read_be_u32(mpayload, 20).unwrap_or(0);
                        let dur = read_be_u64(mpayload, 24).unwrap_or(0);
                        if ts > 0 {
                            track_dur = dur as f64 / ts as f64;
                        }
                    }
                } else if &mtype == b"hdlr" && mpayload.len() >= 12 {
                    handler.copy_from_slice(&mpayload[8..12]);
                } else if &mtype == b"minf" {
                    parse_bmff_box_slice(mpayload, 0, mpayload.len(), |ftype, fpayload| {
                        if &ftype == b"stbl" {
                            parse_bmff_box_slice(fpayload, 0, fpayload.len(), |stype, spayload| {
                                if &stype == b"stsd" && spayload.len() >= 16 {
                                    // FullBox header: 1 byte version + 3 bytes flags + 4 bytes entry_count
                                    let entry_count = read_be_u32(spayload, 4).unwrap_or(0);
                                    if entry_count >= 1 {
                                        let entry = &spayload[8..];
                                        if entry.len() >= 8 {
                                            stsd_codec.copy_from_slice(&entry[4..8]);
                                        }
                                        // VisualSampleEntry: width @ 32, height @ 34
                                        if entry.len() >= 36 {
                                            stsd_w = read_be_u16(entry, 32).unwrap_or(0) as u32;
                                            stsd_h = read_be_u16(entry, 34).unwrap_or(0) as u32;
                                            // AudioSampleEntry: channels @ 24, samplerate (16.16) @ 32
                                            stsd_ch = read_be_u16(entry, 24).unwrap_or(0) as u32;
                                            stsd_sr = read_be_u32(entry, 32).unwrap_or(0) >> 16;
                                        }
                                    }
                                }
                            });
                        }
                    });
                }
            });
        }
    });

    if meta.duration_sec <= 0.0 && track_dur > 0.0 {
        meta.duration_sec = track_dur;
    }

    if &handler == b"vide" && !meta.has_video {
        meta.has_video = true;
        meta.width = if stsd_w > 0 { stsd_w } else { tkhd_w };
        meta.height = if stsd_h > 0 { stsd_h } else { tkhd_h };
        meta.video_codec = map_video_fourcc(&stsd_codec);
    } else if &handler == b"soun" && !meta.has_audio {
        meta.has_audio = true;
        meta.audio_codec = map_audio_fourcc(&stsd_codec);
        meta.audio_sample_rate = stsd_sr;
        meta.audio_channels = stsd_ch;
    }
}

fn probe_bmff_native(video_path: &Path, file_len: u64) -> Result<VideoProbeInfo, ProbeError> {
    let mut file = fs::File::open(video_path)
        .map_err(|e| ProbeError::ToolUnavailable(format!("Cannot open {}: {e}", video_path.display())))?;
    let mut meta = BmffMeta::default();
    let mut offset = 0u64;
    let mut boxes_seen = 0usize;
    const MAX_MOOV_BYTES: u64 = 16 * 1024 * 1024;

    while let Some((btype, data_start, box_end)) = read_bmff_box_header(&mut file, offset, file_len) {
        boxes_seen += 1;
        if boxes_seen > 4096 {
            break;
        }
        if &btype == b"ftyp" {
            meta.saw_ftyp = true;
        } else if &btype == b"moov" {
            meta.saw_moov = true;
            let moov_len = box_end.saturating_sub(data_start);
            if moov_len > MAX_MOOV_BYTES {
                return Err(ProbeError::ToolUnavailable(
                    "moov box exceeds native inspection limit".to_string(),
                ));
            }
            let mut moov_buf = vec![0u8; moov_len as usize];
            file.seek(SeekFrom::Start(data_start))
                .and_then(|_| file.read_exact(&mut moov_buf))
                .map_err(|_| ProbeError::InvalidMedia("Truncated moov box".to_string()))?;

            parse_bmff_box_slice(&moov_buf, 0, moov_buf.len(), |ctype, cpayload| {
                if &ctype == b"mvhd" && !cpayload.is_empty() {
                    let ver = cpayload[0];
                    if ver == 0 && cpayload.len() >= 20 {
                        let ts = read_be_u32(cpayload, 12).unwrap_or(0);
                        let dur = read_be_u32(cpayload, 16).unwrap_or(0);
                        if ts > 0 {
                            meta.duration_sec = dur as f64 / ts as f64;
                        }
                    } else if ver == 1 && cpayload.len() >= 32 {
                        let ts = read_be_u32(cpayload, 20).unwrap_or(0);
                        let dur = read_be_u64(cpayload, 24).unwrap_or(0);
                        if ts > 0 {
                            meta.duration_sec = dur as f64 / ts as f64;
                        }
                    }
                } else if &ctype == b"trak" {
                    parse_trak_bytes(cpayload, &mut meta);
                }
            });
        }
        if box_end <= offset {
            break;
        }
        offset = box_end;
    }

    if !meta.saw_ftyp && !meta.saw_moov {
        return Err(ProbeError::InvalidMedia(format!(
            "Invalid MP4/MOV container: {}",
            video_path.display()
        )));
    }
    if !meta.has_video {
        return Err(ProbeError::InvalidMedia(format!(
            "No video stream found in {}",
            video_path.display()
        )));
    }

    Ok(VideoProbeInfo {
        path: video_path.to_string_lossy().to_string(),
        width: meta.width,
        height: meta.height,
        duration_sec: (meta.duration_sec * 1000.0).round() / 1000.0,
        fps: 0.0,
        video_codec: meta.video_codec,
        audio_codec: meta.audio_codec,
        has_audio: meta.has_audio,
        audio_sample_rate: meta.audio_sample_rate,
        audio_channels: meta.audio_channels,
        size_bytes: file_len,
    })
}

fn read_ebml_id(bytes: &[u8], off: usize) -> Option<(u64, usize)> {
    let first = *bytes.get(off)?;
    let len = first.leading_zeros() as usize + 1;
    if len == 0 || len > 4 || off.checked_add(len)? > bytes.len() {
        return None;
    }
    let mut val = 0u64;
    for b in &bytes[off..off + len] {
        val = (val << 8) | (*b as u64);
    }
    Some((val, len))
}

fn read_ebml_vint(bytes: &[u8], off: usize) -> Option<(Option<u64>, usize)> {
    let first = *bytes.get(off)?;
    let len = first.leading_zeros() as usize + 1;
    if len == 0 || len > 8 || off.checked_add(len)? > bytes.len() {
        return None;
    }
    let mask = 0xFFu8.checked_shr(len as u32).unwrap_or(0);
    let mut val = (first & mask) as u64;
    let mut all_ones = (first & mask) == mask;
    for b in &bytes[off + 1..off + len] {
        if *b != 0xFF {
            all_ones = false;
        }
        val = (val << 8) | (*b as u64);
    }
    Some((if all_ones { None } else { Some(val) }, len))
}

fn read_ebml_uint(bytes: &[u8]) -> u64 {
    let mut v = 0u64;
    for b in bytes.iter().take(8) {
        v = (v << 8) | (*b as u64);
    }
    v
}

fn probe_ebml_native(video_path: &Path, file_len: u64) -> Result<VideoProbeInfo, ProbeError> {
    let mut file = fs::File::open(video_path)
        .map_err(|e| ProbeError::ToolUnavailable(format!("Cannot open {}: {e}", video_path.display())))?;
    let read_cap = file_len.min(4 * 1024 * 1024) as usize;
    let mut buf = vec![0u8; read_cap];
    file.read_exact(&mut buf)
        .map_err(|_| ProbeError::InvalidMedia("Truncated WebM/MKV header".to_string()))?;

    let mut has_video = false;
    let mut has_audio = false;
    let mut width = 0u32;
    let mut height = 0u32;
    let mut video_codec = String::new();
    let mut audio_codec = String::new();

    // Scan EBML header -> Segment -> Tracks (0x1654AE6B) -> TrackEntry (0xAE)
    let mut off = 0usize;
    let mut guard = 0usize;
    while off < buf.len() && guard < 4096 {
        guard += 1;
        let Some((id, id_len)) = read_ebml_id(&buf, off) else {
            break;
        };
        let Some((size_opt, sz_len)) = read_ebml_vint(&buf, off + id_len) else {
            break;
        };
        let data_start = off + id_len + sz_len;
        if id == 0x1853_8067 {
            // Segment container — step into children
            off = data_start;
            continue;
        }
        let Some(size) = size_opt.and_then(|s| usize::try_from(s).ok()) else {
            break;
        };
        let Some(data_end) = data_start.checked_add(size) else {
            break;
        };
        if id == 0x1654_AE6B {
            // Tracks element
            let tracks_end = data_end.min(buf.len());
            let mut t_off = data_start;
            while t_off < tracks_end {
                let Some((tid, tid_len)) = read_ebml_id(&buf, t_off) else {
                    break;
                };
                let Some((tsize_opt, tsz_len)) = read_ebml_vint(&buf, t_off + tid_len) else {
                    break;
                };
                let tdata = t_off + tid_len + tsz_len;
                let Some(tsize) = tsize_opt.and_then(|s| usize::try_from(s).ok()) else {
                    break;
                };
                let Some(tend) = tdata.checked_add(tsize) else {
                    break;
                };
                if tend > tracks_end {
                    break;
                }
                if tid == 0xAE {
                    let mut track_type = 0u64;
                    let mut codec_id = String::new();
                    let mut pw = 0u32;
                    let mut ph = 0u32;
                    let mut e_off = tdata;
                    while e_off < tend {
                        let Some((eid, eid_len)) = read_ebml_id(&buf, e_off) else {
                            break;
                        };
                        let Some((esize_opt, esz_len)) = read_ebml_vint(&buf, e_off + eid_len) else {
                            break;
                        };
                        let edata = e_off + eid_len + esz_len;
                        let Some(esize) = esize_opt.and_then(|s| usize::try_from(s).ok()) else {
                            break;
                        };
                        let Some(eend) = edata.checked_add(esize) else {
                            break;
                        };
                        if eend > tend {
                            break;
                        }
                        match eid {
                            0x83 => track_type = read_ebml_uint(&buf[edata..eend]),
                            0x86 => {
                                codec_id = String::from_utf8_lossy(&buf[edata..eend])
                                    .trim()
                                    .to_string();
                            }
                            0xE0 => {
                                let mut v_off = edata;
                                while v_off < eend {
                                    let Some((vid, vid_len)) = read_ebml_id(&buf, v_off) else {
                                        break;
                                    };
                                    let Some((vsize_opt, vsz_len)) = read_ebml_vint(&buf, v_off + vid_len) else {
                                        break;
                                    };
                                    let vdata = v_off + vid_len + vsz_len;
                                    let Some(vsize) = vsize_opt.and_then(|s| usize::try_from(s).ok()) else {
                                        break;
                                    };
                                    let Some(vend) = vdata.checked_add(vsize) else {
                                        break;
                                    };
                                    if vend > eend {
                                        break;
                                    }
                                    if vid == 0xB0 {
                                        pw = read_ebml_uint(&buf[vdata..vend]) as u32;
                                    } else if vid == 0xBA {
                                        ph = read_ebml_uint(&buf[vdata..vend]) as u32;
                                    }
                                    v_off = vend;
                                }
                            }
                            _ => {}
                        }
                        e_off = eend;
                    }
                    if track_type == 1 && !has_video {
                        has_video = true;
                        width = pw;
                        height = ph;
                        video_codec = codec_id;
                    } else if track_type == 2 && !has_audio {
                        has_audio = true;
                        audio_codec = codec_id;
                    }
                }
                t_off = tend;
            }
            break;
        }
        if id == 0x1F43_B675 {
            break;
        }
        if data_end > buf.len() {
            break;
        }
        off = data_end;
    }

    if !has_video {
        return Err(ProbeError::InvalidMedia(format!(
            "No video stream found in {}",
            video_path.display()
        )));
    }

    Ok(VideoProbeInfo {
        path: video_path.to_string_lossy().to_string(),
        width,
        height,
        duration_sec: 0.0,
        fps: 0.0,
        video_codec,
        audio_codec,
        has_audio,
        audio_sample_rate: 0,
        audio_channels: 0,
        size_bytes: file_len,
    })
}

fn probe_container_native(video_path: &Path) -> Result<VideoProbeInfo, ProbeError> {
    let file_len = fs::metadata(video_path)
        .map_err(|e| ProbeError::InvalidMedia(format!("Cannot stat {}: {e}", video_path.display())))?
        .len();
    if file_len < 12 {
        return Err(ProbeError::InvalidMedia(format!(
            "File too small to be a valid video: {}",
            video_path.display()
        )));
    }

    let mut head = [0u8; 12];
    fs::File::open(video_path)
        .and_then(|mut f| f.read_exact(&mut head))
        .map_err(|e| ProbeError::InvalidMedia(format!("Cannot read {}: {e}", video_path.display())))?;

    if head[0..4] == [0x1A, 0x45, 0xDF, 0xA3] {
        return probe_ebml_native(video_path, file_len);
    }
    if matches!(
        &head[4..8],
        b"ftyp" | b"moov" | b"mdat" | b"wide" | b"free" | b"skip"
    ) {
        return probe_bmff_native(video_path, file_len);
    }
    if matches!(&head[0..4], b"RIFF" | b"OggS" | b"FLV\x01") {
        return Err(ProbeError::ToolUnavailable(
            "ffprobe/ffmpeg not found on PATH for container format".to_string(),
        ));
    }

    Err(ProbeError::InvalidMedia(format!(
        "Unrecognized or corrupt video container: {}",
        video_path.display()
    )))
}

pub fn probe_video_with_bins(
    video_path: &Path,
    ffprobe_opt: Option<&Path>,
    ffmpeg_opt: Option<&Path>,
) -> Result<VideoProbeInfo, ProbeError> {
    if !video_path.is_file() {
        return Err(ProbeError::InvalidMedia(format!(
            "Video file not found: {}",
            video_path.display()
        )));
    }
    if let Some(ffprobe) = ffprobe_opt {
        if let Some(info) = probe_with_ffprobe(ffprobe, video_path)? {
            return Ok(info);
        }
    }
    if let Some(ffmpeg) = ffmpeg_opt {
        if let Some(info) = probe_with_ffmpeg(ffmpeg, video_path)? {
            return Ok(info);
        }
    }
    probe_container_native(video_path)
}

pub fn probe_video_detailed_sync(video_path: &Path) -> Result<VideoProbeInfo, ProbeError> {
    let ffprobe = crate::config::find_tool_binary("ffprobe", None);
    let ffmpeg = crate::config::find_tool_binary("ffmpeg", None);
    probe_video_with_bins(video_path, ffprobe.as_deref(), ffmpeg.as_deref())
}

pub async fn probe_video_detailed(video_path: PathBuf) -> Result<VideoProbeInfo, ProbeError> {
    tokio::task::spawn_blocking(move || probe_video_detailed_sync(&video_path))
        .await
        .map_err(|e| ProbeError::ToolUnavailable(format!("probe_video join error: {e}")))?
}

pub fn probe_video_sync(video_path: &Path) -> Result<VideoProbeInfo, String> {
    probe_video_detailed_sync(video_path).map_err(|e| e.to_string())
}

pub async fn probe_video(video_path: PathBuf) -> Result<VideoProbeInfo, String> {
    probe_video_detailed(video_path)
        .await
        .map_err(|e| e.to_string())
}

pub fn generate_demo_source_video_sync(out_path: &Path, duration_sec: f64) -> Result<PathBuf, String> {
    let ffmpeg = crate::config::find_tool_binary("ffmpeg", None)
        .ok_or_else(|| "ffmpeg is not installed or not on PATH".to_string())?;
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
    let ytdlp = crate::config::find_tool_binary("yt-dlp", None)
        .ok_or_else(|| "Chưa cài đặt yt-dlp trên PATH.".to_string())?;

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

    if let Some(ffmpeg) = crate::config::find_tool_binary("ffmpeg", None) {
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
        let upload_ext = src
            .extension()
            .and_then(|e| e.to_str())
            .map(|e| e.to_ascii_lowercase())
            .filter(|e| matches!(e.as_str(), "mp4" | "mov" | "m4v" | "webm" | "mkv"))
            .unwrap_or_else(|| "mp4".to_string());
        let upload_dest = out_dir.join(format!("source.{upload_ext}"));
        let src_canon = fs::canonicalize(src).unwrap_or_else(|_| src.to_path_buf());
        let dest_canon = fs::canonicalize(&upload_dest).unwrap_or_else(|_| upload_dest.clone());
        if src_canon != dest_canon {
            fs::copy(src, &upload_dest).map_err(|e| e.to_string())?;
        }
        let info = probe_video(upload_dest.clone()).await?;
        return Ok(build_ingest_result(&upload_dest, "upload", &cleaned_url, info));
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

    #[test]
    fn test_probe_video_with_bins_falls_back_to_ffmpeg_and_native_mp4_when_ffprobe_missing() {
        let tmp = tempfile::tempdir().unwrap();
        let mp4_path = tmp.path().join("sample.mp4");
        generate_demo_source_video_sync(&mp4_path, 3.0).unwrap();
        let ffmpeg_path = which::which("ffmpeg").expect("ffmpeg must be installed for tests");

        // Tier 2: ffmpeg -i fallback when ffprobe is missing
        let tier2 = probe_video_with_bins(&mp4_path, None, Some(&ffmpeg_path))
            .expect("ffmpeg fallback should probe valid mp4");
        assert_eq!(tier2.width, 1080);
        assert_eq!(tier2.height, 1920);
        assert!(tier2.duration_sec > 0.0);
        assert!(tier2.has_audio);
        assert!(!tier2.video_codec.is_empty());

        // Tier 3: pure-Rust ISO-BMFF parser when both ffprobe and ffmpeg are missing
        let tier3 = probe_video_with_bins(&mp4_path, None, None)
            .expect("native ISO-BMFF parser should probe valid mp4");
        assert_eq!(tier3.width, 1080);
        assert_eq!(tier3.height, 1920);
        assert!(tier3.duration_sec > 0.0);
        assert!(tier3.has_audio);
        assert!(!tier3.video_codec.is_empty());
    }

    #[test]
    fn test_probe_video_with_bins_rejects_corrupt_and_audio_only_files_as_invalid_media() {
        let tmp = tempfile::tempdir().unwrap();
        let ffmpeg_path = which::which("ffmpeg").expect("ffmpeg must be installed for tests");

        let corrupt = tmp.path().join("corrupt.mp4");
        fs::write(&corrupt, b"not a video at all").unwrap();

        let audio_only = tmp.path().join("audio_only.mp4");
        let status = std::process::Command::new(&ffmpeg_path)
            .args([
                "-y",
                "-hide_banner",
                "-loglevel",
                "error",
                "-f",
                "lavfi",
                "-i",
                "anullsrc=r=44100:cl=stereo",
                "-t",
                "0.5",
                "-c:a",
                "aac",
            ])
            .arg(&audio_only)
            .status()
            .unwrap();
        assert!(status.success());

        for path in [&corrupt, &audio_only] {
            let native_res = probe_video_with_bins(path, None, None);
            assert!(
                matches!(native_res, Err(ProbeError::InvalidMedia(_))),
                "Expected InvalidMedia from native parser for {}, got {:?}",
                path.display(),
                native_res
            );
            let ffmpeg_res = probe_video_with_bins(path, None, Some(&ffmpeg_path));
            assert!(
                matches!(ffmpeg_res, Err(ProbeError::InvalidMedia(_))),
                "Expected InvalidMedia from ffmpeg fallback for {}, got {:?}",
                path.display(),
                ffmpeg_res
            );
        }
    }

    #[tokio::test]
    async fn test_ingest_source_preserves_uploaded_extension_without_misnaming_mov_or_webm() {
        let tmp = tempfile::tempdir().unwrap();
        let seed_mp4 = tmp.path().join("seed.mp4");
        generate_demo_source_video_sync(&seed_mp4, 3.0).unwrap();

        let in_mov = tmp.path().join("upload_clip.mov");
        let ffmpeg_path = which::which("ffmpeg").expect("ffmpeg must be installed for tests");
        let status = std::process::Command::new(&ffmpeg_path)
            .args(["-y", "-hide_banner", "-loglevel", "error", "-i"])
            .arg(&seed_mp4)
            .args(["-c", "copy"])
            .arg(&in_mov)
            .status()
            .unwrap();
        assert!(status.success());

        let out_dir = tmp.path().join("source_out");
        let res = ingest_source(&out_dir, None, Some(&in_mov), false, false)
            .await
            .expect("ingest_source should accept uploaded .mov");
        assert!(
            res.source_video_path.ends_with(".mov"),
            "Expected .mov extension to be preserved, got {}",
            res.source_video_path
        );
        assert_eq!(res.width, 1080);
        assert_eq!(res.height, 1920);
    }
}

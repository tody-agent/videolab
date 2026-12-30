use crate::pipeline::imaging::render_demo_frame;
use regex::Regex;
use sha1::{Digest, Sha1};
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock, RwLock};
use std::time::{Duration, Instant};
use tokio::process::Command;

pub const MAX_NANO3_REFS: usize = 14;
pub const OMNI_MIN_DURATION: i64 = 3;
pub const OMNI_MAX_DURATION: i64 = 15;
const PREFLIGHT_CACHE_TTL: Duration = Duration::from_secs(60);

const AUTH_ERROR_PATTERNS: [&str; 17] = [
    "not signed in",
    "signed out",
    "sign in",
    "log in",
    "login required",
    "auth required",
    "not authenticated",
    "authentication failed",
    "authentication required",
    "session expired",
    "unauthorized",
    "unauthenticated",
    "accounts.google.com",
    "re-authenticate",
    "reauth",
    "not eligible",
    "cookie",
];

#[derive(Debug, Clone)]
pub struct GflowError {
    pub message: String,
    pub signed_out: bool,
    pub exit_code: i32,
}

impl std::fmt::Display for GflowError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.message)
    }
}

impl std::error::Error for GflowError {}

pub fn is_auth_error(text: &str) -> bool {
    let low = text.to_ascii_lowercase();
    AUTH_ERROR_PATTERNS.iter().any(|p| low.contains(p))
}

fn validate_local_ref_path(raw_ref: &Path, label: &str) -> Result<PathBuf, String> {
    let raw_text = raw_ref.to_string_lossy();
    let trimmed = raw_text.trim();
    if trimmed.is_empty() {
        return Err(format!("{label} path must not be empty"));
    }
    if trimmed.starts_with('@') {
        return Err(format!(
            "{label} must be a local file path, not an @Name reference: {trimmed}"
        ));
    }
    static UUID_RE: OnceLock<Regex> = OnceLock::new();
    let uuid_re = UUID_RE.get_or_init(|| {
        Regex::new(r"^[0-9a-fA-F]{8}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{12}$")
            .unwrap()
    });
    if uuid_re.is_match(trimmed) {
        return Err(format!(
            "{label} must be a local file path, not a UUID reference: {trimmed}"
        ));
    }
    if !raw_ref.is_file() {
        return Err(format!("{label} file does not exist: {}", raw_ref.display()));
    }
    fs::canonicalize(raw_ref).map_err(|e| e.to_string())
}

pub fn build_image_i2i_cmd(
    prompt: &str,
    refs: &[PathBuf],
    out_file: &Path,
    project_id: &str,
    profile: &str,
    model: &str,
    aspect: &str,
    gflow_bin: &str,
) -> Result<Vec<String>, String> {
    if prompt.trim().is_empty() {
        return Err("prompt must not be empty".to_string());
    }
    if project_id.trim().is_empty() {
        return Err("project_id must not be empty".to_string());
    }
    if profile.trim().is_empty() {
        return Err("profile must not be empty".to_string());
    }
    if refs.is_empty() {
        return Err("At least one local --ref image is required".to_string());
    }
    if model == "nano3" && refs.len() > MAX_NANO3_REFS {
        return Err(format!(
            "Model nano3 supports at most {MAX_NANO3_REFS} --ref files, got {}",
            refs.len()
        ));
    }

    let mut cmd = vec![
        gflow_bin.to_string(),
        "image".to_string(),
        "i2i".to_string(),
        prompt.to_string(),
        "--model".to_string(),
        model.to_string(),
        "--aspect".to_string(),
        aspect.to_string(),
    ];

    for r in refs {
        let resolved = validate_local_ref_path(r, "--ref")?;
        cmd.push("--ref".to_string());
        cmd.push(resolved.to_string_lossy().to_string());
    }

    let abs_out = if out_file.is_absolute() {
        out_file.to_path_buf()
    } else {
        std::env::current_dir()
            .unwrap_or_else(|_| PathBuf::from("."))
            .join(out_file)
    };
    cmd.extend([
        "--out-file".to_string(),
        abs_out.to_string_lossy().to_string(),
        "--project".to_string(),
        project_id.trim().to_string(),
        "--profile".to_string(),
        profile.trim().to_string(),
    ]);
    Ok(cmd)
}

pub fn build_video_i2v_cmd(
    initial_frame: &Path,
    prompt: &str,
    out_file: &Path,
    project_id: &str,
    profile: &str,
    model: &str,
    duration_sec: Option<i64>,
    aspect: &str,
    gflow_bin: &str,
) -> Result<Vec<String>, String> {
    if prompt.trim().is_empty() {
        return Err("prompt must not be empty".to_string());
    }
    if project_id.trim().is_empty() {
        return Err("project_id must not be empty".to_string());
    }
    if profile.trim().is_empty() {
        return Err("profile must not be empty".to_string());
    }
    if model != "omni-1.2" && model != "veo-lite" {
        return Err(format!(
            "Unsupported video model '{model}'. Expected 'omni-1.2' or 'veo-lite'"
        ));
    }

    let frame_path = validate_local_ref_path(initial_frame, "--initial-frame")?;
    let mut cmd = vec![
        gflow_bin.to_string(),
        "video".to_string(),
        "i2v".to_string(),
        "--initial-frame".to_string(),
        frame_path.to_string_lossy().to_string(),
        prompt.to_string(),
        "--model".to_string(),
        model.to_string(),
        "--aspect".to_string(),
        aspect.to_string(),
    ];

    // veo-lite must omit --duration, --resolution, and --end-frame
    if model == "omni-1.2" {
        let d = duration_sec.unwrap_or(4);
        if !(OMNI_MIN_DURATION..=OMNI_MAX_DURATION).contains(&d) {
            return Err(format!(
                "omni-1.2 duration_sec must be between {OMNI_MIN_DURATION} and {OMNI_MAX_DURATION}, got {d}"
            ));
        }
        cmd.push("--duration".to_string());
        cmd.push(d.to_string());
    }

    let abs_out = if out_file.is_absolute() {
        out_file.to_path_buf()
    } else {
        std::env::current_dir()
            .unwrap_or_else(|_| PathBuf::from("."))
            .join(out_file)
    };
    cmd.extend([
        "--project".to_string(),
        project_id.trim().to_string(),
        "--out-file".to_string(),
        abs_out.to_string_lossy().to_string(),
        "--profile".to_string(),
        profile.trim().to_string(),
    ]);
    Ok(cmd)
}

pub fn render_demo_clip_sync(
    initial_frame: &Path,
    out_path: &Path,
    duration_sec: f64,
    aspect: &str,
) -> Result<PathBuf, GflowError> {
    if !initial_frame.is_file() {
        return Err(GflowError {
            message: format!("Initial frame not found: {}", initial_frame.display()),
            signed_out: false,
            exit_code: 1,
        });
    }
    let ffmpeg = which::which("ffmpeg").map_err(|_| GflowError {
        message: "ffmpeg is not installed or not on PATH".to_string(),
        signed_out: false,
        exit_code: 127,
    })?;

    if let Some(parent) = out_path.parent() {
        let _ = fs::create_dir_all(parent);
    }

    let (w, h) = match aspect {
        "1:1" => (1080u32, 1080u32),
        "16:9" => (1920u32, 1080u32),
        "4:5" => (1080u32, 1350u32),
        _ => (1080u32, 1920u32),
    };
    let dur = duration_sec.clamp(2.5, 15.0);
    let frames = ((dur * 30.0).round() as u32).max(75);
    let vf = format!(
        "scale={w}:{h}:force_original_aspect_ratio=increase,crop={w}:{h},\
         zoompan=z='min(zoom+0.0007,1.05)':d={frames}:x='iw/2-(iw/zoom/2)':y='ih/2-(ih/zoom/2)':s={w}x{h}:fps=30,\
         format=yuv420p"
    );

    // Built-in pleasant stereo acoustic chime + warm room ambiance so generated demo videos always have native audio!
    let audio_expr = "aevalsrc='0.05*sin(2*PI*440*t)*exp(-2.1*mod(t,1.4))+0.035*sin(2*PI*554.37*t)*exp(-2.4*mod(t,1.4))+0.004*sin(2*PI*110*t)|0.05*sin(2*PI*440*t)*exp(-2.1*mod(t,1.4))+0.035*sin(2*PI*659.25*t)*exp(-2.4*mod(t,1.4))+0.004*sin(2*PI*110*t)':s=44100";

    let output = std::process::Command::new(ffmpeg)
        .args(["-y", "-hide_banner", "-loglevel", "error", "-i"])
        .arg(initial_frame)
        .args(["-f", "lavfi", "-i", audio_expr])
        .args([
            "-vf",
            &vf,
            "-map",
            "0:v",
            "-map",
            "1:a",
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
            "-ar",
            "44100",
            "-ac",
            "2",
            "-b:a",
            "128k",
            "-t",
            &format!("{dur:.3}"),
            "-shortest",
            "-movflags",
            "+faststart",
        ])
        .arg(out_path)
        .output()
        .map_err(|e| GflowError {
            message: format!("ffmpeg demo clip failed to start: {e}"),
            signed_out: false,
            exit_code: 1,
        })?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(GflowError {
            message: format!(
                "ffmpeg demo clip rendering failed: {}",
                stderr.trim().chars().take(400).collect::<String>()
            ),
            signed_out: false,
            exit_code: output.status.code().unwrap_or(1),
        });
    }
    Ok(out_path.to_path_buf())
}

#[derive(Debug, Clone)]
struct CachedPreflightProbe {
    authenticated: bool,
    credits: Option<serde_json::Value>,
    gflow_error: Option<String>,
    agy_version: Option<String>,
    agy_error: Option<String>,
    fetched_at: Instant,
}

pub type GflowExecFn = dyn Fn(&[String]) -> Result<(i32, String, String), GflowError> + Send + Sync;

#[derive(Clone)]
pub struct GflowRunner {
    pub demo_mode: bool,
    pub gflow_bin: String,
    pub timeout_sec: u64,
    profile_locks: Arc<Mutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>>>,
    preflight_cache: Arc<RwLock<HashMap<String, CachedPreflightProbe>>>,
    exec_fn: Option<Arc<GflowExecFn>>,
}

impl GflowRunner {
    pub fn new(demo_mode: bool) -> Self {
        Self {
            demo_mode,
            gflow_bin: "gflow".to_string(),
            timeout_sec: 300,
            profile_locks: Arc::new(Mutex::new(HashMap::new())),
            preflight_cache: Arc::new(RwLock::new(HashMap::new())),
            exec_fn: None,
        }
    }

    pub fn with_exec_fn(mut self, f: Arc<GflowExecFn>) -> Self {
        self.exec_fn = Some(f);
        self
    }

    pub fn has_exec_fn(&self) -> bool {
        self.exec_fn.is_some()
    }

    fn profile_lock(&self, profile: &str) -> Arc<tokio::sync::Mutex<()>> {
        let key = if profile.trim().is_empty() {
            "default".to_string()
        } else {
            profile.trim().to_string()
        };
        let mut map = self.profile_locks.lock().unwrap();
        map.entry(key)
            .or_insert_with(|| Arc::new(tokio::sync::Mutex::new(())))
            .clone()
    }

    async fn run_cmd(&self, cmd: &[String], profile: &str) -> Result<(String, String), GflowError> {
        let lock = self.profile_lock(profile);
        let _guard = lock.lock().await;

        let (code, stdout, stderr) = if let Some(ref f) = self.exec_fn {
            f(cmd)?
        } else {
            let bin_path = which::which(&self.gflow_bin).map_err(|_| GflowError {
                message: "gflow CLI is not installed or not on PATH".to_string(),
                signed_out: false,
                exit_code: 127,
            })?;
            let mut proc = Command::new(bin_path);
            if cmd.len() > 1 {
                proc.args(&cmd[1..]);
            }
            let out = tokio::time::timeout(Duration::from_secs(self.timeout_sec), proc.output())
                .await
                .map_err(|_| GflowError {
                    message: format!("gflow CLI timed out after {}s", self.timeout_sec),
                    signed_out: false,
                    exit_code: 124,
                })?
                .map_err(|e| GflowError {
                    message: format!("gflow CLI execution error: {e}"),
                    signed_out: false,
                    exit_code: 1,
                })?;
            (
                out.status.code().unwrap_or(1),
                String::from_utf8_lossy(&out.stdout).to_string(),
                String::from_utf8_lossy(&out.stderr).to_string(),
            )
        };

        if code != 0 {
            let combined = format!("{}\n{}", stderr.trim(), stdout.trim());
            let detail: String = combined.trim().chars().take(400).collect();
            return Err(GflowError {
                signed_out: is_auth_error(&combined),
                message: format!(
                    "gflow failed (exit {code}): {}",
                    if detail.is_empty() {
                        "unknown error"
                    } else {
                        &detail
                    }
                ),
                exit_code: code,
            });
        }
        Ok((stdout, stderr))
    }

    pub async fn create_project(&self, title: &str, profile: &str) -> Result<String, GflowError> {
        let clean_title = title.trim();
        let clean_profile = profile.trim();
        if clean_title.is_empty() || clean_profile.is_empty() {
            return Err(GflowError {
                message: "title and profile must not be empty".to_string(),
                signed_out: false,
                exit_code: 1,
            });
        }
        if self.demo_mode {
            let mut hasher = Sha1::new();
            hasher.update(format!("{clean_profile}:{clean_title}").as_bytes());
            let digest = hex::encode(hasher.finalize());
            return Ok(format!("demo-proj-{}", &digest[..8]));
        }

        let cmd = vec![
            self.gflow_bin.clone(),
            "project".to_string(),
            "create".to_string(),
            "--title".to_string(),
            clean_title.to_string(),
            "--profile".to_string(),
            clean_profile.to_string(),
            "--json".to_string(),
        ];
        let (stdout, _) = self.run_cmd(&cmd, clean_profile).await?;
        let payload: serde_json::Value =
            serde_json::from_str(stdout.trim()).map_err(|_| GflowError {
                message: format!(
                    "Could not parse JSON from gflow project create: {}",
                    stdout.trim().chars().take(200).collect::<String>()
                ),
                signed_out: false,
                exit_code: 1,
            })?;

        for key in ["project_id", "id", "projectId"] {
            if let Some(id) = payload.get(key).and_then(|v| v.as_str()) {
                if !id.trim().is_empty() {
                    return Ok(id.trim().to_string());
                }
            }
            if let Some(id) = payload
                .get("data")
                .and_then(|d| d.get(key))
                .and_then(|v| v.as_str())
            {
                if !id.trim().is_empty() {
                    return Ok(id.trim().to_string());
                }
            }
        }
        Err(GflowError {
            message: format!(
                "gflow project create response missing project id: {}",
                stdout.trim().chars().take(200).collect::<String>()
            ),
            signed_out: false,
            exit_code: 1,
        })
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn generate_image_i2i(
        &self,
        prompt: &str,
        refs: &[PathBuf],
        out_file: &Path,
        project_id: &str,
        profile: &str,
        model: &str,
        aspect: &str,
        shot_label: &str,
        product_name: &str,
    ) -> Result<PathBuf, GflowError> {
        if let Some(parent) = out_file.parent() {
            let _ = fs::create_dir_all(parent);
        }
        if self.demo_mode {
            let lock = self.profile_lock(profile);
            let _guard = lock.lock().await;
            let out = out_file.to_path_buf();
            let refs_vec = refs.to_vec();
            let sl = shot_label.to_string();
            let pn = product_name.to_string();
            let pr = prompt.to_string();
            let asp = aspect.to_string();
            return tokio::task::spawn_blocking(move || {
                render_demo_frame(&out, &refs_vec, &sl, &pn, &pr, &asp)
            })
            .await
            .map_err(|e| GflowError {
                message: e.to_string(),
                signed_out: false,
                exit_code: 1,
            })?
            .map_err(|e| GflowError {
                message: e,
                signed_out: false,
                exit_code: 1,
            });
        }

        let cmd = build_image_i2i_cmd(
            prompt,
            refs,
            out_file,
            project_id,
            profile,
            model,
            aspect,
            &self.gflow_bin,
        )
        .map_err(|e| GflowError {
            message: e,
            signed_out: false,
            exit_code: 1,
        })?;
        self.run_cmd(&cmd, profile).await?;
        if self.exec_fn.is_none() && !out_file.is_file() {
            return Err(GflowError {
                message: format!(
                    "gflow image i2i did not create output file: {}",
                    out_file.display()
                ),
                signed_out: false,
                exit_code: 1,
            });
        }
        Ok(out_file.to_path_buf())
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn generate_video_i2v(
        &self,
        initial_frame: &Path,
        prompt: &str,
        out_file: &Path,
        project_id: &str,
        profile: &str,
        model: &str,
        duration_sec: Option<i64>,
        aspect: &str,
    ) -> Result<PathBuf, GflowError> {
        if let Some(parent) = out_file.parent() {
            let _ = fs::create_dir_all(parent);
        }
        if self.demo_mode {
            let dur = duration_sec
                .map(|d| d.clamp(OMNI_MIN_DURATION, OMNI_MAX_DURATION) as f64)
                .unwrap_or(4.0);
            let lock = self.profile_lock(profile);
            let _guard = lock.lock().await;
            let frame_clone = initial_frame.to_path_buf();
            let out_clone = out_file.to_path_buf();
            let asp = aspect.to_string();
            return tokio::task::spawn_blocking(move || {
                render_demo_clip_sync(&frame_clone, &out_clone, dur, &asp)
            })
            .await
            .map_err(|e| GflowError {
                message: e.to_string(),
                signed_out: false,
                exit_code: 1,
            })?;
        }

        let cmd = build_video_i2v_cmd(
            initial_frame,
            prompt,
            out_file,
            project_id,
            profile,
            model,
            duration_sec,
            aspect,
            &self.gflow_bin,
        )
        .map_err(|e| GflowError {
            message: e,
            signed_out: false,
            exit_code: 1,
        })?;
        self.run_cmd(&cmd, profile).await?;
        if self.exec_fn.is_none() && !out_file.is_file() {
            return Err(GflowError {
                message: format!(
                    "gflow video i2v did not create output file: {}",
                    out_file.display()
                ),
                signed_out: false,
                exit_code: 1,
            });
        }
        Ok(out_file.to_path_buf())
    }

    async fn refresh_preflight_probe(
        &self,
        clean_profile: &str,
        gflow_bin_opt: Option<PathBuf>,
        agy_bin_opt: Option<PathBuf>,
    ) -> CachedPreflightProbe {
        let prof_str = clean_profile.to_string();
        let demo = self.demo_mode;

        let gflow_fut = async {
            let Some(ref bin) = gflow_bin_opt else {
                return (false, None, None);
            };
            if demo {
                return (true, None, None);
            }
            let mut auth_cmd = Command::new(bin);
            auth_cmd.args(["auth", "status", "--profile", &prof_str]);
            let auth_res = tokio::time::timeout(Duration::from_secs(12), auth_cmd.output()).await;
            let (authed, mut err_msg) = match auth_res {
                Ok(Ok(out)) => {
                    let text = format!(
                        "{}\n{}",
                        String::from_utf8_lossy(&out.stdout),
                        String::from_utf8_lossy(&out.stderr)
                    );
                    let ok = out.status.success() && !is_auth_error(&text);
                    let err = if ok {
                        None
                    } else {
                        Some(text.trim().chars().take(240).collect::<String>())
                    };
                    (ok, err)
                }
                Ok(Err(e)) => (false, Some(e.to_string())),
                Err(_) => (false, Some("gflow auth status timed out".to_string())),
            };

            let mut credits = None;
            if authed {
                let mut cred_cmd = Command::new(bin);
                cred_cmd.args(["credits", "user", "--profile", &prof_str, "--json"]);
                if let Ok(Ok(out)) =
                    tokio::time::timeout(Duration::from_secs(10), cred_cmd.output()).await
                {
                    if out.status.success() {
                        credits = serde_json::from_slice(&out.stdout).ok();
                    }
                }
            }
            if err_msg.as_deref() == Some("") {
                err_msg = None;
            }
            (authed, credits, err_msg)
        };

        let agy_fut = async {
            let Some(ref bin) = agy_bin_opt else {
                return (None, None);
            };
            if demo {
                return (Some("demo".to_string()), None);
            }
            let mut cmd = Command::new(bin);
            cmd.arg("--version");
            match tokio::time::timeout(Duration::from_secs(10), cmd.output()).await {
                Ok(Ok(out)) if out.status.success() => (
                    Some(
                        String::from_utf8_lossy(&out.stdout)
                            .trim()
                            .chars()
                            .take(120)
                            .collect::<String>(),
                    ),
                    None,
                ),
                Ok(Ok(out)) => (
                    None,
                    Some(
                        String::from_utf8_lossy(&out.stderr)
                            .trim()
                            .chars()
                            .take(200)
                            .collect::<String>(),
                    ),
                ),
                Ok(Err(e)) => (None, Some(e.to_string())),
                Err(_) => (None, Some("agy --version timed out".to_string())),
            }
        };

        let ((authenticated, credits, gflow_error), (agy_version, agy_error)) =
            tokio::join!(gflow_fut, agy_fut);

        let fresh = CachedPreflightProbe {
            authenticated,
            credits,
            gflow_error,
            agy_version,
            agy_error,
            fetched_at: Instant::now(),
        };
        if let Ok(mut map) = self.preflight_cache.write() {
            map.insert(clean_profile.to_string(), fresh.clone());
        }
        fresh
    }

    pub async fn preflight_check(
        &self,
        profile: &str,
        force_refresh: bool,
    ) -> serde_json::Value {
        let clean_profile = if profile.trim().is_empty() {
            "default"
        } else {
            profile.trim()
        };

        let gflow_path = which::which(&self.gflow_bin).ok();
        let agy_path = which::which("agy").ok();
        let ffmpeg_path = which::which("ffmpeg").ok();
        let ffprobe_path = which::which("ffprobe").ok();
        let ytdlp_path = which::which("yt-dlp").ok();

        let cached = self
            .preflight_cache
            .read()
            .ok()
            .and_then(|map| map.get(clean_profile).cloned())
            .filter(|entry| entry.fetched_at.elapsed() < PREFLIGHT_CACHE_TTL);

        let probe = if !force_refresh {
            if let Some(hit) = cached {
                hit
            } else {
                if !self.demo_mode && (gflow_path.is_some() || agy_path.is_some()) {
                    let runner_clone = self.clone();
                    let prof_owned = clean_profile.to_string();
                    let gp = gflow_path.clone();
                    let ap = agy_path.clone();
                    tokio::spawn(async move {
                        let _ = runner_clone.refresh_preflight_probe(&prof_owned, gp, ap).await;
                    });
                }
                CachedPreflightProbe {
                    authenticated: gflow_path.is_some(),
                    credits: None,
                    gflow_error: None,
                    agy_version: None,
                    agy_error: None,
                    fetched_at: Instant::now(),
                }
            }
        } else {
            self.refresh_preflight_probe(clean_profile, gflow_path.clone(), agy_path.clone())
                .await
        };

        let ready = ffmpeg_path.is_some()
            && ffprobe_path.is_some()
            && (self.demo_mode
                || (gflow_path.is_some()
                    && probe.authenticated
                    && agy_path.is_some()
                    && ytdlp_path.is_some()));

        serde_json::json!({
            "profile": clean_profile,
            "demo_mode": self.demo_mode,
            "ready": ready,
            "gflow": {
                "installed": gflow_path.is_some(),
                "path": gflow_path.map(|p| p.to_string_lossy().to_string()),
                "authenticated": probe.authenticated,
                "credits": probe.credits,
                "doctor": null,
                "error": probe.gflow_error,
            },
            "agy": {
                "installed": agy_path.is_some(),
                "path": agy_path.map(|p| p.to_string_lossy().to_string()),
                "version": probe.agy_version,
                "error": probe.agy_error,
            },
            "ffmpeg": {
                "installed": ffmpeg_path.is_some(),
                "path": ffmpeg_path.map(|p| p.to_string_lossy().to_string()),
            },
            "ffprobe": {
                "installed": ffprobe_path.is_some(),
                "path": ffprobe_path.map(|p| p.to_string_lossy().to_string()),
            },
            "yt_dlp": {
                "installed": ytdlp_path.is_some(),
                "path": ytdlp_path.map(|p| p.to_string_lossy().to_string()),
            },
            "native_audio": {
                "enabled": true,
                "provider": "omni-1.2 / veo-lite built-in audio",
            },
            "forensics_engine": {
                "installed": true,
                "mode": "native-rust",
            },
            "rea_video": {
                "installed": true,
                "path": "builtin://videolab-forensics",
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pipeline::ingestor::probe_video_sync;

    #[test]
    fn test_gflow_cmd_builders_enforce_local_refs_and_veo_lite_flags() {
        let tmp = tempfile::tempdir().unwrap();
        let ref_img = tmp.path().join("ref.png");
        fs::write(&ref_img, b"fake").unwrap();

        assert!(build_image_i2i_cmd(
            "prompt",
            &[PathBuf::from("@SavedAsset")],
            &tmp.path().join("out.png"),
            "proj1",
            "default",
            "nano3",
            "9:16",
            "gflow"
        )
        .is_err());

        let veo_cmd = build_video_i2v_cmd(
            &ref_img,
            "motion + native audio",
            &tmp.path().join("clip.mp4"),
            "proj1",
            "default",
            "veo-lite",
            Some(8),
            "9:16",
            "gflow",
        )
        .unwrap();
        assert!(!veo_cmd.contains(&"--duration".to_string()));

        let omni_cmd = build_video_i2v_cmd(
            &ref_img,
            "motion + native audio",
            &tmp.path().join("clip.mp4"),
            "proj1",
            "default",
            "omni-1.2",
            Some(5),
            "9:16",
            "gflow",
        )
        .unwrap();
        assert!(omni_cmd.contains(&"--duration".to_string()));
        assert!(omni_cmd.contains(&"5".to_string()));
    }

    #[tokio::test]
    async fn test_demo_i2i_and_i2v_produce_1080x1920_clip_with_native_stereo_audio() {
        let tmp = tempfile::tempdir().unwrap();
        let runner = GflowRunner::new(true);
        let frame_path = tmp.path().join("shot_00.png");
        let clip_path = tmp.path().join("shot_00.mp4");

        runner
            .generate_image_i2i(
                "test prompt",
                &[],
                &frame_path,
                "demo-proj",
                "default",
                "nano3",
                "9:16",
                "Cảnh 1",
                "Serum Vitamin C",
            )
            .await
            .unwrap();
        assert!(frame_path.is_file());

        runner
            .generate_video_i2v(
                &frame_path,
                "motion + audio",
                &clip_path,
                "demo-proj",
                "default",
                "omni-1.2",
                Some(3),
                "9:16",
            )
            .await
            .unwrap();
        assert!(clip_path.is_file());

        let probe = probe_video_sync(&clip_path).unwrap();
        assert_eq!(probe.width, 1080);
        assert_eq!(probe.height, 1920);
        assert!(probe.has_audio, "Generated video clip MUST have built-in audio");
        assert_eq!(probe.audio_channels, 2);
    }

    #[tokio::test]
    async fn test_preflight_exposes_native_forensics_engine_and_rea_video_compat() {
        let runner = GflowRunner::new(true);
        let preflight = runner.preflight_check("default", false).await;

        assert_eq!(preflight["forensics_engine"]["installed"], true);
        assert_eq!(preflight["forensics_engine"]["mode"], "native-rust");
        assert!(preflight["rea_video"]["installed"].is_boolean());
        assert!(preflight["rea_video"].get("path").is_some());
    }
}

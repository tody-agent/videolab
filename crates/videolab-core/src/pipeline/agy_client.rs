use regex::{Regex, RegexBuilder};
use sha1::{Digest, Sha1};
use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;
use tokio::process::Command;
use tokio::sync::Semaphore;

const AUTH_ERROR_PATTERNS: [&str; 12] = [
    "not eligible",
    "accounts.google.com",
    "sign in",
    "log in",
    "login required",
    "auth required",
    "not authenticated",
    "authentication failed",
    "authentication required",
    "re-authenticate",
    "unauthorized",
    "unauthenticated",
];

const ENVELOPE_KEYS: [&str; 18] = [
    "response",
    "result",
    "text",
    "output",
    "content",
    "status",
    "subtype",
    "session_id",
    "conversation_id",
    "duration_ms",
    "usage",
    "stats",
    "type",
    "model",
    "metadata",
    "is_error",
    "num_turns",
    "total_cost_usd",
];

const ENVELOPE_TEXT_FIELDS: [&str; 5] = ["response", "result", "output", "content", "text"];

#[derive(Debug, Clone)]
pub struct AgyError {
    pub message: String,
    pub signed_out: bool,
}

impl std::fmt::Display for AgyError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.message)
    }
}

impl std::error::Error for AgyError {}

pub fn is_auth_error(text: &str) -> bool {
    let low = text.to_ascii_lowercase();
    AUTH_ERROR_PATTERNS.iter().any(|p| low.contains(p))
}

fn try_parse_object(text: &str) -> Option<serde_json::Map<String, serde_json::Value>> {
    match serde_json::from_str::<serde_json::Value>(text) {
        Ok(serde_json::Value::Object(map)) => Some(map),
        _ => None,
    }
}

fn extract_from_text(text: &str) -> Option<serde_json::Map<String, serde_json::Value>> {
    let stripped = text.trim();
    if stripped.is_empty() {
        return None;
    }
    if let Some(obj) = try_parse_object(stripped) {
        return Some(obj);
    }

    static FENCED_RE: OnceLock<Regex> = OnceLock::new();
    let re = FENCED_RE.get_or_init(|| {
        RegexBuilder::new(r"```(?:json)?\s*(.*?)\s*```")
            .dot_matches_new_line(true)
            .case_insensitive(true)
            .build()
            .unwrap()
    });
    for cap in re.captures_iter(stripped) {
        if let Some(m) = cap.get(1) {
            if let Some(obj) = try_parse_object(m.as_str().trim()) {
                return Some(obj);
            }
        }
    }

    // Scan for first valid JSON object starting at any '{'
    for (idx, ch) in stripped.char_indices() {
        if ch == '{' {
            let slice = &stripped[idx..];
            let mut stream =
                serde_json::Deserializer::from_str(slice).into_iter::<serde_json::Value>();
            if let Some(Ok(serde_json::Value::Object(map))) = stream.next() {
                return Some(map);
            }
        }
    }
    None
}

pub fn extract_json_object(
    raw: &str,
) -> Result<serde_json::Map<String, serde_json::Value>, AgyError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(AgyError {
            message: "Empty response from agy CLI".to_string(),
            signed_out: false,
        });
    }

    if let Some(direct) = try_parse_object(trimmed) {
        if direct.get("is_error").and_then(|v| v.as_bool()) == Some(true) {
            let msg = ["result", "error", "message"]
                .iter()
                .find_map(|k| direct.get(*k).and_then(|v| v.as_str()))
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or("agy CLI returned is_error=true");
            let truncated: String = msg.chars().take(400).collect();
            return Err(AgyError {
                signed_out: is_auth_error(&truncated),
                message: truncated,
            });
        }

        let env_set: HashSet<&str> = ENVELOPE_KEYS.into_iter().collect();
        if direct.keys().all(|k| env_set.contains(k.as_str())) {
            for field in ENVELOPE_TEXT_FIELDS {
                if let Some(inner) = direct.get(field).and_then(|v| v.as_str()) {
                    if let Some(unwrapped) = extract_from_text(inner) {
                        return Ok(unwrapped);
                    }
                }
            }
        }
        return Ok(direct);
    }

    if let Some(extracted) = extract_from_text(trimmed) {
        return Ok(extracted);
    }

    let snippet: String = trimmed.replace('\n', " ").chars().take(240).collect();
    Err(AgyError {
        message: format!("Could not extract JSON object from agy response: {snippet}"),
        signed_out: false,
    })
}

fn sanitize_staged_filename(index: usize, src: &Path) -> String {
    static SAFE_RE: OnceLock<Regex> = OnceLock::new();
    let re = SAFE_RE.get_or_init(|| Regex::new(r"[^A-Za-z0-9._-]+").unwrap());
    let raw_stem = src
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("media");
    let stem = re
        .replace_all(raw_stem, "_")
        .trim_matches(|c| c == '.' || c == '_')
        .to_string();
    let stem = if stem.is_empty() {
        "media".to_string()
    } else {
        stem
    };
    let ext = src
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| format!(".{}", e.to_ascii_lowercase()))
        .unwrap_or_default();
    let clean_ext = re.replace_all(&ext, "");
    let short_ext: String = clean_ext.chars().take(10).collect();
    format!("media_{index:02}_{stem}{short_ext}")
}

pub type AgyResponderFn = dyn Fn(&str, &[(PathBuf, String)]) -> Result<serde_json::Map<String, serde_json::Value>, AgyError>
    + Send
    + Sync;

#[derive(Clone)]
pub struct AgyClient {
    pub cache_dir: Option<PathBuf>,
    model: Arc<Mutex<String>>,
    pub timeout_sec: u64,
    pub bin_name: String,
    semaphore: Arc<Semaphore>,
    responder: Option<Arc<AgyResponderFn>>,
}

impl AgyClient {
    pub fn new(cache_dir: Option<PathBuf>, model: impl Into<String>) -> Self {
        Self {
            cache_dir,
            model: Arc::new(Mutex::new(model.into())),
            timeout_sec: 300,
            bin_name: "agy".to_string(),
            semaphore: Arc::new(Semaphore::new(2)),
            responder: None,
        }
    }

    pub fn with_responder(mut self, responder: Arc<AgyResponderFn>) -> Self {
        self.responder = Some(responder);
        self
    }

    pub fn set_model(&self, next_model: &str) {
        if let Ok(mut guard) = self.model.lock() {
            *guard = next_model.trim().to_string();
        }
    }

    pub fn get_model(&self) -> String {
        self.model
            .lock()
            .map(|g| g.clone())
            .unwrap_or_default()
    }

    pub fn has_responder(&self) -> bool {
        self.responder.is_some()
    }

    pub fn is_available(&self) -> bool {
        if self.responder.is_some() {
            return true;
        }
        which::which(&self.bin_name).is_ok()
    }

    fn compute_cache_key(&self, prompt: &str, media: &[(PathBuf, String)]) -> Result<String, AgyError> {
        let mut hasher = Sha1::new();
        hasher.update(prompt.as_bytes());
        hasher.update(b"\0");
        hasher.update(self.get_model().as_bytes());
        hasher.update(b"\0");
        for (path, label) in media {
            hasher.update(label.as_bytes());
            hasher.update(b"\0");
            let bytes = fs::read(path).map_err(|e| AgyError {
                message: format!("Failed reading media {}: {e}", path.display()),
                signed_out: false,
            })?;
            hasher.update(&bytes);
            hasher.update(b"\0");
        }
        Ok(hex::encode(hasher.finalize()))
    }

    fn read_cache(cache_file: &Path) -> Option<serde_json::Map<String, serde_json::Value>> {
        let raw = fs::read_to_string(cache_file).ok()?;
        try_parse_object(&raw)
    }

    fn write_cache(
        cache_file: &Path,
        payload: &serde_json::Map<String, serde_json::Value>,
    ) -> Result<(), String> {
        if let Some(parent) = cache_file.parent() {
            fs::create_dir_all(parent).map_err(|e| e.to_string())?;
            let serialized = serde_json::to_string_pretty(payload).map_err(|e| e.to_string())?;
            let tmp = tempfile::NamedTempFile::new_in(parent).map_err(|e| e.to_string())?;
            fs::write(tmp.path(), serialized).map_err(|e| e.to_string())?;
            tmp.persist(cache_file).map_err(|e| e.to_string())?;
        }
        Ok(())
    }

    pub async fn ask_json(
        &self,
        prompt: &str,
        media: &[(PathBuf, String)],
    ) -> Result<serde_json::Map<String, serde_json::Value>, AgyError> {
        for (p, _) in media {
            if !p.is_file() {
                return Err(AgyError {
                    message: format!("Media file does not exist: {}", p.display()),
                    signed_out: false,
                });
            }
        }

        let cache_file = if let Some(ref dir) = self.cache_dir {
            let digest = self.compute_cache_key(prompt, media)?;
            let path = dir.join(format!("{digest}.json"));
            if let Some(cached) = Self::read_cache(&path) {
                return Ok(cached);
            }
            Some(path)
        } else {
            None
        };

        let _permit = self.semaphore.acquire().await.map_err(|_| AgyError {
            message: "Semaphore closed".to_string(),
            signed_out: false,
        })?;

        if let Some(ref path) = cache_file {
            if let Some(cached) = Self::read_cache(path) {
                return Ok(cached);
            }
        }

        let parsed = if let Some(ref resp_fn) = self.responder {
            resp_fn(prompt, media)?
        } else {
            self.run_with_staging(prompt, media).await?
        };

        if let Some(ref path) = cache_file {
            let _ = Self::write_cache(path, &parsed);
        }
        Ok(parsed)
    }

    async fn run_with_staging(
        &self,
        prompt: &str,
        media: &[(PathBuf, String)],
    ) -> Result<serde_json::Map<String, serde_json::Value>, AgyError> {
        let bin = which::which(&self.bin_name).map_err(|_| AgyError {
            message: "agy CLI is not installed or not on PATH".to_string(),
            signed_out: false,
        })?;

        let tmp = tempfile::Builder::new()
            .prefix("videolab_agy_")
            .tempdir()
            .map_err(|e| AgyError {
                message: e.to_string(),
                signed_out: false,
            })?;

        let ask = if !media.is_empty() {
            let mut staged_lines = Vec::with_capacity(media.len());
            for (idx, (src, label)) in media.iter().enumerate() {
                let safe_name = sanitize_staged_filename(idx + 1, src);
                let dest = tmp.path().join(&safe_name);
                fs::copy(src, &dest).map_err(|e| AgyError {
                    message: format!("Failed staging media {}: {e}", src.display()),
                    signed_out: false,
                })?;
                staged_lines.push(format!("- {label}: `{safe_name}` (open using read_file)"));
            }
            format!(
                "Inspect the following local media files in the current directory using read_file before answering:\n{}\n\n{}",
                staged_lines.join("\n"),
                prompt
            )
        } else {
            prompt.to_string()
        };

        let model = self.get_model();
        let timeout_dur = Duration::from_secs(self.timeout_sec + 30);

        for attempt in 0..2 {
            let mut cmd = Command::new(&bin);
            cmd.current_dir(tmp.path()).args([
                "-p",
                &ask,
                "--output-format",
                "json",
                "--sandbox",
                "--print-timeout",
                &format!("{}s", self.timeout_sec),
            ]);
            if !model.is_empty() {
                cmd.args(["--model", &model]);
            }

            match tokio::time::timeout(timeout_dur, cmd.output()).await {
                Ok(Ok(output)) => {
                    let stdout = String::from_utf8_lossy(&output.stdout);
                    let stderr = String::from_utf8_lossy(&output.stderr);
                    if !output.status.success() {
                        let combined = format!("{}\n{}", stderr.trim(), stdout.trim());
                        let signed_out = is_auth_error(&combined);
                        let detail: String = combined.trim().chars().take(400).collect();
                        return Err(AgyError {
                            message: format!(
                                "agy CLI failed (exit {:?}): {}",
                                output.status.code(),
                                detail
                            ),
                            signed_out,
                        });
                    }
                    return extract_json_object(&stdout);
                }
                Ok(Err(e)) => {
                    return Err(AgyError {
                        message: format!("agy CLI failed to execute: {e}"),
                        signed_out: false,
                    });
                }
                Err(_) => {
                    if attempt == 1 {
                        return Err(AgyError {
                            message: format!(
                                "agy CLI timed out after {}s (retried once)",
                                self.timeout_sec
                            ),
                            signed_out: false,
                        });
                    }
                }
            }
        }
        Err(AgyError {
            message: "agy CLI did not return a result".to_string(),
            signed_out: false,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_extract_json_object_handles_envelope_and_fences() {
        let envelope = r#"{"type":"result","is_error":false,"result":"Here is JSON:\n```json\n{\"category\":\"Mỹ phẩm\",\"score\":95}\n```"}"#;
        let obj = extract_json_object(envelope).unwrap();
        assert_eq!(obj.get("category").and_then(|v| v.as_str()), Some("Mỹ phẩm"));
        assert_eq!(obj.get("score").and_then(|v| v.as_i64()), Some(95));

        let err_env = r#"{"is_error":true,"error":"Session unauthorized, please sign in"}"#;
        let err = extract_json_object(err_env).unwrap_err();
        assert!(err.signed_out);
    }
}

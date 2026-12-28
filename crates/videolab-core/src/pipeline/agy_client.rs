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

const ENVELOPE_KEYS: [&str; 22] = [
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
    "duration_seconds",
    "usage",
    "stats",
    "type",
    "model",
    "metadata",
    "is_error",
    "num_turns",
    "total_cost_usd",
    "structured_output",
    "json_schema",
    "error",
];

const ENVELOPE_META_KEYS: [&str; 12] = [
    "conversation_id",
    "session_id",
    "duration_seconds",
    "duration_ms",
    "num_turns",
    "usage",
    "stats",
    "subtype",
    "total_cost_usd",
    "is_error",
    "structured_output",
    "json_schema",
];

const ENVELOPE_TEXT_FIELDS: [&str; 5] = ["response", "result", "output", "content", "text"];
const CACHE_SCHEMA_VERSION: &[u8] = b"agy_cache_v2\0";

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

pub fn is_agy_envelope(obj: &serde_json::Map<String, serde_json::Value>) -> bool {
    if obj.is_empty() {
        return false;
    }
    let has_text_field = ENVELOPE_TEXT_FIELDS
        .iter()
        .any(|k| obj.get(*k).and_then(|v| v.as_str()).is_some());
    let has_structured = obj
        .get("structured_output")
        .and_then(|v| v.as_object())
        .is_some();
    let meta_set: HashSet<&str> = ENVELOPE_META_KEYS.into_iter().collect();
    let env_set: HashSet<&str> = ENVELOPE_KEYS.into_iter().collect();
    let has_meta = obj.keys().any(|k| meta_set.contains(k.as_str()));

    if obj.get("is_error").and_then(|v| v.as_bool()) == Some(true) {
        return true;
    }
    if has_structured && (has_meta || obj.contains_key("status")) {
        return true;
    }
    if has_text_field && has_meta {
        return true;
    }
    if obj.get("status").and_then(|v| v.as_str()).is_some()
        && (obj.contains_key("error") || has_text_field)
        && (has_meta || obj.keys().all(|k| k == "error" || env_set.contains(k.as_str())))
    {
        return true;
    }
    if obj.keys().all(|k| k == "error" || env_set.contains(k.as_str()))
        && (has_text_field || has_structured)
    {
        return true;
    }
    false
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

fn unwrap_agy_envelope(
    direct: serde_json::Map<String, serde_json::Value>,
) -> Result<serde_json::Map<String, serde_json::Value>, AgyError> {
    if direct.get("is_error").and_then(|v| v.as_bool()) == Some(true) {
        let msg = ["error", "result", "message", "response"]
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

    if is_agy_envelope(&direct) {
        if let Some(status_val) = direct.get("status").and_then(|v| v.as_str()) {
            let norm = status_val.trim().to_ascii_uppercase();
            if !norm.is_empty() && norm != "SUCCESS" && norm != "OK" {
                let msg = ["error", "result", "message", "response"]
                    .iter()
                    .find_map(|k| direct.get(*k).and_then(|v| v.as_str()))
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(ToString::to_string)
                    .unwrap_or_else(|| format!("agy CLI returned status={status_val}"));
                let truncated: String = msg.chars().take(400).collect();
                return Err(AgyError {
                    signed_out: is_auth_error(&truncated),
                    message: truncated,
                });
            }
        }

        if let Some(structured) = direct.get("structured_output").and_then(|v| v.as_object()) {
            return Ok(structured.clone());
        }

        let mut first_text = String::new();
        for field in ENVELOPE_TEXT_FIELDS {
            if let Some(inner) = direct.get(field).and_then(|v| v.as_str()) {
                if first_text.is_empty() && !inner.trim().is_empty() {
                    first_text = inner.trim().to_string();
                }
                if let Some(unwrapped) = extract_from_text(inner) {
                    return Ok(unwrapped);
                }
            }
        }

        let snippet: String = first_text.replace('\n', " ").chars().take(240).collect();
        return Err(AgyError {
            signed_out: is_auth_error(&first_text),
            message: format!(
                "agy response did not contain a JSON object: {}",
                if snippet.is_empty() {
                    "(empty response)"
                } else {
                    &snippet
                }
            ),
        });
    }

    Ok(direct)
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

    let mut direct = try_parse_object(trimmed);
    if direct.is_none() {
        for line in trimmed.lines().rev() {
            if let Some(cand) = try_parse_object(line.trim()) {
                if is_agy_envelope(&cand) {
                    direct = Some(cand);
                    break;
                }
            }
        }
    }

    if let Some(obj) = direct {
        return unwrap_agy_envelope(obj);
    }

    if let Some(extracted) = extract_from_text(trimmed) {
        if is_agy_envelope(&extracted) {
            return unwrap_agy_envelope(extracted);
        }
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
        hasher.update(CACHE_SCHEMA_VERSION);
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
        let parsed = try_parse_object(&raw)?;
        if is_agy_envelope(&parsed) {
            return None;
        }
        Some(parsed)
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

    #[tokio::test]
    async fn test_extract_json_unwraps_agy_164_envelope_and_rejects_poisoned_cache() {
        let real_agy_164 = serde_json::json!({
            "conversation_id": "055a398f-db14-4c5f-abbb-1bf03f8120a7",
            "status": "SUCCESS",
            "response": "```json\n{\"shots\": [{\"shot_index\": 1, \"script_vi\": \"Xin chào\"}]}\n```\n",
            "duration_seconds": 7.16,
            "num_turns": 1,
            "usage": { "input_tokens": 10415, "output_tokens": 657, "total_tokens": 11072 },
            "future_cli_field": "should-never-break-unwrapping"
        })
        .to_string();

        let unwrapped = extract_json_object(&real_agy_164).unwrap();
        assert_eq!(
            unwrapped["shots"][0]["script_vi"].as_str(),
            Some("Xin chào")
        );

        let noisy = format!("Loaded workspace skills\n{real_agy_164}");
        assert!(extract_json_object(&noisy).unwrap().contains_key("shots"));

        let structured = serde_json::json!({
            "conversation_id": "4e502687-290c-4030-b908-5ed6c68fa5dc",
            "status": "SUCCESS",
            "response": "{\"shots\":[{\"shot_index\":1}]}",
            "structured_output": { "shots": [{ "shot_index": 1 }] },
            "duration_seconds": 4.45,
            "num_turns": 1
        })
        .to_string();
        assert!(extract_json_object(&structured).unwrap().contains_key("shots"));

        let err_env = serde_json::json!({
            "conversation_id": "",
            "status": "ERROR",
            "response": "",
            "error": "invalid model selection",
            "duration_seconds": 0,
            "num_turns": 0
        })
        .to_string();
        assert!(extract_json_object(&err_env)
            .unwrap_err()
            .message
            .contains("invalid model"));

        let plain_text_env = serde_json::json!({
            "conversation_id": "abc-123",
            "status": "SUCCESS",
            "response": "Sorry, I could not open the video file.",
            "duration_seconds": 2.1,
            "num_turns": 1
        })
        .to_string();
        assert!(extract_json_object(&plain_text_env).is_err());

        // Poisoned cache file storing a raw agy envelope must be ignored and recomputed
        let tmp = tempfile::tempdir().unwrap();
        let cache_dir = tmp.path().join("agy_cache");
        fs::create_dir_all(&cache_dir).unwrap();
        let calls = Arc::new(Mutex::new(0usize));
        let calls_clone = calls.clone();
        let raw_clone = real_agy_164.clone();
        let client = AgyClient::new(Some(cache_dir.clone()), "").with_responder(Arc::new(
            move |_, _| {
                *calls_clone.lock().unwrap() += 1;
                extract_json_object(&raw_clone)
            },
        ));
        let key = client.compute_cache_key("Plan shots", &[]).unwrap();
        fs::write(cache_dir.join(format!("{key}.json")), &real_agy_164).unwrap();

        let res = client.ask_json("Plan shots", &[]).await.unwrap();
        assert_eq!(*calls.lock().unwrap(), 1);
        assert!(res.contains_key("shots"));
    }
}

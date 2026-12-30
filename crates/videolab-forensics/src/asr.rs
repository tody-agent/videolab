use std::fs::{self, File, OpenOptions};
use std::io::{BufReader, ErrorKind, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Instant, SystemTime};

use flate2::read::GzDecoder;
use sha2::{Digest, Sha256};

use crate::models::{
    AsrLanguageStatus, AsrModelSpec, AsrModelsStatus, AsrStatus, SpeechTranscript,
    TranscriptSegment,
};

pub const ASR_HF_MIRROR_BASE: &str = "https://huggingface.co/TelegramMessenger/TinyASR/resolve/0b8ad96c026b90e3d47e20fa2b3d7b0c87a68239/models";
pub const ASR_GH_MIRROR_BASE: &str = "https://raw.githubusercontent.com/dkaraush/tinyasr/c2e03f26442ab2e4b9e14c3919a85eede2f86d84/models";
pub const ASR_MAX_DECOMPRESSED_BYTES: u64 = 256 * 1024 * 1024;
pub const ASR_PRIORITY_LANGS: &[&str] = &["vi", "en", "zh"];

const CORE_VAD_FILE: &str = "silero_vad.onnx";
const CORE_LID_FILE: &str = "tinylid.bin";
const ENGINE_NAME: &str = "tinyasr";
const DECOMPRESS_BUF_BYTES: usize = 64 * 1024;
const LID_PRIMARY_THRESHOLD: f32 = 0.50;
const LID_RESTRICTED_THRESHOLD: f32 = 0.35;

const CORE_MODEL_SPECS: &[AsrModelSpec] = &[
    AsrModelSpec {
        id: "silero_vad",
        lang_code: None,
        tinyasr_lang: None,
        label_vi: "Silero VAD (phát hiện giọng nói)",
        filename: CORE_VAD_FILE,
        archive_name: "silero_vad.onnx.gz",
        download_mb: 1.9,
        decompressed_sha256: "f6f4407b41e05e277e7f5cfd9b9ae957b1dfe763c6076a934734c0b448e09b31",
    },
    AsrModelSpec {
        id: "tinylid",
        lang_code: None,
        tinyasr_lang: None,
        label_vi: "TinyLID (nhận diện ngôn ngữ)",
        filename: CORE_LID_FILE,
        archive_name: "tinylid.bin.gz",
        download_mb: 3.8,
        decompressed_sha256: "fd4535843d26625a3267b5ca269e145007c62188da718672930bb409653e64bc",
    },
];

const LANGUAGE_MODEL_SPECS: &[AsrModelSpec] = &[
    AsrModelSpec {
        id: "vi",
        lang_code: Some("vi"),
        tinyasr_lang: Some("vi"),
        label_vi: "Tiếng Việt",
        filename: "vi.tzf",
        archive_name: "vi.tzf.gz",
        download_mb: 35.1,
        decompressed_sha256: "6c4f2ad58ad6444bae8c636c98d0ed6ef8305f266bac5769d948dcb366ade31f",
    },
    AsrModelSpec {
        id: "en",
        lang_code: Some("en"),
        tinyasr_lang: Some("en"),
        label_vi: "Tiếng Anh",
        filename: "en-ru-uk.tzf",
        archive_name: "en-ru-uk.tzf.gz",
        download_mb: 33.4,
        decompressed_sha256: "78ab8bfdf294829dcc804ec9403283bb9ce4e69483ea59812c49ea5934b7ee69",
    },
    AsrModelSpec {
        id: "zh",
        lang_code: Some("zh"),
        tinyasr_lang: Some("zh-Hans"),
        label_vi: "Tiếng Trung",
        filename: "zh.tzf",
        archive_name: "zh.tzf.gz",
        download_mb: 37.2,
        decompressed_sha256: "77e634e6b16298862169df056b9f279dc9d4fd13f982eccc4f690c86a35e1bdd",
    },
];

pub struct AsrRunConfig<'a> {
    pub models_dir: &'a Path,
    pub preferred_languages: &'a [&'a str],
    pub fallback_language: Option<&'a str>,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum LanguageDecision {
    UseLanguage {
        lang: String,
        detected_language: String,
        confidence: Option<f64>,
    },
    NoSpeech,
    UnsupportedLanguage {
        detected_language: Option<String>,
        confidence: Option<f64>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct FileStamp {
    path: PathBuf,
    len: u64,
    modified: Option<SystemTime>,
}

struct LidCacheEntry {
    lid_stamp: FileStamp,
    vad_stamp: FileStamp,
    model: Arc<tinyasr::lid::Model>,
}

struct AsrModelCacheEntry {
    lang: String,
    asr_stamp: FileStamp,
    vad_stamp: FileStamp,
    models: Arc<tinyasr::Models>,
}

struct AsrCache {
    lid: Option<LidCacheEntry>,
    asr: Option<AsrModelCacheEntry>,
}

static ASR_CACHE: OnceLock<Mutex<AsrCache>> = OnceLock::new();

fn asr_cache() -> &'static Mutex<AsrCache> {
    ASR_CACHE.get_or_init(|| Mutex::new(AsrCache { lid: None, asr: None }))
}

fn asr_thread_count() -> usize {
    std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(1)
        .clamp(1, 4)
}

pub fn core_model_specs() -> &'static [AsrModelSpec] {
    CORE_MODEL_SPECS
}

pub fn language_model_specs() -> &'static [AsrModelSpec] {
    LANGUAGE_MODEL_SPECS
}

pub fn model_spec_for_language(code: &str) -> Option<&'static AsrModelSpec> {
    let trimmed = code.trim();
    LANGUAGE_MODEL_SPECS
        .iter()
        .find(|s| s.lang_code.is_some_and(|c| c.eq_ignore_ascii_case(trimmed)))
}

pub fn mirror_urls(spec: &AsrModelSpec) -> [String; 2] {
    [
        format!("{ASR_HF_MIRROR_BASE}/{}", spec.archive_name),
        format!("{ASR_GH_MIRROR_BASE}/{}", spec.archive_name),
    ]
}

fn is_valid_real_dir(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|m| m.file_type().is_dir())
}

fn is_valid_regular_file(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|m| m.file_type().is_file() && m.len() > 0)
}

fn file_stamp(path: &Path) -> Result<FileStamp, String> {
    let meta = fs::symlink_metadata(path)
        .map_err(|e| format!("không đọc được thông tin file {}: {e}", path.display()))?;
    if !meta.file_type().is_file() {
        return Err(format!(
            "đường dẫn mô hình không phải file thường: {}",
            path.display()
        ));
    }
    if meta.len() == 0 {
        return Err(format!("file mô hình rỗng: {}", path.display()));
    }
    Ok(FileStamp {
        path: path.to_path_buf(),
        len: meta.len(),
        modified: meta.modified().ok(),
    })
}

pub fn inspect_asr_models(models_dir: &Path) -> AsrModelsStatus {
    let dir_ok = is_valid_real_dir(models_dir);
    let core_ready = dir_ok
        && CORE_MODEL_SPECS
            .iter()
            .all(|spec| is_valid_regular_file(&models_dir.join(spec.filename)));

    let mut installed_languages = Vec::new();
    let mut available_languages = Vec::with_capacity(LANGUAGE_MODEL_SPECS.len());

    for spec in LANGUAGE_MODEL_SPECS {
        let code = spec.lang_code.unwrap_or(spec.id);
        let installed = dir_ok && is_valid_regular_file(&models_dir.join(spec.filename));
        if installed {
            installed_languages.push(code.to_string());
        }
        available_languages.push(AsrLanguageStatus {
            code: code.to_string(),
            label: spec.label_vi.to_string(),
            installed,
            size_mb: spec.download_mb,
        });
    }

    AsrModelsStatus {
        models_dir: models_dir.display().to_string(),
        core_ready,
        installed_languages,
        available_languages,
    }
}

fn constant_time_eq_bytes(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (&x, &y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

pub fn decompress_and_verify_gz_file(
    gz_path: &Path,
    dest_tmp: &Path,
    expected_sha256: &str,
    max_bytes: u64,
) -> Result<u64, String> {
    let expected_lower = expected_sha256.trim().to_ascii_lowercase();
    if expected_lower.len() != 64 || hex::decode(&expected_lower).is_err() {
        return Err("expected_sha256 must be a valid 64-character hex digest".to_string());
    }
    if !is_valid_regular_file(gz_path) {
        return Err(format!(
            "archive path is missing, empty, or not a regular file: {}",
            gz_path.display()
        ));
    }
    if fs::symlink_metadata(dest_tmp).is_ok_and(|m| m.file_type().is_symlink()) {
        return Err(format!(
            "refusing to write decompressed output through symlink: {}",
            dest_tmp.display()
        ));
    }

    let mut created = false;
    let result = (|| -> Result<u64, String> {
        let src = File::open(gz_path)
            .map_err(|e| format!("failed to open gzip archive {}: {e}", gz_path.display()))?;
        let mut decoder = GzDecoder::new(BufReader::new(src));

        let mut opts = OpenOptions::new();
        opts.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(0o600);
        }
        let mut out = opts
            .open(dest_tmp)
            .map_err(|e| format!("failed to create temp file {}: {e}", dest_tmp.display()))?;
        created = true;

        let mut hasher = Sha256::new();
        let mut buf = vec![0u8; DECOMPRESS_BUF_BYTES];
        let mut total: u64 = 0;

        loop {
            let n = match decoder.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => n,
                Err(e) if e.kind() == ErrorKind::Interrupted => continue,
                Err(e) => {
                    return Err(format!(
                        "gzip decompression failed for {}: {e}",
                        gz_path.display()
                    ));
                }
            };
            let next_total = total
                .checked_add(n as u64)
                .ok_or_else(|| "decompressed size overflow".to_string())?;
            if next_total > max_bytes {
                return Err(format!(
                    "decompressed payload exceeds cap ({next_total} > {max_bytes} bytes)"
                ));
            }
            hasher.update(&buf[..n]);
            out.write_all(&buf[..n]).map_err(|e| {
                format!(
                    "failed to write decompressed file {}: {e}",
                    dest_tmp.display()
                )
            })?;
            total = next_total;
        }

        out.flush()
            .map_err(|e| format!("failed to flush {}: {e}", dest_tmp.display()))?;
        drop(out);

        let actual_lower = hex::encode(hasher.finalize());
        if !constant_time_eq_bytes(actual_lower.as_bytes(), expected_lower.as_bytes()) {
            return Err(format!(
                "SHA-256 mismatch for {}: expected {expected_lower}, got {actual_lower}",
                gz_path.display()
            ));
        }

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(dest_tmp, fs::Permissions::from_mode(0o600)).map_err(|e| {
                format!("failed to chmod 0600 on {}: {e}", dest_tmp.display())
            })?;
        }

        Ok(total)
    })();

    if result.is_err() && created {
        let _ = fs::remove_file(dest_tmp);
    }
    result
}

pub fn join_tinyasr_words(words: &[tinyasr::Word]) -> String {
    let mut out = String::new();
    for w in words {
        let t = w.text.trim();
        if t.is_empty() {
            continue;
        }
        if !out.is_empty() && !w.join {
            out.push(' ');
        }
        out.push_str(t);
    }
    out
}

pub fn align_words_to_shots(
    words: &[tinyasr::Word],
    shot_bounds: &[(f64, f64)],
) -> Vec<Option<String>> {
    if shot_bounds.is_empty() {
        return Vec::new();
    }
    let mut buckets: Vec<Vec<tinyasr::Word>> = vec![Vec::new(); shot_bounds.len()];
    let last_idx = shot_bounds.len() - 1;

    for w in words {
        if w.text.trim().is_empty() {
            continue;
        }
        let mid = (w.start as f64 + w.end as f64) * 0.5;
        if !mid.is_finite() {
            continue;
        }
        for (i, &(start, end)) in shot_bounds.iter().enumerate() {
            let in_shot = if i == last_idx {
                // Allow a small margin past the final shot boundary for tinyasr's 40 ms frame padding.
                mid >= start - 1e-6 && mid <= end + 0.05
            } else {
                mid >= start - 1e-6 && mid < end - 1e-6
            };
            if in_shot {
                buckets[i].push(w.clone());
                break;
            }
        }
    }

    buckets
        .into_iter()
        .map(|ws| {
            let joined = join_tinyasr_words(&ws);
            if joined.is_empty() {
                None
            } else {
                Some(joined)
            }
        })
        .collect()
}

fn normalize_supported_lang(raw: &str, allowed: &[&str]) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let base = trimmed.split(['-', '_']).next().unwrap_or(trimmed);
    if allowed.iter().any(|c| c.eq_ignore_ascii_case(base)) {
        model_spec_for_language(base).and_then(|s| s.lang_code.map(str::to_string))
    } else {
        None
    }
}

pub(crate) fn resolve_language_decision(
    unrestricted: Option<(&str, f32)>,
    restricted: Option<(&str, f32)>,
    preferred_languages: &[&str],
    fallback_language: Option<&str>,
) -> LanguageDecision {
    let Some((raw_lang, raw_p)) = unrestricted else {
        return LanguageDecision::NoSpeech;
    };
    let allowed = if preferred_languages.is_empty() {
        ASR_PRIORITY_LANGS
    } else {
        preferred_languages
    };

    if raw_p >= LID_PRIMARY_THRESHOLD {
        if let Some(lang) = normalize_supported_lang(raw_lang, allowed) {
            return LanguageDecision::UseLanguage {
                detected_language: lang.clone(),
                lang,
                confidence: Some(raw_p as f64),
            };
        }
        return LanguageDecision::UnsupportedLanguage {
            detected_language: Some(raw_lang.to_string()),
            confidence: Some(raw_p as f64),
        };
    }

    if let Some((r_lang, r_p)) = restricted {
        if r_p >= LID_RESTRICTED_THRESHOLD {
            if let Some(lang) = normalize_supported_lang(r_lang, allowed) {
                return LanguageDecision::UseLanguage {
                    detected_language: lang.clone(),
                    lang,
                    confidence: Some(r_p as f64),
                };
            }
        }
    }

    if let Some(fb) = fallback_language
        .and_then(|f| f.trim().split(['-', '_']).next())
        .and_then(model_spec_for_language)
        .and_then(|s| s.lang_code)
    {
        return LanguageDecision::UseLanguage {
            lang: fb.to_string(),
            detected_language: raw_lang.to_string(),
            confidence: Some(raw_p as f64),
        };
    }

    LanguageDecision::UnsupportedLanguage {
        detected_language: Some(raw_lang.to_string()),
        confidence: Some(raw_p as f64),
    }
}

fn is_cjk(c: char) -> bool {
    matches!(
        c as u32,
        0x3400..=0x4DBF
            | 0x4E00..=0x9FFF
            | 0xF900..=0xFAFF
            | 0x3040..=0x30FF
            | 0xAC00..=0xD7AF
    )
}

fn count_words_cjk_aware(text: &str) -> usize {
    let mut count = 0usize;
    for token in text.split_whitespace() {
        if token.chars().any(is_cjk) {
            count += token.chars().filter(|c| c.is_alphanumeric()).count();
        } else if token.chars().any(|c| c.is_alphanumeric()) {
            count += 1;
        }
    }
    count
}

fn get_or_load_lid(models_dir: &Path) -> Result<Arc<tinyasr::lid::Model>, String> {
    let lid_path = models_dir.join(CORE_LID_FILE);
    let vad_path = models_dir.join(CORE_VAD_FILE);
    let lid_stamp = file_stamp(&lid_path)?;
    let vad_stamp = file_stamp(&vad_path)?;

    let mut cache = asr_cache().lock().unwrap_or_else(|e| e.into_inner());
    if let Some(ref entry) = cache.lid {
        if entry.lid_stamp == lid_stamp && entry.vad_stamp == vad_stamp {
            return Ok(Arc::clone(&entry.model));
        }
    }

    let mut model =
        tinyasr::lid::Model::from_file(&lid_path).map_err(|e| format!("tinylid load failed: {e}"))?;
    let vad_bytes =
        fs::read(&vad_path).map_err(|e| format!("failed to read {}: {e}", vad_path.display()))?;
    model
        .set_vad(&vad_bytes)
        .map_err(|e| format!("silero vad load failed for tinylid: {e}"))?;
    model.set_threads(asr_thread_count());

    let arc = Arc::new(model);
    cache.lid = Some(LidCacheEntry {
        lid_stamp,
        vad_stamp,
        model: Arc::clone(&arc),
    });
    Ok(arc)
}

fn get_or_load_models(
    models_dir: &Path,
    lang: &str,
    filename: &str,
) -> Result<Arc<tinyasr::Models>, String> {
    let asr_path = models_dir.join(filename);
    let vad_path = models_dir.join(CORE_VAD_FILE);
    let asr_stamp = file_stamp(&asr_path)?;
    let vad_stamp = file_stamp(&vad_path)?;

    let mut cache = asr_cache().lock().unwrap_or_else(|e| e.into_inner());
    if let Some(ref entry) = cache.asr {
        if entry.lang == lang && entry.asr_stamp == asr_stamp && entry.vad_stamp == vad_stamp {
            return Ok(Arc::clone(&entry.models));
        }
    }

    // Evict previous language recognizer first so peak RAM stays bounded to at most 1 .tzf model.
    cache.asr = None;
    let mut models = tinyasr::Models::load_file(&asr_path, &vad_path)
        .map_err(|e| format!("tinyasr load failed for {filename}: {e}"))?;
    models.set_threads(asr_thread_count());

    let arc = Arc::new(models);
    cache.asr = Some(AsrModelCacheEntry {
        lang: lang.to_string(),
        asr_stamp,
        vad_stamp,
        models: Arc::clone(&arc),
    });
    Ok(arc)
}

fn empty_transcript(
    status: AsrStatus,
    detected_language: Option<String>,
    language_confidence: Option<f64>,
    asr_ms: u64,
    note_vi: Option<String>,
) -> SpeechTranscript {
    SpeechTranscript {
        engine: ENGINE_NAME.to_string(),
        status,
        detected_language,
        language_confidence,
        full_text: String::new(),
        segments: Vec::new(),
        word_count: 0,
        words_per_sec: None,
        asr_ms,
        note_vi,
    }
}

fn collect_piece(
    piece: Vec<tinyasr::Word>,
    segments: &mut Vec<TranscriptSegment>,
    all_words: &mut Vec<tinyasr::Word>,
) {
    let text = join_tinyasr_words(&piece);
    if !text.is_empty() {
        if let (Some(first), Some(last)) = (piece.first(), piece.last()) {
            segments.push(TranscriptSegment {
                start_sec: first.start as f64,
                end_sec: last.end as f64,
                text,
            });
        }
    }
    all_words.extend(piece);
}

pub fn transcribe_pcm_22k(
    pcm_22k: &[f32],
    sample_rate: u32,
    cfg: &AsrRunConfig<'_>,
) -> (SpeechTranscript, Vec<tinyasr::Word>) {
    let started = Instant::now();
    let elapsed_ms = || started.elapsed().as_millis() as u64;

    let status = inspect_asr_models(cfg.models_dir);
    if !status.core_ready {
        return (
            empty_transcript(
                AsrStatus::ModelNotInstalled,
                None,
                None,
                elapsed_ms(),
                Some(
                    "Chưa tải gói phân tích lời thoại cục bộ (tinyasr). Vào mục Kết nối & Tín dụng để tải mô hình."
                        .to_string(),
                ),
            ),
            Vec::new(),
        );
    }

    if pcm_22k.is_empty() || sample_rate == 0 {
        return (
            empty_transcript(
                AsrStatus::NoSpeech,
                Some("silent".to_string()),
                None,
                elapsed_ms(),
                Some("Không phát hiện lời thoại rõ ràng trong video.".to_string()),
            ),
            Vec::new(),
        );
    }

    let pcm_16k = if sample_rate == tinyasr::SAMPLE_RATE {
        pcm_22k.to_vec()
    } else {
        tinyasr::lid::resample(pcm_22k, sample_rate, tinyasr::SAMPLE_RATE)
    };
    if pcm_16k.is_empty() {
        return (
            empty_transcript(
                AsrStatus::Error,
                None,
                None,
                elapsed_ms(),
                Some(format!(
                    "Không thể chuyển mẫu âm thanh từ {sample_rate} Hz sang {} Hz.",
                    tinyasr::SAMPLE_RATE
                )),
            ),
            Vec::new(),
        );
    }

    let lid = match get_or_load_lid(cfg.models_dir) {
        Ok(m) => m,
        Err(e) => {
            return (
                empty_transcript(
                    AsrStatus::Error,
                    None,
                    None,
                    elapsed_ms(),
                    Some(format!("Lỗi nạp mô hình nhận diện ngôn ngữ (tinylid): {e}")),
                ),
                Vec::new(),
            );
        }
    };

    let unrestricted = lid.detect(&pcm_16k, &[]);
    let restricted = match unrestricted {
        Some((_, p)) if p < LID_PRIMARY_THRESHOLD => {
            let candidates = if cfg.preferred_languages.is_empty() {
                ASR_PRIORITY_LANGS
            } else {
                cfg.preferred_languages
            };
            lid.detect(&pcm_16k, candidates)
        }
        _ => None,
    };

    let decision = resolve_language_decision(
        unrestricted.as_ref().map(|(l, p)| (l.as_str(), *p)),
        restricted.as_ref().map(|(l, p)| (l.as_str(), *p)),
        cfg.preferred_languages,
        cfg.fallback_language,
    );

    let (target_lang, detected_language, language_confidence) = match decision {
        LanguageDecision::NoSpeech => {
            return (
                empty_transcript(
                    AsrStatus::NoSpeech,
                    Some("silent".to_string()),
                    None,
                    elapsed_ms(),
                    Some("Không phát hiện lời thoại rõ ràng trong video.".to_string()),
                ),
                Vec::new(),
            );
        }
        LanguageDecision::UnsupportedLanguage {
            detected_language,
            confidence,
        } => {
            let label = detected_language.as_deref().unwrap_or("không rõ");
            return (
                empty_transcript(
                    AsrStatus::UnsupportedLanguage,
                    detected_language.clone(),
                    confidence,
                    elapsed_ms(),
                    Some(format!(
                        "Ngôn ngữ phát hiện ({label}) chưa nằm trong nhóm hỗ trợ ưu tiên (VI/EN/ZH)."
                    )),
                ),
                Vec::new(),
            );
        }
        LanguageDecision::UseLanguage {
            lang,
            detected_language,
            confidence,
        } => (lang, detected_language, confidence),
    };

    let Some(spec) = model_spec_for_language(&target_lang) else {
        return (
            empty_transcript(
                AsrStatus::UnsupportedLanguage,
                Some(detected_language),
                language_confidence,
                elapsed_ms(),
                Some(format!(
                    "Ngôn ngữ '{target_lang}' chưa có gói mô hình được hỗ trợ."
                )),
            ),
            Vec::new(),
        );
    };

    if !is_valid_regular_file(&cfg.models_dir.join(spec.filename)) {
        return (
            empty_transcript(
                AsrStatus::ModelNotInstalled,
                Some(detected_language.clone()),
                language_confidence,
                elapsed_ms(),
                Some(format!(
                    "Đã nhận diện ngôn ngữ '{detected_language}' nhưng chưa tải gói mô hình {}. Vào mục Kết nối & Tín dụng để tải.",
                    spec.label_vi
                )),
            ),
            Vec::new(),
        );
    }

    let models = match get_or_load_models(cfg.models_dir, &target_lang, spec.filename) {
        Ok(m) => m,
        Err(e) => {
            return (
                empty_transcript(
                    AsrStatus::Error,
                    Some(detected_language),
                    language_confidence,
                    elapsed_ms(),
                    Some(format!("Lỗi nạp mô hình nhận dạng lời thoại (tinyasr): {e}")),
                ),
                Vec::new(),
            );
        }
    };

    let tinyasr_lang = spec.tinyasr_lang.unwrap_or(&target_lang);
    let mut tx = match tinyasr::Transcription::new(&models, tinyasr_lang, tinyasr::DEFAULT_BEAM) {
        Ok(t) => t,
        Err(e) => {
            return (
                empty_transcript(
                    AsrStatus::Error,
                    Some(detected_language),
                    language_confidence,
                    elapsed_ms(),
                    Some(format!("Lỗi khởi tạo phiên nhận dạng tinyasr: {e}")),
                ),
                Vec::new(),
            );
        }
    };

    let mut segments = Vec::new();
    let mut all_words = Vec::new();
    let chunk_size = tinyasr::SAMPLE_RATE as usize;

    for chunk in pcm_16k.chunks(chunk_size) {
        tx.push(chunk);
        for piece in tx.by_ref() {
            collect_piece(piece, &mut segments, &mut all_words);
        }
    }
    tx.finish();
    for piece in tx {
        collect_piece(piece, &mut segments, &mut all_words);
    }

    let full_text = join_tinyasr_words(&all_words);
    if full_text.is_empty() {
        return (
            empty_transcript(
                AsrStatus::NoSpeech,
                Some(detected_language),
                language_confidence,
                elapsed_ms(),
                Some("Không phát hiện lời thoại rõ ràng trong video.".to_string()),
            ),
            Vec::new(),
        );
    }

    let word_count = count_words_cjk_aware(&full_text);
    let duration_sec = pcm_22k.len() as f64 / sample_rate as f64;
    let words_per_sec = if word_count > 0 && duration_sec > 0.0 && duration_sec.is_finite() {
        Some(word_count as f64 / duration_sec)
    } else {
        None
    };

    (
        SpeechTranscript {
            engine: ENGINE_NAME.to_string(),
            status: AsrStatus::Ok,
            detected_language: Some(detected_language),
            language_confidence,
            full_text,
            segments,
            word_count,
            words_per_sec,
            asr_ms: elapsed_ms(),
            note_vi: None,
        },
        all_words,
    )
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::io::Write;

    use flate2::write::GzEncoder;
    use flate2::Compression;
    use sha2::{Digest, Sha256};

    use super::*;
    use crate::models::AsrStatus;

    fn write_gz(path: &Path, payload: &[u8]) {
        let f = fs::File::create(path).unwrap();
        let mut enc = GzEncoder::new(f, Compression::default());
        enc.write_all(payload).unwrap();
        enc.finish().unwrap();
    }

    fn sha256_hex(bytes: &[u8]) -> String {
        hex::encode(Sha256::digest(bytes))
    }

    #[test]
    fn test_manifest_specs_have_valid_sha256_and_pinned_mirrors() {
        let core = core_model_specs();
        let langs = language_model_specs();
        assert_eq!(core.len(), 2);
        assert_eq!(langs.len(), 3);

        let expected = [
            (
                "silero_vad.onnx",
                "f6f4407b41e05e277e7f5cfd9b9ae957b1dfe763c6076a934734c0b448e09b31",
            ),
            (
                "tinylid.bin",
                "fd4535843d26625a3267b5ca269e145007c62188da718672930bb409653e64bc",
            ),
            (
                "vi.tzf",
                "6c4f2ad58ad6444bae8c636c98d0ed6ef8305f266bac5769d948dcb366ade31f",
            ),
            (
                "en-ru-uk.tzf",
                "78ab8bfdf294829dcc804ec9403283bb9ce4e69483ea59812c49ea5934b7ee69",
            ),
            (
                "zh.tzf",
                "77e634e6b16298862169df056b9f279dc9d4fd13f982eccc4f690c86a35e1bdd",
            ),
        ];

        let all: Vec<&AsrModelSpec> = core.iter().chain(langs.iter()).collect();
        assert_eq!(all.len(), expected.len());
        for (spec, (fname, digest)) in all.iter().zip(expected.iter()) {
            assert_eq!(spec.filename, *fname);
            assert_eq!(spec.decompressed_sha256, *digest);
            assert_eq!(spec.decompressed_sha256.len(), 64);
            let urls = mirror_urls(spec);
            assert_eq!(
                urls[0],
                format!("{ASR_HF_MIRROR_BASE}/{}", spec.archive_name)
            );
            assert_eq!(
                urls[1],
                format!("{ASR_GH_MIRROR_BASE}/{}", spec.archive_name)
            );
            assert!(urls[0].contains("0b8ad96c026b90e3d47e20fa2b3d7b0c87a68239"));
            assert!(urls[1].contains("c2e03f26442ab2e4b9e14c3919a85eede2f86d84"));
        }

        assert_eq!(model_spec_for_language("vi").unwrap().filename, "vi.tzf");
        assert_eq!(
            model_spec_for_language("en").unwrap().filename,
            "en-ru-uk.tzf"
        );
        assert_eq!(model_spec_for_language("zh").unwrap().filename, "zh.tzf");
        assert_eq!(
            model_spec_for_language("zh").unwrap().tinyasr_lang,
            Some("zh-Hans")
        );
        assert!(model_spec_for_language("ko").is_none());
    }

    #[test]
    fn test_inspect_asr_models_rejects_symlinks_and_empty_files() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();

        fs::write(dir.join("silero_vad.onnx"), b"vad-bytes").unwrap();
        fs::write(dir.join("tinylid.bin"), b"lid-bytes").unwrap();
        fs::write(dir.join("vi.tzf"), b"vi-bytes").unwrap();
        fs::write(dir.join("zh.tzf"), b"").unwrap(); // 0-byte must be rejected

        let target = dir.join("real_en.tzf");
        fs::write(&target, b"en-bytes").unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(&target, dir.join("en-ru-uk.tzf")).unwrap();

        let status = inspect_asr_models(dir);
        assert!(status.core_ready);
        assert_eq!(status.installed_languages, vec!["vi".to_string()]);
        assert_eq!(status.available_languages.len(), 3);
    }

    #[test]
    fn test_decompress_and_verify_rejects_bad_sha256_and_oversized_payload() {
        let tmp = tempfile::tempdir().unwrap();
        let payload = b"tinyasr verified decompression payload";
        let expected_sha = sha256_hex(payload);

        let gz_path = tmp.path().join("model.bin.gz");
        write_gz(&gz_path, payload);

        let dest_ok = tmp.path().join("model.bin");
        let written =
            decompress_and_verify_gz_file(&gz_path, &dest_ok, &expected_sha, 1024).unwrap();
        assert_eq!(written, payload.len() as u64);
        assert_eq!(fs::read(&dest_ok).unwrap(), payload);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(&dest_ok).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o600);
        }

        let dest_bad_sha = tmp.path().join("bad_sha.bin");
        let bad_sha = "0".repeat(64);
        assert!(decompress_and_verify_gz_file(&gz_path, &dest_bad_sha, &bad_sha, 1024).is_err());
        assert!(!dest_bad_sha.exists());

        let big_payload = vec![b'A'; 128];
        let big_sha = sha256_hex(&big_payload);
        let big_gz = tmp.path().join("big.bin.gz");
        write_gz(&big_gz, &big_payload);

        let dest_big = tmp.path().join("big.bin");
        assert!(decompress_and_verify_gz_file(&big_gz, &dest_big, &big_sha, 64).is_err());
        assert!(!dest_big.exists());
    }

    #[test]
    fn test_decompress_and_verify_preserves_preexisting_dest_tmp() {
        let tmp = tempfile::tempdir().unwrap();
        let payload = b"tinyasr valid payload";
        let expected_sha = sha256_hex(payload);

        let existing_content = b"pre-existing-untouched-bytes";
        let dest_tmp = tmp.path().join("existing.tmp");
        fs::write(&dest_tmp, existing_content).unwrap();

        // Missing gz_path must return Err and leave pre-existing dest_tmp intact.
        let missing_gz = tmp.path().join("does_not_exist.gz");
        assert!(decompress_and_verify_gz_file(&missing_gz, &dest_tmp, &expected_sha, 1024).is_err());
        assert_eq!(fs::read(&dest_tmp).unwrap(), existing_content);

        // Valid gz_path with pre-existing dest_tmp must return Err (create_new) without overwriting.
        let valid_gz = tmp.path().join("valid.bin.gz");
        write_gz(&valid_gz, payload);
        assert!(decompress_and_verify_gz_file(&valid_gz, &dest_tmp, &expected_sha, 1024).is_err());
        assert_eq!(fs::read(&dest_tmp).unwrap(), existing_content);
    }

    #[test]
    fn test_join_words_cjk_and_vi_and_align_shot_boundaries() {
        let zh_words = vec![
            tinyasr::Word {
                text: "你".to_string(),
                start: 0.2,
                end: 0.5,
                join: false,
            },
            tinyasr::Word {
                text: "好".to_string(),
                start: 0.5,
                end: 0.9,
                join: true,
            },
        ];
        assert_eq!(join_tinyasr_words(&zh_words), "你好");

        let vi_words = vec![
            tinyasr::Word {
                text: "Sản".to_string(),
                start: 0.1,
                end: 0.5,
                join: false,
            },
            tinyasr::Word {
                text: "phẩm".to_string(),
                start: 0.6,
                end: 1.0,
                join: false,
            },
            tinyasr::Word {
                text: "dịu".to_string(),
                start: 3.1,
                end: 3.5,
                join: false,
            },
            tinyasr::Word {
                text: "nhẹ.".to_string(),
                start: 5.8,
                end: 6.2, // midpoint == 6.0, exactly on final shot end_sec
                join: false,
            },
        ];
        assert_eq!(join_tinyasr_words(&vi_words), "Sản phẩm dịu nhẹ.");

        let aligned = align_words_to_shots(&vi_words, &[(0.0, 3.0), (3.0, 6.0)]);
        assert_eq!(
            aligned,
            vec![
                Some("Sản phẩm".to_string()),
                Some("dịu nhẹ.".to_string()),
            ]
        );
    }

    #[test]
    fn test_resolve_language_decision_branches() {
        assert_eq!(
            resolve_language_decision(None, None, ASR_PRIORITY_LANGS, None),
            LanguageDecision::NoSpeech
        );

        assert_eq!(
            resolve_language_decision(Some(("ko", 0.82)), None, ASR_PRIORITY_LANGS, None),
            LanguageDecision::UnsupportedLanguage {
                detected_language: Some("ko".to_string()),
                confidence: Some(0.82_f32 as f64),
            }
        );

        assert_eq!(
            resolve_language_decision(Some(("zh-Hant", 0.91)), None, ASR_PRIORITY_LANGS, None),
            LanguageDecision::UseLanguage {
                lang: "zh".to_string(),
                detected_language: "zh".to_string(),
                confidence: Some(0.91_f32 as f64),
            }
        );

        assert_eq!(
            resolve_language_decision(
                Some(("fr", 0.30)),
                Some(("vi", 0.42)),
                ASR_PRIORITY_LANGS,
                None
            ),
            LanguageDecision::UseLanguage {
                lang: "vi".to_string(),
                detected_language: "vi".to_string(),
                confidence: Some(0.42_f32 as f64),
            }
        );

        let fb = resolve_language_decision(
            Some(("fr", 0.25)),
            Some(("vi", 0.28)),
            ASR_PRIORITY_LANGS,
            Some("vi"),
        );
        match fb {
            LanguageDecision::UseLanguage { lang, .. } => assert_eq!(lang, "vi"),
            other => panic!("expected fallback UseLanguage(vi), got {other:?}"),
        }
    }

    #[test]
    fn test_transcribe_pcm_22k_degrades_gracefully_when_models_missing() {
        let tmp = tempfile::tempdir().unwrap();
        let cfg = AsrRunConfig {
            models_dir: tmp.path(),
            preferred_languages: ASR_PRIORITY_LANGS,
            fallback_language: None,
        };
        let pcm = vec![0.0_f32; 22_050];
        let (transcript, words) = transcribe_pcm_22k(&pcm, 22_050, &cfg);
        assert_eq!(transcript.status, AsrStatus::ModelNotInstalled);
        assert!(words.is_empty());
        assert!(transcript
            .note_vi
            .as_deref()
            .is_some_and(|n| n.contains("Kết nối")));
    }

    #[test]
    fn test_count_words_cjk_aware() {
        assert_eq!(count_words_cjk_aware("你好，世界！"), 4);
        assert_eq!(count_words_cjk_aware("Sản phẩm dịu nhẹ."), 4);
        assert_eq!(count_words_cjk_aware("你好 hello world"), 4);
        assert_eq!(count_words_cjk_aware("..."), 0);
    }
}

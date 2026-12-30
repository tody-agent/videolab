use std::collections::HashSet;
use std::ffi::OsString;
use std::fs;
use std::future::Future;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::OnceLock;
use tokio::process::Command;
use uuid::Uuid;
use videolab_forensics::asr::{
    core_model_specs, decompress_and_verify_gz_file, mirror_urls, model_spec_for_language,
    ASR_MAX_DECOMPRESSED_BYTES,
};
use videolab_forensics::AsrModelSpec;

const FFMPEG_STATIC_RELEASE_BASE: &str =
    "https://github.com/eugeneware/ffmpeg-static/releases/download/b6.1.1";
const YTDLP_RELEASE_BASE: &str = "https://github.com/yt-dlp/yt-dlp/releases/latest/download";

static ASR_INSTALL_LOCK: OnceLock<tokio::sync::Mutex<()>> = OnceLock::new();

fn asr_install_lock() -> &'static tokio::sync::Mutex<()> {
    ASR_INSTALL_LOCK.get_or_init(|| tokio::sync::Mutex::new(()))
}

struct TempFileGuard(PathBuf);

impl Drop for TempFileGuard {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

pub struct ToolDownloadSpec {
    pub name: &'static str,
    pub binary_filename: &'static str,
    pub url: String,
}

pub fn resolve_platform_tool_specs() -> Result<Vec<ToolDownloadSpec>, String> {
    let (ffmpeg_asset, ffprobe_asset, bin_ext, ytdlp_asset, ytdlp_filename) =
        if cfg!(target_os = "macos") {
            if cfg!(target_arch = "aarch64") {
                (
                    "ffmpeg-darwin-arm64",
                    "ffprobe-darwin-arm64",
                    "",
                    "yt-dlp_macos",
                    "yt-dlp",
                )
            } else {
                (
                    "ffmpeg-darwin-x64",
                    "ffprobe-darwin-x64",
                    "",
                    "yt-dlp_macos",
                    "yt-dlp",
                )
            }
        } else if cfg!(target_os = "windows") {
            (
                "ffmpeg-win32-x64",
                "ffprobe-win32-x64",
                ".exe",
                "yt-dlp.exe",
                "yt-dlp.exe",
            )
        } else if cfg!(target_os = "linux") {
            if cfg!(target_arch = "aarch64") {
                (
                    "ffmpeg-linux-arm64",
                    "ffprobe-linux-arm64",
                    "",
                    "yt-dlp_linux_aarch64",
                    "yt-dlp",
                )
            } else {
                (
                    "ffmpeg-linux-x64",
                    "ffprobe-linux-x64",
                    "",
                    "yt-dlp_linux",
                    "yt-dlp",
                )
            }
        } else {
            return Err("Hệ điều hành hiện tại chưa hỗ trợ tải tự động binary.".to_string());
        };

    let ffmpeg_filename: &'static str = if bin_ext == ".exe" {
        "ffmpeg.exe"
    } else {
        "ffmpeg"
    };
    let ffprobe_filename: &'static str = if bin_ext == ".exe" {
        "ffprobe.exe"
    } else {
        "ffprobe"
    };

    Ok(vec![
        ToolDownloadSpec {
            name: "ffmpeg",
            binary_filename: ffmpeg_filename,
            url: format!("{FFMPEG_STATIC_RELEASE_BASE}/{ffmpeg_asset}"),
        },
        ToolDownloadSpec {
            name: "ffprobe",
            binary_filename: ffprobe_filename,
            url: format!("{FFMPEG_STATIC_RELEASE_BASE}/{ffprobe_asset}"),
        },
        ToolDownloadSpec {
            name: "yt-dlp",
            binary_filename: ytdlp_filename,
            url: format!("{YTDLP_RELEASE_BASE}/{ytdlp_asset}"),
        },
    ])
}

async fn download_executable(url: &str, dest: &Path) -> Result<(), String> {
    if let Some(parent) = dest.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("Không thể tạo thư mục bin: {e}"))?;
    }
    let tmp_dest = dest.with_extension("downloading");
    let _ = fs::remove_file(&tmp_dest);

    let out = Command::new("curl")
        .args([
            "-fL",
            "--retry",
            "2",
            "--connect-timeout",
            "20",
            "--max-time",
            "300",
            "-o",
        ])
        .arg(&tmp_dest)
        .arg(url)
        .output()
        .await
        .map_err(|e| format!("Không thể gọi curl để tải {url}: {e}"))?;

    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr);
        let _ = fs::remove_file(&tmp_dest);
        return Err(format!(
            "Tải công cụ thất bại ({url}): {}",
            stderr.trim().chars().take(200).collect::<String>()
        ));
    }

    let meta = fs::metadata(&tmp_dest).map_err(|e| e.to_string())?;
    if meta.len() < 64 * 1024 {
        let _ = fs::remove_file(&tmp_dest);
        return Err(format!("File tải về quá nhỏ hoặc không hợp lệ ({url})"));
    }

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let perms = fs::Permissions::from_mode(0o755);
        fs::set_permissions(&tmp_dest, perms).map_err(|e| e.to_string())?;
    }

    if cfg!(target_os = "macos") {
        let _ = Command::new("xattr")
            .arg("-c")
            .arg(&tmp_dest)
            .output()
            .await;
        let _ = Command::new("/usr/bin/codesign")
            .args(["--force", "--sign", "-"])
            .arg(&tmp_dest)
            .output()
            .await;
    }

    fs::rename(&tmp_dest, dest).map_err(|e| format!("Không thể lưu binary {}: {e}", dest.display()))
}

pub async fn install_missing_media_tools(bin_dir: &Path) -> Result<Vec<String>, String> {
    fs::create_dir_all(bin_dir).map_err(|e| e.to_string())?;
    let specs = resolve_platform_tool_specs()?;
    let mut installed = Vec::new();

    for spec in specs {
        let already_found = which::which(spec.name).is_ok() || bin_dir.join(spec.binary_filename).is_file();
        if already_found {
            continue;
        }
        let target = bin_dir.join(spec.binary_filename);
        download_executable(&spec.url, &target).await?;
        installed.push(spec.name.to_string());
    }

    Ok(installed)
}

pub fn launch_gflow_browser_login(
    profile: &str,
    extra_bin_dir: Option<&Path>,
) -> Result<PathBuf, String> {
    let gflow_bin = crate::config::find_tool_binary("gflow", extra_bin_dir).ok_or_else(|| {
        "Chưa tìm thấy gflow-cli trên máy. Hãy cài qua: uv tool install gflow-cli".to_string()
    })?;

    let clean_profile = profile.trim();
    let mut cmd = std::process::Command::new(&gflow_bin);
    cmd.args(["auth", "login", "--browser", "chrome"]);
    if !clean_profile.is_empty() && clean_profile != "default" {
        cmd.args(["--profile", clean_profile]);
    }
    cmd.stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());

    cmd.spawn()
        .map_err(|e| format!("Không thể khởi chạy gflow auth login: {e}"))?;
    Ok(gflow_bin)
}

fn ensure_real_models_dir(models_dir: &Path) -> Result<PathBuf, String> {
    match fs::symlink_metadata(models_dir) {
        Ok(meta) => {
            if meta.file_type().is_symlink() {
                return Err(format!(
                    "Từ chối thư mục mô hình là symlink: {}",
                    models_dir.display()
                ));
            }
            if !meta.file_type().is_dir() {
                return Err(format!(
                    "Đường dẫn thư mục mô hình không phải thư mục hợp lệ: {}",
                    models_dir.display()
                ));
            }
        }
        Err(e) if e.kind() == ErrorKind::NotFound => {
            fs::create_dir_all(models_dir)
                .map_err(|err| format!("Không thể tạo thư mục mô hình ASR: {err}"))?;
        }
        Err(e) => {
            return Err(format!(
                "Không thể kiểm tra thư mục mô hình ASR {}: {e}",
                models_dir.display()
            ));
        }
    }
    let meta = fs::symlink_metadata(models_dir)
        .map_err(|e| format!("Không thể đọc metadata thư mục mô hình ASR: {e}"))?;
    if meta.file_type().is_symlink() || !meta.file_type().is_dir() {
        return Err(format!(
            "Thư mục mô hình ASR không phải thư mục thật (symlink bị từ chối): {}",
            models_dir.display()
        ));
    }
    fs::canonicalize(models_dir)
        .map_err(|e| format!("Không thể chuẩn hóa đường dẫn thư mục mô hình ASR: {e}"))
}

fn validate_model_filename(filename: &str) -> Result<(), String> {
    if filename.is_empty()
        || filename.contains('/')
        || filename.contains('\\')
        || filename.contains('\0')
        || filename == "."
        || filename == ".."
    {
        return Err(format!("Tên file mô hình không hợp lệ: '{filename}'"));
    }
    Ok(())
}

fn validate_target_not_symlink(target: &Path) -> Result<bool, String> {
    match fs::symlink_metadata(target) {
        Ok(meta) => {
            if meta.file_type().is_symlink() {
                return Err(format!(
                    "Từ chối ghi đè file mô hình là symlink: {}",
                    target.display()
                ));
            }
            if !meta.file_type().is_file() {
                return Err(format!(
                    "Đường dẫn mô hình không phải file thường: {}",
                    target.display()
                ));
            }
            Ok(meta.len() > 0)
        }
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(false),
        Err(e) => Err(format!(
            "Không thể kiểm tra file mô hình {}: {e}",
            target.display()
        )),
    }
}

const ASR_MAX_ARCHIVE_BYTES: &str = "134217728"; // 128 MiB; largest .gz model is 37.2 MiB

fn build_asr_curl_args(url: &str, dest_gz: &Path) -> Vec<OsString> {
    vec![
        OsString::from("-fL"),
        OsString::from("--proto"),
        OsString::from("=https"),
        OsString::from("--proto-redir"),
        OsString::from("=https"),
        OsString::from("--max-filesize"),
        OsString::from(ASR_MAX_ARCHIVE_BYTES),
        OsString::from("--retry"),
        OsString::from("2"),
        OsString::from("--connect-timeout"),
        OsString::from("20"),
        OsString::from("--max-time"),
        OsString::from("300"),
        OsString::from("-o"),
        dest_gz.as_os_str().to_os_string(),
        OsString::from("--"),
        OsString::from(url),
    ]
}

async fn download_asr_archive_curl(url: &str, dest_gz: &Path) -> Result<(), String> {
    if fs::symlink_metadata(dest_gz).is_ok_and(|m| m.file_type().is_symlink()) {
        return Err(format!(
            "Từ chối ghi file tải tạm qua symlink: {}",
            dest_gz.display()
        ));
    }
    let _ = fs::remove_file(dest_gz);

    let out = Command::new("curl")
        .args(build_asr_curl_args(url, dest_gz))
        .output()
        .await
        .map_err(|e| format!("Không thể gọi curl để tải {url}: {e}"))?;

    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr);
        let _ = fs::remove_file(dest_gz);
        return Err(format!(
            "Tải mô hình thất bại ({url}): {}",
            stderr.trim().chars().take(200).collect::<String>()
        ));
    }
    Ok(())
}

async fn install_asr_model_with_downloader<F, Fut>(
    models_dir: &Path,
    spec: &AsrModelSpec,
    mut download_fn: F,
) -> Result<bool, String>
where
    F: FnMut(String, PathBuf) -> Fut,
    Fut: Future<Output = Result<(), String>>,
{
    let models_canon = ensure_real_models_dir(models_dir)?;
    validate_model_filename(spec.filename)?;

    let target = models_canon.join(spec.filename);
    let parent_canon = target
        .parent()
        .ok_or_else(|| "Đường dẫn mô hình thiếu thư mục cha.".to_string())
        .and_then(|p| {
            fs::canonicalize(p)
                .map_err(|e| format!("Không thể chuẩn hóa thư mục cha mô hình: {e}"))
        })?;
    if parent_canon != models_canon {
        return Err(format!(
            "Đường dẫn đích mô hình vượt ngoài thư mục mô hình: {}",
            target.display()
        ));
    }

    if validate_target_not_symlink(&target)? {
        return Ok(false);
    }

    let nonce = Uuid::new_v4().simple();
    let tmp_gz = models_canon.join(format!(".{}.{nonce}.part", spec.filename));
    let tmp_out = models_canon.join(format!(".{}.{nonce}.tmp", spec.filename));
    let _gz_guard = TempFileGuard(tmp_gz.clone());
    let _out_guard = TempFileGuard(tmp_out.clone());

    let mut errors = Vec::new();
    for url in mirror_urls(spec) {
        let _ = fs::remove_file(&tmp_gz);
        let _ = fs::remove_file(&tmp_out);

        if let Err(e) = download_fn(url.clone(), tmp_gz.clone()).await {
            let _ = fs::remove_file(&tmp_gz);
            let _ = fs::remove_file(&tmp_out);
            errors.push(format!("{url}: {e}"));
            continue;
        }

        if fs::symlink_metadata(&tmp_gz).is_ok_and(|m| m.file_type().is_symlink()) {
            let _ = fs::remove_file(&tmp_gz);
            let _ = fs::remove_file(&tmp_out);
            errors.push(format!("{url}: temporary archive path became a symlink"));
            continue;
        }

        let gz_clone = tmp_gz.clone();
        let out_clone = tmp_out.clone();
        let expected_sha = spec.decompressed_sha256;
        let verify_res = tokio::task::spawn_blocking(move || {
            decompress_and_verify_gz_file(
                &gz_clone,
                &out_clone,
                expected_sha,
                ASR_MAX_DECOMPRESSED_BYTES,
            )
        })
        .await
        .map_err(|e| format!("tác vụ giải nén bị gián đoạn: {e}"))
        .and_then(|inner| inner);

        if let Err(e) = verify_res {
            let _ = fs::remove_file(&tmp_gz);
            let _ = fs::remove_file(&tmp_out);
            errors.push(format!("{url}: {e}"));
            continue;
        }

        let _ = validate_target_not_symlink(&target)?;
        fs::rename(&tmp_out, &target).map_err(|e| {
            format!(
                "Không thể lưu mô hình {} vào {}: {e}",
                spec.id,
                target.display()
            )
        })?;
        let _ = fs::remove_file(&tmp_gz);
        return Ok(true);
    }

    Err(format!(
        "Không thể tải và xác minh mô hình '{}' từ mọi mirror: {}",
        spec.id,
        errors.join(" | ")
    ))
}

pub async fn install_asr_models(
    models_dir: &Path,
    languages: &[String],
) -> Result<Vec<String>, String> {
    let mut requested_specs: Vec<&'static AsrModelSpec> = Vec::new();
    let mut seen_ids = HashSet::new();
    for raw in languages {
        let trimmed = raw.trim();
        let spec = model_spec_for_language(trimmed).ok_or_else(|| {
            format!("Ngôn ngữ ASR không được hỗ trợ: '{trimmed}' (chỉ hỗ trợ vi, en, zh).")
        })?;
        if seen_ids.insert(spec.id) {
            requested_specs.push(spec);
        }
    }

    let _guard = asr_install_lock().lock().await;
    let models_canon = ensure_real_models_dir(models_dir)?;
    let mut installed = Vec::new();

    for spec in core_model_specs() {
        if install_asr_model_with_downloader(&models_canon, spec, |url, dest| async move {
            download_asr_archive_curl(&url, &dest).await
        })
        .await?
        {
            installed.push(spec.id.to_string());
        }
    }

    for spec in requested_specs {
        if install_asr_model_with_downloader(&models_canon, spec, |url, dest| async move {
            download_asr_archive_curl(&url, &dest).await
        })
        .await?
        {
            installed.push(spec.id.to_string());
        }
    }

    Ok(installed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_resolve_platform_tool_specs_returns_ffmpeg_ffprobe_and_ytdlp() {
        let specs = resolve_platform_tool_specs().unwrap();
        assert_eq!(specs.len(), 3);
        assert_eq!(specs[0].name, "ffmpeg");
        assert_eq!(specs[1].name, "ffprobe");
        assert_eq!(specs[2].name, "yt-dlp");
        assert!(specs[0].url.starts_with("https://github.com/"));
        assert!(specs[2].url.starts_with("https://github.com/yt-dlp/"));
    }

    fn crc32_ieee(data: &[u8]) -> u32 {
        let mut crc: u32 = 0xFFFF_FFFF;
        for &b in data {
            crc ^= b as u32;
            for _ in 0..8 {
                let mask = (crc & 1).wrapping_neg();
                crc = (crc >> 1) ^ (0xEDB8_8320 & mask);
            }
        }
        !crc
    }

    fn gzip_stored(data: &[u8]) -> Vec<u8> {
        assert!(data.len() <= u16::MAX as usize);
        let len16 = data.len() as u16;
        let mut out = Vec::with_capacity(data.len() + 23);
        out.extend_from_slice(&[0x1f, 0x8b, 0x08, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0xff]);
        out.push(0x01); // BFINAL=1, BTYPE=00 (stored)
        out.extend_from_slice(&len16.to_le_bytes());
        out.extend_from_slice(&(!len16).to_le_bytes());
        out.extend_from_slice(data);
        out.extend_from_slice(&crc32_ieee(data).to_le_bytes());
        out.extend_from_slice(&(data.len() as u32).to_le_bytes());
        out
    }

    #[tokio::test]
    async fn test_install_asr_models_falls_back_to_second_mirror_on_corrupt_primary() {
        use sha2::{Digest, Sha256};
        use std::sync::{Arc, Mutex};

        let tmp = tempfile::tempdir().unwrap();
        let models_dir = tmp.path().join("tinyasr");
        let payload = b"verified-tinyasr-model-bytes-v1";
        let valid_gz = gzip_stored(payload);
        let expected_sha = Box::leak(hex::encode(Sha256::digest(payload)).into_boxed_str());
        let spec = AsrModelSpec {
            id: "test_model",
            lang_code: None,
            tinyasr_lang: None,
            label_vi: "Test Model",
            filename: "test_model.bin",
            archive_name: "test_model.bin.gz",
            download_mb: 0.1,
            decompressed_sha256: expected_sha,
        };

        let seen_urls: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
        let seen_clone = Arc::clone(&seen_urls);
        let valid_gz_clone = valid_gz.clone();
        let installed = install_asr_model_with_downloader(&models_dir, &spec, move |url, dest| {
            let seen_inner = Arc::clone(&seen_clone);
            let gz_inner = valid_gz_clone.clone();
            async move {
                let idx = {
                    let mut g = seen_inner.lock().unwrap();
                    g.push(url);
                    g.len()
                };
                if idx == 1 {
                    fs::write(&dest, b"not-a-gzip-archive").unwrap();
                } else {
                    fs::write(&dest, &gz_inner).unwrap();
                }
                Ok(())
            }
        })
        .await
        .expect("should fall back to second mirror");

        assert!(installed);
        assert_eq!(seen_urls.lock().unwrap().len(), 2);

        let target = models_dir.join("test_model.bin");
        assert_eq!(fs::read(&target).unwrap(), payload);

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(&target).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o600);
        }

        let leftovers: Vec<String> = fs::read_dir(&models_dir)
            .unwrap()
            .filter_map(|e| e.ok())
            .map(|e| e.file_name().to_string_lossy().to_string())
            .filter(|name| name.ends_with(".part") || name.ends_with(".tmp"))
            .collect();
        assert!(leftovers.is_empty(), "leftover temp files: {leftovers:?}");

        // Second call skips already-installed valid non-empty regular file without downloading.
        let skipped = install_asr_model_with_downloader(&models_dir, &spec, |_url, _dest| async {
            panic!("should not download already-installed model")
        })
        .await
        .unwrap();
        assert!(!skipped);

        // Wrong SHA-256 on mirror 1 also falls back to mirror 2.
        let bad_sha_models_dir = tmp.path().join("tinyasr_bad_sha");
        let wrong_gz = gzip_stored(b"wrong-model-bytes");
        let calls = Arc::new(Mutex::new(0usize));
        let calls_clone = Arc::clone(&calls);
        let installed_2 =
            install_asr_model_with_downloader(&bad_sha_models_dir, &spec, move |_url, dest| {
                let calls_inner = Arc::clone(&calls_clone);
                let wrong_inner = wrong_gz.clone();
                let valid_inner = valid_gz.clone();
                async move {
                    let n = {
                        let mut g = calls_inner.lock().unwrap();
                        *g += 1;
                        *g
                    };
                    if n == 1 {
                        fs::write(&dest, &wrong_inner).unwrap();
                    } else {
                        fs::write(&dest, &valid_inner).unwrap();
                    }
                    Ok(())
                }
            })
            .await
            .expect("should fall back on sha256 mismatch");
        assert!(installed_2);
        assert_eq!(*calls.lock().unwrap(), 2);
        assert_eq!(
            fs::read(bad_sha_models_dir.join("test_model.bin")).unwrap(),
            payload
        );
        let leftovers_2: Vec<String> = fs::read_dir(&bad_sha_models_dir)
            .unwrap()
            .filter_map(|e| e.ok())
            .map(|e| e.file_name().to_string_lossy().to_string())
            .filter(|name| name.ends_with(".part") || name.ends_with(".tmp"))
            .collect();
        assert!(leftovers_2.is_empty(), "leftover temp files: {leftovers_2:?}");

        // Unknown language code must be rejected before any download.
        let err = install_asr_models(&models_dir, &["jp".to_string()])
            .await
            .unwrap_err();
        assert!(err.contains("jp"), "unexpected error: {err}");
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn test_install_asr_models_rejects_symlink_dir_and_target() {
        use std::os::unix::fs::symlink;

        let tmp = tempfile::tempdir().unwrap();
        let real_dir = tmp.path().join("real");
        fs::create_dir_all(&real_dir).unwrap();
        let link_dir = tmp.path().join("link_dir");
        symlink(&real_dir, &link_dir).unwrap();

        let spec = AsrModelSpec {
            id: "sym_test",
            lang_code: None,
            tinyasr_lang: None,
            label_vi: "Sym Test",
            filename: "sym_test.bin",
            archive_name: "sym_test.bin.gz",
            download_mb: 0.1,
            decompressed_sha256:
                "0000000000000000000000000000000000000000000000000000000000000000",
        };

        let dir_err = install_asr_model_with_downloader(&link_dir, &spec, |_u, _d| async {
            panic!("should reject symlink models_dir before download")
        })
        .await
        .unwrap_err();
        assert!(dir_err.to_lowercase().contains("symlink"), "{dir_err}");

        let outside = tmp.path().join("outside.bin");
        fs::write(&outside, b"outside").unwrap();
        let target_link = real_dir.join("sym_test.bin");
        symlink(&outside, &target_link).unwrap();

        let target_err = install_asr_model_with_downloader(&real_dir, &spec, |_u, _d| async {
            panic!("should reject symlink target before download")
        })
        .await
        .unwrap_err();
        assert!(target_err.to_lowercase().contains("symlink"), "{target_err}");
    }

    #[test]
    fn test_build_asr_curl_args_hardens_redirects_size_and_url_delimiter() {
        let url = "https://huggingface.co/TelegramMessenger/TinyASR/resolve/deadbeef/models/vi.tzf.gz";
        let dest = Path::new("/tmp/models/vi.tzf.gz.part");
        let args: Vec<String> = build_asr_curl_args(url, dest)
            .into_iter()
            .map(|a| a.to_string_lossy().into_owned())
            .collect();

        let has_pair = |flag: &str, value: &str| {
            args.windows(2).any(|w| w[0] == flag && w[1] == value)
        };

        assert!(args.iter().any(|a| a == "-fL"));
        assert!(has_pair("--proto", "=https"));
        assert!(has_pair("--proto-redir", "=https"));
        assert!(has_pair("--max-filesize", "134217728"));
        assert!(has_pair("--retry", "2"));
        assert!(has_pair("--connect-timeout", "20"));
        assert!(has_pair("--max-time", "300"));
        assert!(has_pair("-o", "/tmp/models/vi.tzf.gz.part"));
        assert_eq!(&args[args.len() - 2..], &["--", url]);
    }
}

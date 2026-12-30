use std::fs;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use tokio::process::Command;

const FFMPEG_STATIC_RELEASE_BASE: &str =
    "https://github.com/eugeneware/ffmpeg-static/releases/download/b6.1.1";
const YTDLP_RELEASE_BASE: &str = "https://github.com/yt-dlp/yt-dlp/releases/latest/download";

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
}

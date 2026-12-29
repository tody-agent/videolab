use std::collections::HashSet;
use std::env;
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone)]
pub struct AppConfig {
    pub repo_root: PathBuf,
    pub data_dir: PathBuf,
    pub bin_dir: PathBuf,
    pub db_path: PathBuf,
    pub runs_dir: PathBuf,
    pub characters_dir: PathBuf,
    pub bgm_dir: PathBuf,
    pub cache_dir: PathBuf,
    pub exports_dir: PathBuf,
    pub frontend_dist_dir: PathBuf,
}

impl AppConfig {
    pub fn ensure_dirs(&self) -> std::io::Result<()> {
        for dir in [
            &self.data_dir,
            &self.bin_dir,
            self.db_path.parent().unwrap_or(&self.data_dir),
            &self.runs_dir,
            &self.characters_dir,
            &self.bgm_dir,
            &self.cache_dir,
            &self.exports_dir,
        ] {
            fs::create_dir_all(dir)?;
        }
        Ok(())
    }

    pub fn from_data_dir(data_dir: impl AsRef<Path>, repo_root: impl AsRef<Path>) -> Self {
        let data_dir = data_dir.as_ref().to_path_buf();
        let repo_root = repo_root.as_ref().to_path_buf();
        Self {
            bin_dir: data_dir.join("bin"),
            db_path: data_dir.join("videolab.db"),
            runs_dir: data_dir.join("runs"),
            characters_dir: data_dir.join("characters"),
            bgm_dir: data_dir.join("bgm"),
            cache_dir: data_dir.join("cache"),
            exports_dir: data_dir.join("exports"),
            frontend_dist_dir: repo_root.join("frontend").join("dist"),
            repo_root,
            data_dir,
        }
    }
}

pub fn home_dir() -> PathBuf {
    if let Ok(home) = env::var("HOME") {
        if !home.trim().is_empty() {
            return PathBuf::from(home);
        }
    }
    if let Ok(profile) = env::var("USERPROFILE") {
        if !profile.trim().is_empty() {
            return PathBuf::from(profile);
        }
    }
    env::temp_dir()
}

pub fn get_default_user_data_dir() -> PathBuf {
    let home = home_dir();
    if cfg!(target_os = "macos") {
        home.join("Library")
            .join("Application Support")
            .join("VideoLab Studio")
    } else if cfg!(target_os = "windows") {
        if let Ok(local) = env::var("LOCALAPPDATA") {
            if !local.trim().is_empty() {
                return PathBuf::from(local).join("VideoLab Studio");
            }
        }
        home.join("AppData").join("Local").join("VideoLab Studio")
    } else {
        if let Ok(xdg) = env::var("XDG_DATA_HOME") {
            if !xdg.trim().is_empty() {
                return PathBuf::from(xdg).join("videolab-studio");
            }
        }
        home.join(".local").join("share").join("videolab-studio")
    }
}

pub fn get_resource_root(base_dir: Option<&Path>) -> PathBuf {
    if let Some(dir) = base_dir {
        return dir.to_path_buf();
    }
    if let Ok(env_res) = env::var("VIDEOLAB_RESOURCE_ROOT") {
        let trimmed = env_res.trim();
        if !trimmed.is_empty() {
            return PathBuf::from(trimmed);
        }
    }
    let manifest_root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(|p| p.parent())
        .map(Path::to_path_buf);
    if let Some(root) = manifest_root {
        if root.join("frontend").exists() || root.join("Cargo.toml").exists() {
            return root;
        }
    }
    env::current_dir().unwrap_or_else(|_| PathBuf::from("."))
}

pub fn load_config(base_dir: Option<&Path>) -> AppConfig {
    let repo_root = get_resource_root(base_dir);
    let data_dir = if let Some(base) = base_dir {
        base.join("data")
    } else if let Ok(env_data) = env::var("VIDEOLAB_DATA_DIR") {
        let trimmed = env_data.trim();
        if !trimmed.is_empty() {
            PathBuf::from(trimmed)
        } else {
            get_default_user_data_dir()
        }
    } else {
        get_default_user_data_dir()
    };
    AppConfig::from_data_dir(data_dir, repo_root)
}

fn probe_login_shell_paths() -> Vec<PathBuf> {
    if cfg!(target_os = "windows") {
        return Vec::new();
    }
    let shell = env::var("SHELL")
        .ok()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| {
            if cfg!(target_os = "macos") {
                "/bin/zsh".to_string()
            } else {
                "/bin/sh".to_string()
            }
        });
    let output = std::process::Command::new(&shell)
        .args(["-lc", "printf '%s' \"$PATH\""])
        .output();
    match output {
        Ok(out) if out.status.success() => {
            let text = String::from_utf8_lossy(&out.stdout);
            env::split_paths(text.trim()).collect()
        }
        _ => Vec::new(),
    }
}

pub fn find_tool_binary(name: &str, extra_bin_dir: Option<&Path>) -> Option<PathBuf> {
    if let Some(dir) = extra_bin_dir {
        let direct = dir.join(name);
        if direct.is_file() {
            return Some(direct);
        }
        if cfg!(target_os = "windows") && !name.to_ascii_lowercase().ends_with(".exe") {
            let with_exe = dir.join(format!("{name}.exe"));
            if with_exe.is_file() {
                return Some(with_exe);
            }
        }
    }
    which::which(name).ok()
}

pub fn augment_runtime_path() -> Vec<PathBuf> {
    let home = home_dir();
    let default_data_dir = get_default_user_data_dir();
    let active_data_dir = load_config(None).data_dir;
    let mut candidates = Vec::new();

    // 1. App-managed standalone tools directory + legacy v0.1.x .venv binaries
    for data_dir in [&active_data_dir, &default_data_dir] {
        let managed_bin = data_dir.join("bin");
        let _ = fs::create_dir_all(&managed_bin);
        candidates.push(managed_bin);
        if cfg!(target_os = "windows") {
            candidates.push(data_dir.join(".venv").join("Scripts"));
        } else {
            candidates.push(data_dir.join(".venv").join("bin"));
        }
    }

    if let Ok(exe) = env::current_exe() {
        if let Some(parent) = exe.parent() {
            candidates.push(parent.to_path_buf());
            candidates.push(parent.join("bin"));
        }
    }

    if cfg!(target_os = "macos") {
        candidates.extend([
            PathBuf::from("/opt/homebrew/bin"),
            PathBuf::from("/opt/homebrew/sbin"),
            PathBuf::from("/usr/local/bin"),
            PathBuf::from("/usr/local/sbin"),
            PathBuf::from("/opt/local/bin"),
            PathBuf::from("/nix/var/nix/profiles/default/bin"),
            home.join(".nix-profile").join("bin"),
            home.join(".local").join("bin"),
            home.join(".cargo").join("bin"),
            home.join("bin"),
            home.join(".antigravity").join("bin"),
            home.join(".local").join("share").join("mise").join("shims"),
            home.join(".asdf").join("shims"),
            home.join(".pyenv").join("shims"),
            home.join("miniconda3").join("bin"),
            home.join("miniforge3").join("bin"),
            home.join("anaconda3").join("bin"),
            PathBuf::from("/opt/miniconda3/bin"),
            PathBuf::from("/opt/anaconda3/bin"),
        ]);
    } else if cfg!(target_os = "linux") {
        candidates.extend([
            home.join(".local").join("bin"),
            home.join(".cargo").join("bin"),
            home.join("bin"),
            PathBuf::from("/usr/local/bin"),
            PathBuf::from("/snap/bin"),
            home.join(".nix-profile").join("bin"),
            home.join(".local").join("share").join("mise").join("shims"),
            home.join(".asdf").join("shims"),
            home.join("miniconda3").join("bin"),
        ]);
    } else if cfg!(target_os = "windows") {
        candidates.extend([
            home.join(".local").join("bin"),
            home.join(".cargo").join("bin"),
            home.join("scoop").join("shims"),
            home.join("AppData")
                .join("Local")
                .join("Microsoft")
                .join("WinGet")
                .join("Links"),
        ]);
    }

    // Also merge directories from the user's login shell PATH (vital for macOS GUI .app bundles!)
    candidates.extend(probe_login_shell_paths());

    let current_raw = env::var_os("PATH").unwrap_or_default();
    let current_entries: Vec<PathBuf> = env::split_paths(&current_raw).collect();
    let mut seen: HashSet<PathBuf> = current_entries.iter().cloned().collect();
    let mut added = Vec::new();
    for cand in candidates {
        if cand.is_dir() && !seen.contains(&cand) {
            seen.insert(cand.clone());
            added.push(cand);
        }
    }
    if !added.is_empty() {
        let mut combined = added.clone();
        combined.extend(current_entries);
        if let Ok(joined) = env::join_paths(combined) {
            env::set_var("PATH", joined);
        }
    }
    added
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_config_from_data_dir_creates_expected_layout() {
        let tmp = tempfile::tempdir().unwrap();
        let cfg = load_config(Some(tmp.path()));
        cfg.ensure_dirs().unwrap();
        assert!(cfg.data_dir.is_dir());
        assert!(cfg.bin_dir.is_dir());
        assert!(cfg.runs_dir.is_dir());
        assert!(cfg.characters_dir.is_dir());
        assert!(cfg.cache_dir.is_dir());
        assert_eq!(cfg.db_path, tmp.path().join("data").join("videolab.db"));

        let fake_tool = cfg.bin_dir.join("videolab-fake-tool");
        fs::write(&fake_tool, b"#!/bin/sh\nexit 0\n").unwrap();
        assert_eq!(
            find_tool_binary("videolab-fake-tool", Some(&cfg.bin_dir)),
            Some(fake_tool)
        );
    }
}

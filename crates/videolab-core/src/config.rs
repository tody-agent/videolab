use std::collections::HashSet;
use std::env;
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone)]
pub struct AppConfig {
    pub repo_root: PathBuf,
    pub data_dir: PathBuf,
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

pub fn augment_runtime_path() -> Vec<PathBuf> {
    let home = home_dir();
    let mut candidates = Vec::new();
    if let Ok(exe) = env::current_exe() {
        if let Some(parent) = exe.parent() {
            candidates.push(parent.to_path_buf());
            candidates.push(parent.join("bin"));
        }
    }
    if cfg!(target_os = "macos") {
        candidates.push(PathBuf::from("/opt/homebrew/bin"));
        candidates.push(PathBuf::from("/opt/homebrew/sbin"));
        candidates.push(PathBuf::from("/usr/local/bin"));
        candidates.push(home.join(".local").join("bin"));
        candidates.push(home.join(".cargo").join("bin"));
    } else if cfg!(target_os = "linux") {
        candidates.push(home.join(".local").join("bin"));
        candidates.push(home.join(".cargo").join("bin"));
        candidates.push(PathBuf::from("/usr/local/bin"));
    } else if cfg!(target_os = "windows") {
        candidates.push(home.join(".local").join("bin"));
        candidates.push(home.join(".cargo").join("bin"));
    }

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
        assert!(cfg.runs_dir.is_dir());
        assert!(cfg.characters_dir.is_dir());
        assert!(cfg.cache_dir.is_dir());
        assert_eq!(cfg.db_path, tmp.path().join("data").join("videolab.db"));
    }
}

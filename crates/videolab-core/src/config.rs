use std::collections::HashSet;
use std::env;
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone)]
pub struct AppConfig {
    pub repo_root: PathBuf,
    pub data_dir: PathBuf,
    pub bin_dir: PathBuf,
    pub models_dir: PathBuf,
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
            &self.models_dir,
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
            models_dir: data_dir.join("models").join("tinyasr"),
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

use std::io::Read;
use std::process::{Command, Stdio};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

const LOGIN_PATH_START: &str = "__VIDEOLAB_PATH__=";
const LOGIN_PATH_END: &str = "=__VIDEOLAB_END__";
const LOGIN_SHELL_TIMEOUT: Duration = Duration::from_millis(1500);

pub fn parse_login_shell_path_marker(stdout: &str) -> Vec<PathBuf> {
    let Some(start_idx) = stdout.find(LOGIN_PATH_START) else {
        return Vec::new();
    };
    let rest = &stdout[start_idx + LOGIN_PATH_START.len()..];
    let Some(end_idx) = rest.find(LOGIN_PATH_END) else {
        return Vec::new();
    };
    let raw = rest[..end_idx].trim();
    if raw.is_empty() {
        return Vec::new();
    }
    env::split_paths(raw)
        .filter(|p| !p.as_os_str().is_empty())
        .collect()
}

fn sorted_child_dirs_desc(parent: &Path, suffix: &[&str]) -> Vec<PathBuf> {
    let Ok(entries) = fs::read_dir(parent) else {
        return Vec::new();
    };
    let mut dirs: Vec<(String, PathBuf)> = entries
        .filter_map(|e| e.ok())
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().to_string();
            let mut p = e.path();
            for s in suffix {
                p = p.join(s);
            }
            p.is_dir().then_some((name, p))
        })
        .collect();
    dirs.sort_by(|a, b| b.0.cmp(&a.0));
    dirs.into_iter().map(|(_, p)| p).collect()
}

fn check_bin_in_dir(dir: &Path, name: &str) -> Option<PathBuf> {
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
    None
}

pub fn find_tool_binary(name: &str, extra_bin_dir: Option<&Path>) -> Option<PathBuf> {
    if let Some(dir) = extra_bin_dir {
        if let Some(found) = check_bin_in_dir(dir, name) {
            return Some(found);
        }
    }
    if let Ok(found) = which::which(name) {
        return Some(found);
    }
    let active_bin = load_config(None).bin_dir;
    if let Some(found) = check_bin_in_dir(&active_bin, name) {
        return Some(found);
    }
    let default_bin = get_default_user_data_dir().join("bin");
    if default_bin != active_bin {
        if let Some(found) = check_bin_in_dir(&default_bin, name) {
            return Some(found);
        }
    }
    if let Ok(exe) = env::current_exe() {
        if let Some(parent) = exe.parent() {
            for cand_dir in [parent.join("bin"), parent.join("resources").join("bin")] {
                if let Some(found) = check_bin_in_dir(&cand_dir, name) {
                    return Some(found);
                }
            }
            if parent.file_name().and_then(|n| n.to_str()) == Some("MacOS") {
                if let Some(contents) = parent.parent() {
                    if let Some(found) = check_bin_in_dir(&contents.join("Resources").join("bin"), name) {
                        return Some(found);
                    }
                }
            }
        }
    }
    None
}

pub fn collect_extra_path_candidates(
    exe_path: Option<&Path>,
    data_dir: Option<&Path>,
    home: &Path,
    shell_paths: &[PathBuf],
) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mut seen: HashSet<PathBuf> = HashSet::new();
    let mut push = |p: PathBuf| {
        if !p.as_os_str().is_empty() && seen.insert(p.clone()) {
            out.push(p);
        }
    };

    // 1. Highest priority: bundled binaries inside app package & user data bin dir (+ legacy .venv)
    if let Some(exe) = exe_path {
        if let Some(parent) = exe.parent() {
            push(parent.to_path_buf());
            push(parent.join("bin"));
            push(parent.join("resources").join("bin"));
            if parent.file_name().and_then(|n| n.to_str()) == Some("MacOS") {
                if let Some(contents) = parent.parent() {
                    push(contents.join("Resources").join("bin"));
                }
            }
        }
    }
    if let Some(dd) = data_dir {
        push(dd.join("bin"));
        if cfg!(target_os = "windows") {
            push(dd.join(".venv").join("Scripts"));
        } else {
            push(dd.join(".venv").join("bin"));
        }
    }

    // 2. User login-shell $PATH (covers custom .zprofile/.zshrc/.bashrc entries)
    for sp in shell_paths {
        push(sp.clone());
    }

    // 3. Common package-manager & runtime tool directories
    if cfg!(target_os = "macos") {
        for p in [
            PathBuf::from("/opt/homebrew/bin"),
            PathBuf::from("/opt/homebrew/sbin"),
            PathBuf::from("/usr/local/bin"),
            PathBuf::from("/usr/local/sbin"),
            PathBuf::from("/opt/local/bin"),
            PathBuf::from("/opt/local/sbin"),
        ] {
            push(p);
        }
    } else if cfg!(target_os = "linux") {
        for p in [
            PathBuf::from("/usr/local/bin"),
            PathBuf::from("/usr/local/sbin"),
            PathBuf::from("/snap/bin"),
        ] {
            push(p);
        }
    }

    for rel in [
        ".local/bin",
        ".cargo/bin",
        "bin",
        ".bun/bin",
        ".volta/bin",
        ".pyenv/shims",
        ".asdf/shims",
        ".local/share/mise/shims",
        "Library/pnpm",
        ".local/share/pnpm",
        ".antigravity/bin",
    ] {
        push(home.join(rel));
    }

    for p in sorted_child_dirs_desc(&home.join("Library").join("Python"), &["bin"]) {
        push(p);
    }
    for p in sorted_child_dirs_desc(&home.join(".nvm").join("versions").join("node"), &["bin"]) {
        push(p);
    }
    for fnm_root in [
        home.join(".local").join("share").join("fnm").join("node-versions"),
        home.join("Library")
            .join("Application Support")
            .join("fnm")
            .join("node-versions"),
    ] {
        for p in sorted_child_dirs_desc(&fnm_root, &["installation", "bin"]) {
            push(p);
        }
    }

    for conda_dir in [
        home.join("miniforge3").join("bin"),
        home.join("miniconda3").join("bin"),
        home.join("anaconda3").join("bin"),
        PathBuf::from("/opt/miniforge3/bin"),
        PathBuf::from("/opt/miniconda3/bin"),
        PathBuf::from("/opt/anaconda3/bin"),
        home.join(".nix-profile").join("bin"),
        PathBuf::from("/nix/var/nix/profiles/default/bin"),
        PathBuf::from("/Applications/Antigravity.app/Contents/Resources/app/bin"),
    ] {
        push(conda_dir);
    }

    if cfg!(target_os = "windows") {
        if let Ok(local) = env::var("LOCALAPPDATA") {
            let l = PathBuf::from(local);
            push(l.join("Microsoft").join("WinGet").join("Links"));
            push(l.join("pnpm"));
            push(l.join("Programs").join("Antigravity").join("bin"));
        }
        if let Ok(appdata) = env::var("APPDATA") {
            let a = PathBuf::from(appdata);
            push(a.join("npm"));
            push(a.join("Python").join("Scripts"));
        }
        push(home.join("scoop").join("shims"));
        push(PathBuf::from(r"C:\ProgramData\chocolatey\bin"));
    }

    out
}

fn probe_login_shell_paths() -> Vec<PathBuf> {
    if cfg!(target_os = "windows") {
        return Vec::new();
    }
    let mut shells: Vec<String> = Vec::new();
    if let Ok(sh) = env::var("SHELL") {
        let trimmed = sh.trim();
        if !trimmed.is_empty() && Path::new(trimmed).is_file() {
            shells.push(trimmed.to_string());
        }
    }
    for fallback in ["/bin/zsh", "/bin/bash"] {
        if Path::new(fallback).is_file() && !shells.iter().any(|s| s == fallback) {
            shells.push(fallback.to_string());
        }
    }

    let script = format!("printf \"{LOGIN_PATH_START}%s{LOGIN_PATH_END}\" \"$PATH\"");
    for shell in shells {
        let mut child = match Command::new(&shell)
            .args(["-lic", &script])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
        {
            Ok(c) => c,
            Err(_) => continue,
        };

        let start = Instant::now();
        loop {
            match child.try_wait() {
                Ok(Some(_status)) => {
                    let mut out = String::new();
                    if let Some(mut stdout) = child.stdout.take() {
                        let _ = stdout.read_to_string(&mut out);
                    }
                    let parsed = parse_login_shell_path_marker(&out);
                    if !parsed.is_empty() {
                        return parsed;
                    }
                    break;
                }
                Ok(None) => {
                    if start.elapsed() >= LOGIN_SHELL_TIMEOUT {
                        let _ = child.kill();
                        let _ = child.wait();
                        break;
                    }
                    std::thread::sleep(Duration::from_millis(25));
                }
                Err(_) => break,
            }
        }
    }
    Vec::new()
}

fn resolve_login_shell_paths(force_refresh: bool) -> Vec<PathBuf> {
    static CACHE: OnceLock<Mutex<Option<Vec<PathBuf>>>> = OnceLock::new();
    let cache = CACHE.get_or_init(|| Mutex::new(None));
    if !force_refresh {
        if let Ok(guard) = cache.lock() {
            if let Some(ref hit) = *guard {
                return hit.clone();
            }
        }
    }
    let resolved = probe_login_shell_paths();
    if let Ok(mut guard) = cache.lock() {
        *guard = Some(resolved.clone());
    }
    resolved
}

fn augment_runtime_path_inner(force_refresh: bool) -> Vec<PathBuf> {
    let home = home_dir();
    let exe_path = env::current_exe().ok();
    let default_data_dir = get_default_user_data_dir();
    let active_data_dir = load_config(None).data_dir;
    for data_dir in [&active_data_dir, &default_data_dir] {
        let managed_bin = data_dir.join("bin");
        let _ = fs::create_dir_all(&managed_bin);
    }
    let shell_paths = resolve_login_shell_paths(force_refresh);
    let mut candidates = collect_extra_path_candidates(
        exe_path.as_deref(),
        Some(&active_data_dir),
        &home,
        &shell_paths,
    );
    if default_data_dir != active_data_dir {
        candidates.insert(0, default_data_dir.join("bin"));
        if cfg!(target_os = "windows") {
            candidates.push(default_data_dir.join(".venv").join("Scripts"));
        } else {
            candidates.push(default_data_dir.join(".venv").join("bin"));
        }
    }

    let current_raw = env::var_os("PATH").unwrap_or_default();
    let current_entries: Vec<PathBuf> = env::split_paths(&current_raw).collect();
    let mut seen: HashSet<PathBuf> = current_entries.iter().cloned().collect();
    let mut added = Vec::new();
    for cand in candidates {
        if cand.is_dir() && seen.insert(cand.clone()) {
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

pub fn augment_runtime_path() -> Vec<PathBuf> {
    augment_runtime_path_inner(false)
}

pub fn refresh_runtime_path() -> Vec<PathBuf> {
    augment_runtime_path_inner(true)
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
        assert!(cfg.models_dir.is_dir());
        assert!(cfg.runs_dir.is_dir());
        assert!(cfg.characters_dir.is_dir());
        assert!(cfg.cache_dir.is_dir());
        assert_eq!(cfg.db_path, tmp.path().join("data").join("videolab.db"));
        assert_eq!(
            cfg.models_dir,
            tmp.path().join("data").join("models").join("tinyasr")
        );

        let fake_tool = cfg.bin_dir.join("videolab-fake-tool");
        fs::write(&fake_tool, b"#!/bin/sh\nexit 0\n").unwrap();
        assert_eq!(
            find_tool_binary("videolab-fake-tool", Some(&cfg.bin_dir)),
            Some(fake_tool)
        );
    }

    #[test]
    fn test_collect_extra_path_candidates_discovers_nvm_python_user_conda_bundle_and_shell_paths() {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path().join("home");
        let nvm_bin = home.join(".nvm").join("versions").join("node").join("v22.14.0").join("bin");
        let py_bin = home.join("Library").join("Python").join("3.12").join("bin");
        let pnpm_bin = home.join("Library").join("pnpm");
        let bun_bin = home.join(".bun").join("bin");
        let conda_bin = home.join("miniforge3").join("bin");
        let app_macos = tmp.path().join("VideoLab Studio.app").join("Contents").join("MacOS");
        let exe_path = app_macos.join("videolab-studio");
        let macos_bin = app_macos.join("bin");
        let resources_bin = tmp.path().join("VideoLab Studio.app").join("Contents").join("Resources").join("bin");
        let data_dir = tmp.path().join("app-data");
        let data_bin = data_dir.join("bin");

        for dir in [
            &nvm_bin,
            &py_bin,
            &pnpm_bin,
            &bun_bin,
            &conda_bin,
            &app_macos,
            &macos_bin,
            &resources_bin,
            &data_bin,
        ] {
            fs::create_dir_all(dir).unwrap();
        }
        fs::write(&exe_path, b"").unwrap();

        let shell_bin = PathBuf::from("/custom/shell/bin");
        let cands = collect_extra_path_candidates(
            Some(&exe_path),
            Some(&data_dir),
            &home,
            std::slice::from_ref(&shell_bin),
        );

        let pos = |p: &Path| {
            cands
                .iter()
                .position(|c| c == p)
                .unwrap_or_else(|| panic!("Expected {} in candidates: {:?}", p.display(), cands))
        };

        let macos_pos = pos(&macos_bin);
        let res_pos = pos(&resources_bin);
        let data_pos = pos(&data_bin);
        let shell_pos = pos(&shell_bin);
        let nvm_pos = pos(&nvm_bin);
        let py_pos = pos(&py_bin);
        let pnpm_pos = pos(&pnpm_bin);
        let bun_pos = pos(&bun_bin);
        let conda_pos = pos(&conda_bin);

        // Bundled bin and data_dir/bin come before login-shell and package-manager paths
        assert!(macos_pos < shell_pos);
        assert!(res_pos < shell_pos);
        assert!(data_pos < shell_pos);
        assert!(shell_pos < nvm_pos);
        assert!(shell_pos < py_pos);
        assert!(shell_pos < pnpm_pos);
        assert!(shell_pos < bun_pos);
        assert!(shell_pos < conda_pos);
    }

    #[test]
    fn test_parse_login_shell_path_marker_extracts_clean_paths() {
        let noisy = "Welcome to zsh!\nLast login: Mon\n__VIDEOLAB_PATH__=/opt/custom/bin:/Users/test/.nvm/bin=__VIDEOLAB_END__\nbye\n";
        let parsed = parse_login_shell_path_marker(noisy);
        assert_eq!(
            parsed,
            vec![
                PathBuf::from("/opt/custom/bin"),
                PathBuf::from("/Users/test/.nvm/bin"),
            ]
        );
        assert!(parse_login_shell_path_marker("no marker here").is_empty());
    }
}

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::env;
use std::fs;
use std::net::SocketAddr;
use std::path::PathBuf;
use tauri::{Manager, WebviewUrl, WebviewWindowBuilder};
use tauri_plugin_dialog::DialogExt;
use videolab_core::config::{augment_runtime_path, load_config};
use videolab_core::pipeline::assembler::build_clips_zip_sync;
use videolab_core::pipeline::imaging::generate_tauri_icons_dir;
use videolab_core::pipeline::policy_filter::default_policy_rules;
use videolab_core::server::{build_app_state, create_router, AppState};

struct DesktopBridgeState {
    app_state: AppState,
    api_base: String,
}

#[tauri::command]
async fn get_api_base(state: tauri::State<'_, DesktopBridgeState>) -> Result<String, String> {
    Ok(state.api_base.clone())
}

#[tauri::command]
async fn save_exported_file(
    app: tauri::AppHandle,
    state: tauri::State<'_, DesktopBridgeState>,
    run_id: String,
    kind: String,
    default_filename: String,
    allow_warning: bool,
) -> Result<Option<String>, String> {
    let run = state
        .app_state
        .db
        .get_run(&run_id)?
        .ok_or_else(|| "Không tìm thấy lượt chạy.".to_string())?;

    let hard_blocked = run.status == "policy_blocked"
        || run
            .qa2_result
            .as_ref()
            .map(|q| q.hard_blocked)
            .unwrap_or(false);
    if hard_blocked {
        return Err("Video bị chặn xuất cứng do vi phạm chính sách hoặc watermark.".to_string());
    }
    let soft_warn = run.status == "completed_with_warnings"
        || run
            .qa2_result
            .as_ref()
            .map(|q| q.has_soft_warnings)
            .unwrap_or(false);
    if soft_warn && !run.exported && !allow_warning {
        return Err("Vui lòng xác nhận cảnh báo mềm trước khi lưu file.".to_string());
    }

    let src_path: PathBuf = if kind == "zip" {
        let srt_path = run
            .output_srt
            .as_deref()
            .map(PathBuf::from)
            .filter(|p| p.is_file())
            .ok_or_else(|| "Chưa có file phụ đề SRT.".to_string())?;
        let shots = state.app_state.db.get_shots(&run_id)?;
        let clips: Vec<PathBuf> = shots
            .iter()
            .filter_map(|s| s.clip_path.as_deref().map(PathBuf::from))
            .filter(|p| p.is_file())
            .collect();
        let zip_out = state
            .app_state
            .config
            .runs_dir
            .join(&run_id)
            .join("output")
            .join("bundle.zip");
        let zc = zip_out.clone();
        tokio::task::spawn_blocking(move || build_clips_zip_sync(&clips, &srt_path, &zc))
            .await
            .map_err(|e| e.to_string())??;
        zip_out
    } else {
        run.output_mp4
            .as_deref()
            .map(PathBuf::from)
            .filter(|p| p.is_file())
            .ok_or_else(|| "File video final.mp4 chưa sẵn sàng.".to_string())?
    };

    let picked = tokio::task::spawn_blocking(move || {
        let mut dialog = app.dialog().file().set_file_name(&default_filename);
        if kind == "zip" {
            dialog = dialog.add_filter("ZIP Archive", &["zip"]);
        } else {
            dialog = dialog.add_filter("MPEG-4 Video", &["mp4"]);
        }
        dialog.blocking_save_file()
    })
    .await
    .map_err(|e| e.to_string())?;

    let Some(file_path) = picked else {
        return Ok(None);
    };
    let dest = file_path
        .into_path()
        .map_err(|e| format!("Đường dẫn lưu file không hợp lệ: {e}"))?;
    if let Some(parent) = dest.parent() {
        let _ = fs::create_dir_all(parent);
    }
    fs::copy(&src_path, &dest).map_err(|e| format!("Không thể lưu file: {e}"))?;
    Ok(Some(dest.to_string_lossy().to_string()))
}

fn run_self_check() -> Result<(), String> {
    augment_runtime_path();
    let cfg = load_config(None);
    cfg.ensure_dirs().map_err(|e| e.to_string())?;
    let rules = default_policy_rules();
    if rules.is_empty() {
        return Err("No embedded TikTok Shop VN policy rules loaded".to_string());
    }
    let state = build_app_state(cfg.clone())?;
    let chars = state.db.list_characters()?;
    let _router = create_router(state);

    let report = serde_json::json!({
        "status": "ok",
        "engine": "rust-tauri-v2",
        "version": env!("CARGO_PKG_VERSION"),
        "data_dir": cfg.data_dir,
        "policy_rules_count": rules.len(),
        "seeded_characters": chars.len(),
        "native_video_audio": true,
    });
    println!(
        "{}",
        serde_json::to_string(&report).unwrap_or_else(|_| "{\"status\":\"ok\"}".into())
    );
    Ok(())
}

async fn bind_in_process_server(
    state: AppState,
    host: &str,
    preferred_port: u16,
    allow_ephemeral_fallback: bool,
) -> Result<SocketAddr, String> {
    let router = create_router(state);
    let primary = format!("{host}:{preferred_port}");
    let listener = match tokio::net::TcpListener::bind(&primary).await {
        Ok(l) => l,
        Err(e) if allow_ephemeral_fallback => {
            tokio::net::TcpListener::bind(format!("{host}:0"))
                .await
                .map_err(|e2| format!("Failed binding {primary} ({e}) and ephemeral port ({e2})"))?
        }
        Err(e) => return Err(format!("Failed binding {primary}: {e}")),
    };
    let local_addr = listener.local_addr().map_err(|e| e.to_string())?;
    tokio::spawn(async move {
        let _ = axum::serve(listener, router).await;
    });
    Ok(local_addr)
}

fn main() {
    let args: Vec<String> = env::args().skip(1).collect();

    if args.iter().any(|a| a == "--check") {
        if let Err(e) = run_self_check() {
            eprintln!("Self-check failed: {e}");
            std::process::exit(1);
        }
        return;
    }

    if let Some(pos) = args.iter().position(|a| a == "--gen-icons") {
        let dir = args
            .get(pos + 1)
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("src-tauri/icons"));
        if let Err(e) = generate_tauri_icons_dir(&dir) {
            eprintln!("Icon generation failed: {e}");
            std::process::exit(1);
        }
        println!("Generated Tauri icons in {}", dir.display());
        return;
    }

    let mut host = env::var("VIDEOLAB_HOST").unwrap_or_else(|_| "127.0.0.1".to_string());
    let mut port: u16 = env::var("PORT")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(8420);
    let mut headless_server = false;

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--server" | "--headless" => headless_server = true,
            "--host" => {
                if let Some(h) = args.get(i + 1) {
                    host = h.clone();
                    i += 1;
                }
            }
            "--port" => {
                if let Some(p) = args.get(i + 1).and_then(|s| s.parse().ok()) {
                    port = p;
                    i += 1;
                }
            }
            _ => {}
        }
        i += 1;
    }

    augment_runtime_path();
    let cfg = load_config(None);
    let app_state = match build_app_state(cfg) {
        Ok(s) => s,
        Err(e) => {
            eprintln!("Failed to initialize VideoLab engine: {e}");
            std::process::exit(1);
        }
    };

    if headless_server {
        let rt = tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()
            .expect("Tokio runtime failed");
        rt.block_on(async move {
            let router = create_router(app_state);
            let addr = format!("{host}:{port}");
            let listener = tokio::net::TcpListener::bind(&addr)
                .await
                .unwrap_or_else(|e| panic!("Could not bind {addr}: {e}"));
            println!(
                "VideoLab Studio Rust Engine listening on http://{}",
                listener.local_addr().unwrap()
            );
            axum::serve(listener, router).await.unwrap();
        });
        return;
    }

    // Native Desktop GUI Mode (Tauri v2 + In-Process Rust Engine — Zero Chrome, Zero Python!)
    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .expect("Tokio runtime failed");
    tauri::async_runtime::set(rt.handle().clone());

    let bound_addr = rt
        .block_on(bind_in_process_server(app_state.clone(), "127.0.0.1", port, true))
        .expect("Failed to bind internal loopback engine");
    let api_base = format!("http://127.0.0.1:{}", bound_addr.port());
    let init_js = format!(
        "window.__VIDEOLAB_API_BASE__ = {:?}; window.__VIDEOLAB_NATIVE_DESKTOP__ = true;",
        api_base
    );

    tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, _argv, _cwd| {
            if let Some(win) = app.get_webview_window("main") {
                let _ = win.unminimize();
                let _ = win.show();
                let _ = win.set_focus();
            }
        }))
        .plugin(tauri_plugin_dialog::init())
        .manage(DesktopBridgeState {
            app_state,
            api_base,
        })
        .invoke_handler(tauri::generate_handler![get_api_base, save_exported_file])
        .setup(move |app| {
            WebviewWindowBuilder::new(app, "main", WebviewUrl::App("index.html".into()))
                .title("VideoLab Studio")
                .inner_size(1360.0, 860.0)
                .min_inner_size(1100.0, 700.0)
                .center()
                .initialization_script(&init_js)
                .build()?;
            Ok(())
        })
        .run(tauri::generate_context!())
        .expect("Error while running VideoLab Studio native desktop application");
}

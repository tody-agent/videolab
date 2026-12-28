use std::env;
use std::path::PathBuf;
use videolab_core::pipeline::imaging::generate_tauri_icons_dir;

fn main() {
    let dir = env::args()
        .nth(1)
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("src-tauri/icons"));
    generate_tauri_icons_dir(&dir).expect("Failed to generate Tauri icons");
    println!("Generated Tauri icons in {}", dir.display());
}

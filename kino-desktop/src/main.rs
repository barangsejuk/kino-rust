#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::path::PathBuf;
use tauri::{WebviewUrl, WebviewWindowBuilder};

fn data_base_dir() -> PathBuf {
    if let Some(proj) = directories::ProjectDirs::from("io", "barangsejuk", "Kino") {
        proj.data_local_dir().to_path_buf()
    } else {
        std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."))
    }
}

fn main() {
    let base_dir = data_base_dir();
    let port = kino_server::spawn_server_blocking(base_dir, 0)
        .expect("Failed to start embedded Kino server");
    let url: tauri::Url = format!("http://127.0.0.1:{port}")
        .parse()
        .expect("Invalid localhost URL");

    tauri::Builder::default()
        .setup(move |app| {
            WebviewWindowBuilder::new(app, "main", WebviewUrl::External(url))
                .title("Kino")
                .inner_size(1280.0, 820.0)
                .min_inner_size(900.0, 600.0)
                .build()?;
            Ok(())
        })
        .run(tauri::generate_context!())
        .expect("error while running Kino desktop");
}

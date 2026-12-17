#[cfg(all(target_os = "macos", feature = "desktop"))]
#[path = "src/commands.rs"]
mod commands;

fn main() {
    #[cfg(all(target_os = "macos", feature = "desktop"))]
    {
        // Cargo can build directly without running the frontend build command.
        let directory = std::path::Path::new("ui/dist");
        let mut assets = Vec::new();
        for entry in directory
            .read_dir()
            .expect("Build the local UI before the native reader")
        {
            let entry = entry.expect("The reader cannot inspect a bundled asset");
            assert!(
                entry.file_type().is_ok_and(|t| t.is_file()),
                "Only local reader files can ship (D-74)"
            );
            assets.push(
                entry
                    .file_name()
                    .into_string()
                    .expect("Reader asset names must be UTF-8"),
            );
        }
        assets.sort();
        assert_eq!(
            assets,
            [
                "index.html",
                "main.js",
                "reader.css",
                "records.html",
                "records.js"
            ],
            "Build the UI in an empty output directory before bundling (D-74)"
        );
        println!("cargo:rerun-if-changed=ui/dist");
        let manifest = tauri_build::AppManifest::new()
            .commands(commands::COMMANDS)
            .permissions_path_pattern("permissions/reader.json");
        tauri_build::try_build(tauri_build::Attributes::new().app_manifest(manifest))
            .expect("desktop build stopped because Tauri could not validate the reader manifest");
    }
}

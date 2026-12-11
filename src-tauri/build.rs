fn main() {
    let attrs = tauri_build::Attributes::new().plugin(
        "local-model",
        tauri_build::InlinedPlugin::new().commands(&["start", "status", "stop"]),
    );
    tauri_build::try_build(attrs).expect("构建 Tauri 失败");
}

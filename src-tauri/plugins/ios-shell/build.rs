fn main() {
    tauri_plugin::Builder::new(&["start", "select", "stop", "reply"])
        .ios_path("ios")
        .build();
}

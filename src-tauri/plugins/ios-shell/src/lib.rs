use tauri::plugin::{Builder, PluginHandle, TauriPlugin};
use tauri::{AppHandle, Manager, Runtime};

tauri::ios_plugin_binding!(init_plugin_ios_shell);

struct ShellHandle<R: Runtime>(PluginHandle<R>);

pub async fn query_sports<R: Runtime>(app: &AppHandle<R>, script: &'static str) -> Result<serde_json::Value, String> {
    app.state::<ShellHandle<R>>().0
        .run_mobile_plugin_async("querySports", serde_json::json!({ "script": script }))
        .await
        .map_err(|err| err.to_string())
}

pub fn init<R: Runtime>() -> TauriPlugin<R> {
    Builder::new("ios-shell")
        .setup(|app, api| {
            app.manage(ShellHandle(api.register_ios_plugin(init_plugin_ios_shell)?));
            Ok(())
        })
        .build()
}

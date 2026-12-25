mod dotnet;

use tauri::Manager;

#[tauri::command]
fn bridge_send(
    runtime: tauri::State<'_, dotnet::RuntimeHost>,
    frame: serde_json::Value,
) -> Result<(), String> {
    runtime.dispatch(&frame)
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let runtime_root =
        dotnet::locate_runtime_root().expect("failed to locate bundled .NET runtime directory");
    let runtime_config = runtime_root.join("RuntimeHost.runtimeconfig.json");
    let runtime_host = dotnet::RuntimeHost::start(&runtime_root, &runtime_config)
        .expect("failed to start bundled .NET runtime");

    let app = tauri::Builder::default()
        .manage(runtime_host)
        .plugin(tauri_plugin_opener::init())
        .invoke_handler(tauri::generate_handler![bridge_send])
        .setup(|app| {
            app.state::<dotnet::RuntimeHost>()
                .set_app_handle(app.handle().clone())
                .map_err(std::io::Error::other)?;
            Ok(())
        })
        .build(tauri::generate_context!())
        .expect("failed to build Tauri application");

    app.run(|_, _| {});
}

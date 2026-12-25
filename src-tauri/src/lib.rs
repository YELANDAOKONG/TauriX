mod dotnet;

// Learn more about Tauri commands at https://tauri.app/develop/calling-rust/
#[tauri::command]
fn greet(name: &str) -> String {
    format!("Hello, {}! You've been greeted from Rust!", name)
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let runtime_root = dotnet::locate_runtime_root()
        .expect("failed to locate bundled .NET runtime directory");
    let runtime_config = runtime_root.join("RuntimeHost.runtimeconfig.json");
    let runtime_host = dotnet::RuntimeHost::start(&runtime_root, &runtime_config)
        .expect("failed to start bundled .NET runtime");

    let app = tauri::Builder::default()
        .plugin(tauri_plugin_opener::init())
        .invoke_handler(tauri::generate_handler![greet])
        .build(tauri::generate_context!())
        .expect("failed to build Tauri application");
    let _runtime_host = runtime_host;

    app.run(|_, _| {});
}

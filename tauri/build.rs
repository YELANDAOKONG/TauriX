use std::env;
use std::fs;
use std::path::PathBuf;
use std::process::Command;

fn main() {
    // Java/JVM hosting is deferred; this build pipeline only prepares .NET.
    let manifest_dir = PathBuf::from(env::var_os("CARGO_MANIFEST_DIR").unwrap());
    let project_dir = manifest_dir.parent().unwrap();
    let backend_builder = project_dir.join("scripts").join("build-backend.mjs");
    let installer = project_dir.join("scripts").join("prepare-dotnet.mjs");
    let target = env::var("TARGET").unwrap();
    let rid = rid_for_target(&target);
    let profile = env::var("PROFILE").unwrap();
    let configuration = if profile == "release" {
        "Release"
    } else {
        "Debug"
    };

    println!("cargo:rerun-if-changed=dotnet-runtime.json");
    println!("cargo:rerun-if-changed=dotnet-bridge.json");
    println!("cargo:rerun-if-changed=dotnet-backend.json");
    println!("cargo:rerun-if-changed=../backend");
    println!("cargo:rerun-if-changed=../scripts/build-backend.mjs");
    println!("cargo:rerun-if-changed=../scripts/prepare-dotnet.mjs");
    println!("cargo:rerun-if-env-changed=TAURI_ENV_TARGET_TRIPLE");
    println!("cargo:rerun-if-changed=resources/dotnet/{rid}/.tauri-dotnet-profile");

    if let Ok(hook_target) = env::var("TAURI_ENV_TARGET_TRIPLE") {
        assert_eq!(
            hook_target, target,
            "Tauri target does not match Cargo target"
        );
    }

    let backend_status = Command::new("node")
        .arg(backend_builder)
        .arg(configuration)
        .status()
        .expect("failed to run the .NET backend build script");
    assert!(
        backend_status.success(),
        "failed to build the configured .NET backend"
    );

    let status = Command::new("node")
        .arg(installer)
        .env("TAURI_ENV_TARGET_TRIPLE", &target)
        .status()
        .expect("failed to run the .NET runtime preparation script");
    assert!(
        status.success(),
        "failed to prepare the configured .NET runtime"
    );

    let marker = fs::read_to_string(
        manifest_dir.join(format!("resources/dotnet/{rid}/.tauri-dotnet-profile")),
    )
    .expect("failed to read the prepared .NET runtime profile");
    let fields = marker.lines().collect::<Vec<_>>();
    assert_eq!(fields.len(), 4, "invalid prepared .NET runtime profile");
    assert_eq!(
        fields[0], "dotnet-profile-v2",
        "unsupported .NET profile marker"
    );
    assert_eq!(
        fields[3], rid,
        "prepared .NET runtime target does not match Cargo target"
    );
    println!("cargo:rustc-env=TAURI_DOTNET_PACKAGE={}", fields[1]);
    println!("cargo:rustc-env=TAURI_DOTNET_VERSION={}", fields[2]);
    println!("cargo:rustc-env=TAURI_DOTNET_RID={rid}");

    let bridge_config: serde_json::Value = serde_json::from_slice(
        &fs::read(manifest_dir.join("dotnet-bridge.json"))
            .expect("failed to read .NET bridge configuration"),
    )
    .expect("invalid .NET bridge configuration");
    let codec = bridge_config["codec"]
        .as_str()
        .filter(|codec| matches!(*codec, "json" | "messagepack"))
        .expect("bridge codec must be json or messagepack");
    println!("cargo:rustc-env=TAURI_DOTNET_BRIDGE_CODEC={codec}");

    let backend_config: serde_json::Value = serde_json::from_slice(
        &fs::read(manifest_dir.join("dotnet-backend.json"))
            .expect("failed to read .NET backend configuration"),
    )
    .expect("invalid .NET backend configuration");
    let host = &bridge_config["host"];
    let host_project = required_config_string(host, "project");
    let host_assembly = required_config_string(host, "assembly");
    let host_type = required_config_string(host, "type");
    let methods = &host["methods"];
    let initialize_method = required_config_string(methods, "initialize");
    let dispatch_method = required_config_string(methods, "dispatch");
    let shutdown_method = required_config_string(methods, "shutdown");
    let configured_projects = backend_config["projects"]
        .as_array()
        .expect("backend projects must be an array");
    assert!(
        configured_projects
            .iter()
            .any(|project| project["name"].as_str() == Some(host_project)),
        "bridge host project must be listed in dotnet-backend.json"
    );
    println!("cargo:rustc-env=TAURI_DOTNET_BRIDGE_HOST_PROJECT={host_project}");
    println!("cargo:rustc-env=TAURI_DOTNET_BRIDGE_HOST_ASSEMBLY={host_assembly}");
    println!("cargo:rustc-env=TAURI_DOTNET_BRIDGE_HOST_TYPE={host_type}");
    println!("cargo:rustc-env=TAURI_DOTNET_BRIDGE_INITIALIZE={initialize_method}");
    println!("cargo:rustc-env=TAURI_DOTNET_BRIDGE_DISPATCH={dispatch_method}");
    println!("cargo:rustc-env=TAURI_DOTNET_BRIDGE_SHUTDOWN={shutdown_method}");

    tauri_build::build()
}

fn required_config_string<'a>(config: &'a serde_json::Value, property: &str) -> &'a str {
    config[property]
        .as_str()
        .filter(|value| !value.trim().is_empty() && !value.contains('\n') && !value.contains('\r'))
        .unwrap_or_else(|| {
            panic!(
                "dotnet-bridge.json host field '{property}' must be a non-empty single-line string"
            )
        })
}

fn rid_for_target(target: &str) -> &'static str {
    match target {
        "x86_64-apple-darwin" => "osx-x64",
        "aarch64-apple-darwin" => "osx-arm64",
        "x86_64-unknown-linux-gnu" => "linux-x64",
        "aarch64-unknown-linux-gnu" => "linux-arm64",
        "x86_64-unknown-linux-musl" => "linux-musl-x64",
        "aarch64-unknown-linux-musl" => "linux-musl-arm64",
        "x86_64-pc-windows-msvc" => "win-x64",
        "aarch64-pc-windows-msvc" => "win-arm64",
        _ => panic!("unsupported .NET target triple: {target}"),
    }
}

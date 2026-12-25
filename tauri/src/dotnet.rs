use std::cmp::Ordering;
use std::ffi::{CStr, CString, c_char, c_void};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex};
#[cfg(test)]
use std::time::Duration;

use serde_json::Value;
use tauri::Emitter;

const HOSTFXR_LOAD_ASSEMBLY_AND_GET_FUNCTION_POINTER: i32 = 5;

pub fn locate_runtime_root() -> Result<PathBuf, String> {
    // Java/JVM hosting is deferred; this host initializes CLR only.
    let executable = std::env::current_exe()
        .map_err(|error| format!("failed to resolve application executable: {error}"))?;
    let executable_dir = executable
        .parent()
        .ok_or_else(|| "application executable has no parent directory".to_owned())?;
    let rid = env!("TAURI_DOTNET_RID");
    let expected_profile = format!(
        "dotnet-profile-v2\n{}\n{}\n{rid}\n",
        env!("TAURI_DOTNET_PACKAGE"),
        env!("TAURI_DOTNET_VERSION"),
    );
    let mut candidates = vec![
        executable_dir.join("dotnet").join(rid),
        executable_dir.join("resources").join("dotnet").join(rid),
        executable_dir.join("Resources").join("dotnet").join(rid),
        executable_dir
            .join("../lib")
            .join(env!("CARGO_PKG_NAME"))
            .join("dotnet")
            .join(rid),
    ];

    if let Some(contents_dir) = executable_dir.parent() {
        candidates.push(contents_dir.join("Resources").join("dotnet").join(rid));
    }
    if let Some(app_dir) = std::env::var_os("APPDIR") {
        candidates.push(
            PathBuf::from(app_dir)
                .join("usr/lib")
                .join(env!("CARGO_PKG_NAME"))
                .join("dotnet")
                .join(rid),
        );
    }

    candidates
        .into_iter()
        .find(|path| {
            fs::read_to_string(path.join(".tauri-dotnet-profile"))
                .is_ok_and(|profile| profile == expected_profile)
                && path.join("RuntimeHost.runtimeconfig.json").is_file()
        })
        .ok_or_else(|| "bundled .NET runtime directory was not found".to_owned())
}

type HostfxrHandle = *mut c_void;
type HostfxrInitialize =
    unsafe extern "C" fn(*const HostChar, *const c_void, *mut HostfxrHandle) -> i32;
type HostfxrGetRuntimeDelegate = unsafe extern "C" fn(HostfxrHandle, i32, *mut *mut c_void) -> i32;
type HostfxrClose = unsafe extern "C" fn(HostfxrHandle) -> i32;
type ManagedBridgeInitialize = unsafe extern "C" fn(i32, usize, *mut c_void) -> i32;
type ManagedBridgeDispatch = unsafe extern "C" fn(*const u8, i32) -> i32;
type ManagedBridgeShutdown = unsafe extern "C" fn() -> i32;
type LoadAssembly = unsafe extern "system" fn(
    *const HostChar,
    *const HostChar,
    *const HostChar,
    *const HostChar,
    *const c_void,
    *mut *mut c_void,
) -> i32;
#[repr(C)]
struct HostfxrInitializeParameters {
    size: usize,
    host_path: *const HostChar,
    dotnet_root: *const HostChar,
}

#[cfg(windows)]
type HostChar = u16;
#[cfg(not(windows))]
type HostChar = c_char;

struct CallbackContext {
    app: Mutex<Option<tauri::AppHandle>>,
    frames: Mutex<Vec<Value>>,
    frame_ready: Condvar,
    codec: WireCodec,
}

#[derive(Clone, Copy)]
enum WireCodec {
    Json,
    MessagePack,
}

impl WireCodec {
    fn configured() -> Self {
        match env!("TAURI_DOTNET_BRIDGE_CODEC") {
            "json" => Self::Json,
            "messagepack" => Self::MessagePack,
            _ => unreachable!("Cargo build script validates bridge codec"),
        }
    }

    fn encode(self, frame: &Value) -> Result<Vec<u8>, String> {
        match self {
            Self::Json => serde_json::to_vec(frame).map_err(|error| error.to_string()),
            Self::MessagePack => rmp_serde::to_vec_named(frame).map_err(|error| error.to_string()),
        }
    }

    fn decode(self, bytes: &[u8]) -> Result<Value, String> {
        match self {
            Self::Json => serde_json::from_slice(bytes).map_err(|error| error.to_string()),
            Self::MessagePack => rmp_serde::from_slice(bytes).map_err(|error| error.to_string()),
        }
    }

    fn managed_id(self) -> i32 {
        match self {
            Self::Json => 0,
            Self::MessagePack => 1,
        }
    }
}

pub struct RuntimeHost {
    _library: DynamicLibrary,
    dispatch: ManagedBridgeDispatch,
    shutdown: ManagedBridgeShutdown,
    callback_context: Arc<CallbackContext>,
}

impl RuntimeHost {
    pub fn start(runtime_root: &Path, runtime_config: &Path) -> Result<Self, String> {
        let hostfxr_path = find_hostfxr(runtime_root, runtime_config)?;
        let library = DynamicLibrary(unsafe { platform::open(&hostfxr_path)? });

        let initialize = unsafe {
            load_symbol::<HostfxrInitialize>(library.0, "hostfxr_initialize_for_runtime_config")?
        };
        let get_runtime_delegate = unsafe {
            load_symbol::<HostfxrGetRuntimeDelegate>(library.0, "hostfxr_get_runtime_delegate")?
        };
        let close = unsafe { load_symbol::<HostfxrClose>(library.0, "hostfxr_close")? };
        let config_path = host_path(runtime_config)?;
        let root_path = host_path(runtime_root)?;
        let parameters = HostfxrInitializeParameters {
            size: std::mem::size_of::<HostfxrInitializeParameters>(),
            host_path: std::ptr::null(),
            dotnet_root: root_path.as_ptr(),
        };
        let mut context = std::ptr::null_mut();

        let status = unsafe {
            initialize(
                config_path.as_ptr(),
                &parameters as *const _ as *const c_void,
                &mut context,
            )
        };
        if status < 0 {
            if !context.is_null() {
                unsafe { close(context) };
            }
            return Err(format!(
                "hostfxr initialization failed with status {status}"
            ));
        }

        let mut load_assembly_pointer = std::ptr::null_mut();
        let status = unsafe {
            get_runtime_delegate(
                context,
                HOSTFXR_LOAD_ASSEMBLY_AND_GET_FUNCTION_POINTER,
                &mut load_assembly_pointer,
            )
        };
        unsafe { close(context) };

        if status < 0 || load_assembly_pointer.is_null() {
            return Err(format!(
                "hostfxr runtime initialization failed with status {status}"
            ));
        }

        let load_assembly =
            unsafe { std::mem::transmute::<*mut c_void, LoadAssembly>(load_assembly_pointer) };
        let resources_root = runtime_root
            .parent()
            .and_then(Path::parent)
            .ok_or_else(|| "bundled resource directory was not found".to_owned())?;
        let host_project = env!("TAURI_DOTNET_BRIDGE_HOST_PROJECT");
        let host_assembly = env!("TAURI_DOTNET_BRIDGE_HOST_ASSEMBLY");
        let host_type = format!("{}, {host_assembly}", env!("TAURI_DOTNET_BRIDGE_HOST_TYPE"));
        let assembly_path = resources_root
            .join("backend")
            .join(host_project)
            .join(format!("{host_assembly}.dll"));
        let initialize = load_managed_method::<ManagedBridgeInitialize>(
            load_assembly,
            &assembly_path,
            &host_type,
            env!("TAURI_DOTNET_BRIDGE_INITIALIZE"),
        )?;
        let dispatch = load_managed_method::<ManagedBridgeDispatch>(
            load_assembly,
            &assembly_path,
            &host_type,
            env!("TAURI_DOTNET_BRIDGE_DISPATCH"),
        )?;
        let shutdown = load_managed_method::<ManagedBridgeShutdown>(
            load_assembly,
            &assembly_path,
            &host_type,
            env!("TAURI_DOTNET_BRIDGE_SHUTDOWN"),
        )?;
        let codec = WireCodec::configured();
        let callback_context = Arc::new(CallbackContext {
            app: Mutex::new(None),
            frames: Mutex::new(Vec::new()),
            frame_ready: Condvar::new(),
            codec,
        });
        let context_pointer = Arc::as_ptr(&callback_context) as *mut c_void;
        let status = unsafe {
            initialize(
                codec.managed_id(),
                bridge_callback as *const () as usize,
                context_pointer,
            )
        };
        if status != 0 {
            return Err(format!(
                "configured .NET bridge host initialization failed with status {status}"
            ));
        }

        Ok(Self {
            _library: library,
            dispatch,
            shutdown,
            callback_context,
        })
    }

    pub fn set_app_handle(&self, app: tauri::AppHandle) -> Result<(), String> {
        *self
            .callback_context
            .app
            .lock()
            .map_err(|_| "bridge callback lock was poisoned".to_owned())? = Some(app);
        Ok(())
    }

    pub fn dispatch(&self, frame: &Value) -> Result<(), String> {
        let bytes = self.callback_context.codec.encode(frame)?;
        let length =
            i32::try_from(bytes.len()).map_err(|_| "bridge frame is too large".to_owned())?;
        let status = unsafe { (self.dispatch)(bytes.as_ptr(), length) };
        if status == 0 {
            Ok(())
        } else {
            Err(format!(
                "managed bridge rejected frame with status {status}"
            ))
        }
    }

    #[cfg(test)]
    fn take_frame(&self, timeout: Duration) -> Result<Value, String> {
        let frames = self
            .callback_context
            .frames
            .lock()
            .map_err(|_| "bridge frame lock was poisoned".to_owned())?;
        let (mut frames, result) = self
            .callback_context
            .frame_ready
            .wait_timeout_while(frames, timeout, |frames| frames.is_empty())
            .map_err(|_| "bridge frame wait lock was poisoned".to_owned())?;
        if result.timed_out() && frames.is_empty() {
            return Err("timed out waiting for a managed bridge frame".to_owned());
        }
        Ok(frames.remove(0))
    }
}

unsafe extern "C" fn bridge_callback(context: *mut c_void, payload: *const u8, length: i32) -> i32 {
    if context.is_null() || payload.is_null() || length <= 0 {
        return -1;
    }

    let callback_context = unsafe { &*(context as *const CallbackContext) };
    let bytes = unsafe { std::slice::from_raw_parts(payload, length as usize) };
    let frame = match callback_context.codec.decode(bytes) {
        Ok(frame) => frame,
        Err(_) => return -1,
    };

    let app = match callback_context.app.lock() {
        Ok(app) => app.clone(),
        Err(_) => return -1,
    };
    if let Some(app) = app {
        return if app.emit("dotnet-bridge-frame", frame).is_ok() {
            0
        } else {
            -1
        };
    }

    let mut frames = match callback_context.frames.lock() {
        Ok(frames) => frames,
        Err(_) => return -1,
    };
    frames.push(frame);
    callback_context.frame_ready.notify_one();
    0
}

impl Drop for RuntimeHost {
    fn drop(&mut self) {
        unsafe { (self.shutdown)() };
    }
}

fn load_managed_method<T: Copy>(
    load_assembly: LoadAssembly,
    assembly_path: &Path,
    type_name: &str,
    method_name: &str,
) -> Result<T, String> {
    let method_description = format!("{type_name}.{method_name}");
    let assembly_path = host_path(&assembly_path)?;
    let type_name = host_string(type_name)?;
    let method_name = host_string(method_name)?;
    let mut method = std::ptr::null_mut();
    let status = unsafe {
        load_assembly(
            assembly_path.as_ptr(),
            type_name.as_ptr(),
            method_name.as_ptr(),
            (-1isize) as *const HostChar,
            std::ptr::null(),
            &mut method,
        )
    };
    if status < 0 || method.is_null() {
        return Err(format!(
            "failed to load configured managed method {method_description} with status {status}"
        ));
    }
    Ok(unsafe { std::mem::transmute_copy(&method) })
}

struct DynamicLibrary(*mut c_void);

// The library stays loaded for the full app lifetime, and managed calls are serialized by RuntimeHost.
unsafe impl Send for DynamicLibrary {}
unsafe impl Sync for DynamicLibrary {}

impl Drop for DynamicLibrary {
    fn drop(&mut self) {
        unsafe { platform::close(self.0) };
    }
}

unsafe fn load_symbol<T: Copy>(library: *mut c_void, name: &str) -> Result<T, String> {
    let name = CString::new(name).map_err(|error| error.to_string())?;
    let address = unsafe { platform::symbol(library, &name)? };
    if address.is_null() {
        return Err("hostfxr returned a null function pointer".to_owned());
    }
    Ok(unsafe { std::mem::transmute_copy(&address) })
}

fn find_hostfxr(runtime_root: &Path, runtime_config: &Path) -> Result<PathBuf, String> {
    let config: serde_json::Value = serde_json::from_slice(
        &fs::read(runtime_config)
            .map_err(|error| format!("failed to read {}: {error}", runtime_config.display()))?,
    )
    .map_err(|error| format!("invalid .NET runtime configuration: {error}"))?;
    let framework_version = config["runtimeOptions"]["frameworks"]
        .as_array()
        .and_then(|frameworks| {
            frameworks.iter().find_map(|framework| {
                (framework["name"] == "Microsoft.NETCore.App")
                    .then(|| framework["version"].as_str())
                    .flatten()
            })
        })
        .ok_or_else(|| "runtime configuration does not specify Microsoft.NETCore.App".to_owned())?;
    let mut framework_parts = framework_version.split('.');
    let major = framework_parts
        .next()
        .ok_or_else(|| "invalid .NET framework version".to_owned())?;
    let minor = framework_parts
        .next()
        .ok_or_else(|| "invalid .NET framework version".to_owned())?;
    let compatible_prefix = format!("{major}.{minor}.");

    let fxr_root = runtime_root.join("host").join("fxr");
    let entries = fs::read_dir(&fxr_root)
        .map_err(|error| format!("failed to read {}: {error}", fxr_root.display()))?;
    let mut versions = entries
        .filter_map(Result::ok)
        .filter(|entry| entry.path().is_dir())
        .collect::<Vec<_>>();
    versions.sort_by(|left, right| compare_versions(&left.file_name(), &right.file_name()));

    let library_name = if cfg!(windows) {
        "hostfxr.dll"
    } else if cfg!(target_os = "macos") {
        "libhostfxr.dylib"
    } else {
        "libhostfxr.so"
    };

    let hostfxr_for_framework = versions
        .into_iter()
        .filter(|entry| {
            let version = entry.file_name();
            let version = version.to_string_lossy();
            version == framework_version || version.starts_with(&compatible_prefix)
        })
        .collect::<Vec<_>>();
    hostfxr_for_framework
        .iter()
        .find(|entry| entry.file_name().to_string_lossy() == framework_version)
        .map(|entry| entry.path().join(library_name))
        .filter(|path| path.is_file())
        .or_else(|| {
            hostfxr_for_framework
                .into_iter()
                .rev()
                .map(|entry| entry.path().join(library_name))
                .find(|path| path.is_file())
        })
        .ok_or_else(|| format!("hostfxr was not found under {}", fxr_root.display()))
}

fn compare_versions(left: &std::ffi::OsStr, right: &std::ffi::OsStr) -> Ordering {
    let parse = |value: &std::ffi::OsStr| {
        value
            .to_string_lossy()
            .split('.')
            .map(|part| part.parse::<u32>().unwrap_or(0))
            .collect::<Vec<_>>()
    };
    let left = parse(left);
    let right = parse(right);
    let length = left.len().max(right.len());
    (0..length)
        .map(|index| {
            left.get(index)
                .copied()
                .unwrap_or_default()
                .cmp(&right.get(index).copied().unwrap_or_default())
        })
        .find(|ordering| *ordering != Ordering::Equal)
        .unwrap_or(Ordering::Equal)
}

#[cfg(test)]
mod tests {
    use super::RuntimeHost;
    use std::path::PathBuf;
    use std::time::Duration;

    #[test]
    fn bridge_routes_request_response_and_stream_frames() {
        let runtime_root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("resources")
            .join("dotnet")
            .join(env!("TAURI_DOTNET_RID"));
        let runtime_config = runtime_root.join("RuntimeHost.runtimeconfig.json");

        let runtime_host = RuntimeHost::start(&runtime_root, &runtime_config)
            .expect("failed to initialize CLR and load the configured bridge host");
        runtime_host
            .dispatch(&serde_json::json!({
                "version": 0,
                "type": "request",
                "id": "hello-1",
                "method": "example.message",
                "params": { "msg": "你好 🌍" }
            }))
            .unwrap();
        let response = runtime_host.take_frame(Duration::from_secs(2)).unwrap();
        assert_eq!(response["type"], "response");
        assert_eq!(response["result"]["message"], "Hello, 你好 🌍");

        runtime_host
            .dispatch(&serde_json::json!({
                "version": 0,
                "type": "notification",
                "method": "example.counter.increment",
                "params": {}
            }))
            .unwrap();
        let event = runtime_host.take_frame(Duration::from_secs(2)).unwrap();
        assert_eq!(event["type"], "event");
        assert_eq!(event["method"], "example.counter.changed");
        assert_eq!(event["params"]["value"], 1);

        runtime_host
            .dispatch(&serde_json::json!({
                "version": 0,
                "type": "stream",
                "id": "progress-1",
                "method": "example.progress",
                "params": { "steps": 2 }
            }))
            .unwrap();
        let first = runtime_host.take_frame(Duration::from_secs(2)).unwrap();
        let second = runtime_host.take_frame(Duration::from_secs(2)).unwrap();
        let ended = runtime_host.take_frame(Duration::from_secs(2)).unwrap();
        assert_eq!(first["type"], "event");
        assert_eq!(first["sequence"], 0);
        assert_eq!(second["sequence"], 1);
        assert_eq!(ended["type"], "stream_end");
    }
}

#[cfg(windows)]
fn host_path(path: &Path) -> Result<Vec<HostChar>, String> {
    use std::os::windows::ffi::OsStrExt;
    Ok(path.as_os_str().encode_wide().chain(Some(0)).collect())
}

#[cfg(windows)]
fn host_string(value: &str) -> Result<Vec<HostChar>, String> {
    Ok(value.encode_utf16().chain(Some(0)).collect())
}

#[cfg(not(windows))]
fn host_path(path: &Path) -> Result<CString, String> {
    use std::os::unix::ffi::OsStrExt;
    CString::new(path.as_os_str().as_bytes()).map_err(|error| error.to_string())
}

#[cfg(not(windows))]
fn host_string(value: &str) -> Result<CString, String> {
    CString::new(value).map_err(|error| error.to_string())
}

#[cfg(windows)]
mod platform {
    use super::*;
    use std::os::windows::ffi::OsStrExt;

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn LoadLibraryW(path: *const u16) -> *mut c_void;
        fn GetProcAddress(library: *mut c_void, name: *const c_char) -> *mut c_void;
        fn FreeLibrary(library: *mut c_void) -> i32;
    }

    pub unsafe fn open(path: &Path) -> Result<*mut c_void, String> {
        let path = path
            .as_os_str()
            .encode_wide()
            .chain(Some(0))
            .collect::<Vec<_>>();
        let library = unsafe { LoadLibraryW(path.as_ptr()) };
        if library.is_null() {
            return Err("failed to load hostfxr library".to_owned());
        }
        Ok(library)
    }

    pub unsafe fn symbol(library: *mut c_void, name: &CStr) -> Result<*mut c_void, String> {
        Ok(unsafe { GetProcAddress(library, name.as_ptr()) })
    }

    pub unsafe fn close(library: *mut c_void) {
        unsafe { FreeLibrary(library) };
    }
}

#[cfg(unix)]
mod platform {
    use super::*;
    use std::os::unix::ffi::OsStrExt;

    #[cfg(target_os = "macos")]
    #[link(name = "System")]
    unsafe extern "C" {
        fn dlopen(path: *const c_char, mode: i32) -> *mut c_void;
        fn dlsym(library: *mut c_void, name: *const c_char) -> *mut c_void;
        fn dlclose(library: *mut c_void) -> i32;
    }

    #[cfg(not(target_os = "macos"))]
    #[link(name = "dl")]
    unsafe extern "C" {
        fn dlopen(path: *const c_char, mode: i32) -> *mut c_void;
        fn dlsym(library: *mut c_void, name: *const c_char) -> *mut c_void;
        fn dlclose(library: *mut c_void) -> i32;
    }

    pub unsafe fn open(path: &Path) -> Result<*mut c_void, String> {
        let path = CString::new(path.as_os_str().as_bytes()).map_err(|error| error.to_string())?;
        let library = unsafe { dlopen(path.as_ptr(), 2) };
        if library.is_null() {
            return Err("failed to load hostfxr library".to_owned());
        }
        Ok(library)
    }

    pub unsafe fn symbol(library: *mut c_void, name: &CStr) -> Result<*mut c_void, String> {
        Ok(unsafe { dlsym(library, name.as_ptr()) })
    }

    pub unsafe fn close(library: *mut c_void) {
        unsafe { dlclose(library) };
    }
}

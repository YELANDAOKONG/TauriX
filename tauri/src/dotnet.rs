use std::cmp::Ordering;
use std::ffi::{CStr, CString, c_char, c_void};
use std::fs;
use std::path::{Path, PathBuf};

const HOSTFXR_GET_FUNCTION_POINTER: i32 = 6;

pub fn locate_runtime_root() -> Result<PathBuf, String> {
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

pub struct RuntimeHost {
    _library: DynamicLibrary,
    _get_function_pointer: *mut c_void,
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

        let mut delegate = std::ptr::null_mut();
        let status =
            unsafe { get_runtime_delegate(context, HOSTFXR_GET_FUNCTION_POINTER, &mut delegate) };
        unsafe { close(context) };

        if status < 0 || delegate.is_null() {
            return Err(format!(
                "hostfxr runtime initialization failed with status {status}"
            ));
        }

        Ok(Self {
            _library: library,
            _get_function_pointer: delegate,
        })
    }
}

struct DynamicLibrary(*mut c_void);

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

#[cfg(windows)]
fn host_path(path: &Path) -> Result<Vec<HostChar>, String> {
    use std::os::windows::ffi::OsStrExt;
    Ok(path.as_os_str().encode_wide().chain(Some(0)).collect())
}

#[cfg(not(windows))]
fn host_path(path: &Path) -> Result<CString, String> {
    use std::os::unix::ffi::OsStrExt;
    CString::new(path.as_os_str().as_bytes()).map_err(|error| error.to_string())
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

use std::ffi::CStr;
use std::os::raw::c_char;
use std::path::PathBuf;
use std::sync::OnceLock;

static SERVER_PORT: OnceLock<u16> = OnceLock::new();

fn start_with_dir(dir: PathBuf) -> u16 {
    *SERVER_PORT.get_or_init(|| {
        kino_server::spawn_server_blocking(dir, 0).unwrap_or(0)
    })
}

/// Starts the embedded Kino Rust HTTP server on a free localhost port.
/// Returns the bound port (> 0), or 0 if startup failed.
#[no_mangle]
pub unsafe extern "C" fn kino_start_server(data_dir: *const c_char) -> u16 {
    let dir = if data_dir.is_null() {
        PathBuf::from(".")
    } else {
        match CStr::from_ptr(data_dir).to_str() {
            Ok(s) if !s.is_empty() => PathBuf::from(s),
            _ => PathBuf::from("."),
        }
    };
    start_with_dir(dir)
}

#[cfg(target_os = "android")]
#[no_mangle]
pub extern "system" fn Java_io_barangsejuk_kino_KinoBridge_startServer(
    mut env: jni::JNIEnv,
    _class: jni::objects::JClass,
    data_dir: jni::objects::JString,
) -> jni::sys::jint {
    let dir: PathBuf = match env.get_string(&data_dir) {
        Ok(s) => PathBuf::from(s.to_str().unwrap_or(".")),
        Err(_) => PathBuf::from("."),
    };
    start_with_dir(dir) as jni::sys::jint
}

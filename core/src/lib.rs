pub mod bridge;
pub mod macros;
pub mod modules;
pub mod transport;

use modules::bvs::BvsConfig;
use modules::Modules;
use once_cell::sync::OnceCell;
use std::sync::{Arc, Mutex};
use tracing::{debug, error, warn};
use transport::Transport;

pub use bridge::lua_print;

static THREAD_START_HOOK: OnceCell<fn()> = OnceCell::new();

pub fn set_thread_start_hook(hook: fn()) {
    let _ = THREAD_START_HOOK.set(hook);
}

pub(crate) fn run_thread_start_hook() {
    if let Some(hook) = THREAD_START_HOOK.get() {
        hook();
    }
}

#[cfg(not(target_os = "switch"))]
static MOD_DIR: OnceCell<std::path::PathBuf> = OnceCell::new();

#[cfg(not(target_os = "switch"))]
pub fn mod_dir() -> Option<&'static std::path::Path> {
    MOD_DIR.get().map(|dir| dir.as_path())
}

pub fn get_bvs_config() -> &'static Arc<BvsConfig> {
    static INSTANCE: OnceCell<Arc<BvsConfig>> = OnceCell::new();
    INSTANCE.get_or_init(|| {
        #[cfg(target_os = "windows")]
        {
            let path = mod_dir()
                .expect("[bvs_config] mod folder unknown")
                .join("lovely")
                .join("bvs.json");
            let content = std::fs::read_to_string(&path)
                .unwrap_or_else(|e| panic!("[bvs_config] Could not read {path:?}: {e}"));
            let config = serde_json::from_str::<BvsConfig>(&content)
                .unwrap_or_else(|e| panic!("[bvs_config] Failed to parse config: {e:?}"));
            return Arc::new(config);
        }

        #[cfg(not(target_os = "windows"))]
        {
            // Android and Switch, the Lua side knows where the mod folder is
            use crate::macros::macros::execute_lua_function_with_result;

            let bvs_conf = execute_lua_function_with_result!("get_bvs_json", String);
            if bvs_conf.is_empty() {
                panic!("[bvs_config] Config file not found (bvs.json missing from mod folder)");
            }
            match serde_json::from_str::<BvsConfig>(&bvs_conf) {
                Ok(config) => return Arc::new(config),
                Err(e) => {
                    panic!("[bvs_config] Failed to parse config: {:?}", e);
                }
            }
        }
    })
}

pub fn get_modules() -> &'static Arc<Mutex<Modules>> {
    static INSTANCE: OnceCell<Arc<Mutex<Modules>>> = OnceCell::new();
    INSTANCE.get_or_init(|| {
        let modules = Arc::new(Mutex::new(Modules::init()));
        modules
    })
}

pub fn reset_modules() {
    let modules = get_modules();

    *modules.lock().unwrap() = Modules::init();
}

/// The connection to the opponent (WebRTC socket or relay client)
static TRANSPORT: OnceCell<Arc<Mutex<Option<Transport>>>> = OnceCell::new();

/// True once a transport exists and its background routine has ended
pub fn is_ws_routine_finished() -> bool {
    match TRANSPORT.get() {
        Some(transport) => match transport.lock() {
            Ok(guard) => guard
                .as_ref()
                .map(|t| !t.is_routine_running())
                .unwrap_or(false),
            Err(_) => false,
        },
        None => false,
    }
}

#[cfg(not(target_os = "switch"))]
static RUNTIME: OnceCell<tokio::runtime::Runtime> = OnceCell::new();

#[cfg(not(target_os = "switch"))]
pub fn get_runtime() -> &'static tokio::runtime::Runtime {
    RUNTIME.get_or_init(|| {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(4)
            .enable_all()
            .build()
            .unwrap();
        runtime
    })
}

pub fn get_transport() -> Option<&'static Arc<Mutex<Option<Transport>>>> {
    TRANSPORT.get()
}

pub fn set_transport(transport: Transport) {
    if TRANSPORT.get().is_some() && TRANSPORT.get().unwrap().lock().unwrap().is_some() {
        warn!("[Network] transport already set");
        return;
    }

    if TRANSPORT.get().is_none() {
        match TRANSPORT.set(Arc::new(Mutex::new(Some(transport)))) {
            Ok(_) => debug!("[Network] transport set"),
            Err(_) => error!("[Network] failed to set the transport"),
        }
    } else {
        TRANSPORT.get().unwrap().lock().unwrap().replace(transport);
        debug!("[Network] transport replaced");
    }
}

pub fn reset_transport() {
    if TRANSPORT.get().is_none() {
        warn!("[Network] transport already reset");
        return;
    }

    if let Some(transport) = TRANSPORT.get() {
        match transport.lock() {
            Ok(mut transport) => {
                transport.take();
            }
            Err(poison) => {
                let mut transport = poison.into_inner();
                transport.take();
            }
        }
    }

    debug!("[Network] transport reset");
}

#[cfg(all(target_os = "windows", feature = "mlua"))]
const MAX_LOG_FILES: usize = 10;

#[cfg(all(target_os = "windows", feature = "mlua"))]
fn create_log_file() -> Option<std::fs::File> {
    use std::{
        fs::{create_dir_all, read_dir},
        path::PathBuf,
    };

    use time::OffsetDateTime;

    let dir = mod_dir()?.join("logs");
    create_dir_all(&dir).ok()?;

    let mut logs: Vec<PathBuf> = read_dir(&dir)
        .ok()?
        .filter_map(|entry| entry.ok().map(|e| e.path()))
        .filter(|path| {
            path.file_name()
                .and_then(|name| name.to_str())
                .map_or(false, |name| {
                    name.starts_with("bvs-") && name.ends_with(".log")
                })
        })
        .collect();
    logs.sort();
    let excess = logs.len().saturating_sub(MAX_LOG_FILES - 1);
    for path in logs.iter().take(excess) {
        let _ = std::fs::remove_file(path);
    }

    let now = OffsetDateTime::now_utc();
    let stamp = format!(
        "{:04}.{:02}.{:02}-{:02}.{:02}.{:02}",
        now.year(),
        u8::from(now.month()),
        now.day(),
        now.hour(),
        now.minute(),
        now.second()
    );

    let mut path = dir.join(format!("bvs-{stamp}.log"));
    if path.exists() {
        path = dir.join(format!("bvs-{stamp}-{}.log", std::process::id()));
    }

    std::fs::File::create(path).ok()
}

#[cfg(all(target_os = "windows", feature = "mlua"))]
fn init_tracing_with_file() {
    use tracing_subscriber::prelude::*;

    let console = tracing_subscriber::fmt::layer()
        .compact()
        .with_thread_names(true)
        .with_target(true)
        .with_ansi(false); // lovely console doesn't support ANSI

    let file_layer = create_log_file().map(|f| {
        tracing_subscriber::fmt::layer()
            .compact()
            .with_thread_names(true)
            .with_target(true)
            .with_ansi(false)
            .with_writer(std::sync::Mutex::new(f))
    });

    let file_filter = tracing_subscriber::filter::Targets::new()
        .with_default(tracing::Level::INFO)
        .with_target("bvs", tracing::Level::DEBUG)
        .with_target("matchbox_socket", tracing::Level::DEBUG);

    let _ = tracing_subscriber::registry()
        .with(console.with_filter(tracing_subscriber::filter::LevelFilter::INFO))
        .with(file_layer.map(|l| l.with_filter(file_filter)))
        .try_init();
}

/// Pin our dll so that SMODS restarts dont break the game
#[cfg(all(target_os = "windows", feature = "mlua"))]
unsafe fn keep_dll_loaded() {
    use std::ffi::c_void;

    extern "system" {
        fn GetModuleHandleExW(flags: u32, address: *const c_void, module: *mut *mut c_void) -> i32;
    }
    const PIN: u32 = 1;
    const FROM_ADDRESS: u32 = 4;

    let mut module = std::ptr::null_mut();
    GetModuleHandleExW(
        PIN | FROM_ADDRESS,
        luaopen_bvs as *const c_void,
        &mut module,
    );
}

#[cfg(feature = "mlua")]
#[no_mangle]
pub unsafe extern "C" fn luaopen_bvs(lua: *mut mlua::lua_State) -> i32 {
    #[cfg(target_os = "windows")]
    keep_dll_loaded();

    if let Some(dir) = bridge::mlua::global_string(lua, "BVS_MOD_DIR") {
        let _ = MOD_DIR.set(dir.into());
    }

    static TRACING: std::sync::Once = std::sync::Once::new();
    TRACING.call_once(|| {
        #[cfg(target_os = "windows")]
        init_tracing_with_file();

        #[cfg(not(target_os = "windows"))]
        let _ = tracing_subscriber::fmt()
            .compact()
            .with_max_level(tracing::Level::DEBUG)
            .with_ansi(false)
            .try_init();
    });

    bridge::mlua::install_state(lua);

    0
}

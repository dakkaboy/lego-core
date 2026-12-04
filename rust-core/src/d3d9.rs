use crate::{
    game, game_menu,
    loader::{self, Bridge},
};
use std::cell::Cell;
use std::ffi::{CStr, OsString, c_char};
use std::os::windows::ffi::OsStringExt;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, OnceLock};

#[link(name = "kernel32")]
unsafe extern "system" {
    fn GetSystemDirectoryW(path: *mut u16, length: u32) -> u32;
    fn GetModuleHandleExW(flags: u32, address: *const u16, module: *mut usize) -> i32;
    fn GetModuleFileNameW(module: usize, path: *mut u16, length: u32) -> u32;
    fn LoadLibraryW(path: *const u16) -> usize;
    fn GetProcAddress(module: usize, name: *const c_char) -> usize;
}

const GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS: u32 = 4;
const GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT: u32 = 2;

static SYSTEM_DLL: AtomicUsize = AtomicUsize::new(0);
static SYSTEM_LOAD: Mutex<()> = Mutex::new(());
static CORE: OnceLock<Core> = OnceLock::new();
thread_local! {
    static INITIALIZING: Cell<bool> = const { Cell::new(false) };
}

struct Startup;

impl Startup {
    fn enter() -> Option<Self> {
        if INITIALIZING.replace(true) {
            None
        } else {
            Some(Self)
        }
    }
}

impl Drop for Startup {
    fn drop(&mut self) {
        INITIALIZING.set(false);
    }
}

struct Core {
    on12: bool,
    mods: loader::Loaded,
}

fn entry_directory() -> Option<PathBuf> {
    let mut module = 0;
    let flags =
        GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT;
    let address = entry_directory as *const ();
    if unsafe { GetModuleHandleExW(flags, address.cast(), &mut module) } == 0 {
        return None;
    }
    let mut path = [0; 260];
    let length =
        unsafe { GetModuleFileNameW(module, path.as_mut_ptr(), path.len() as u32) } as usize;
    if length == 0 || length == path.len() {
        return None;
    }
    PathBuf::from(OsString::from_wide(&path[..length]))
        .parent()
        .map(PathBuf::from)
}

fn system_dll() -> usize {
    let dll = SYSTEM_DLL.load(Ordering::Acquire);
    if dll != 0 {
        return dll;
    }
    let _guard = SYSTEM_LOAD.lock().unwrap();
    let dll = SYSTEM_DLL.load(Ordering::Relaxed);
    if dll != 0 {
        return dll;
    }
    let mut path = [0; 260];
    let len = unsafe { GetSystemDirectoryW(path.as_mut_ptr(), path.len() as u32) } as usize;
    let name = loader::wide("\\d3d9.dll");
    if len == 0 || len + name.len() > path.len() {
        return 0;
    }
    path[len..len + name.len()].copy_from_slice(&name);
    let dll = unsafe { LoadLibraryW(path.as_ptr()) };
    if dll != 0 {
        SYSTEM_DLL.store(dll, Ordering::Release);
    }
    dll
}

fn resolve(name: &CStr) -> usize {
    let dll = system_dll();
    if dll == 0 {
        0
    } else {
        unsafe { GetProcAddress(dll, name.as_ptr()) }
    }
}

const BRIDGE: Bridge = Bridge {
    prepare_multiplayer: game::prepare_multiplayer,
    menu: game_menu::load_provider,
};

fn core() -> Option<&'static Core> {
    // Init and READY callbacks may construct their own D3D9 object. Only the
    // outer call should initialize the core or apply the game's device hooks.
    let _startup = Startup::enter()?;
    Some(CORE.get_or_init(|| {
        let root = entry_directory().filter(|_| game::supported());
        let (mods, on12) = root.as_ref().map_or_else(
            || (loader::Loaded::default(), false),
            |root| {
                let mods = loader::load_mods(root, false, &BRIDGE);
                let on12 = mods.graphics.is_some() || loader::force_on12();
                crate::d3d_events::set_scene_support(mods.scene_attach != 0);
                game::ready(mods.multiplayer);
                (mods, on12)
            },
        );
        Core { mods, on12 }
    }))
}

#[unsafe(no_mangle)]
extern "C" fn lego_core_preview_v1() {
    if game::supported() {
        return;
    }
    if let Some(root) = entry_directory() {
        loader::load_mods(&root, true, &BRIDGE);
    }
}

#[repr(C)]
struct On12Args {
    enable: i32,
    device: usize,
    queues: [usize; 2],
    count: u32,
    node: u32,
}

fn create_on12(version: u32) -> usize {
    let address = resolve(c"Direct3DCreate9On12");
    if address == 0 {
        return 0;
    }
    let f = unsafe {
        std::mem::transmute::<usize, unsafe extern "system" fn(u32, *const On12Args, u32) -> usize>(
            address,
        )
    };
    unsafe {
        f(
            version,
            &On12Args {
                enable: 1,
                device: 0,
                queues: [0; 2],
                count: 0,
                node: 0,
            },
            1,
        )
    }
}

fn create_native(address: usize, version: u32) -> usize {
    if address == 0 {
        return 0;
    }
    let create: unsafe extern "system" fn(u32) -> usize = unsafe { std::mem::transmute(address) };
    unsafe { create(version) }
}

#[unsafe(no_mangle)]
extern "system" fn Direct3DCreate9(version: u32) -> usize {
    let original = resolve(c"Direct3DCreate9");
    let Some(core) = core() else {
        return create_native(original, version);
    };
    let translated = if core.on12 { create_on12(version) } else { 0 };
    let api = if translated != 0 {
        translated
    } else {
        create_native(original, version)
    };
    if api == 0 {
        return 0;
    }
    if core.mods.multiplayer {
        game::background_device(api);
    }
    if let Some(graphics) = core.mods.graphics.as_ref().filter(|_| translated != 0) {
        let f = unsafe {
            std::mem::transmute::<usize, unsafe extern "C" fn(usize, *const u16) -> i32>(
                graphics.attach,
            )
        };
        unsafe { f(api, loader::wide(&graphics.worker).as_ptr()) };
    } else if core.mods.scene_attach != 0 && crate::d3d_events::scene_requested() {
        let attach: unsafe extern "C" fn(usize) -> i32 =
            unsafe { std::mem::transmute(core.mods.scene_attach) };
        unsafe { attach(api) };
    }
    crate::d3d_events::watch(api);
    api
}

#[cfg(feature = "compat-api")]
pub(crate) fn test_startup_reentry() -> bool {
    let Some(startup) = Startup::enter() else {
        return false;
    };
    let nested = core().is_none() && Direct3DCreate9(0) == 0 && core().is_none();
    drop(startup);
    nested && CORE.get().is_none() && !INITIALIZING.get()
}

macro_rules! forward {
    ($name:ident, $symbol:expr, ($($arg:ident: $ty:ty),*) $(-> $result:ty, $fallback:expr)?) => {
        #[unsafe(no_mangle)]
        unsafe extern "system" fn $name($($arg: $ty),*) $(-> $result)? {
            let address = resolve($symbol);
            if address == 0 { return $($fallback)?; }
            let f = unsafe { std::mem::transmute::<usize, unsafe extern "system" fn($($ty),*) $(-> $result)?>(address) };
            unsafe { f($($arg),*) }
        }
    };
}

forward!(Direct3DCreate9Ex, c"Direct3DCreate9Ex", (version: u32, device: *mut usize) -> i32, 0x8000_4001u32 as i32);
forward!(D3DPERF_BeginEvent, c"D3DPERF_BeginEvent", (color: u32, name: *const u16) -> i32, -1);
forward!(D3DPERF_EndEvent, c"D3DPERF_EndEvent", () -> i32, -1);
forward!(D3DPERF_SetMarker, c"D3DPERF_SetMarker", (color: u32, name: *const u16));
forward!(D3DPERF_SetRegion, c"D3DPERF_SetRegion", (color: u32, name: *const u16));
forward!(D3DPERF_SetOptions, c"D3DPERF_SetOptions", (options: u32));
forward!(D3DPERF_GetStatus, c"D3DPERF_GetStatus", () -> u32, 0);
forward!(D3DPERF_QueryRepeatFrame, c"D3DPERF_QueryRepeatFrame", () -> i32, 0);
forward!(DebugSetMute, c"DebugSetMute", ());

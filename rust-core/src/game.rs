use crate::events::{Message, lego_core_events_emit, lego_core_events_wants};
use crate::game_memory::{self as memory, PAGE_READWRITE, VirtualProtect, game_address};
use crate::game_menu;
use crate::game_patch::{self, Patch};
use std::ffi::c_char;
use std::mem;
use std::ptr;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, OnceLock};

const GAME_BASE: usize = 0x400000;
const GAME_TIMESTAMP: u32 = 0x4d5abe1c;
const GAME_WORLD: usize = 0xfb4a20;
const WORLD_DEFINITION: usize = 0x220;
const DEFINITION_LEVEL: usize = 0x94;
const GAME_CLOCK: usize = 0xfb4b6c;
const INSTANCE_DEVICE: usize = 0xf92280;
const WINDOWED_FLAG: usize = 0xf92730;
const PROFILE_IMPORT: usize = 0xabf25c;
const TICK_CALL: usize = 0x889fa0;
const ORIGINAL_TICK: usize = 0x889640;
const DIRECT3D_CREATE_DEVICE_SLOT: usize = 16;

#[link(name = "kernel32")]
unsafe extern "system" {
    pub(crate) fn GetModuleHandleA(module: *const c_char) -> usize;
    fn GetEnvironmentVariableA(name: *const c_char, output: *mut u8, capacity: u32) -> u32;
}

pub(crate) fn supported() -> bool {
    let base = unsafe { GetModuleHandleA(ptr::null()) };
    if base != GAME_BASE || !memory::accessible(base, 0x40, false) {
        return false;
    }
    let pe_offset = unsafe { memory::load::<u32>(base + 0x3c) } as usize;
    let Some(pe) = base.checked_add(pe_offset) else {
        return false;
    };
    memory::accessible(pe, 12, false)
        && unsafe {
            memory::load::<u32>(pe) == u32::from_le_bytes(*b"PE\0\0")
                && memory::load::<u32>(pe + 8) == GAME_TIMESTAMP
                && memory::load::<u16>(pe + 4) == 0x14c
        }
}

static PROFILE: OnceLock<[u8; 260]> = OnceLock::new();
static ORIGINAL_FOLDER: AtomicUsize = AtomicUsize::new(0);
type FolderPath = unsafe extern "system" fn(usize, i32, usize, u32, *mut u8) -> i32;

fn read_env<const N: usize>(name: &std::ffi::CStr) -> Option<([u8; N], usize)> {
    let mut data = [0; N];
    let length =
        unsafe { GetEnvironmentVariableA(name.as_ptr(), data.as_mut_ptr(), N as u32) } as usize;
    (length != 0 && length < N).then_some((data, length))
}

unsafe extern "system" fn folder_path(
    owner: usize,
    folder: i32,
    token: usize,
    flags: u32,
    path: *mut u8,
) -> i32 {
    if let Some(profile) = PROFILE
        .get()
        .filter(|_| folder & 0xff == 0x1a && !path.is_null())
    {
        let length = profile.iter().position(|&b| b == 0).unwrap();
        unsafe { ptr::copy_nonoverlapping(profile.as_ptr(), path, length + 1) };
        return 0;
    }
    let native: FolderPath = unsafe { mem::transmute(ORIGINAL_FOLDER.load(Ordering::Acquire)) };
    unsafe { native(owner, folder, token, flags, path) }
}

pub(crate) fn prepare_multiplayer() {
    // Match the native launcher path which assigns the first controller to each network process.
    unsafe { memory::store::<i32>(game_address(INSTANCE_DEVICE), 1) };
    game_patch::apply(&[Patch {
        address: game_address(0x63d633),
        expected: [0x3b, 0x05, 0x04, 0xf0, 0xfd, 0x00],
        replacement: [0x83, 0xf8, 0x01, 0x90, 0x90, 0x90],
    }]);
    if let Some((profile, _)) = read_env::<260>(c"CLONEWARS_PROFILE") {
        let _ = PROFILE.set(profile);
        let hook = folder_path as *const () as usize;
        let original = unsafe { memory::load::<usize>(game_address(PROFILE_IMPORT)) };
        if original != 0 && original != hook {
            replace_pointer(game_address(PROFILE_IMPORT), hook, &ORIGINAL_FOLDER);
        }
    }
}

pub(crate) fn replace_pointer(slot: usize, hook: usize, original: &AtomicUsize) {
    let mut previous = 0;
    if !slot.is_multiple_of(mem::align_of::<AtomicUsize>())
        || unsafe { VirtualProtect(slot, mem::size_of::<usize>(), PAGE_READWRITE, &mut previous) }
            == 0
    {
        return;
    }
    unsafe {
        let entry = AtomicUsize::from_ptr(slot as *mut usize);
        let native = entry.load(Ordering::Acquire);
        if native != hook && native != 0 {
            original.store(native, Ordering::Release);
            entry.store(hook, Ordering::Release);
        }
        let mut ignored = 0;
        VirtualProtect(slot, mem::size_of::<usize>(), previous, &mut ignored);
    }
}

#[repr(C)]
struct Parameters {
    back_width: u32,
    back_height: u32,
    back_format: u32,
    back_count: u32,
    multisample: u32,
    quality: u32,
    swap_effect: u32,
    window: usize,
    windowed: i32,
    auto_depth: i32,
    depth_format: u32,
    flags: u32,
    fullscreen_refresh: u32,
    interval: u32,
}
const _: () =
    assert!(mem::size_of::<Parameters>() == 56 && mem::offset_of!(Parameters, windowed) == 32);

type CreateDevice =
    unsafe extern "system" fn(usize, u32, u32, usize, u32, *mut Parameters, *mut usize) -> i32;
static ORIGINAL_CREATE: AtomicUsize = AtomicUsize::new(0);
static BACKGROUND_INSTALL: Mutex<()> = Mutex::new(());

unsafe extern "system" fn create_device(
    api: usize,
    adapter: u32,
    kind: u32,
    window: usize,
    flags: u32,
    parameters: *mut Parameters,
    device: *mut usize,
) -> i32 {
    if let Some(parameters) = unsafe { parameters.as_mut() } {
        parameters.windowed = 1;
        parameters.fullscreen_refresh = 0;
        unsafe { memory::store::<i32>(game_address(WINDOWED_FLAG), 1) };
    }
    let native: CreateDevice = unsafe { mem::transmute(ORIGINAL_CREATE.load(Ordering::Acquire)) };
    unsafe { native(api, adapter, kind, window, flags, parameters, device) }
}

pub(crate) fn background_device(api: usize) {
    if api == 0 {
        return;
    }
    let windowed = read_env::<8>(c"CLONEWARS_BACKGROUND_CAPTURE")
        .is_some_and(|(value, length)| length == 1 && value[0] == b'1')
        || crate::settings::get("Display", "Windowed", 0) == 1;
    if !windowed {
        return;
    }
    let _guard = BACKGROUND_INSTALL.lock().unwrap();
    // Only the first vtable is chained. A second call after the core's event vtable
    // hook must not rebind the original pointer back to that hook.
    if ORIGINAL_CREATE.load(Ordering::Acquire) != 0 {
        return;
    }
    let vtable = unsafe { memory::load::<usize>(api) };
    if vtable != 0 {
        replace_pointer(
            vtable + DIRECT3D_CREATE_DEVICE_SLOT * mem::size_of::<usize>(),
            create_device as *const () as usize,
            &ORIGINAL_CREATE,
        );
    }
}

extern "thiscall" fn solo_tick(flow: usize) {
    let native: unsafe extern "thiscall" fn(usize) =
        unsafe { mem::transmute(game_address(ORIGINAL_TICK)) };
    unsafe { native(flow) };
    lego_core_scene_inspect_v1();
    lego_core_simulation_tick_v1();
}

pub(crate) fn observed_level() -> i32 {
    let world = unsafe { memory::load::<usize>(game_address(GAME_WORLD)) };
    if !memory::accessible(world, WORLD_DEFINITION + mem::size_of::<usize>(), false) {
        return -1;
    }
    let definition = unsafe { memory::load::<usize>(world + WORLD_DEFINITION) };
    if !memory::accessible(definition, DEFINITION_LEVEL + 2, false) {
        return -1;
    }
    i32::from(unsafe { memory::load::<i16>(definition + DEFINITION_LEVEL) })
}

pub(crate) fn observed_clock() -> u32 {
    unsafe { memory::load(game_address(GAME_CLOCK)) }
}

static READY_THREAD: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

#[link(name = "kernel32")]
unsafe extern "system" {
    fn GetCurrentThreadId() -> u32;
}

pub(crate) fn in_ready() -> bool {
    READY_THREAD.load(std::sync::atomic::Ordering::Acquire) == unsafe { GetCurrentThreadId() }
}

pub(crate) fn ready(multiplayer: bool) {
    let inspection = lego_core_events_wants(crate::scene_objects::INSPECT_EVENT) != 0;
    let solo_tick_hook = !multiplayer
        && (inspection || lego_core_events_wants(256) != 0)
        && game_patch::apply(&[Patch::game_branch(
            TICK_CALL,
            ORIGINAL_TICK,
            solo_tick as *const () as usize,
            0xe8,
        )]);
    if solo_tick_hook
        || (multiplayer
            && crate::gameplay::multiplayer_export(c"clonewars_sdk_scene_inspect_supported_v1")
                != 0)
    {
        crate::gameplay::enable_scene_inspection();
    }
    crate::gameplay::install(multiplayer);
    game_menu::install_back();
    if !multiplayer {
        game_menu::install_solo();
    }
    if supported() {
        READY_THREAD.store(
            unsafe { GetCurrentThreadId() },
            std::sync::atomic::Ordering::Release,
        );
    }
    unsafe { lego_core_events_emit(1, 0, ptr::null()) };
    READY_THREAD.store(0, std::sync::atomic::Ordering::Release);
}

#[unsafe(no_mangle)]
extern "C" fn lego_core_simulation_tick_v1() {
    unsafe { lego_core_events_emit(256, 0, ptr::null()) };
}

#[unsafe(no_mangle)]
extern "C" fn lego_core_scene_inspect_v1() {
    lego_core_scene_inspect_v2(0, 0);
}

#[unsafe(no_mangle)]
extern "C" fn lego_core_scene_inspect_v2(session: u32, epoch: u32) {
    let event = crate::scene_objects::INSPECT_EVENT;
    if lego_core_events_wants(event) != 0 && supported() {
        let level = observed_level();
        if level >= 0 {
            crate::scene_objects::begin_epoch(session, epoch, level);
            crate::scene_objects::dispatch(|| unsafe {
                lego_core_events_emit(event, level as usize, ptr::null());
            });
        }
    }
}

#[unsafe(no_mangle)]
extern "C" fn lego_core_before_input_v1(slot: u32, data: *mut core::ffi::c_void) {
    let input = Message {
        topic: c"clonewars.player.input".as_ptr(),
        bytes: data,
        size: 12,
    };
    unsafe { lego_core_events_emit(512, slot as usize, &input) };
}

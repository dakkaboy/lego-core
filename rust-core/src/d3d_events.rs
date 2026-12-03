use crate::events::{lego_core_events_emit, lego_core_events_wants};
use crate::game;
use crate::game_memory::{PAGE_READWRITE, VirtualProtect};
use std::mem;
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

const DEVICE_CREATED: u32 = 2;
const DEVICE_RESET: u32 = 4;
const LEVEL_ENTER: u32 = 8;
const LEVEL_LEAVE: u32 = 16;
const CLOCK_CHANGED: u32 = 32;
const PRESENT: u32 = 64;

static ORIGINAL_CREATE: AtomicUsize = AtomicUsize::new(0);
static ORIGINAL_RESET: AtomicUsize = AtomicUsize::new(0);
static ORIGINAL_PRESENT: AtomicUsize = AtomicUsize::new(0);
static DEVICE: AtomicUsize = AtomicUsize::new(0);
static INSTALL: Mutex<()> = Mutex::new(());
static TIMELINE: Mutex<Timeline> = Mutex::new(Timeline {
    level: -1,
    clock: None,
});

struct Timeline {
    level: i32,
    clock: Option<u32>,
}

fn emit(event: u32, value: usize) {
    unsafe { lego_core_events_emit(event, value, std::ptr::null()) };
}

unsafe fn install(interface: usize, index: usize, hook: usize, original: &AtomicUsize) {
    let _guard = INSTALL.lock().unwrap();
    if original.load(Ordering::Acquire) != 0 {
        return;
    }
    let table = unsafe { *(interface as *const *mut usize) };
    let slot = unsafe { table.add(index) };
    let address = unsafe { slot.read() };
    if address == hook || address == 0 {
        return;
    }
    let mut protection = 0;
    if unsafe {
        VirtualProtect(
            slot as usize,
            mem::size_of::<usize>(),
            PAGE_READWRITE,
            &mut protection,
        )
    } == 0
    {
        return;
    }
    original.store(address, Ordering::Release);
    unsafe {
        // COM vtable entries are pointer-aligned. Publish the chain atomically.
        AtomicUsize::from_ptr(slot).store(hook, Ordering::Release);
        VirtualProtect(
            slot as usize,
            mem::size_of::<usize>(),
            protection,
            &mut protection,
        );
    }
}

pub(super) fn watch(api: usize) {
    if api != 0 && lego_core_events_wants(u32::MAX) != 0 {
        unsafe { install(api, 16, create as *const () as usize, &ORIGINAL_CREATE) };
    }
}

unsafe extern "system" fn create(
    object: usize,
    adapter: u32,
    kind: u32,
    window: usize,
    flags: u32,
    params: usize,
    out: *mut usize,
) -> i32 {
    let native: unsafe extern "system" fn(usize, u32, u32, usize, u32, usize, *mut usize) -> i32 =
        unsafe { mem::transmute(ORIGINAL_CREATE.load(Ordering::Acquire)) };
    let result = unsafe { native(object, adapter, kind, window, flags, params, out) };
    if result < 0 || out.is_null() || DEVICE.load(Ordering::Acquire) != 0 {
        return result;
    }
    let device = unsafe { *out };
    if device != 0
        && DEVICE
            .compare_exchange(0, device, Ordering::AcqRel, Ordering::Acquire)
            .is_ok()
    {
        unsafe {
            install(device, 16, reset as *const () as usize, &ORIGINAL_RESET);
            install(device, 17, present as *const () as usize, &ORIGINAL_PRESENT);
        }
        emit(DEVICE_CREATED, device);
    }
    result
}

unsafe extern "system" fn reset(device: usize, params: usize) -> i32 {
    let native: unsafe extern "system" fn(usize, usize) -> i32 =
        unsafe { mem::transmute(ORIGINAL_RESET.load(Ordering::Acquire)) };
    let result = unsafe { native(device, params) };
    if result >= 0 && device == DEVICE.load(Ordering::Acquire) {
        emit(DEVICE_RESET, device);
    }
    result
}

fn presented(device: usize) {
    let level = game::observed_level();
    let clock = game::observed_clock();
    let (previous_level, clock_changed) = {
        let mut timeline = TIMELINE.lock().unwrap();
        let previous_level = timeline.level;
        if previous_level != level {
            timeline.level = level;
            timeline.clock = None;
        }
        let clock_changed = level >= 0 && timeline.clock != Some(clock);
        if clock_changed {
            timeline.clock = Some(clock);
        }
        (previous_level, clock_changed)
    };
    if previous_level != level {
        if previous_level >= 0 {
            emit(LEVEL_LEAVE, previous_level as usize);
        }
        if level >= 0 {
            emit(LEVEL_ENTER, level as usize);
        }
    }
    if clock_changed {
        emit(CLOCK_CHANGED, clock as usize);
    }
    emit(PRESENT, device);
}

unsafe extern "system" fn present(device: usize, a: usize, b: usize, c: usize, d: usize) -> i32 {
    let native: unsafe extern "system" fn(usize, usize, usize, usize, usize) -> i32 =
        unsafe { mem::transmute(ORIGINAL_PRESENT.load(Ordering::Acquire)) };
    if device == DEVICE.load(Ordering::Acquire) {
        presented(device);
    }
    unsafe { native(device, a, b, c, d) }
}

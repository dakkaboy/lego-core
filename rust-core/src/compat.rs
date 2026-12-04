use crate::game_memory::game_address;
use crate::{
    game, game_memory as memory, game_menu,
    game_patch::{self, Patch},
};
use std::ffi::{CStr, c_char};
use std::ptr;
use std::sync::Mutex;
use std::sync::atomic::{AtomicI32, AtomicU32, AtomicUsize, Ordering};

#[link(name = "kernel32")]
unsafe extern "system" {
    fn VirtualAlloc(address: usize, bytes: usize, kind: u32, protection: u32) -> usize;
    fn VirtualFree(address: usize, bytes: usize, kind: u32) -> i32;
    fn SetEnvironmentVariableA(name: *const c_char, value: *const c_char) -> i32;
}

struct Allocation(usize);
impl Allocation {
    fn new(address: usize, size: usize, protection: u32) -> Option<Self> {
        let start = unsafe { VirtualAlloc(address, size, 0x3000, protection) };
        if start == 0 {
            return None;
        }
        let allocated = Self(start);
        (address == 0 || address == start).then_some(allocated)
    }
}
impl Drop for Allocation {
    fn drop(&mut self) {
        unsafe { VirtualFree(self.0, 0, 0x8000) };
    }
}

fn patch_protections() -> bool {
    let Some(region) = Allocation::new(0, 0x2000, memory::PAGE_READWRITE) else {
        return false;
    };
    let a = region.0 + 1;
    let b = region.0 + 65;
    let patch = |address, expected| Patch {
        address,
        expected,
        replacement: [1, 2, 3, 4, 5],
    };
    if game_patch::apply(&[patch(a, [0; 5]), patch(b, [1; 5])])
        || unsafe { memory::load::<[u8; 5]>(a) } != [0; 5]
    {
        return false;
    }
    if !game_patch::apply(&[patch(a, [0; 5]), patch(b, [0; 5])])
        || unsafe { memory::load::<[u8; 5]>(a) } != [1, 2, 3, 4, 5]
    {
        return false;
    }
    let mut before = 0;
    unsafe {
        // Both patches occupied one page. Its original protection must be restored.
        if memory::VirtualProtect(region.0, 0x1000, memory::PAGE_READWRITE, &mut before) == 0
            || before != memory::PAGE_READWRITE
            || memory::VirtualProtect(region.0 + 0x1000, 0x1000, 2, &mut before) == 0
        {
            return false;
        }
    }
    memory::accessible(region.0 + 0xfff, 2, false)
        && !memory::accessible(region.0 + 0xfff, 2, true)
        && !memory::accessible(usize::MAX - 2, 4, false)
}

static CAPTIONS: Mutex<Vec<(usize, Vec<u8>)>> = Mutex::new(Vec::new());
static ARM: AtomicU32 = AtomicU32::new(0);
static LABEL_LANGUAGE: AtomicU32 = AtomicU32::new(0);
static SELECTED_INDEX: AtomicI32 = AtomicI32::new(-1);
static MENU_ARGUMENT: AtomicUsize = AtomicUsize::new(0);
static SOLO_TICK: AtomicUsize = AtomicUsize::new(0);

unsafe extern "thiscall" fn caption(widget: usize, text: *const c_char) -> usize {
    let text = unsafe { CStr::from_ptr(text) }.to_bytes().to_vec();
    CAPTIONS.lock().unwrap().push((widget, text));
    widget
}

unsafe extern "C" fn translate(_: *const c_char, _: *mut usize) -> *const c_char {
    if LABEL_LANGUAGE.load(Ordering::Relaxed) == 2 {
        c"\xcd\xee\xe2".as_ptr()
    } else {
        c"NEW GAME".as_ptr()
    }
}
extern "thiscall" fn rebuild(_: usize, _: u32, _: usize) {}
extern "thiscall" fn select(_: usize, _: u32, index: i32, _: u32) {
    SELECTED_INDEX.store(index, Ordering::Relaxed);
}
extern "thiscall" fn highlight(_: usize, _: u32, _: i32, _: u32, _: u32) {}
extern "thiscall" fn old_init(_: usize, argument: usize) {
    MENU_ARGUMENT.store(argument, Ordering::Relaxed);
}
extern "thiscall" fn old_config(_: usize) {}
extern "thiscall" fn old_update(_: usize) {}
extern "thiscall" fn old_select(_: usize, _: i32) -> usize {
    0
}
extern "thiscall" fn old_tick(value: usize) {
    SOLO_TICK.store(value, Ordering::Relaxed);
}

type Register = extern "C" fn(Option<unsafe extern "C" fn(u32, u32, u32) -> *const c_char>) -> i32;
extern "C" fn first_page(option: u32, activate: u32, _: u32) -> *const c_char {
    if option == 0 {
        return c"First".as_ptr();
    }
    if option == 1 {
        if activate != 0 {
            ARM.fetch_add(1, Ordering::Relaxed);
        }
        return c"Enable".as_ptr();
    }
    ptr::null()
}
extern "C" fn second_page(option: u32, _: u32, _: u32) -> *const c_char {
    if option == 0 {
        c"Second".as_ptr()
    } else {
        ptr::null()
    }
}
extern "C" fn first_provider(register: Register) -> i32 {
    register(Some(first_page))
}
extern "C" fn second_provider(register: Register) -> i32 {
    register(Some(second_page))
}

extern "C" fn numbered_page<const INDEX: usize>(option: u32, _: u32, _: u32) -> *const c_char {
    if option == 0 {
        [c"Third", c"Fourth", c"Fifth", c"Sixth"][INDEX].as_ptr()
    } else {
        ptr::null()
    }
}

extern "C" fn more_pages(register: Register) -> i32 {
    register(Some(numbered_page::<0>))
        & register(Some(numbered_page::<1>))
        & register(Some(numbered_page::<2>))
        & register(Some(numbered_page::<3>))
}

unsafe fn branch(address: usize, destination: usize, opcode: u8) {
    let displacement = (destination.wrapping_sub(address + 5) as u32).to_le_bytes();
    unsafe {
        memory::store(
            address,
            [
                opcode,
                displacement[0],
                displacement[1],
                displacement[2],
                displacement[3],
            ],
        )
    };
    memory::flush(address, 5);
}

unsafe fn called_target(address: usize) -> usize {
    (address + 5).wrapping_add(unsafe { memory::load::<i32>(address + 1) } as usize)
}

fn caption_is(widget: usize, expected: &[u8]) -> bool {
    CAPTIONS
        .lock()
        .unwrap()
        .iter()
        .rev()
        .find(|(slot, _)| *slot == widget + 0x74)
        .is_some_and(|(_, text)| text == expected)
}

fn synthetic_menu() -> bool {
    if !game_menu::load_provider(first_provider as *const () as usize)
        || !game_menu::load_provider(second_provider as *const () as usize)
        || !game_menu::load_provider(more_pages as *const () as usize)
        || game_menu::load_provider(first_provider as *const () as usize)
    {
        return false;
    }
    let mut rows = [[0u8; 0x7c]; 8];
    let mut group = [0u8; 0x1e0];
    let mut menu = [0u8; 0x60];
    let group = group.as_mut_ptr() as usize;
    let menu = menu.as_mut_ptr() as usize;
    let first = rows.as_mut_ptr() as usize;
    let widget = |i: usize| first + i * 0x7c;
    let offsets = [0x44, 0x3c, 0x4c, 0x50, 0x54, 0x48, 0x40, 0x58];
    unsafe {
        memory::store::<usize>(game_address(0xfb0b4c), group);
        memory::store::<usize>(group + 0x7c, widget(1));
        memory::store::<f32>(group + 0x114, 0.030);
        for (i, offset) in offsets.iter().enumerate() {
            memory::store::<usize>(menu + offset, widget(i));
            memory::store::<u32>(widget(i) + 0x58, u32::from(i != 0));
        }
        let order = [1, 2, 3, 4, 5, 6, 0, 7];
        for (i, &row) in order.iter().enumerate() {
            let next = order.get(i + 1).map_or(0, |&i| widget(i));
            memory::store::<usize>(widget(row) + 8, next);
        }

        for (address, target) in [
            (0x7679a0, caption as *const () as usize),
            (0x584560, translate as *const () as usize),
            (0x6bd8a0, rebuild as *const () as usize),
            (0x6b1810, select as *const () as usize),
            (0x6bbac0, highlight as *const () as usize),
            (0x757f60, old_init as *const () as usize),
            (0x75e770, old_config as *const () as usize),
            (0x6b15d0, old_select as *const () as usize),
            (0x758250, old_update as *const () as usize),
            (0x889640, old_tick as *const () as usize),
        ] {
            branch(game_address(address), target, 0xe9);
        }
        for (site, original, op) in [
            (0x76010f, 0x757f60, 0xe8),
            (0x7600e7, 0x75e770, 0xe9),
            (0x758272, 0x6b15d0, 0xe8),
            (0x760127, 0x758250, 0xe8),
        ] {
            branch(game_address(site), game_address(original), op);
        }

        game_menu::install_solo();
        game_menu::install_back();
        if called_target(game_address(0x76010f)) == game_address(0x757f60)
            || called_target(game_address(0x760127)) == game_address(0x758250)
        {
            return false;
        }
        let init: unsafe extern "thiscall" fn(usize, usize) =
            std::mem::transmute(called_target(game_address(0x76010f)));
        let config: unsafe extern "thiscall" fn(usize) =
            std::mem::transmute(called_target(game_address(0x7600e7)));
        init(menu, 0x1932);
        config(menu);
    }
    let check = |ok: bool, description: &str| {
        if !ok {
            eprintln!("Menu fixture failed at {description}");
        }
        ok
    };
    let navigation_ok = check(
        MENU_ARGUMENT.load(Ordering::Relaxed) == 0x1932,
        "native thiscall",
    ) && check(caption_is(widget(0), b"Mods"), "root title")
        && check(
            game_menu::lego_menu_selected_v1(menu, widget(0)) == 1,
            "open directory",
        )
        && check(caption_is(widget(1), b"First"), "first provider title")
        && check(
            game_menu::lego_menu_selected_v1(menu, widget(1)) == 1,
            "open provider page",
        )
        && check(caption_is(widget(1), b"Enable"), "provider setting caption")
        && check(
            game_menu::lego_menu_selected_v1(menu, widget(1)) == 1,
            "invoke provider setting",
        )
        && check(ARM.load(Ordering::Relaxed) == 1, "provider activation")
        && check(
            game_menu::lego_menu_selected_v1(menu, widget(7)) == 1,
            "return to directory",
        )
        && check(caption_is(widget(1), b"First"), "restore directory title")
        && check(
            game_menu::lego_menu_selected_v1(menu, widget(2)) == 1,
            "open second provider",
        )
        && check(
            game_menu::lego_menu_selected_v1(menu, widget(7)) == 1
                && SELECTED_INDEX.load(Ordering::Relaxed) == 1,
            "focus the provider after Back",
        )
        && check(
            game_menu::lego_menu_selected_v1(menu, widget(6)) == 1
                && caption_is(widget(1), b"Sixth")
                && SELECTED_INDEX.load(Ordering::Relaxed) == 0,
            "focus the first provider on the next page",
        )
        && check(
            game_menu::lego_menu_selected_v1(menu, widget(0)) == 1
                && caption_is(widget(1), b"First")
                && SELECTED_INDEX.load(Ordering::Relaxed) == 0,
            "focus the first provider on the previous page",
        )
        && check(
            game_menu::lego_menu_selected_v1(menu, widget(7)) == 1,
            "return to root",
        )
        && check(caption_is(widget(0), b"Mods"), "restore root title");
    if !navigation_ok {
        return false;
    }
    LABEL_LANGUAGE.store(2, Ordering::Relaxed);
    unsafe {
        memory::store::<u32>(widget(0) + 0x58, 0);
        let init: unsafe extern "thiscall" fn(usize, usize) =
            std::mem::transmute(called_target(game_address(0x76010f)));
        init(menu, 0x1932);
    }
    check(
        game_menu::lego_menu_selected_v1(menu, widget(0)) == 1,
        "open localized list",
    ) && check(
        game_menu::lego_menu_selected_v1(menu, widget(6)) == 1,
        "open localized second page",
    ) && check(
        caption_is(widget(0), b"\xcf\xf0\xe5\xe4\xfb\xe4\xf3\xf9\xe0\xff"),
        "localized previous page label",
    ) && check(
        caption_is(widget(7), b"\xcd\xe0\xe7\xe0\xe4"),
        "localized Back label",
    )
}

fn synthetic_game() -> bool {
    let Some(arena) = Allocation::new(0, 0xa40000, memory::PAGE_EXECUTE_READWRITE) else {
        eprintln!("Could not allocate fixture image");
        return false;
    };
    memory::FIXTURE_OFFSET.store(arena.0.wrapping_sub(0x580000), Ordering::Relaxed);
    if !synthetic_menu() {
        eprintln!("Synthetic menu failed");
        return false;
    }

    let mut world = [0u8; 0x224];
    let mut definition = [0u8; 0x96];
    unsafe {
        memory::store::<usize>(game_address(0xfb4a20), world.as_mut_ptr() as usize);
        memory::store::<usize>(
            world.as_mut_ptr() as usize + 0x220,
            definition.as_mut_ptr() as usize,
        );
        memory::store::<i16>(definition.as_mut_ptr() as usize + 0x94, 74);
        memory::store::<u32>(game_address(0xfb4b6c), 980);
        // Keep this test local to this process even when caller environment runs a test profile.
        SetEnvironmentVariableA(c"CLONEWARS_PROFILE".as_ptr(), ptr::null());
        memory::store(
            game_address(0x63d633),
            [0x3bu8, 0x05, 0x04, 0xf0, 0xfd, 0x00],
        );
        branch(game_address(0x889fa0), game_address(0x889640), 0xe8);
    };
    game::prepare_multiplayer();
    game::ready(false);
    unsafe {
        let tick: unsafe extern "thiscall" fn(usize) =
            std::mem::transmute(called_target(game_address(0x889fa0)));
        tick(0x1234);
        let actual = (
            called_target(game_address(0x889fa0)) != game_address(0x889640),
            SOLO_TICK.load(Ordering::Relaxed),
            memory::load::<i32>(game_address(0xf92280)),
            memory::load::<[u8; 6]>(game_address(0x63d633)),
            game::observed_level(),
            game::observed_clock(),
        );
        let expected = (
            true,
            0x1234,
            1,
            [0x83, 0xf8, 0x01, 0x90, 0x90, 0x90],
            74,
            980,
        );
        if actual != expected {
            eprintln!("Native tick/world fixture values: {actual:?}");
        }
        actual == expected
    }
}

#[unsafe(no_mangle)]
extern "C" fn lego_core_test_adapter() -> i32 {
    if !crate::d3d9::test_startup_reentry() {
        return 3;
    }
    if !crate::loader::test_preflight() {
        return 4;
    }
    if !crate::assets::test_resolution() {
        return 5;
    }
    if !crate::model::test_import() {
        return 6;
    }
    if !patch_protections() {
        return 1;
    }
    if !entry_gateway() {
        return 7;
    }
    let ok = synthetic_game();
    memory::FIXTURE_OFFSET.store(0, Ordering::Relaxed);
    if ok { 0 } else { 2 }
}

fn entry_gateway() -> bool {
    let Some(region) = Allocation::new(0, 0x1000, memory::PAGE_EXECUTE_READWRITE) else {
        return false;
    };
    let site = region.0;
    let original = AtomicUsize::new(0);
    extern "C" fn replacement() -> i32 {
        42
    }
    let entry: unsafe extern "C" fn() -> i32 = unsafe { std::mem::transmute(site) };
    // mov eax,7; ret
    let prologue = [0xb8, 7, 0, 0, 0];
    unsafe {
        memory::store(site, prologue);
        memory::store::<u8>(site + 5, 0xc3);
    }
    if unsafe { entry() } != 7
        || game_patch::entry_hook(site, [0; 5], replacement as *const () as usize, &original)
        || original.load(Ordering::Acquire) != 0
        || !game_patch::entry_hook(site, prologue, replacement as *const () as usize, &original)
    {
        return false;
    }
    let gateway: unsafe extern "C" fn() -> i32 =
        unsafe { std::mem::transmute(original.load(Ordering::Acquire)) };
    unsafe { entry() == 42 && gateway() == 7 }
}

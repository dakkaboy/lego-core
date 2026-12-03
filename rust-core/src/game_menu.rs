use crate::game_memory::{self as memory, game_address, load, store};
use crate::game_patch::{self, Patch};
use std::cell::{Cell, RefCell};
use std::ffi::{CStr, c_char};
use std::mem;
use std::ptr;
use std::sync::{Mutex, OnceLock};

type Callback = unsafe extern "C" fn(u32, u32, u32) -> *const c_char;
type ProviderInit = unsafe extern "C" fn(*const u16, extern "C" fn(Option<Callback>) -> i32) -> i32;
type Caption = unsafe extern "thiscall" fn(usize, *const c_char) -> usize;
type Translate = unsafe extern "C" fn(*const c_char, *mut usize) -> *const c_char;
type Initialize = unsafe extern "thiscall" fn(usize, usize);
type Configure = unsafe extern "thiscall" fn(usize);
type Select = unsafe extern "thiscall" fn(usize, i32) -> usize;
type XInput = unsafe extern "system" fn(u32, *mut Pad) -> u32;

const MAX_PAGES: usize = 32;
const SLOTS: usize = 8;
const OPTIONS: usize = 5;
const MENU_GROUP: usize = 0xfb0b4c;
const FRONTEND: usize = 0xfb087c;
const ROW_OFFSETS: [usize; SLOTS] = [0x44, 0x3c, 0x4c, 0x50, 0x54, 0x48, 0x40, 0x58];
const CAPTION: usize = 0x7679a0;
const TRANSLATE: usize = 0x584560;
const REBUILD: usize = 0x6bd8a0;
const SELECT: usize = 0x6b1810;
const HIGHLIGHT: usize = 0x6bbac0;
const ORIGINAL_INIT: usize = 0x757f60;
const ORIGINAL_CONFIGURE: usize = 0x75e770;
const ORIGINAL_SELECT: usize = 0x6b15d0;
const ORIGINAL_UPDATE: usize = 0x758250;
const WIDGET_FLAG: usize = 0x58;
const WIDGET_CAPTION: usize = 0x74;
const WIDGET_STRING: usize = 0x78;
const GROUP_SPACING: usize = 0x114;
const GROUP_CURSOR: usize = 0x1d0;

static PAGES: Mutex<Vec<Callback>> = Mutex::new(Vec::new());
static XINPUT_GET_STATE: OnceLock<Option<XInput>> = OnceLock::new();
thread_local! {
    static REGISTRATION: RefCell<Option<Vec<Callback>>> = const { RefCell::new(None) };
    // These are title-menu objects owned by the game UI thread.
    static STATE: Cell<MenuState> = const { Cell::new(MenuState::new()) };
    static BACK_HELD: Cell<bool> = const { Cell::new(false) };
}

#[derive(Clone, Copy)]
struct Slot {
    widget: usize,
    flag: u32,
    text: [u8; 256],
}

#[derive(Clone, Copy)]
enum View {
    Root,
    Directory,
    Page(usize),
}

#[derive(Clone, Copy)]
struct MenuState {
    menu: usize,
    language: u32,
    view: View,
    batch: usize,
    rows: [Slot; SLOTS],
    order: [usize; SLOTS],
    group: usize,
    original_spacing: f32,
    root_spacing: f32,
}

impl MenuState {
    const fn new() -> Self {
        Self {
            menu: 0,
            language: 0,
            view: View::Root,
            batch: 0,
            group: 0,
            rows: [Slot {
                widget: 0,
                flag: 0,
                text: [0; 256],
            }; SLOTS],
            order: [0; SLOTS],
            original_spacing: 0.0,
            root_spacing: 0.0,
        }
    }

    fn set(&self, slot: usize, label: *const c_char) {
        let widget = self.rows[slot].widget;
        let flag = if label.is_null() {
            0
        } else {
            self.rows[1].flag
        };
        unsafe {
            store(widget + WIDGET_FLAG, flag);
            if !label.is_null() {
                caption(widget, label);
            }
        }
    }

    fn localized(&self, english: &CStr, russian: &CStr, ansi: &CStr) -> *const c_char {
        match self.language {
            1 => russian.as_ptr(),
            2 => ansi.as_ptr(),
            _ => english.as_ptr(),
        }
    }

    fn root_title(&self) -> *const c_char {
        if page_count() == 1 {
            return label(0, 0, false, self.language);
        }
        self.localized(c"Mods", c"Моды", c"\xcc\xee\xe4\xfb")
    }

    fn restore_root(&self) {
        for row in &self.rows {
            unsafe {
                caption(row.widget, row.text.as_ptr().cast());
                store(row.widget + WIDGET_FLAG, row.flag);
            }
        }
        self.set(0, self.root_title());
    }

    fn draw(&self) {
        match self.view {
            View::Page(page) => {
                for (i, &slot) in self.order[..OPTIONS].iter().enumerate() {
                    self.set(slot, label(page, i as u32 + 1, false, self.language));
                }
                self.set(self.order[5], ptr::null());
                self.set(self.order[6], ptr::null());
            }
            View::Directory => {
                for (i, &slot) in self.order[..OPTIONS].iter().enumerate() {
                    self.set(slot, label(self.batch + i, 0, false, self.language));
                }
                let next = if self.batch + OPTIONS < page_count() {
                    self.localized(c"Next", c"Далее", c"\xc4\xe0\xeb\xe5\xe5")
                } else {
                    ptr::null()
                };
                let previous = if self.batch != 0 {
                    self.localized(
                        c"Previous",
                        c"Предыдущая",
                        c"\xcf\xf0\xe5\xe4\xfb\xe4\xf3\xf9\xe0\xff",
                    )
                } else {
                    ptr::null()
                };
                self.set(self.order[5], next);
                self.set(self.order[6], previous);
            }
            View::Root => return,
        }
        self.set(
            self.order[7],
            self.localized(c"Back", c"Назад", c"\xcd\xe0\xe7\xe0\xe4"),
        );
    }

    fn refresh(&self, focus: usize) {
        let rebuild: unsafe extern "thiscall" fn(usize, u32, usize) =
            unsafe { mem::transmute(game_address(REBUILD)) };
        let select: unsafe extern "thiscall" fn(usize, u32, i32, u32) =
            unsafe { mem::transmute(game_address(SELECT)) };
        let highlight: unsafe extern "thiscall" fn(usize, u32, i32, u32, u32) =
            unsafe { mem::transmute(game_address(HIGHLIGHT)) };
        let index = self
            .order
            .iter()
            .map(|&slot| self.rows[slot].widget)
            .filter(|&widget| unsafe { load::<u32>(widget + WIDGET_FLAG) != 0 })
            .position(|widget| widget == focus)
            .unwrap_or(0) as i32;
        let spacing = if matches!(self.view, View::Root) {
            self.root_spacing
        } else {
            self.original_spacing
        };
        unsafe {
            store(self.group + GROUP_SPACING, spacing);
            rebuild(self.group, 5, 0);
            select(self.group, 0, index, 0);
            highlight(self.group, 1, load::<i32>(self.group + GROUP_CURSOR), 0, 0);
        }
    }
}

unsafe fn caption(widget: usize, label: *const c_char) {
    let native: Caption = unsafe { mem::transmute(game_address(CAPTION)) };
    unsafe { native(widget + WIDGET_CAPTION, label) };
}

fn page_count() -> usize {
    PAGES.lock().unwrap().len()
}

fn label(page: usize, row: u32, activate: bool, language: u32) -> *const c_char {
    let callback = PAGES.lock().unwrap().get(page).copied();
    callback.map_or(ptr::null(), |f| unsafe {
        f(row, u32::from(activate), language)
    })
}

pub(crate) fn load_provider(address: usize, config: &[u16]) -> bool {
    if REGISTRATION.with(|current| {
        let mut current = current.borrow_mut();
        if current.is_some() {
            return false;
        }
        *current = Some(Vec::new());
        true
    }) {
        let init: ProviderInit = unsafe { mem::transmute(address) };
        let accepted = unsafe { init(config.as_ptr(), register) } != 0;
        let pending = REGISTRATION.with(|current| current.borrow_mut().take().unwrap());
        if accepted && !pending.is_empty() {
            let mut pages = PAGES.lock().unwrap();
            if pages.len() + pending.len() <= MAX_PAGES
                && pending.iter().all(|candidate| {
                    !pages
                        .iter()
                        .any(|page| std::ptr::fn_addr_eq(*page, *candidate))
                })
            {
                pages.extend(pending);
                return true;
            }
        }
    }
    false
}

extern "C" fn register(callback: Option<Callback>) -> i32 {
    let Some(callback) = callback else {
        return 0;
    };
    REGISTRATION.with(|current| {
        let mut current = current.borrow_mut();
        let Some(pending) = current.as_mut() else {
            return 0;
        };
        let pages = PAGES.lock().unwrap();
        if pending.len() + pages.len() == MAX_PAGES
            || pending
                .iter()
                .chain(pages.iter())
                .any(|&page| std::ptr::fn_addr_eq(page, callback))
        {
            return 0;
        }
        pending.push(callback);
        1
    })
}

fn menu_language() -> u32 {
    let translate: Translate = unsafe { mem::transmute(game_address(TRANSLATE)) };
    let key = unsafe { translate(c"NEW_GAME".as_ptr(), ptr::null_mut()) };
    if memory::accessible(key as usize, 4, false)
        && unsafe { *(key as *const [u8; 4]) == *"Но".as_bytes() }
    {
        1
    } else if memory::accessible(key as usize, 2, false)
        && unsafe { *(key as *const [u8; 2]) == [0xcd, 0xee] }
    {
        2
    } else {
        0
    }
}

fn capture_menu(menu: usize) -> Option<MenuState> {
    if page_count() == 0 || !memory::accessible(menu, 0x60, false) {
        return None;
    }
    let mut state = MenuState::new();
    for (row, offset) in state.rows.iter_mut().zip(ROW_OFFSETS) {
        let widget = unsafe { load::<usize>(menu + offset) };
        if !memory::accessible(widget, 0x7c, true) {
            return None;
        }
        row.widget = widget;
        row.flag = unsafe { load::<u32>(widget + WIDGET_FLAG) };
        let buffer = unsafe { load::<usize>(widget + WIDGET_STRING) };
        if buffer != 0 {
            if !memory::accessible(buffer, 2, false) {
                return None;
            }
            let length = usize::from(unsafe { load::<u16>(buffer) } & 0x7fff);
            if length >= row.text.len() || !memory::accessible(buffer + 2, length, false) {
                return None;
            }
            unsafe {
                ptr::copy_nonoverlapping((buffer + 2) as *const u8, row.text.as_mut_ptr(), length)
            };
        }
    }
    if state.rows[0].flag != 0 || state.rows[1].flag == 0 {
        return None;
    }
    let group = unsafe { load::<usize>(game_address(MENU_GROUP)) };
    if !memory::accessible(group, 0x1e0, true) {
        return None;
    }
    let mut widget = unsafe { load::<usize>(group + 0x7c) };
    for slot in &mut state.order {
        *slot = state.rows.iter().position(|row| row.widget == widget)?;
        widget = unsafe { load::<usize>(widget + 8) };
    }
    if widget != 0 {
        return None;
    }
    let spacing = unsafe { load::<f32>(group + GROUP_SPACING) };
    state.original_spacing = spacing;
    state.root_spacing = if spacing > 0.02 && spacing <= 0.04 {
        spacing - 0.005
    } else {
        spacing
    };
    state.menu = menu;
    state.group = group;
    state.language = menu_language();
    Some(state)
}

#[unsafe(no_mangle)]
extern "C" fn lego_menu_initialized_v1(menu: usize) {
    STATE.set(MenuState::new());
    if let Some(state) = capture_menu(menu) {
        unsafe { store(state.group + GROUP_SPACING, state.root_spacing) };
        STATE.set(state);
        state.set(0, state.root_title());
    }
}

#[unsafe(no_mangle)]
extern "C" fn lego_menu_configured_v1(menu: usize) {
    let mut state = STATE.get();
    if state.menu == 0 || state.menu != menu {
        return;
    }
    if !matches!(state.view, View::Root) {
        state.draw();
        return;
    }
    for row in &mut state.rows[1..] {
        row.flag = unsafe { load::<u32>(row.widget + WIDGET_FLAG) };
    }
    STATE.set(state);
    unsafe { store(state.rows[0].widget + WIDGET_FLAG, state.rows[1].flag) };
}

#[unsafe(no_mangle)]
pub(crate) extern "C" fn lego_menu_selected_v1(menu: usize, item: usize) -> i32 {
    let mut state = STATE.get();
    if state.menu == 0 || state.menu != menu || item == 0 {
        return 0;
    }
    let Some(position) = state
        .order
        .iter()
        .position(|&slot| state.rows[slot].widget == item)
    else {
        return 0;
    };
    let count = page_count();
    let mut focus = item;
    match state.view {
        View::Root => {
            if state.order[position] != 0 {
                return 0;
            }
            focus = state.rows[state.order[0]].widget;
            state.view = if count == 1 {
                View::Page(0)
            } else {
                View::Directory
            };
        }
        View::Page(page) if position == 7 && count > 1 => {
            state.view = View::Directory;
            focus = state.rows[state.order[page - state.batch]].widget;
        }
        _ if position == 7 => {
            state.view = View::Root;
            state.batch = 0;
            STATE.set(state);
            state.restore_root();
            state.refresh(state.rows[0].widget);
            return 1;
        }
        View::Page(page) => {
            if position < OPTIONS {
                label(page, position as u32 + 1, true, state.language);
            }
        }
        View::Directory => match position {
            5 if state.batch + OPTIONS < count => {
                state.batch += OPTIONS;
                focus = state.rows[state.order[0]].widget;
            }
            6 if state.batch >= OPTIONS => {
                state.batch -= OPTIONS;
                focus = state.rows[state.order[0]].widget;
            }
            index if index < OPTIONS && state.batch + index < count => {
                state.view = View::Page(state.batch + index);
                focus = state.rows[state.order[0]].widget;
            }
            _ => {}
        },
    }
    STATE.set(state);
    state.draw();
    state.refresh(focus);
    1
}

extern "thiscall" fn init_solo(menu: usize, argument: usize) {
    let original: Initialize = unsafe { mem::transmute(game_address(ORIGINAL_INIT)) };
    unsafe { original(menu, argument) };
    lego_menu_initialized_v1(menu);
}

extern "thiscall" fn configure_solo(menu: usize) {
    let original: Configure = unsafe { mem::transmute(game_address(ORIGINAL_CONFIGURE)) };
    unsafe { original(menu) };
    lego_menu_configured_v1(menu);
}

extern "thiscall" fn select_solo(group: usize, index: i32) -> usize {
    let original: Select = unsafe { mem::transmute(game_address(ORIGINAL_SELECT)) };
    let item = unsafe { original(group, index) };
    if lego_menu_selected_v1(STATE.get().menu, item) != 0 {
        0
    } else {
        item
    }
}

pub(crate) fn install_solo() {
    if page_count() == 0 {
        return;
    }
    game_patch::apply(&[
        Patch::game_branch(
            0x76010f,
            ORIGINAL_INIT,
            init_solo as *const () as usize,
            0xe8,
        ),
        Patch::game_branch(
            0x7600e7,
            ORIGINAL_CONFIGURE,
            configure_solo as *const () as usize,
            0xe9,
        ),
        Patch::game_branch(
            0x758272,
            ORIGINAL_SELECT,
            select_solo as *const () as usize,
            0xe8,
        ),
    ]);
}

fn back(state: MenuState) -> bool {
    let frontend = unsafe { load::<usize>(game_address(FRONTEND)) };
    if !memory::accessible(frontend, 0x410, false)
        || unsafe { load::<u32>(frontend + 0x408) } != 5
        || unsafe { load::<i32>(frontend + 0x40c) } != -1
    {
        return false;
    }
    lego_menu_selected_v1(state.menu, state.rows[state.order[7]].widget) != 0
}

#[link(name = "user32")]
unsafe extern "system" {
    fn GetForegroundWindow() -> usize;
    fn GetWindowThreadProcessId(window: usize, pid: *mut u32) -> u32;
    fn GetAsyncKeyState(key: i32) -> i16;
}

#[link(name = "kernel32")]
unsafe extern "system" {
    fn GetCurrentProcessId() -> u32;
    fn LoadLibraryExW(name: *const u16, file: usize, flags: u32) -> usize;
    fn GetProcAddress(module: usize, name: *const c_char) -> usize;
}

#[derive(Default)]
#[repr(C)]
struct Pad {
    packet: u32,
    buttons: u16,
    rest: [u8; 10],
}

fn load_xinput() -> Option<XInput> {
    let module = unsafe { LoadLibraryExW(crate::loader::wide("xinput1_4.dll").as_ptr(), 0, 0x800) };
    if module == 0 {
        return None;
    }
    let address = unsafe { GetProcAddress(module, c"XInputGetState".as_ptr()) };
    if address == 0 {
        return None;
    }
    Some(unsafe { mem::transmute::<usize, XInput>(address) })
}

extern "thiscall" fn menu_update(menu: usize) {
    let state = STATE.get();
    let mut pid = 0;
    if state.menu == menu
        && menu != 0
        && !matches!(state.view, View::Root)
        && unsafe {
            GetWindowThreadProcessId(GetForegroundWindow(), &mut pid) != 0
                && pid == GetCurrentProcessId()
        }
    {
        let mut down = unsafe { (GetAsyncKeyState(27) | GetAsyncKeyState(8)) < 0 };
        if let Some(get) = XINPUT_GET_STATE.get_or_init(load_xinput) {
            let mut pad = Pad::default();
            down |= unsafe { get(0, &mut pad) } == 0 && pad.buttons & 0x2000 != 0;
        }
        let edge = !BACK_HELD.replace(down) && down;
        if edge && back(state) {
            return;
        }
    } else {
        BACK_HELD.set(false);
    }
    let original: Configure = unsafe { mem::transmute(game_address(ORIGINAL_UPDATE)) };
    unsafe { original(menu) };
}

pub(crate) fn install_back() {
    if page_count() != 0 {
        game_patch::apply(&[Patch::game_branch(
            0x760127,
            ORIGINAL_UPDATE,
            menu_update as *const () as usize,
            0xe8,
        )]);
    }
}

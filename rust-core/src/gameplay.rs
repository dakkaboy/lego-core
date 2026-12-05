use crate::{
    events::{self, Message},
    game, game_memory as memory, game_patch, loader,
};
use std::cell::Cell;
use std::ffi::{CStr, c_char, c_void};
use std::mem::{self, size_of};
use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering};

pub(crate) const SCRIPT_COMMAND: u32 = 1024;
pub(crate) const ANIMATION: u32 = 2048;
pub(crate) const CUTSCENE: u32 = 4096;
pub(crate) const CHARACTER_SPAWN: u32 = 8192;
pub(crate) const SCRIPT_DISPATCH: u32 = 16384;
pub(crate) const PLAYER_MODEL: u32 = 32768;
const MAX_ARGUMENTS: usize = 16;
pub(crate) const MAX_NAME: usize = 128;

#[repr(C)]
pub(crate) struct Api {
    version: u32,
    size: u32,
    available_events: extern "C" fn() -> u32,
    queue_npc_spawn: unsafe extern "C" fn(*const NpcSpawn) -> i32,
    replace_static_collider: unsafe extern "C" fn(u64, *const crate::model::ColliderView) -> i32,
    static_collider_instances: extern "C" fn(u64) -> u32,
    replace_player_model:
        unsafe extern "C" fn(*const crate::model::player_replacement::Request) -> i32,
    player_replacement_stats:
        unsafe extern "C" fn(u32, *mut crate::model::player_replacement::Stats) -> i32,
    register_live_collider: unsafe extern "C" fn(u64, *const crate::model::ColliderView) -> i32,
    queue_live_collider: extern "C" fn(u64) -> i32,
    live_collider_swaps: extern "C" fn(u64) -> u32,
    queue_environment_spawn: unsafe extern "C" fn(*const crate::environment_spawn::Request) -> i32,
    environment_object_present: extern "C" fn(u32) -> i32,
    register_glb_environment:
        unsafe extern "C" fn(*const crate::model::environment_glb::Registration, *mut u64) -> i32,
    queue_glb_environment_spawn:
        unsafe extern "C" fn(*const crate::environment_spawn::Request) -> i32,
    scene_list: unsafe extern "C" fn(*mut crate::scene_objects::Object, u32, *mut u32) -> i32,
    scene_find: unsafe extern "C" fn(
        *const crate::scene_objects::Query,
        *mut crate::scene_objects::Object,
    ) -> i32,
    scene_get: unsafe extern "C" fn(u64, *mut crate::scene_objects::Object) -> i32,
}
const _: () = assert!(mem::offset_of!(Api, scene_list) == 60);

pub(crate) static API: Api = Api {
    version: 1,
    size: size_of::<Api>() as u32,
    available_events,
    queue_npc_spawn,
    replace_static_collider: crate::environment_collision::replace,
    static_collider_instances: crate::environment_collision::instances,
    replace_player_model: crate::model::player_replacement::register,
    player_replacement_stats: crate::model::player_replacement::stats,
    register_live_collider: crate::environment_collision::register_live,
    queue_live_collider,
    live_collider_swaps: crate::environment_collision::live_swaps,
    queue_environment_spawn: crate::environment_spawn::queue,
    environment_object_present: crate::environment_spawn::present,
    register_glb_environment: crate::model::environment_glb::register,
    queue_glb_environment_spawn: crate::environment_spawn::queue_glb,
    scene_list: crate::scene_objects::list,
    scene_find: crate::scene_objects::find,
    scene_get: crate::scene_objects::get,
};

static AVAILABLE: AtomicU32 = AtomicU32::new(0);
static DISPATCH: AtomicUsize = AtomicUsize::new(0);
static SEND_TO_MODULE: AtomicUsize = AtomicUsize::new(0);
static SET_STATE: AtomicUsize = AtomicUsize::new(0);
static SET_ANIMATION: AtomicUsize = AtomicUsize::new(0);
static CUTSCENE_REQUEST: AtomicUsize = AtomicUsize::new(0);
static SPAWN_CHARACTER: AtomicUsize = AtomicUsize::new(0);
static COOP_VETO: AtomicUsize = AtomicUsize::new(0);
static COOP_VETO_HOOKS: AtomicU32 = AtomicU32::new(0);

#[unsafe(no_mangle)]
extern "C" fn lego_core_veto_hooks_v1() -> u32 {
    COOP_VETO_HOOKS.load(Ordering::Acquire)
}

thread_local! {
    static IN_VETO: Cell<bool> = const { Cell::new(false) };
}

extern "C" fn available_events() -> u32 {
    AVAILABLE.load(Ordering::Acquire)
}

pub(crate) fn enable_scene_inspection() {
    AVAILABLE.fetch_or(crate::scene_objects::INSPECT_EVENT, Ordering::Release);
}

#[repr(C)]
struct NpcSpawn {
    character: u32,
    position: [f32; 3],
}

pub(crate) fn multiplayer_export(name: &CStr) -> usize {
    let coop = unsafe { game::GetModuleHandleA(c"clonewars-camera.dll".as_ptr()) };
    if coop == 0 {
        0
    } else {
        loader::export(coop, name)
    }
}

unsafe extern "C" fn queue_npc_spawn(request: *const NpcSpawn) -> i32 {
    if request.is_null() || crate::scene_objects::in_inspection() {
        return 0;
    }
    let address = multiplayer_export(c"clonewars_sdk_queue_spawn");
    if address == 0 {
        return 0;
    }
    let queue: unsafe extern "C" fn(*const NpcSpawn) -> i32 = unsafe { mem::transmute(address) };
    unsafe { queue(request) }
}

extern "C" fn queue_live_collider(key: u64) -> i32 {
    if !crate::environment_collision::has_live_collider(key) {
        return 0;
    }
    let address = multiplayer_export(c"clonewars_sdk_queue_collider_v1");
    if address == 0 {
        return 0;
    }
    let queue: unsafe extern "C" fn(u64) -> i32 = unsafe { mem::transmute(address) };
    unsafe { queue(key) }
}

pub(crate) fn consumes(event: u32, result: i32) -> bool {
    result == 1
        && matches!(
            event,
            SCRIPT_COMMAND | ANIMATION | CUTSCENE | CHARACTER_SPAWN | PLAYER_MODEL
        )
}

pub(crate) fn install_player_model() -> bool {
    if available_events() & PLAYER_MODEL != 0 {
        return true;
    }
    let installed = game_patch::apply(&[game_patch::Patch::game_branch(
        0x6616dc,
        PLAYER_SUBMIT,
        submit_player_model as *const () as usize,
        0xe8,
    )]);
    if installed {
        AVAILABLE.fetch_or(PLAYER_MODEL, Ordering::Release);
    }
    installed
}

pub(crate) fn install(multiplayer: bool) {
    if events::lego_core_events_wants(PLAYER_MODEL) != 0 {
        install_player_model();
    }
    if multiplayer {
        let bridge = multiplayer_export(c"clonewars_sdk_veto_v1");
        if bridge == 0 {
            return;
        }
        COOP_VETO.store(bridge, Ordering::Release);
    }
    let script = multiplayer || events::lego_core_events_wants(SCRIPT_COMMAND) != 0;
    let mut veto_hooks = 0;
    if script {
        let state = game_patch::entry_hook(
            0x6d59a0,
            [0x83, 0x7c, 0x24, 0x18, 0],
            set_state as *const () as usize,
            &SET_STATE,
        );
        let send = game_patch::entry_hook(
            0x4a3870,
            [0x56, 0x8b, 0x74, 0x24, 0x14],
            send_to_module as *const () as usize,
            &SEND_TO_MODULE,
        );
        if state || send {
            AVAILABLE.fetch_or(SCRIPT_COMMAND, Ordering::Release);
        }
        veto_hooks |= u32::from(state) | (u32::from(send) << 1);
    }
    for (event, installed) in [
        (
            SCRIPT_DISPATCH,
            !multiplayer
                && events::lego_core_events_wants(SCRIPT_DISPATCH) != 0
                && game_patch::entry_hook(
                    0x6f3fe0,
                    [0x8b, 0xc1, 0x8b, 0x4c, 0x24, 0x08],
                    script_dispatch as *const () as usize,
                    &DISPATCH,
                ),
        ),
        (
            ANIMATION,
            (multiplayer || events::lego_core_events_wants(ANIMATION) != 0)
                && game_patch::entry_hook(
                    0x94a0e0,
                    [0x83, 0xec, 0x14, 0x53, 0x8b, 0x5c, 0x24, 0x20],
                    set_animation as *const () as usize,
                    &SET_ANIMATION,
                ),
        ),
        (
            CUTSCENE,
            (multiplayer || events::lego_core_events_wants(CUTSCENE) != 0)
                && game_patch::entry_hook(
                    0x84a0e0,
                    [0x8b, 0x44, 0x24, 0x04, 0x56],
                    cutscene as *const () as usize,
                    &CUTSCENE_REQUEST,
                ),
        ),
        (
            CHARACTER_SPAWN,
            !multiplayer
                && events::lego_core_events_wants(CHARACTER_SPAWN) != 0
                && game_patch::entry_hook(
                    0x9de240,
                    [0x83, 0xec, 0x20, 0x53, 0x55],
                    character_spawn as *const () as usize,
                    &SPAWN_CHARACTER,
                ),
        ),
    ] {
        if installed {
            AVAILABLE.fetch_or(event, Ordering::Release);
            veto_hooks |= match event {
                ANIMATION => 4,
                CUTSCENE => 8,
                _ => 0,
            };
        }
    }
    if multiplayer {
        COOP_VETO_HOOKS.store(veto_hooks, Ordering::Release);
    }
}

fn emit<T>(event: u32, name: &CStr, call: &mut T) -> bool {
    let payload = Message {
        topic: name.as_ptr(),
        bytes: (call as *mut T).cast::<c_void>(),
        size: size_of::<T>() as u32,
    };
    unsafe { events::lego_core_events_emit(event, game::observed_level() as usize, &payload) == 1 }
}

fn veto<T>(event: u32, name: &CStr, call: &mut T, identity: impl Iterator<Item = u8>) -> bool {
    type Callback = unsafe extern "C" fn(*mut c_void) -> i32;
    type Bridge = unsafe extern "C" fn(u64, Callback, *mut c_void) -> i32;

    unsafe extern "C" fn emit_veto<T>(context: *mut c_void) -> i32 {
        let (event, name, call) = unsafe { &mut *context.cast::<(u32, &CStr, &mut T)>() };
        i32::from(emit(*event, name, *call))
    }

    let address = COOP_VETO.load(Ordering::Acquire);
    if address == 0 {
        return emit(event, name, call);
    }
    IN_VETO.with(|active| {
        if active.replace(true) {
            return false;
        }
        let bridge: Bridge = unsafe { mem::transmute(address) };
        let identity = name
            .to_bytes_with_nul()
            .iter()
            .copied()
            .chain(identity)
            .fold(0xcbf29ce484222325_u64, |hash, byte| {
                (hash ^ u64::from(byte)).wrapping_mul(0x100000001b3)
            });
        let mut context = (event, name, call);
        let result = unsafe {
            bridge(
                identity,
                emit_veto::<T>,
                std::ptr::from_mut(&mut context).cast(),
            )
        };
        active.set(false);
        result == 1
    })
}

const PLAYER_SUBMIT: usize = 0x5a5cd0;
type PoseMatrix = [f32; 16];

#[repr(C)]
pub(crate) struct PlayerModel {
    pub(crate) slot: u32,
    pub(crate) character: u32,
    pub(crate) joint_count: u32,
    pub(crate) model_to_world: *const PoseMatrix,
    pub(crate) joint_to_model: *const PoseMatrix,
}

fn player_model(slot: u32, world: usize, joints: usize) -> Option<PlayerModel> {
    let entry = memory::game_address(0xfb4940 + slot as usize * 4);
    if !memory::accessible(entry, 4, false) {
        return None;
    }
    let actor = unsafe { memory::load::<usize>(entry) };
    if !memory::accessible(actor, 0xdc2, false)
        || unsafe { memory::load::<u32>(actor + 0x50) } & 3 != 3
    {
        return None;
    }
    let model = unsafe { memory::load::<usize>(actor + 8) };
    if !memory::accessible(model, 0x40, false) {
        return None;
    }
    let instance = unsafe { memory::load::<usize>(model + 0x3c) };
    if !memory::accessible(instance, 0x9c8, false)
        || unsafe { memory::load::<usize>(instance + 0x9c0) } != joints
    {
        return None;
    }
    let joint_count = unsafe { memory::load::<u32>(instance + 0x9c4) };
    if !(1..=255).contains(&joint_count)
        || world % core::mem::align_of::<PoseMatrix>() != 0
        || joints % core::mem::align_of::<PoseMatrix>() != 0
        || !memory::accessible(world, size_of::<PoseMatrix>(), false)
        || !memory::accessible(
            joints,
            joint_count as usize * size_of::<PoseMatrix>(),
            false,
        )
    {
        return None;
    }
    let character = unsafe { memory::load::<u16>(actor + 0xdc0) };
    Some(PlayerModel {
        slot,
        character: character as u32,
        joint_count,
        model_to_world: world as *const PoseMatrix,
        joint_to_model: joints as *const PoseMatrix,
    })
}

unsafe extern "C" fn submit_player_model(
    rig: usize,
    world: usize,
    count: usize,
    layers: usize,
    joints: usize,
    previous: usize,
    a: usize,
    b: usize,
    c: usize,
    d: usize,
    e: usize,
) -> i32 {
    if game::observed_level() >= 0
        && let Some(mut model) = (0..2).find_map(|slot| player_model(slot, world, joints))
        && (crate::model::player_replacement::observe(&model)
            || emit(PLAYER_MODEL, c"clonewars.player.model", &mut model))
    {
        return 0;
    }
    let native: unsafe extern "C" fn(
        usize,
        usize,
        usize,
        usize,
        usize,
        usize,
        usize,
        usize,
        usize,
        usize,
        usize,
    ) -> i32 = unsafe { mem::transmute(memory::game_address(PLAYER_SUBMIT)) };
    unsafe { native(rig, world, count, layers, joints, previous, a, b, c, d, e) }
}

pub(crate) fn copy_name(address: usize, output: &mut [u8; MAX_NAME]) -> Option<()> {
    if !memory::accessible(address, MAX_NAME, false) {
        return None;
    }
    *output = unsafe { memory::load(address) };
    output.contains(&0).then_some(())
}

#[repr(C)]
struct ScriptCall {
    command: *const c_char,
    arguments: *const *const c_char,
    argument_count: u32,
}

fn intercept_script(event: u32, command: &CStr, argv: usize, argc: i32) -> bool {
    let Ok(count) = usize::try_from(argc) else {
        return false;
    };
    if count > MAX_ARGUMENTS
        || (count != 0 && !memory::accessible(argv, count * size_of::<usize>(), false))
    {
        return false;
    }
    let mut names = [[0; MAX_NAME]; MAX_ARGUMENTS];
    let mut arguments = [std::ptr::null(); MAX_ARGUMENTS];
    for (i, name) in names[..count].iter_mut().enumerate() {
        let source = unsafe { memory::load::<usize>(argv + i * size_of::<usize>()) };
        if copy_name(source, name).is_none() {
            return false;
        }
        arguments[i] = name.as_ptr().cast();
    }
    let mut call = ScriptCall {
        command: command.as_ptr(),
        arguments: arguments.as_ptr(),
        argument_count: count as u32,
    };
    if event == SCRIPT_DISPATCH {
        return emit(event, command, &mut call);
    }
    let identity = names[..count].iter().flat_map(|name| {
        CStr::from_bytes_until_nul(name)
            .unwrap()
            .to_bytes_with_nul()
            .iter()
            .copied()
    });
    veto(event, command, &mut call, identity)
}

extern "thiscall" fn script_dispatch(
    descriptor: usize,
    first: usize,
    state: usize,
    context: usize,
    argv: usize,
    argc: i32,
    initialize: usize,
    elapsed: f32,
) -> i32 {
    if memory::accessible(descriptor, 0x14, false)
        && memory::accessible(state, 8, false)
        && unsafe { memory::load::<usize>(state + 4) } == 0
    {
        let handler = unsafe { memory::load::<usize>(descriptor + 0x10) };
        if memory::accessible(handler, 8, false) {
            let name = unsafe { memory::load::<usize>(handler) };
            let mut copy = [0; MAX_NAME];
            if copy_name(name, &mut copy).is_some()
                && let Ok(command) = CStr::from_bytes_until_nul(&copy)
                && !command.is_empty()
                && command
                    .to_bytes()
                    .iter()
                    .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'#'))
            {
                intercept_script(SCRIPT_DISPATCH, command, argv, argc);
            }
        }
    }
    let native: unsafe extern "thiscall" fn(
        usize,
        usize,
        usize,
        usize,
        usize,
        i32,
        usize,
        f32,
    ) -> i32 = unsafe { mem::transmute(DISPATCH.load(Ordering::Acquire)) };
    unsafe {
        native(
            descriptor, first, state, context, argv, argc, initialize, elapsed,
        )
    }
}

type Script = unsafe extern "C" fn(usize, usize, usize, usize, i32, usize) -> i32;

extern "C" fn send_to_module(a: usize, b: usize, c: usize, argv: usize, argc: i32) -> i32 {
    if intercept_script(SCRIPT_COMMAND, c"SendToModule", argv, argc) {
        return 1;
    }
    let native: unsafe extern "C" fn(usize, usize, usize, usize, i32) -> i32 =
        unsafe { mem::transmute(SEND_TO_MODULE.load(Ordering::Acquire)) };
    unsafe { native(a, b, c, argv, argc) }
}

extern "C" fn set_state(a: usize, b: usize, c: usize, argv: usize, argc: i32, f: usize) -> i32 {
    if intercept_script(SCRIPT_COMMAND, c"SetState", argv, argc) {
        return 0;
    }
    let native: Script = unsafe { mem::transmute(SET_STATE.load(Ordering::Acquire)) };
    unsafe { native(a, b, c, argv, argc, f) }
}

extern "C" fn set_animation(a: usize, b: usize, c: usize, argv: usize, argc: i32, f: usize) -> i32 {
    if intercept_script(ANIMATION, c"ContextSetAnimation", argv, argc) {
        return 0;
    }
    let native: Script = unsafe { mem::transmute(SET_ANIMATION.load(Ordering::Acquire)) };
    unsafe { native(a, b, c, argv, argc, f) }
}

#[repr(C)]
struct CutsceneRequest {
    name: *const c_char,
    next_level: i32,
    flags: u32,
}

extern "thiscall" fn cutscene(manager: usize, name: usize, next_level: i32, flags: u32) -> u8 {
    let mut copy = [0; MAX_NAME];
    if copy_name(name, &mut copy).is_some()
        && let Ok(scene_name) = CStr::from_bytes_until_nul(&copy)
    {
        let mut call = CutsceneRequest {
            name: copy.as_ptr().cast(),
            next_level,
            flags,
        };
        let identity = scene_name
            .to_bytes_with_nul()
            .iter()
            .copied()
            .chain(next_level.to_le_bytes())
            .chain(flags.to_le_bytes());
        if veto(CUTSCENE, c"CutsceneRequest", &mut call, identity) {
            return 0;
        }
    }
    let native: unsafe extern "thiscall" fn(usize, usize, i32, u32) -> u8 =
        unsafe { mem::transmute(CUTSCENE_REQUEST.load(Ordering::Acquire)) };
    unsafe { native(manager, name, next_level, flags) }
}

#[repr(C)]
struct CharacterSpawn {
    original_character: u32,
    character: u32,
}

extern "C" fn character_spawn(
    character: u32,
    b: u32,
    c: u32,
    d: u32,
    e: u32,
    f: u32,
    g: u32,
    h: u32,
    i: u32,
    j: u32,
    k: u32,
    l: u32,
) -> usize {
    let mut call = CharacterSpawn {
        original_character: character,
        character,
    };
    let character = if character < 600
        && emit(CHARACTER_SPAWN, c"CharacterSpawn", &mut call)
        && call.character < 600
    {
        call.character
    } else {
        character
    };
    let native: unsafe extern "C" fn(
        u32,
        u32,
        u32,
        u32,
        u32,
        u32,
        u32,
        u32,
        u32,
        u32,
        u32,
        u32,
    ) -> usize = unsafe { mem::transmute(SPAWN_CHARACTER.load(Ordering::Acquire)) };
    unsafe { native(character, b, c, d, e, f, g, h, i, j, k, l) }
}

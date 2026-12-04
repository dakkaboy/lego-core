use crate::{environment_collision, game, game_memory as memory, gameplay};
use std::{mem, sync::Mutex};

#[repr(C)]
pub(crate) struct Request {
    template_key: u64,
    id: u32,
    position: [f32; 3],
}
const _: () = assert!(size_of::<Request>() == 24);

struct Instance {
    id: u32,
    level: i32,
    scene: usize,
    owner: usize,
    body: usize,
    model: usize,
    glb: u64,
}

static INSTANCES: Mutex<Vec<Instance>> = Mutex::new(Vec::new());

pub(crate) unsafe extern "C" fn queue(request: *const Request) -> i32 {
    unsafe { queue_with(request, c"clonewars_sdk_queue_environment_v1") }
}

pub(crate) unsafe extern "C" fn queue_glb(request: *const Request) -> i32 {
    let Some(value) = (unsafe { request.as_ref() }) else {
        return 0;
    };
    if crate::model::environment_glb::asset(value.template_key).is_none() {
        return 0;
    }
    unsafe { queue_with(request, c"clonewars_sdk_queue_glb_environment_v1") }
}

unsafe fn queue_with(request: *const Request, entry: &std::ffi::CStr) -> i32 {
    if request.is_null() {
        return 0;
    }
    let address = gameplay::multiplayer_export(entry);
    if address == 0 {
        return 0;
    }
    let queue: unsafe extern "C" fn(*const Request) -> i32 = unsafe { mem::transmute(address) };
    unsafe { queue(request) }
}

pub(crate) fn glb_transforms() -> Vec<(u64, [[f32; 4]; 4])> {
    let Some(scene) = environment_collision::current_scene() else {
        return Vec::new();
    };
    let level = game::observed_level();
    let instances = INSTANCES.lock().unwrap();
    instances
        .iter()
        .filter(|instance| instance.glb != 0 && in_scene(instance, &scene, level))
        .filter_map(|instance| {
            if !memory::accessible(instance.body, 0x80, false)
                || unsafe { memory::load::<usize>(instance.body + 0x2c) } != scene.physics
            {
                return None;
            }
            let matrix = unsafe { memory::load::<[[f32; 4]; 4]>(instance.body + 0x40) };
            matrix
                .iter()
                .flatten()
                .all(|value| value.is_finite())
                .then_some((instance.glb, matrix))
        })
        .collect()
}

fn in_scene(instance: &Instance, scene: &environment_collision::Scene, level: i32) -> bool {
    instance.scene == scene.address && instance.level == level
}

pub(crate) fn scene_clones(scene: &environment_collision::Scene) -> Vec<usize> {
    let level = game::observed_level();
    INSTANCES
        .lock()
        .unwrap()
        .iter()
        .filter(|instance| in_scene(instance, scene, level))
        .map(|instance| instance.owner)
        .collect()
}

pub(crate) fn forget_level(level: i32) {
    INSTANCES
        .lock()
        .unwrap()
        .retain(|instance| instance.level != level);
}

pub(crate) extern "C" fn present(id: u32) -> i32 {
    let Some(scene) = environment_collision::current_scene() else {
        return 0;
    };
    let level = game::observed_level();
    let instances = INSTANCES.lock().unwrap();
    let Some(instance) = instances
        .iter()
        .find(|instance| instance.id == id && in_scene(instance, &scene, level))
    else {
        return 0;
    };
    let mut found = false;
    let valid = scene.visit(|owner| found |= owner == instance.owner);
    if !valid
        || !found
        || !memory::accessible(instance.owner, 0x1a4, false)
        || !memory::accessible(instance.body, 0x30, false)
        || (instance.glb == 0 && !memory::accessible(instance.model, 0x40, false))
    {
        return 0;
    }
    i32::from(unsafe {
        memory::load::<usize>(instance.owner + 0x1a0) == instance.body
            && memory::load::<usize>(instance.body + 0x2c) == scene.physics
            && memory::load::<usize>(instance.owner + 0x18) == instance.model
            && (instance.glb != 0 || memory::load::<usize>(instance.model + 0x3c) == instance.owner)
    })
}

#[repr(align(16))]
struct Transform([f32; 16]);

fn admit(request: &Request) -> Option<(environment_collision::Scene, i32)> {
    let scene = environment_collision::current_scene()?;
    let level = game::observed_level();
    if level < 0
        || request.id == 0
        || !request
            .position
            .iter()
            .all(|axis| axis.is_finite() && axis.abs() <= 8192.)
    {
        return None;
    }
    let mut instances = INSTANCES.lock().unwrap();
    instances.retain(|instance| in_scene(instance, &scene, level));
    if instances.len() >= 16 || instances.iter().any(|instance| instance.id == request.id) {
        return None;
    }
    Some((scene, level))
}

#[unsafe(no_mangle)]
extern "C" fn lego_core_spawn_environment_v1(request: *const Request) -> i32 {
    use memory::{accessible, game_address, load};
    let Some(request) = (unsafe { request.as_ref() }) else {
        return 0;
    };
    let Some((scene, level)) = admit(request) else {
        return 0;
    };
    let Some((physics, template_body, _)) = environment_collision::live_body(request.template_key)
    else {
        return 0;
    };
    let template = unsafe { load::<usize>(template_body + 0x28) };
    if !accessible(template, 0x1b4, false)
        || unsafe { load::<usize>(template) } != game_address(0xc20f64)
    {
        return 0;
    }
    let source_model = unsafe { load::<usize>(template + 0x18) };
    let model_class = game_address(0xc50344);
    if !accessible(source_model, 0x5c, false)
        || unsafe { load::<usize>(source_model) } != model_class
        || unsafe { load::<usize>(source_model + 0x3c) } != template
    {
        return 0;
    }
    let group = unsafe { load::<usize>(source_model + 0x40) };
    if !accessible(group, 0x16, true) {
        return 0;
    }
    let clone: unsafe extern "thiscall" fn(usize, usize, *const Transform, usize) -> usize =
        unsafe { mem::transmute(game_address(0x8f8c30)) };
    let add: unsafe extern "thiscall" fn(usize, usize) =
        unsafe { mem::transmute(game_address(0xa35fb0)) };
    let mut transform = Transform(unsafe { load::<[f32; 16]>(template + 0x40) });
    if !transform.0.iter().all(|value| value.is_finite()) {
        return 0;
    }
    transform.0[12..15].copy_from_slice(&request.position);
    // Clone through the scene model group so the native renderer and the
    // entity list both own their parts of the new instance.
    let model = unsafe { clone(group, source_model, &transform, 0) };
    if model == source_model
        || !accessible(model, 0x5c, false)
        || unsafe { load::<usize>(model) } != model_class
    {
        return 0;
    }
    let owner = unsafe { load::<usize>(model + 0x3c) };
    if owner == template
        || !accessible(owner, 0x1a4, false)
        || unsafe { load::<usize>(owner) } != game_address(0xc20f64)
        || unsafe { load::<usize>(owner + 0x18) } != model
    {
        return 0;
    }
    let body = unsafe { load::<usize>(owner + 0x1a0) };
    if !accessible(body, 0xa0, true)
        || body == template_body
        || unsafe { load::<usize>(body) } != game_address(0xc69eac)
        || unsafe { load::<usize>(body + 0x28) } != owner
    {
        return 0;
    }
    if unsafe { load::<usize>(body + 0x2c) } == 0 {
        unsafe { add(physics, body) };
    }
    if unsafe { load::<usize>(body + 0x2c) } != physics {
        return 0;
    }
    INSTANCES.lock().unwrap().push(Instance {
        id: request.id,
        level,
        scene: scene.address,
        owner,
        body,
        model,
        glb: 0,
    });
    1
}

#[unsafe(no_mangle)]
extern "C" fn lego_core_spawn_glb_environment_v1(request: *const Request) -> i32 {
    use memory::{accessible, game_address, load, store};
    let Some(request) = (unsafe { request.as_ref() }) else {
        return 0;
    };
    let Some((scene, level)) = admit(request) else {
        return 0;
    };
    let Some((carrier, mesh)) = crate::model::environment_glb::asset(request.template_key) else {
        return 0;
    };
    let Some((physics, prototype_body, _)) = environment_collision::live_body(carrier) else {
        return 0;
    };
    let prototype = unsafe { load::<usize>(prototype_body + 0x28) };
    let class = game_address(0xc20f64);
    if !accessible(prototype, 0x1b4, false) || unsafe { load::<usize>(prototype) } != class {
        return 0;
    }
    let clone: unsafe extern "thiscall" fn(usize, *const [u32; 2], u32) -> usize =
        unsafe { mem::transmute(game_address(0x66d4f0)) };
    let relocate: unsafe extern "thiscall" fn(usize, *const Transform) =
        unsafe { mem::transmute(game_address(0x66b570)) };
    let moved: unsafe extern "thiscall" fn(usize, u32) =
        unsafe { mem::transmute(game_address(0x66b7d0)) };
    let activate: unsafe extern "thiscall" fn(usize, usize) =
        unsafe { mem::transmute(game_address(0x66b750)) };
    let add: unsafe extern "thiscall" fn(usize, usize) =
        unsafe { mem::transmute(game_address(0xa35fb0)) };
    let options = [1, u32::from(unsafe { load::<u8>(game_address(0xfafa60)) })];
    let mut transform = Transform([
        1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1.,
    ]);
    transform.0[12..15].copy_from_slice(&request.position);
    // This game path clones a level-owned physics receiver without its mesh.
    let owner = unsafe { clone(prototype, &options, 0) };
    if owner == prototype
        || !accessible(owner, 0x1a4, false)
        || unsafe { load::<usize>(owner) } != class
        || unsafe { load::<usize>(owner + 0x18) } != 0
    {
        return 0;
    }
    let body = unsafe { load::<usize>(owner + 0x1a0) };
    if body == prototype_body
        || !accessible(body, 0xa0, true)
        || unsafe { load::<usize>(body) } != game_address(0xc69eac)
        || unsafe { load::<usize>(body + 0x2c) } != 0
        || !unsafe { mesh.install_on_clone(body) }
    {
        return 0;
    }
    unsafe {
        store(body + 0x90, load::<u16>(body + 0x90) & !1);
        relocate(owner, &transform);
        moved(owner, 1);
        activate(owner, 0);
        add(physics, body);
        if load::<usize>(body + 0x2c) != physics {
            return 0;
        }
    }
    INSTANCES.lock().unwrap().push(Instance {
        id: request.id,
        level,
        scene: scene.address,
        owner,
        body,
        model: 0,
        glb: request.template_key,
    });
    1
}

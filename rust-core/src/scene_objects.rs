use crate::{environment_collision, environment_spawn, game, game_memory as memory, gameplay};
use std::{cell::Cell, collections::HashMap, ffi::CStr};

pub(crate) const INSPECT_EVENT: u32 = 131072;
const OK: i32 = 1;
const NOT_FOUND: i32 = 0;
const INVALID_ARGUMENT: i32 = -1;
const UNAVAILABLE: i32 = -2;
const AMBIGUOUS: i32 = -3;
const BUFFER_TOO_SMALL: i32 = -4;
const NEAR_PLACEMENT: u32 = 1;
const NAME: usize = gameplay::MAX_NAME;
const DESTROY_MALEVOLENCE_A: i32 = 46;
const DEFENDERS_OF_THE_PEACE_A: i32 = 57;

thread_local! {
    static INSPECTING: Cell<bool> = const { Cell::new(false) };
    static SEED: Cell<Option<SceneSeed>> = const { Cell::new(None) };
}

#[derive(Clone, Copy)]
struct SceneSeed {
    session: u32,
    epoch: u32,
    level: i32,
    scene: usize,
    origin: i64,
}

pub(crate) fn begin_epoch(session: u32, epoch: u32, level: i32) {
    if session == 0 || epoch == 0 {
        SEED.set(None);
        return;
    }
    let Some(scene) = environment_collision::current_scene() else {
        return;
    };
    if SEED.get().is_some_and(|seed| {
        seed.session == session
            && seed.epoch == epoch
            && seed.level == level
            && seed.scene == scene.address
    }) {
        return;
    }

    // A native load may reuse the previous scene address.
    SEED.set(None);

    // At the first simulation tick both peers have the authored GIZ list.
    // Pin its first numbered placement for this load, even if it is destroyed later.
    let sources = authored_placements(&scene).unwrap_or_default();
    let origin = sources
        .authored
        .keys()
        .filter_map(|&owner| generated_instance(owner))
        .min()
        .or_else(|| first_prefab_instance(&scene, level, &sources));
    if let Some(origin) = origin {
        SEED.set(Some(SceneSeed {
            session,
            epoch,
            level,
            scene: scene.address,
            origin: i64::from(origin),
        }));
    }
}

pub(crate) fn dispatch(emit: impl FnOnce()) {
    INSPECTING.with(|active| {
        if !active.replace(true) {
            emit();
            active.set(false);
        }
    });
}

pub(crate) fn in_inspection() -> bool {
    INSPECTING.get()
}

#[repr(C)]
pub(crate) struct Query {
    name: [u8; NAME],
    flags: u32,
    placement: [f32; 3],
    radius: f32,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub(crate) struct Object {
    id: u64,
    level: i32,
    placement: [f32; 3],
    position: [f32; 3],
    name: [u8; NAME],
    resource: [u8; NAME],
}
const _: () = assert!(size_of::<Query>() == 148 && size_of::<Object>() == 296);

fn object_id(
    level: i32,
    resource: &[u8],
    entry: &[u8],
    name: &[u8],
    key: impl Iterator<Item = u8>,
) -> u64 {
    level
        .to_le_bytes()
        .into_iter()
        .chain([resource, entry, name].into_iter().flat_map(|text| {
            (text.len() as u32)
                .to_le_bytes()
                .into_iter()
                .chain(text.iter().map(u8::to_ascii_lowercase))
        }))
        .chain(key)
        .fold(0xcbf29ce484222325_u64, |hash, byte| {
            (hash ^ u64::from(byte)).wrapping_mul(0x100000001b3)
        })
        .max(1)
}

fn placement_key(matrix: [f32; 16]) -> impl Iterator<Item = u8> {
    matrix
        .into_iter()
        .flat_map(|value| (if value == 0.0 { 0 } else { value.to_bits() }).to_le_bytes())
}

#[derive(Clone, Copy)]
struct AuthoredPlacement {
    name: [u8; 32],
    position: [f32; 3],
}

#[derive(Default)]
struct SceneSources {
    authored: HashMap<usize, AuthoredPlacement>,
    instance_offset: Option<i64>,
}

fn generated_instance(owner: usize) -> Option<u32> {
    use memory::{accessible, load};
    let generated = unsafe { load::<usize>(owner + 0xc) };
    if !accessible(generated, 1, false) {
        return None;
    }
    let length = usize::from(unsafe { load::<u8>(generated) });
    if !(4..=12).contains(&length) || !accessible(generated, length, false) {
        return None;
    }
    let name = unsafe { std::slice::from_raw_parts((generated + 1) as *const u8, length - 1) };
    let digits = name.strip_prefix(b"#")?.strip_suffix(b"\0")?;
    std::str::from_utf8(digits).ok()?.parse().ok()
}

fn reference_instance(name: &[u8; 32]) -> Option<u32> {
    // Named GIZ records give a fixed origin for the loader's consecutive
    // prefab numbers. The game advances their common offset on every reload.
    match CStr::from_bytes_until_nul(name).ok()?.to_bytes() {
        b"ishiny_s_crate_2_bl10" => Some(434),
        b"iengineside_l_bl" => Some(516),
        b"iengineside_r_bl" => Some(517),
        b"ishiny_s_crate_2_bl" => Some(520),
        b"ishiny_s_crate_2_bl1" => Some(521),
        _ => None,
    }
}

fn authored_placements(scene: &environment_collision::Scene) -> Option<SceneSources> {
    use memory::{accessible, game_address, load};
    let world = unsafe { load::<usize>(scene.container + 0xc) };
    let registry = unsafe { load::<usize>(game_address(0xe90184)) };
    if !accessible(world, 0x404, false) || !accessible(registry, 0x2c, false) {
        return None;
    }
    let count = unsafe { load::<usize>(registry + 0x28) };
    let handle = unsafe { load::<usize>(world + 0x400) };
    if !(2..=4096).contains(&count) || !accessible(handle, 4, false) {
        return None;
    }
    let table = unsafe { load::<usize>(handle) };
    if !accessible(table, count * 4, false) {
        return None;
    }
    // The Blowup manager owns the already loaded GIZ instances.
    let manager = unsafe { load::<usize>(table + 4) };
    if !accessible(manager, 0x28, false) {
        return None;
    }
    let mut records = HashMap::new();
    let mut owners = HashMap::new();
    let mut node = unsafe { load::<usize>(manager + 0x24) };
    for _ in 0..65536 {
        if node == 0 {
            let authored: HashMap<usize, AuthoredPlacement> = owners
                .into_iter()
                .filter_map(|(owner, placement)| {
                    let key = placement?;
                    records
                        .get(&key)
                        .copied()
                        .flatten()
                        .map(|record| (owner, record))
                })
                .collect();
            let mut offsets = authored.iter().filter_map(|(&owner, record)| {
                Some(
                    i64::from(generated_instance(owner)?)
                        - i64::from(reference_instance(&record.name)?),
                )
            });
            let instance_offset = offsets
                .next()
                .filter(|first| offsets.all(|offset| offset == *first));
            return Some(SceneSources {
                authored,
                instance_offset,
            });
        }
        if !accessible(node, 0x2c, false) {
            return None;
        }
        if unsafe { load::<usize>(node) } == game_address(0xad953c) {
            if !accessible(node, 0x8c, false) || unsafe { load::<usize>(node + 0x28) } != manager {
                return None;
            }
            let mut name = unsafe { load::<[u8; 32]>(node + 0x30) };
            let position = unsafe { load::<[f32; 3]>(node + 0x50) };
            if let Some(len) = name.iter().position(|byte| *byte == 0)
                && len != 0
                // The engine assigns #cg_ names to generated instances.
                && name[0] != b'#'
                && name[..len].iter().all(u8::is_ascii_graphic)
                && position.iter().all(|value| value.is_finite())
            {
                name[len..].fill(0);
                name.make_ascii_lowercase();
                let model = unsafe { load::<usize>(node + 0x88) };
                let record = AuthoredPlacement { name, position };
                records
                    .entry(name)
                    .and_modify(|value| *value = None)
                    .or_insert(Some(record));
                if accessible(model, 0x40, false) {
                    let owner = unsafe { load::<usize>(model + 0x3c) };
                    if accessible(owner, 0x1c, false)
                        && unsafe { load::<usize>(owner) } == game_address(0xc20f64)
                        && unsafe { load::<usize>(owner + 0x18) } == model
                    {
                        owners
                            .entry(owner)
                            .and_modify(|value| *value = None)
                            .or_insert(Some(name));
                    }
                }
            }
        }
        node = unsafe { load::<usize>(node + 0x24) };
    }
    None
}

fn prefab_id(
    level: i32,
    registry: usize,
    level_resource: &[u8],
    owner: usize,
    instance_offset: i64,
) -> Option<u64> {
    use memory::{accessible, game_address, load};
    let instance = i32::try_from(i64::from(generated_instance(owner)?) - instance_offset).ok()?;

    let resource = unsafe { load::<usize>(owner + 0x2c) };
    let poi = unsafe { load::<usize>(owner + 0x30) };
    if !accessible(resource, 0x738, false) || !accessible(poi, 0xe0, false) {
        return None;
    }
    let runtime = unsafe { load::<usize>(resource + 0x6f8) };
    if !accessible(runtime, 0x70, false) {
        return None;
    }
    let count = unsafe { load::<usize>(runtime + 0x68) };
    let array = unsafe { load::<usize>(runtime + 0x6c) };
    let offset = poi.checked_sub(array)?;
    if array == 0 || count == 0 || count > 65536 || offset >= count * 0xe0 || offset % 0xe0 != 0 {
        return None;
    }
    let ordinal = (offset / 0xe0) as u32;

    // Follow cloned models to the GSC whose runtime owns this exact POI.
    let mut model = unsafe { load::<usize>(owner + 0x18) };
    for _ in 0..8 {
        if !accessible(model, 0x4c, false)
            || unsafe { load::<usize>(model) } != game_address(0xc50344)
        {
            return None;
        }
        let receiver = unsafe { load::<usize>(model + 0x3c) };
        if !accessible(receiver, 0x34, false)
            || unsafe { load::<usize>(receiver + 0x18) } != model
            || unsafe { load::<usize>(receiver + 0x2c) } != resource
            || unsafe { load::<usize>(receiver + 0x30) } != poi
        {
            return None;
        }
        let index = usize::from(unsafe { load::<u8>(receiver + 6) });
        if index < 199 {
            let entry = unsafe { load::<usize>(registry + 8 + index * 4) };
            if accessible(entry, 0x50, false) {
                let root = unsafe { load::<usize>(resource + 0x734) };
                let asset = unsafe { load::<usize>(entry + 0x4c) };
                if asset == resource || (root != 0 && asset == root) {
                    let mut name = [0; NAME];
                    gameplay::copy_name(unsafe { load(entry + 0x34) }, &mut name)?;
                    let filename = CStr::from_bytes_until_nul(&name).ok()?.to_bytes();
                    if filename
                        .get(filename.len().checked_sub(4)?..)?
                        .eq_ignore_ascii_case(b".gsc")
                    {
                        if let Some(position) = rts_prefab_position(level, filename, ordinal, owner)
                        {
                            return Some(object_id(
                                level,
                                level_resource,
                                b"rts-gsc-placement",
                                filename,
                                ordinal
                                    .to_le_bytes()
                                    .into_iter()
                                    .chain(position.into_iter().flat_map(i32::to_le_bytes)),
                            ));
                        }
                        return Some(object_id(
                            level,
                            level_resource,
                            b"gsc-poi",
                            filename,
                            ordinal
                                .to_le_bytes()
                                .into_iter()
                                .chain(instance.to_le_bytes()),
                        ));
                    }
                }
            }
        }
        let parent = unsafe { load::<usize>(model + 0x48) };
        if parent == model {
            return None;
        }
        model = parent;
    }
    None
}

fn rts_prefab_position(
    level: i32,
    resource: &[u8],
    ordinal: u32,
    owner: usize,
) -> Option<[i32; 2]> {
    if !matches!(level, 93 | 96 | 111) {
        return None;
    }

    let resource = resource.rsplit(|&byte| byte == b'\\').next()?;
    let generic = resource.eq_ignore_ascii_case(b"RTSGenericStuff_nxg.gsc");
    let petals = generic && (2..=9).contains(&ordinal);
    let fixed = (generic && matches!(ordinal, 29 | 30 | 33))
        || (resource.eq_ignore_ascii_case(b"BuilderTNTDetonator_nxg.gsc") && ordinal <= 1)
        || (resource.eq_ignore_ascii_case(b"BuilderDefault_nxg.gsc") && ordinal == 55)
        || (resource.eq_ignore_ascii_case(b"BuilderPilon_nxg.gsc") && ordinal == 0);
    if !petals && !fixed {
        return None;
    }

    // The decoration's vertical pose can change during intro/reload. Petals
    // have a separate POI per part and belong to the same 20-unit pad.
    let [x, _, z] = unsafe { memory::load::<[f32; 3]>(owner + 0x70) };
    if petals {
        let pad = [x, z].map(|coordinate| (coordinate / 20.0).round());
        return ((x - pad[0] * 20.0).abs() < 0.5 && (z - pad[1] * 20.0).abs() < 0.5)
            .then(|| pad.map(|coordinate| coordinate as i32));
    }
    Some([x, z].map(|coordinate| (coordinate * 100.0).round() as i32))
}

fn actor_part_id(level: i32, filename: &[u8], label: &[u8], body: usize) -> Option<u64> {
    let entry = gameplay::multiplayer_export(c"clonewars_sdk_actor_part_v1");
    if entry == 0 {
        return None;
    }
    let resolve: unsafe extern "C" fn(usize, *mut [u32; 5]) -> i32 =
        unsafe { std::mem::transmute(entry) };
    let mut keys = [0; 5];
    let provenance = unsafe { resolve(body, &mut keys) };
    let [character, slot, producer, serial, site] = keys;
    // The generation establishes liveness in Multiplayer. It advances across loads.
    let (domain, source): (&[u8], _) = match provenance {
        1 if producer != 0 => (b"actor-rig-spawn", [character, producer, serial, site]),
        1 => (b"actor-rig-slot", [character, slot, 0, 0]),
        2 => (b"actor-rig-authored", [character, 0, 0, 0]),
        3 => (b"rts-gizmo-rig", [character, slot, producer, serial]),
        _ => return None,
    };
    Some(object_id(
        level,
        filename,
        domain,
        label,
        source.into_iter().flat_map(u32::to_le_bytes),
    ))
}

fn effect_id(level: i32, body: usize) -> Option<u64> {
    let entry = gameplay::multiplayer_export(c"clonewars_sdk_effect_birth_v1");
    if entry == 0 {
        return None;
    }
    let resolve: unsafe extern "C" fn(usize, *mut [u32; 3]) -> i32 =
        unsafe { std::mem::transmute(entry) };
    let mut birth = [0; 3];
    if unsafe { resolve(body, &mut birth) } != 1 {
        return None;
    }
    Some(object_id(
        level,
        b"",
        b"effect-birth",
        b"",
        birth.into_iter().flat_map(u32::to_le_bytes),
    ))
}

fn rts_pad_placement(
    level: i32,
    filename: &[u8],
    label: &[u8],
    placement: [f32; 3],
) -> Option<&'static [u8]> {
    if level != DEFENDERS_OF_THE_PEACE_A
        || !filename.eq_ignore_ascii_case(b"DefendersOfThePeace_temp.led")
        || !label.eq_ignore_ascii_case(b"ORB")
    {
        return None;
    }

    // The ORB colliders share a prefab. Their owner retains the original pad's
    // horizontal placement while the sphere moves above it.
    // The MOBJ records are in DefendersOfThePeace_RTS.LED.
    let pads: [(&[u8], f32); 2] = [(b"RTSPadObject03", -18.64), (b"RTSPadObject32", 1.36)];
    if (placement[2] - 19.82).abs() >= 0.001 {
        return None;
    }
    pads.into_iter()
        .find_map(|(name, x)| ((x - placement[0]).abs() < 0.001).then_some(name))
}

fn record(
    scene: &environment_collision::Scene,
    registry: usize,
    level: i32,
    owner: usize,
    sources: &SceneSources,
) -> Option<Object> {
    use memory::{accessible, game_address, load};
    if !accessible(owner, 0x1a4, false) || unsafe { load::<usize>(owner) } != game_address(0xc20f64)
    {
        return None;
    }
    let body = unsafe { load::<usize>(owner + 0x1a0) };
    if !accessible(body, 0xa0, false)
        || unsafe { load::<usize>(body) } != game_address(0xc69eac)
        || unsafe { load::<usize>(body + 0x28) } != owner
        || unsafe { load::<usize>(body + 0x2c) } != scene.physics
        || !matches!(unsafe { load::<u8>(body + 0x19) } & 0x60, 0x20 | 0x40)
    {
        return None;
    }
    let index = usize::from(unsafe { load::<u8>(owner + 6) });
    if index >= 199 {
        return None;
    }
    let entry = unsafe { load::<usize>(registry + 8 + index * 4) };
    if !accessible(entry, 0x58, false)
        || unsafe { load::<usize>(entry + 0x54) } != scene.container
        || unsafe { load::<usize>(entry + 0x4c) } != 0
    {
        return None;
    }
    let table = unsafe { load::<usize>(entry) };
    if !accessible(table, 8, false) || unsafe { load::<usize>(table + 4) } != game_address(0x45cf20)
    {
        return None;
    }
    let mut name = [0; NAME];
    let mut resource = [0; NAME];
    let mut entry_name = [0; NAME];
    gameplay::copy_name(unsafe { load(body + 0x1c) }, &mut name)?;
    gameplay::copy_name(unsafe { load(entry + 0x34) }, &mut resource)?;
    gameplay::copy_name(unsafe { load(entry + 0x40) }, &mut entry_name)?;
    let label = CStr::from_bytes_until_nul(&name).ok()?.to_bytes();
    let filename = CStr::from_bytes_until_nul(&resource).ok()?.to_bytes();
    let lod = CStr::from_bytes_until_nul(&entry_name).ok()?.to_bytes();
    if label.is_empty()
        || !filename
            .get(filename.len().checked_sub(4)?..)?
            .eq_ignore_ascii_case(b".led")
    {
        return None;
    }
    let matrix = unsafe { load::<[f32; 16]>(owner + 0x40) };
    let position = unsafe { load::<[f32; 3]>(body + 0x70) };
    if !matrix
        .iter()
        .chain(&position)
        .all(|value| value.is_finite())
    {
        return None;
    }
    let mut placement = [matrix[12], matrix[13], matrix[14]];
    let id = if label.eq_ignore_ascii_case(b"Shiny_S_Crate_2")
        && (filename.eq_ignore_ascii_case(b"Rookies_A_temp.led")
            || filename.eq_ignore_ascii_case(b"CWHub_temp.led"))
    {
        // These placements repeat between peers and independent level loads.
        object_id(level, filename, lod, label, placement_key(matrix))
    } else if let Some(source) = sources.authored.get(&owner) {
        placement = source.position;
        object_id(
            level,
            filename,
            b"giz-blowup",
            &source.name,
            std::iter::empty(),
        )
    } else if let Some(pad) = rts_pad_placement(level, filename, label, placement) {
        object_id(level, filename, b"rts-pad-orb", pad, std::iter::empty())
    } else if filename
        .get(filename.len().saturating_sub(9)..)
        .is_some_and(|suffix| suffix.eq_ignore_ascii_case(b"_temp.led"))
    {
        let origin = if level == DESTROY_MALEVOLENCE_A
            && filename.eq_ignore_ascii_case(b"DestroyMalevolence_A_temp.led")
        {
            sources.instance_offset
        } else {
            SEED.get()
                .filter(|seed| seed.level == level && seed.scene == scene.address)
                .map(|seed| seed.origin)
        };
        origin
            .and_then(|offset| prefab_id(level, registry, filename, owner, offset))
            .unwrap_or(0)
    } else {
        0
    };
    let id = if id == 0
        && unsafe { load::<usize>(owner + 0x18) } == 0
        && unsafe { load::<usize>(body + 0x30) } != 0
    {
        actor_part_id(level, filename, label, body).unwrap_or(0)
    } else {
        id
    };
    let id = if id == 0 {
        effect_id(level, body).unwrap_or(0)
    } else {
        id
    };
    let name_length = label.len();
    let resource_length = filename.len();
    name[name_length..].fill(0);
    resource[resource_length..].fill(0);
    Some(Object {
        id,
        level,
        placement,
        position,
        name,
        resource,
    })
}

fn first_prefab_instance(
    scene: &environment_collision::Scene,
    level: i32,
    sources: &SceneSources,
) -> Option<u32> {
    use memory::{accessible, game_address, load};
    let registry = unsafe { load::<usize>(game_address(0xf9dd10)) };
    if !accessible(registry, 8 + 199 * 4, false) {
        return None;
    }
    let mut first: Option<u32> = None;
    let valid = scene.visit(|owner| {
        if let Some(object) = record(scene, registry, level, owner, sources)
            && let Ok(filename) = CStr::from_bytes_until_nul(&object.resource)
            && let Some(number) = generated_instance(owner)
            && first.is_none_or(|first| number < first)
            && prefab_id(level, registry, filename.to_bytes(), owner, 0).is_some()
        {
            first = Some(number);
        }
    });
    if valid { first } else { None }
}

fn snapshot(mut visitor: impl FnMut(Object)) -> Result<(), i32> {
    use memory::{accessible, game_address, load};
    if !in_inspection() {
        return Err(UNAVAILABLE);
    }
    let level = game::observed_level();
    if level < 0 {
        return Err(UNAVAILABLE);
    }
    let scene = environment_collision::current_scene().ok_or(UNAVAILABLE)?;
    let registry = unsafe { load::<usize>(game_address(0xf9dd10)) };
    if !accessible(registry, 8 + 199 * 4, false) {
        return Err(UNAVAILABLE);
    }
    let clones = environment_spawn::scene_clones(&scene);
    let sources = authored_placements(&scene).unwrap_or_default();
    scene
        .visit(|owner| {
            if !clones.contains(&owner)
                && let Some(data) = record(&scene, registry, level, owner, &sources)
            {
                visitor(data);
            }
        })
        .then_some(())
        .ok_or(UNAVAILABLE)
}

pub(crate) unsafe extern "C" fn list(output: *mut Object, capacity: u32, count: *mut u32) -> i32 {
    if count.is_null() || (capacity != 0 && output.is_null()) {
        return INVALID_ARGUMENT;
    }
    let mut found = 0;
    let mut objects = Vec::new();
    if let Err(status) = snapshot(|object| {
        if found < capacity {
            objects.push(object);
        }
        found += 1;
    }) {
        return status;
    }
    unsafe { count.write(found) };
    if capacity == 0 {
        return OK;
    }
    if found > capacity {
        return BUFFER_TOO_SMALL;
    }
    unsafe { std::ptr::copy_nonoverlapping(objects.as_ptr(), output, objects.len()) };
    OK
}

fn select(output: *mut Object, mut matches: impl FnMut(&Object) -> bool) -> i32 {
    let mut found = None;
    let mut ambiguous = false;
    if let Err(status) = snapshot(|object| {
        if matches(&object) {
            ambiguous |= found.replace(object).is_some();
        }
    }) {
        return status;
    }
    if ambiguous {
        return AMBIGUOUS;
    }
    if let Some(record) = found {
        // The FFI callers validate the output before querying.
        unsafe { output.write(record) };
        OK
    } else {
        NOT_FOUND
    }
}

pub(crate) unsafe extern "C" fn find(query: *const Query, output: *mut Object) -> i32 {
    let Some(query) = (unsafe { query.as_ref() }) else {
        return INVALID_ARGUMENT;
    };
    let Ok(name) = CStr::from_bytes_until_nul(&query.name) else {
        return INVALID_ARGUMENT;
    };
    let near = query.flags == NEAR_PLACEMENT;
    if output.is_null()
        || name.is_empty()
        || query.flags & !NEAR_PLACEMENT != 0
        || (near
            && (!query.radius.is_finite()
                || query.radius < 0.0
                || query.radius > 16384.0
                || !query.placement.iter().all(|value| value.is_finite())))
    {
        return INVALID_ARGUMENT;
    }
    select(output, |object| {
        let label =
            CStr::from_bytes_until_nul(&object.name).expect("scene object name is terminated");
        label.to_bytes().eq_ignore_ascii_case(name.to_bytes())
            && (!near
                || object
                    .placement
                    .iter()
                    .zip(query.placement)
                    .map(|(value, near)| (value - near).powi(2))
                    .sum::<f32>()
                    <= query.radius.powi(2))
    })
}

pub(crate) unsafe extern "C" fn get(id: u64, output: *mut Object) -> i32 {
    if id == 0 || output.is_null() {
        return INVALID_ARGUMENT;
    }
    select(output, |object| object.id == id)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn identity_uses_authored_resource_and_placement() {
        let mut matrix = [0.0; 16];
        matrix[15] = 1.0;
        let rookies = object_id(
            15,
            b"Rookies_A_temp.led",
            b"scene",
            b"Shiny_S_Crate_2",
            placement_key(matrix),
        );
        matrix[1] = -0.0;
        assert_eq!(
            rookies,
            object_id(
                15,
                b"ROOKIES_A_TEMP.LED",
                b"scene",
                b"shiny_s_crate_2",
                placement_key(matrix)
            )
        );
        assert_ne!(
            rookies,
            object_id(
                46,
                b"DestroyMalevolence_A_temp.led",
                b"scene",
                b"Shiny_S_Crate_2",
                placement_key(matrix)
            )
        );
        matrix[12] = 1.0;
        assert_ne!(
            rookies,
            object_id(
                15,
                b"Rookies_A_temp.led",
                b"scene",
                b"Shiny_S_Crate_2",
                placement_key(matrix)
            )
        );
    }

    #[test]
    fn refuses_live_reads_outside_inspection() {
        let mut count = 10;
        assert_eq!(
            unsafe { list(std::ptr::null_mut(), 0, &mut count) },
            UNAVAILABLE
        );
        assert_eq!(count, 10);
        assert_eq!(
            unsafe { list(std::ptr::null_mut(), 1, &mut count) },
            INVALID_ARGUMENT
        );
    }
}

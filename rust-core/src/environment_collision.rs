use crate::{game, game_memory as memory, game_patch, model::ColliderView};
use std::mem::{self, size_of};
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

const CONSTRUCT: usize = 0xa19270;
const MAX_VERTICES: u32 = u16::MAX as u32;
const MAX_POLYGONS: u32 = 256;
const MAX_REPLACEMENTS: usize = 16;

#[repr(C)]
#[derive(Clone, Copy)]
struct Descriptor {
    flags: u32,
    vertex_count: u32,
    node_count: u32,
    polygon_count: u32,
    leaf_count: u32,
    surface_count: u32,
    vertices: usize,
    polygons: usize,
    nodes: usize,
    leaves: usize,
    surfaces: usize,
    edge_flags: usize,
    surface_slots: usize,
}
const _: () = assert!(size_of::<Descriptor>() == 0x34);

#[repr(C)]
struct Leaf {
    min: [f32; 3],
    count: u32,
    max: [f32; 3],
    first: u32,
}

#[repr(C)]
struct Node {
    limits: [f32; 2],
    leaf: u16,
    axis: u8,
    padding: u8,
}

struct Replacement {
    key: u64,
    geometry_key: u64,
    at_load: bool,
    instances: u32,
    mesh: Cooked,
}

pub(crate) struct Cooked {
    descriptor: Box<Descriptor>,
    // The native form and its copies borrow these addresses until level unload.
    // Keep ownership even when the same original is constructed in later levels.
    _vertices: Box<[[f32; 3]]>,
    _polygons: Box<[[u16; 5]]>,
    _node: Box<Node>,
    _leaf: Box<Leaf>,
    _surface: Box<[u16; 3]>,
    _edge_flags: Box<[[u16; 2]]>,
    _surface_slots: Box<[u8]>,
}

static ORIGINAL: AtomicUsize = AtomicUsize::new(0);
static REPLACEMENTS: Mutex<Vec<Replacement>> = Mutex::new(Vec::new());

pub(crate) unsafe extern "C" fn replace(key: u64, mesh: *const ColliderView) -> i32 {
    unsafe { register(key, mesh, true) }
}

pub(crate) unsafe extern "C" fn register_live(key: u64, mesh: *const ColliderView) -> i32 {
    unsafe { register(key, mesh, false) }
}

unsafe fn register(key: u64, mesh: *const ColliderView, at_load: bool) -> i32 {
    if !game::in_ready() {
        return 0;
    }
    let Some(mesh) = (unsafe { mesh.as_ref() }) else {
        return 0;
    };
    if key == 0 {
        return 0;
    }
    let mut entries = REPLACEMENTS.lock().unwrap();
    if entries.len() == MAX_REPLACEMENTS || entries.iter().any(|entry| entry.key == key) {
        return 0;
    }
    if at_load
        && ORIGINAL.load(Ordering::Acquire) == 0
        && !game_patch::entry_hook(
            CONSTRUCT,
            [0xd9, 0xe8, 0x33, 0xd2, 0x66, 0x89, 0x51, 0x08],
            construct as *const () as usize,
            &ORIGINAL,
        )
    {
        return 0;
    }
    let Some(mesh) = (unsafe { Cooked::new(mesh) }) else {
        return 0;
    };
    let Some(geometry_key) = original_key(&*mesh.descriptor) else {
        return 0;
    };
    let slot = entries.partition_point(|entry| entry.key < key);
    entries.insert(
        slot,
        Replacement {
            key,
            geometry_key,
            at_load,
            instances: 0,
            mesh,
        },
    );
    1
}

impl Cooked {
    pub(crate) unsafe fn new(mesh: &ColliderView) -> Option<Self> {
        if mesh.vertices.is_null()
            || mesh.triangles.is_null()
            || !(3..=MAX_VERTICES).contains(&mesh.vertex_count)
            || !(1..=MAX_POLYGONS).contains(&mesh.triangle_count)
        {
            return None;
        }
        let vertices =
            unsafe { std::slice::from_raw_parts(mesh.vertices, mesh.vertex_count as usize) }.into();
        let triangles =
            unsafe { std::slice::from_raw_parts(mesh.triangles, mesh.triangle_count as usize) };
        let vertices: Box<[[f32; 3]]> = vertices;
        let mut min = [f32::INFINITY; 3];
        let mut max = [f32::NEG_INFINITY; 3];
        let mut polygons = Vec::with_capacity(triangles.len());
        for triangle in triangles {
            if triangle.extrema > 0xaaa
                || (0..6).any(|axis| (triangle.extrema >> (axis * 2)) & 3 == 3)
            {
                return None;
            }
            for index in triangle.indices {
                let point = vertices.get(index as usize)?;
                for axis in 0..3 {
                    if !point[axis].is_finite() {
                        return None;
                    }
                    min[axis] = min[axis].min(point[axis]);
                    max[axis] = max[axis].max(point[axis]);
                }
            }
            let [a, b, c] = triangle.indices.map(|index| index as u16);
            polygons.push([a, b, c, c, triangle.extrema as u16]);
        }
        let polygons = polygons.into_boxed_slice();
        let node = Box::new(Node {
            limits: [0.; 2],
            leaf: 0,
            axis: 3,
            padding: 0,
        });
        let leaf = Box::new(Leaf {
            min,
            count: mesh.triangle_count,
            max,
            first: 0,
        });
        let surface = Box::new([0_u16; 3]);
        // Match the native surface type and edge data for an isolated triangle.
        let edge_flags = vec![[0x8000_u16, 0]; polygons.len()].into_boxed_slice();
        let surface_slots = vec![0_u8; polygons.len()].into_boxed_slice();
        let descriptor = Box::new(Descriptor {
            flags: 0,
            vertex_count: mesh.vertex_count,
            node_count: 1,
            polygon_count: mesh.triangle_count,
            leaf_count: 1,
            surface_count: 1,
            vertices: vertices.as_ptr() as usize,
            polygons: polygons.as_ptr() as usize,
            nodes: &*node as *const Node as usize,
            leaves: &*leaf as *const Leaf as usize,
            surfaces: surface.as_ptr() as usize,
            edge_flags: edge_flags.as_ptr() as usize,
            surface_slots: surface_slots.as_ptr() as usize,
        });
        Some(Self {
            descriptor,
            _vertices: vertices,
            _polygons: polygons,
            _node: node,
            _leaf: leaf,
            _surface: surface,
            _edge_flags: edge_flags,
            _surface_slots: surface_slots,
        })
    }

    pub(crate) unsafe fn install_on_clone(&self, body: usize) -> bool {
        use memory::{accessible, game_address, load, store};
        let root = unsafe { load::<usize>(body + 0x24) };
        if !accessible(root, 0x70, true) {
            return false;
        }
        let wrapped = unsafe { load::<usize>(root) } == game_address(0xc695d4);
        let shape = if wrapped {
            unsafe { load::<usize>(root + 0x60) }
        } else {
            root
        };
        if !accessible(shape, 0x84, true)
            || unsafe { load::<usize>(shape) } != game_address(0xc69874)
            || unsafe { load::<usize>(shape + 0x60) } != 0
        {
            return false;
        }
        let Some(native) = prepare_native(&*self.descriptor) else {
            return false;
        };
        unsafe {
            write_geometry(shape, &native, true);
            if wrapped {
                store(root + 0x20, crate::model::IDENTITY);
            }
        }
        true
    }
}

pub(crate) fn has_live_collider(key: u64) -> bool {
    REPLACEMENTS
        .lock()
        .unwrap()
        .iter()
        .any(|entry| entry.key == key && !entry.at_load)
}

pub(crate) extern "C" fn instances(key: u64) -> u32 {
    REPLACEMENTS
        .lock()
        .unwrap()
        .iter()
        .find(|entry| entry.key == key && entry.at_load)
        .map_or(0, |entry| entry.instances)
}

pub(crate) extern "C" fn live_swaps(key: u64) -> u32 {
    REPLACEMENTS
        .lock()
        .unwrap()
        .iter()
        .find(|entry| entry.key == key && !entry.at_load)
        .map_or(0, |entry| entry.instances)
}

#[unsafe(no_mangle)]
extern "C" fn lego_core_collider_fingerprint_v1() -> u64 {
    let entries = REPLACEMENTS.lock().unwrap();
    let glb_keys = crate::model::environment_glb::keys();
    if entries.is_empty() && glb_keys.is_empty() {
        return 0;
    }
    let digest = entries
        .iter()
        .flat_map(|entry| [entry.key, entry.geometry_key, u64::from(entry.at_load)])
        .chain(glb_keys.into_iter().flat_map(|key| [key, 0, 2]))
        .flat_map(u64::to_le_bytes)
        .fold(0xcbf29ce484222325_u64, |hash, byte| {
            (hash ^ u64::from(byte)).wrapping_mul(0x100000001b3)
        });
    digest.max(1)
}

fn original_key(original: *const Descriptor) -> Option<u64> {
    if !memory::accessible(original as usize, size_of::<Descriptor>(), false) {
        return None;
    }
    let shape = unsafe { memory::load::<Descriptor>(original as usize) };
    if shape.vertex_count == 0
        || shape.vertex_count > MAX_VERTICES
        || shape.polygon_count == 0
        || shape.polygon_count > MAX_VERTICES
    {
        return None;
    }
    let vertex_bytes = shape.vertex_count as usize * 12;
    let polygon_bytes = shape.polygon_count as usize * 10;
    if !memory::accessible(shape.vertices, vertex_bytes, false)
        || !memory::accessible(shape.polygons, polygon_bytes, false)
    {
        return None;
    }
    let vertices = unsafe { std::slice::from_raw_parts(shape.vertices as *const u8, vertex_bytes) };
    let polygons =
        unsafe { std::slice::from_raw_parts(shape.polygons as *const u8, polygon_bytes) };
    Some(
        shape
            .vertex_count
            .to_le_bytes()
            .into_iter()
            .chain(shape.polygon_count.to_le_bytes())
            .chain(vertices.iter().copied())
            .chain(polygons.iter().copied())
            .fold(0xcbf29ce484222325_u64, |hash, byte| {
                (hash ^ u64::from(byte)).wrapping_mul(0x100000001b3)
            }),
    )
}

unsafe extern "thiscall" fn construct(shape: usize, original: *const Descriptor) -> usize {
    let descriptor = original_key(original).map_or(original, |key| {
        let mut entries = REPLACEMENTS.lock().unwrap();
        entries
            .iter_mut()
            .find(|entry| entry.key == key && entry.at_load)
            .map_or(original, |entry| {
                entry.instances = entry.instances.saturating_add(1);
                &*entry.mesh.descriptor
            })
    });
    let constructor: unsafe extern "thiscall" fn(usize, *const Descriptor) -> usize =
        unsafe { mem::transmute(ORIGINAL.load(Ordering::Acquire)) };
    unsafe { constructor(shape, descriptor) }
}

pub(crate) struct Scene {
    pub(crate) address: usize,
    pub(crate) physics: usize,
    pub(crate) container: usize,
    count: u32,
}

pub(crate) fn current_scene() -> Option<Scene> {
    use memory::{accessible, game_address, load};
    let world = unsafe { load::<usize>(game_address(0xfb4a20)) };
    let physics = unsafe { load::<usize>(game_address(0xfa4010)) };
    if !accessible(world, 0x22e8, false)
        || !accessible(physics, 0x10, false)
        || unsafe { load::<usize>(physics) } != game_address(0xc69dcc)
    {
        return None;
    }
    let container = unsafe { load::<usize>(world + 0x22e4) };
    if !accessible(container, 0x40, false) || unsafe { load::<usize>(container + 0xc) } != world {
        return None;
    }
    let table = unsafe { load::<usize>(container) };
    if !accessible(table, 4, false) || unsafe { load::<usize>(table) } != game_address(0x74ecb0) {
        return None;
    }
    let scene = unsafe { load::<usize>(container + 0x3c) };
    if !accessible(scene, 0x48, false) {
        return None;
    }
    let head = scene + 0x10;
    let tail = scene + 8;
    let count = unsafe { load::<u32>(scene + 0x44) };
    if count > 65536
        || unsafe { load::<usize>(scene + 0x40) } != head
        || unsafe { load::<usize>(scene + 0x3c) } != tail
    {
        return None;
    }
    Some(Scene {
        address: scene,
        physics,
        container,
        count,
    })
}

impl Scene {
    pub(crate) fn visit(&self, mut visit: impl FnMut(usize)) -> bool {
        use memory::{accessible, load};
        let head = self.address + 0x10;
        let tail = self.address + 8;
        let mut previous = head;
        let mut owner = unsafe { load::<usize>(head + 0x24) };
        for _ in 0..self.count {
            if owner == tail
                || !accessible(owner, 0x2c, false)
                || unsafe { load::<usize>(owner + 0x28) } != previous
            {
                return false;
            }
            visit(owner);
            previous = owner;
            owner = unsafe { load::<usize>(owner + 0x24) };
        }
        owner == tail && unsafe { load::<usize>(tail + 0x28) } == previous
    }
}

// Current level's list owns these bodies. Resolve anew within the synchronized
// step, since both the level and the native body addresses can change between ticks.
pub(crate) fn live_body(key: u64) -> Option<(usize, usize, usize)> {
    use memory::{accessible, game_address, load};
    let scene = current_scene()?;
    let physics = scene.physics;
    let live_descriptors: Vec<_> = REPLACEMENTS
        .lock()
        .unwrap()
        .iter()
        .filter(|entry| !entry.at_load)
        .map(|entry| {
            (
                std::ptr::from_ref(&*entry.mesh.descriptor) as usize,
                entry.key,
            )
        })
        .collect();
    let mut found = None;
    let mut ambiguous = false;
    let clones = crate::environment_spawn::scene_clones(&scene);
    let valid = scene.visit(|current| {
        if clones.contains(&current) || !accessible(current, 0x1a4, false) {
            return;
        }
        let body = unsafe { load::<usize>(current + 0x1a0) };
        if !accessible(body, 0xa0, false)
            || unsafe { load::<usize>(body) } != game_address(0xc69eac)
            || unsafe { load::<usize>(body + 0x28) } != current
            || unsafe { load::<usize>(body + 0x2c) } != physics
            || !matches!(unsafe { load::<u8>(body + 0x19) } & 0x60, 0x20 | 0x40)
        {
            return;
        }
        let mut shape = unsafe { load::<usize>(body + 0x24) };
        if !accessible(shape, 0x70, false) {
            return;
        }
        if unsafe { load::<usize>(shape) } == game_address(0xc695d4) {
            shape = unsafe { load::<usize>(shape + 0x60) };
        }
        if !accessible(shape, 0x84, true)
            || unsafe { load::<usize>(shape) } != game_address(0xc69874)
            || unsafe { load::<usize>(shape + 0x60) } != 0
        {
            return;
        }
        // A live swap installs the registered descriptor on the same body.
        // Its address uniquely identifies this registration even if two meshes have identical bytes.
        let descriptor = unsafe { load::<usize>(shape + 0x80) };
        let body_key = live_descriptors
            .iter()
            .find(|&&(address, _)| address == descriptor)
            .map(|&(_, original)| original)
            .or_else(|| original_key(descriptor as *const Descriptor));
        if body_key != Some(key) {
            return;
        }
        if found.replace((physics, body, shape)).is_some() {
            ambiguous = true;
        }
    });
    if valid && !ambiguous { found } else { None }
}

#[repr(align(16))]
struct NativeShape([u8; 0x90]);

fn prepare_native(descriptor: *const Descriptor) -> Option<NativeShape> {
    let mut native = NativeShape([0; 0x90]);
    let address = ORIGINAL.load(Ordering::Acquire);
    let entry = if address == 0 {
        if !matches_entry(CONSTRUCT, &[0xd9, 0xe8, 0x33, 0xd2, 0x66]) {
            return None;
        }
        memory::game_address(CONSTRUCT)
    } else {
        address
    };
    let construct: unsafe extern "thiscall" fn(usize, *const Descriptor) -> usize =
        unsafe { mem::transmute(entry) };
    unsafe { construct(native.0.as_mut_ptr() as usize, descriptor) };
    Some(native)
}

fn matches_entry(address: usize, bytes: &[u8]) -> bool {
    let address = memory::game_address(address);
    memory::accessible(address, bytes.len(), false)
        && unsafe { std::slice::from_raw_parts(address as *const u8, bytes.len()) } == bytes
}

unsafe fn write_geometry(shape: usize, source: &NativeShape, reset_scale: bool) {
    let bounds_end = if reset_scale { 0x50 } else { 0x40 };
    for range in [0x20..bounds_end, 0x50..0x84] {
        unsafe {
            std::ptr::copy_nonoverlapping(
                source.0.as_ptr().add(range.start),
                (shape + range.start) as *mut u8,
                range.len(),
            )
        };
    }
}

#[unsafe(no_mangle)]
extern "C" fn lego_core_apply_live_collider_v1(key: u64) -> i32 {
    use memory::{game_address, load};
    let descriptor = REPLACEMENTS
        .lock()
        .unwrap()
        .iter()
        .find(|entry| entry.key == key && !entry.at_load)
        .map(|entry| std::ptr::from_ref(&*entry.mesh.descriptor));
    let Some(descriptor) = descriptor else {
        return 0;
    };
    let Some((physics, body, shape)) = live_body(key) else {
        return 0;
    };
    if !matches_entry(0xa233f0, &[0x83, 0xec, 0x0c, 0x56, 0x8b])
        || !matches_entry(0xa35fb0, &[0x55, 0x8b, 0xec, 0x83, 0xe4, 0xf0])
    {
        return 0;
    }
    let Some(native) = prepare_native(descriptor) else {
        return 0;
    };
    let remove: unsafe extern "thiscall" fn(usize, usize) =
        unsafe { mem::transmute(game_address(0xa233f0)) };
    let add: unsafe extern "thiscall" fn(usize, usize) =
        unsafe { mem::transmute(game_address(0xa35fb0)) };
    unsafe {
        remove(physics, body);
        if load::<usize>(body + 0x2c) != 0 {
            return 0;
        }
        // The constructor fills the local bounds and triangle data. Preserve
        // native scale, shape identity and all body/filter fields.
        write_geometry(shape, &native, false);
        add(physics, body);
        if load::<usize>(body + 0x2c) != physics {
            return 0;
        }
    }
    if let Some(entry) = REPLACEMENTS
        .lock()
        .unwrap()
        .iter_mut()
        .find(|entry| entry.key == key)
    {
        entry.instances = entry.instances.saturating_add(1);
    }
    1
}

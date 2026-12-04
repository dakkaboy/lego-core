use super::{
    COLLIDER, IDENTITY, INVALID, LIMIT, MAX_FILE, Matrix, Model, NONE, SKELETON, UNSUPPORTED,
    multiply, pose_joint,
};
use crate::{game, gameplay, loader};
use std::ffi::c_void;
use std::mem;
use std::slice;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

#[repr(C)]
pub(crate) struct Request {
    slot: u32,
    character: u32,
    glb: *const u8,
    glb_length: u32,
    joint_indices: *const u32,
    joint_count: u32,
}

#[derive(Clone, Copy, Default)]
#[repr(C)]
pub(crate) struct Stats {
    draws: u32,
    deformed_frames: u32,
    suppressed_submissions: u32,
}

#[derive(Clone, Copy)]
#[repr(C)]
struct DrawVertex {
    position: [f32; 3],
    color: u32,
    uv: [f32; 2],
}

struct Batch {
    start: usize,
    triangles: u32,
    texture: Option<usize>,
    alpha_cutoff: Option<u32>,
}

struct BaseTexture {
    bytes: Box<[u8]>,
    address: [u32; 2],
    filter: [u32; 3],
    handle: Option<usize>,
}

impl BaseTexture {
    fn new(source: &super::Texture) -> Self {
        let address = |wrap| match wrap {
            33648 => 2, // D3DTADDRESS_MIRROR
            33071 => 3, // D3DTADDRESS_CLAMP
            _ => 1,
        };
        let min_filter = if matches!(source.min_filter, 9728 | 9984 | 9986) {
            1
        } else {
            2
        };
        let mip_filter = match source.min_filter {
            9728 | 9729 => 0,
            9984 | 9985 => 1,
            _ => 2,
        };
        Self {
            bytes: unsafe { slice::from_raw_parts(source.bytes, source.length as usize) }.into(),
            address: [address(source.wrap_s), address(source.wrap_t)],
            filter: [
                if source.mag_filter == 9728 { 1 } else { 2 },
                min_filter,
                mip_filter,
            ],
            handle: None,
        }
    }

    fn upload(&mut self, device: usize) -> usize {
        *self
            .handle
            .get_or_insert_with(|| unsafe { upload_base_texture(device, &self.bytes) })
    }

    fn reset(&mut self) {
        if let Some(texture) = self.handle.take().filter(|&value| value != 0) {
            unsafe {
                let release: unsafe extern "system" fn(usize) -> u32 = method(texture, 2);
                release(texture);
            }
        }
    }
}

struct Binding {
    position: [f32; 3],
    joints: [u16; 8],
    weights: [f32; 8],
}

pub(super) struct Replacement {
    character: u32,
    vertices: Vec<DrawVertex>,
    indices: Vec<u32>,
    batches: Vec<Batch>,
    textures: Vec<Option<BaseTexture>>,
    binding: Vec<Binding>,
    joints: Vec<(usize, Matrix)>,
    palette: Vec<Matrix>,
    world: Matrix,
    prepared: bool,
    rendered: bool,
    previous_rendered: bool,
    last_pose: Option<u64>,
    stats: Stats,
}

static REGISTERED: AtomicBool = AtomicBool::new(false);
static PLAYERS: Mutex<[Option<Replacement>; 2]> = Mutex::new([None, None]);

pub(crate) fn active() -> bool {
    REGISTERED.load(Ordering::Acquire)
}

impl Replacement {
    pub(super) fn new(model: &Model, character: u32, joint_indices: &[u32]) -> Result<Self, i32> {
        if model.joints.len() > 1 {
            return Err(UNSUPPORTED);
        }
        let skin = model.joints.first().map_or(&[][..], Vec::as_slice);
        if skin.len() != joint_indices.len() || joint_indices.iter().any(|&i| i >= 255) {
            return Err(SKELETON);
        }
        let joints = skin
            .iter()
            .zip(joint_indices)
            .map(|(joint, &index)| (index as usize, joint.inverse_bind))
            .collect::<Vec<_>>();
        let mut mesh = Self {
            character,
            vertices: Vec::new(),
            indices: Vec::new(),
            batches: Vec::new(),
            textures: (0..model.textures.len()).map(|_| None).collect(),
            binding: Vec::new(),
            palette: vec![IDENTITY; joints.len()],
            joints,
            world: IDENTITY,
            prepared: false,
            rendered: false,
            previous_rendered: false,
            last_pose: None,
            stats: Stats::default(),
        };
        for (index, node) in model.nodes.iter().enumerate() {
            if node.flags & COLLIDER != 0 || node.primitive_count == 0 {
                continue;
            }
            let mut transform = node.local;
            let mut root = index as u32;
            while model.nodes[root as usize].parent != NONE {
                root = model.nodes[root as usize].parent;
                transform = multiply(&model.nodes[root as usize].local, &transform);
            }
            if !model.roots.contains(&root) {
                continue;
            }
            for index in node.first_primitive..node.first_primitive + node.primitive_count {
                let primitive = &model.primitives[index as usize];
                let geometry = &model.geometry[index as usize];
                let (color, texture, uv, cutoff) = match model
                    .materials
                    .get(primitive.material as usize)
                {
                    Some(material) => {
                        if material.alpha_mode == 2
                            || material.maps[1..].iter().any(|slot| slot.texture != NONE)
                        {
                            return Err(UNSUPPORTED);
                        }
                        let base_color = &material.maps[0];
                        let texture = if base_color.texture == NONE {
                            None
                        } else {
                            let index = base_color.texture as usize;
                            if primitive.attributes & (4 << base_color.uv) == 0 {
                                return Err(INVALID);
                            }
                            mesh.textures[index]
                                .get_or_insert_with(|| BaseTexture::new(&model.textures[index]));
                            Some(index)
                        };
                        let cutoff = (material.alpha_mode == 1)
                            .then_some((material.alpha_cutoff.clamp(0., 1.) * 255.).round() as u32);
                        (material.base_color, texture, base_color.uv as usize, cutoff)
                    }
                    None => ([1.; 4], None, 0, None),
                };
                if mesh.vertices.len() + geometry.vertices.len() > 65_536
                    || mesh.indices.len() + geometry.indices.len() > 393_216
                {
                    return Err(LIMIT);
                }
                mesh.batches.push(Batch {
                    start: mesh.indices.len(),
                    triangles: geometry.indices.len() as u32 / 3,
                    texture,
                    alpha_cutoff: cutoff,
                });
                let base = mesh.vertices.len() as u32;
                mesh.indices
                    .extend(geometry.indices.iter().map(|index| base + index));
                for (i, vertex) in geometry.vertices.iter().enumerate() {
                    let mut joints = [0; 8];
                    let mut weights = [0.; 8];
                    let position = if node.skin != NONE {
                        joints[..4].copy_from_slice(&vertex.joints);
                        weights[..4].copy_from_slice(&vertex.weights);
                        if let Some(extra) = geometry.secondary.get(i) {
                            joints[4..].copy_from_slice(&extra.joints);
                            weights[4..].copy_from_slice(&extra.weights);
                        }
                        vertex.position
                    } else {
                        transform_point(vertex.position, &transform)
                    };
                    if !position.iter().all(|v| v.is_finite()) {
                        return Err(INVALID);
                    }
                    let channel = |channel: usize| {
                        (255. * (color[channel] * vertex.color[channel]).clamp(0., 1.)) as u32
                    };
                    mesh.vertices.push(DrawVertex {
                        position,
                        color: (channel(3) << 24)
                            | (channel(0) << 16)
                            | (channel(1) << 8)
                            | channel(2),
                        uv: vertex.uv[uv],
                    });
                    mesh.binding.push(Binding {
                        position,
                        joints,
                        weights,
                    });
                }
            }
        }
        if mesh.indices.is_empty() {
            return Err(INVALID);
        }
        Ok(mesh)
    }

    fn deform(&mut self, world: &Matrix, native: &[Matrix]) -> bool {
        if !world.iter().flatten().all(|value| value.is_finite()) {
            return false;
        }
        for (&(index, ref inverse), matrix) in self.joints.iter().zip(&mut self.palette) {
            let Some(joint) = native
                .get(index)
                .and_then(|m| pose_joint(&IDENTITY, m, inverse))
            else {
                return false;
            };
            *matrix = joint;
        }
        let mut fingerprint = 0xcbf29ce484222325_u64;
        for (binding, vertex) in self.binding.iter().zip(&mut self.vertices) {
            if !binding.weights.iter().any(|&weight| weight != 0.) {
                continue;
            }
            let mut position = [0.; 3];
            for (bone, weight) in binding.joints.into_iter().zip(binding.weights) {
                if weight != 0. {
                    let p = transform_point(binding.position, &self.palette[bone as usize]);
                    for axis in 0..3 {
                        position[axis] += p[axis] * weight;
                    }
                }
            }
            if !position.iter().all(|value| value.is_finite()) {
                return false;
            }
            vertex.position = position;
            for value in position {
                fingerprint =
                    (fingerprint ^ u64::from(value.to_bits())).wrapping_mul(0x100000001b3);
            }
        }
        if self.last_pose.is_some_and(|last| last != fingerprint) {
            self.stats.deformed_frames = self.stats.deformed_frames.saturating_add(1);
        }
        self.last_pose = Some(fingerprint);
        self.world = *world;
        true
    }

    pub(super) fn reset_textures(&mut self) {
        for texture in self.textures.iter_mut().flatten() {
            texture.reset();
        }
    }

    pub(super) fn render(&mut self, device: usize, camera: &Matrix) -> bool {
        self.textures
            .iter_mut()
            .flatten()
            .all(|texture| texture.upload(device) != 0)
            && unsafe { draw_mesh(device, camera, self) }
    }

    pub(super) fn place(&mut self, world: Matrix) {
        self.world = world;
    }
}

fn transform_point([x, y, z]: [f32; 3], matrix: &Matrix) -> [f32; 3] {
    std::array::from_fn(|i| matrix[0][i] * x + matrix[1][i] * y + matrix[2][i] * z + matrix[3][i])
}

pub(crate) unsafe extern "C" fn register(request: *const Request) -> i32 {
    if !game::in_ready() {
        return INVALID;
    }
    let Some(request) = (unsafe { request.as_ref() }) else {
        return INVALID;
    };
    if request.slot > 1
        || request.character >= 600
        || request.glb.is_null()
        || request.glb_length == 0
        || request.joint_count > 255
        || (request.joint_count != 0 && request.joint_indices.is_null())
    {
        return INVALID;
    }
    if request.glb_length as usize > MAX_FILE {
        return LIMIT;
    }
    let mut players = PLAYERS.lock().unwrap();
    let slot = &mut players[request.slot as usize];
    if slot.is_some() {
        return INVALID;
    }
    let glb = unsafe { slice::from_raw_parts(request.glb, request.glb_length as usize) };
    let mapping = if request.joint_count == 0 {
        &[]
    } else {
        unsafe { slice::from_raw_parts(request.joint_indices, request.joint_count as usize) }
    };
    match Model::import(glb, true)
        .and_then(|model| Replacement::new(&model, request.character, mapping))
    {
        Ok(replacement) if gameplay::install_player_model() => {
            *slot = Some(replacement);
            REGISTERED.store(true, Ordering::Release);
            0
        }
        Ok(_) => UNSUPPORTED,
        Err(code) => code,
    }
}

pub(crate) unsafe extern "C" fn stats(slot: u32, out: *mut Stats) -> i32 {
    if out.is_null() || slot > 1 {
        return 0;
    }
    let players = PLAYERS.lock().unwrap();
    let Some(replacement) = &players[slot as usize] else {
        return 0;
    };
    unsafe { out.write(replacement.stats) };
    1
}

pub(crate) fn observe(model: &gameplay::PlayerModel) -> bool {
    if !active() {
        return false;
    }
    let mut players = PLAYERS.lock().unwrap();
    let Some(replacement) = &mut players[model.slot as usize] else {
        return false;
    };
    if model.character != replacement.character {
        replacement.prepared = false;
        replacement.previous_rendered = false;
        replacement.last_pose = None;
        return false;
    }
    let world = unsafe { &*model.model_to_world.cast::<Matrix>() };
    if !replacement.prepared {
        let native = unsafe {
            slice::from_raw_parts(
                model.joint_to_model.cast::<Matrix>(),
                model.joint_count as usize,
            )
        };
        replacement.prepared = replacement.deform(world, native);
    }
    if replacement.prepared && replacement.previous_rendered {
        replacement.stats.suppressed_submissions =
            replacement.stats.suppressed_submissions.saturating_add(1);
        true
    } else {
        false
    }
}

pub(crate) fn finish_frame(discard: bool) {
    if !active() {
        return;
    }
    for replacement in PLAYERS.lock().unwrap().iter_mut().flatten() {
        replacement.prepared = false;
        replacement.previous_rendered = replacement.rendered && !discard;
        replacement.rendered = false;
        if discard {
            replacement.last_pose = None;
        }
    }
}

pub(crate) fn reset_device() {
    if !active() {
        return;
    }
    for replacement in PLAYERS.lock().unwrap().iter_mut().flatten() {
        replacement.reset_textures();
    }
}

pub(crate) fn draw(device: usize, camera: &[f32; 16]) {
    if !active() {
        return;
    }
    let camera = std::array::from_fn(|i| std::array::from_fn(|j| camera[i * 4 + j]));
    for replacement in PLAYERS.lock().unwrap().iter_mut().flatten() {
        if replacement.prepared && replacement.render(device, &camera) {
            replacement.rendered = true;
            replacement.stats.draws = replacement.stats.draws.saturating_add(1);
        }
    }
}

// D3D9 COM methods use the Win32 system calling convention.
unsafe fn method<F: Copy>(object: usize, index: usize) -> F {
    let vtable = unsafe { *(object as *const *const usize) };
    let address = unsafe { *vtable.add(index) };
    unsafe { mem::transmute_copy(&address) }
}

unsafe fn upload_base_texture(device: usize, bytes: &[u8]) -> usize {
    let module = unsafe { game::GetModuleHandleA(c"d3dx9_41.dll".as_ptr()) };
    let info = loader::export(module, c"D3DXGetImageInfoFromFileInMemory");
    let load = loader::export(module, c"D3DXCreateTextureFromFileInMemoryEx");
    if info == 0 || load == 0 {
        return 0;
    }
    let inspect: unsafe extern "system" fn(*const u8, u32, *mut [u32; 7]) -> i32 =
        unsafe { mem::transmute(info) };
    let mut image = [0; 7];
    if unsafe { inspect(bytes.as_ptr(), bytes.len() as u32, &mut image) } < 0
        || !(1..=4096).contains(&image[0])
        || !(1..=4096).contains(&image[1])
    {
        return 0;
    }
    let create: unsafe extern "system" fn(
        usize,
        *const u8,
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
        usize,
        usize,
        *mut usize,
    ) -> i32 = unsafe { mem::transmute(load) };
    let mut texture = 0;
    // A8R8G8B8, managed pool, box-filtered mipmaps.
    if unsafe {
        create(
            device,
            bytes.as_ptr(),
            bytes.len() as u32,
            image[0],
            image[1],
            0,
            0,
            21,
            1,
            3,
            5,
            0,
            0,
            0,
            &mut texture,
        )
    } >= 0
    {
        texture
    } else {
        0
    }
}

unsafe fn draw_mesh(device: usize, camera: &Matrix, mesh: &Replacement) -> bool {
    unsafe {
        let create: unsafe extern "system" fn(usize, u32, *mut usize) -> i32 = method(device, 59);
        let mut block = 0;
        if create(device, 1, &mut block) < 0 || block == 0 {
            return false;
        }
        let transform: unsafe extern "system" fn(usize, u32, *const Matrix) -> i32 =
            method(device, 44);
        let fvf: unsafe extern "system" fn(usize, u32) -> i32 = method(device, 89);
        let shader_vs: unsafe extern "system" fn(usize, usize) -> i32 = method(device, 92);
        let shader_ps: unsafe extern "system" fn(usize, usize) -> i32 = method(device, 107);
        let state: unsafe extern "system" fn(usize, u32, u32) -> i32 = method(device, 57);
        let texture: unsafe extern "system" fn(usize, u32, usize) -> i32 = method(device, 65);
        let stage: unsafe extern "system" fn(usize, u32, u32, u32) -> i32 = method(device, 67);
        let sampler: unsafe extern "system" fn(usize, u32, u32, u32) -> i32 = method(device, 69);
        let indexed: unsafe extern "system" fn(
            usize,
            u32,
            u32,
            u32,
            u32,
            *const u32,
            u32,
            *const c_void,
            u32,
        ) -> i32 = method(device, 84);
        // World/view/projection and XYZ | DIFFUSE | TEX1.
        let mut ok = [
            shader_vs(device, 0),
            shader_ps(device, 0),
            transform(device, 256, &mesh.world),
            transform(device, 2, &IDENTITY),
            transform(device, 3, camera),
            fvf(device, 0x142),
            stage(device, 0, 3, 0),
            stage(device, 0, 5, 2),
            stage(device, 0, 6, 0),
            stage(device, 0, 11, 0),
            stage(device, 0, 24, 0),
            stage(device, 1, 1, 1),
        ]
        .into_iter()
        .all(|hr| hr >= 0);
        // Depth enabled, less/equal, write depth, solid unlit material, no stencil or blending.
        for (kind, setting) in [
            (7, 1),
            (23, 4),
            (14, 1),
            (22, 1),
            (137, 0),
            (52, 0),
            (27, 0),
            (25, 7),
            (168, 15),
        ] {
            ok &= state(device, kind, setting) >= 0;
        }
        for batch in &mesh.batches {
            if !ok {
                break;
            }
            let tex = batch
                .texture
                .and_then(|index| mesh.textures[index].as_ref());
            let handle = tex.and_then(|texture| texture.handle).unwrap_or(0);
            let arg1 = if tex.is_some() { 2 } else { 0 }; // Texture or diffuse.
            let color_op = if tex.is_some() { 4 } else { 2 }; // Modulate or select arg 1.
            ok = [
                texture(device, 0, handle),
                stage(device, 0, 2, arg1),
                stage(device, 0, 5, arg1),
                stage(device, 0, 1, color_op),
                stage(device, 0, 4, color_op),
                state(device, 15, u32::from(batch.alpha_cutoff.is_some())),
                state(device, 24, batch.alpha_cutoff.unwrap_or(0)),
            ]
            .into_iter()
            .all(|hr| hr >= 0);
            if let Some(tex) = tex {
                for (kind, setting) in [
                    (1, tex.address[0]),
                    (2, tex.address[1]),
                    (5, tex.filter[0]),
                    (6, tex.filter[1]),
                    (7, tex.filter[2]),
                ] {
                    ok &= sampler(device, 0, kind, setting) >= 0;
                }
            }
            if ok {
                ok = indexed(
                    device,
                    4,
                    0,
                    mesh.vertices.len() as u32,
                    batch.triangles,
                    mesh.indices.as_ptr().add(batch.start),
                    102,
                    mesh.vertices.as_ptr().cast(),
                    mem::size_of::<DrawVertex>() as u32,
                ) >= 0;
            }
        }
        let apply: unsafe extern "system" fn(usize) -> i32 = method(block, 5);
        let release: unsafe extern "system" fn(usize) -> u32 = method(block, 2);
        ok &= apply(block) >= 0;
        release(block);
        ok
    }
}

#[cfg(feature = "compat-api")]
pub(super) fn test_deform(model: &Model) -> bool {
    if !matches!(Replacement::new(model, 191, &[0]), Err(SKELETON)) {
        return false;
    }
    let Ok(mut mesh) = Replacement::new(model, 191, &[1, 0]) else {
        return false;
    };
    let mut hand = IDENTITY;
    hand[3][0] = 5.;
    if !mesh.deform(&IDENTITY, &[hand, IDENTITY]) || mesh.vertices[0].position != [2.25, 0., 0.] {
        return false;
    }
    hand[3][0] = 7.;
    mesh.deform(&IDENTITY, &[hand, IDENTITY])
        && mesh.vertices[0].position == [3.75, 0., 0.]
        && mesh.stats.deformed_frames == 1
        && !mesh.deform(&IDENTITY, &[hand])
}

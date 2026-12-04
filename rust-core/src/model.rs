#[path = "player_replacement.rs"]
pub(crate) mod player_replacement;
#[path = "environment_glb.rs"]
pub(crate) mod environment_glb;

use gltf::mesh::{Mode, Semantic};
use std::collections::{HashMap, HashSet};
use std::ffi::{CStr, CString, c_char, c_void};
use std::ptr;
use std::slice;

const NONE: u32 = u32::MAX;
const INVALID: i32 = -1;
const BAD_GLB: i32 = -2;
const UNSUPPORTED: i32 = -3;
const LIMIT: i32 = -4;
const SKELETON: i32 = -5;
const MAX_FILE: usize = 64 * 1024 * 1024;
const MAX_NODES: usize = 4096;
const MAX_VERTICES: usize = 1_000_000;
const MAX_INDICES: usize = 3_000_000;
const COLLIDER: u32 = 1;
const SKIN: u32 = 32;
const SKIN_SECOND_SET: u32 = 64;

type LoadGlb = unsafe extern "C" fn(*const c_void, u32, *mut *const View) -> i32;
type Release = unsafe extern "C" fn(*const View);
type MapSkin =
    unsafe extern "C" fn(*const View, u32, *const *const c_char, u32, *mut u32, u32) -> i32;
type SkinPalette = unsafe extern "C" fn(
    *const View,
    u32,
    *const u32,
    u32,
    *const Matrix,
    u32,
    *const Matrix,
    *mut Matrix,
    u32,
) -> i32;

#[repr(C)]
pub(super) struct Api {
    version: u32,
    size: u32,
    load_glb: LoadGlb,
    release: Release,
    map_skin: MapSkin,
    skin_palette: SkinPalette,
    load_glb_skin8: LoadGlb,
    secondary_influences: unsafe extern "C" fn(*const View, u32) -> *const Influences,
    cook_collider:
        unsafe extern "C" fn(*const View, u32, *const Matrix, *mut *const ColliderView) -> i32,
    release_collider: unsafe extern "C" fn(*const ColliderView),
}

pub(super) static API: Api = Api {
    version: 1,
    size: std::mem::size_of::<Api>() as u32,
    load_glb,
    release,
    map_skin,
    skin_palette,
    load_glb_skin8,
    secondary_influences,
    cook_collider,
    release_collider,
};

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct Vertex {
    position: [f32; 3],
    normal: [f32; 3],
    tangent: [f32; 4],
    uv: [[f32; 2]; 2],
    color: [f32; 4],
    joints: [u16; 4],
    weights: [f32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct Influences {
    joints: [u16; 4],
    weights: [f32; 4],
}

struct Geometry {
    vertices: Vec<Vertex>,
    indices: Vec<u32>,
    secondary: Vec<Influences>,
}

#[repr(C)]
struct Primitive {
    vertices: *const Vertex,
    indices: *const u32,
    vertex_count: u32,
    index_count: u32,
    material: u32,
    attributes: u32,
}

#[repr(C)]
struct Node {
    name: *const c_char,
    local: [[f32; 4]; 4],
    parent: u32,
    first_primitive: u32,
    primitive_count: u32,
    skin: u32,
    flags: u32,
}

type Matrix = [[f32; 4]; 4];
pub(crate) const IDENTITY: Matrix = [
    [1., 0., 0., 0.],
    [0., 1., 0., 0.],
    [0., 0., 1., 0.],
    [0., 0., 0., 1.],
];

#[repr(C)]
struct Joint {
    node: u32,
    inverse_bind: Matrix,
}

#[repr(C)]
struct Skin {
    joints: *const Joint,
    count: u32,
}

#[repr(C)]
struct Texture {
    bytes: *const u8,
    length: u32,
    format: u32,
    wrap_s: u32,
    wrap_t: u32,
    min_filter: u32,
    mag_filter: u32,
}

#[repr(C)]
struct Slot {
    texture: u32,
    uv: u32,
}

#[repr(C)]
struct Material {
    base_color: [f32; 4],
    emissive: [f32; 3],
    metallic: f32,
    roughness: f32,
    normal_scale: f32,
    occlusion_strength: f32,
    alpha_cutoff: f32,
    alpha_mode: u32,
    double_sided: u32,
    maps: [Slot; 5],
}

#[repr(C)]
struct View {
    nodes: *const Node,
    primitives: *const Primitive,
    skins: *const Skin,
    materials: *const Material,
    textures: *const Texture,
    roots: *const u32,
    node_count: u32,
    primitive_count: u32,
    skin_count: u32,
    material_count: u32,
    texture_count: u32,
    root_count: u32,
}

// The view borrows the heap allocations owned by this handle.
#[repr(C)]
struct Model {
    view: View,
    nodes: Vec<Node>,
    primitives: Vec<Primitive>,
    skins: Vec<Skin>,
    materials: Vec<Material>,
    textures: Vec<Texture>,
    roots: Vec<u32>,
    names: Vec<CString>,
    geometry: Vec<Geometry>,
    joints: Vec<Vec<Joint>>,
    blob: Vec<u8>,
}

fn index(index: Option<usize>) -> u32 {
    index.map_or(NONE, |i| i as u32)
}

fn material(data: gltf::Material<'_>) -> Result<Material, i32> {
    let pbr = data.pbr_metallic_roughness();
    let normal = data.normal_texture();
    let occlusion = data.occlusion_texture();
    let pair = |map: gltf::texture::Info<'_>| (map.texture().index(), map.tex_coord());
    let sources = [
        pbr.base_color_texture().map(pair),
        pbr.metallic_roughness_texture().map(pair),
        normal
            .as_ref()
            .map(|m| (m.texture().index(), m.tex_coord())),
        occlusion
            .as_ref()
            .map(|m| (m.texture().index(), m.tex_coord())),
        data.emissive_texture().map(pair),
    ];
    if sources.iter().flatten().any(|&(_, uv)| uv > 1) {
        return Err(UNSUPPORTED);
    }
    let m = Material {
        base_color: pbr.base_color_factor(),
        emissive: data.emissive_factor(),
        metallic: pbr.metallic_factor(),
        roughness: pbr.roughness_factor(),
        normal_scale: normal.map_or(1., |m| m.scale()),
        occlusion_strength: occlusion.map_or(1., |m| m.strength()),
        alpha_cutoff: data.alpha_cutoff().unwrap_or(0.5),
        alpha_mode: match data.alpha_mode() {
            gltf::material::AlphaMode::Opaque => 0,
            gltf::material::AlphaMode::Mask => 1,
            gltf::material::AlphaMode::Blend => 2,
        },
        double_sided: u32::from(data.double_sided()),
        maps: sources.map(|m| {
            m.map_or(
                Slot {
                    texture: NONE,
                    uv: 0,
                },
                |(i, uv)| Slot {
                    texture: i as u32,
                    uv,
                },
            )
        }),
    };
    Ok(m)
}

fn texture(data: gltf::Texture<'_>, blob: &[u8]) -> Result<Texture, i32> {
    let gltf::image::Source::View { view, mime_type } = data.source().source() else {
        return Err(UNSUPPORTED);
    };
    let bytes = &blob[view.offset()..view.offset() + view.length()];
    let format = match mime_type {
        "image/png" if bytes.starts_with(b"\x89PNG\r\n\x1a\n") => 1,
        "image/jpeg" if bytes.starts_with(&[0xff, 0xd8]) => 2,
        "image/png" | "image/jpeg" => return Err(BAD_GLB),
        _ => return Err(UNSUPPORTED),
    };
    let sampler = data.sampler();
    Ok(Texture {
        bytes: bytes.as_ptr(),
        length: bytes.len() as u32,
        format,
        wrap_s: sampler.wrap_s().as_gl_enum(),
        wrap_t: sampler.wrap_t().as_gl_enum(),
        min_filter: sampler.min_filter().map_or(0, |f| f.as_gl_enum()),
        mag_filter: sampler.mag_filter().map_or(0, |f| f.as_gl_enum()),
    })
}

fn validate_buffers(doc: &gltf::Document, blob: &[u8]) -> Result<(), i32> {
    if doc.buffers().len() != 1 || doc.extensions_required().next().is_some() {
        return Err(UNSUPPORTED);
    }
    let buffer = doc.buffers().next().unwrap();
    if !matches!(buffer.source(), gltf::buffer::Source::Bin) {
        return Err(UNSUPPORTED);
    }
    if buffer.length() > blob.len() || blob.len() - buffer.length() > 3 {
        return Err(BAD_GLB);
    }
    for view in doc.views() {
        if view
            .offset()
            .checked_add(view.length())
            .is_none_or(|end| end > buffer.length())
        {
            return Err(BAD_GLB);
        }
    }
    for accessor in doc.accessors() {
        if accessor.sparse().is_some() {
            return Err(UNSUPPORTED);
        }
        let view = accessor.view().ok_or(UNSUPPORTED)?;
        let element = accessor.size();
        let stride = view.stride().unwrap_or(element);
        let count = accessor.count().checked_sub(1).ok_or(BAD_GLB)?;
        let end = count
            .checked_mul(stride)
            .and_then(|n| n.checked_add(accessor.offset()))
            .and_then(|n| n.checked_add(element))
            .ok_or(BAD_GLB)?;
        if stride < element || end > view.length() {
            return Err(BAD_GLB);
        }
    }
    Ok(())
}

fn set_attribute<T>(
    vertices: &mut [Vertex],
    values: impl Iterator<Item = T> + ExactSizeIterator,
    mut set: impl FnMut(&mut Vertex, T) -> bool,
) -> Result<(), i32> {
    if vertices.len() != values.len() || !vertices.iter_mut().zip(values).all(|(v, x)| set(v, x)) {
        return Err(BAD_GLB);
    }
    Ok(())
}

macro_rules! float_attribute {
    ($vertices:expr, $values:expr, $flag:expr, $attributes:expr, $field:ident $( [$i:expr] )?) => {
        if let Some(values) = $values {
            set_attribute($vertices, values, |vertex, value| {
                vertex.$field$( [$i] )? = value;
                value.into_iter().all(f32::is_finite)
            })?;
            $attributes |= $flag;
        }
    };
}

fn geometry(
    p: &gltf::Primitive<'_>,
    blob: &[u8],
    a: &mut u32,
    skin8: bool,
) -> Result<Geometry, i32> {
    use gltf::accessor::{DataType::*, Dimensions::*};
    let valid_attribute = |semantic, accessor: gltf::Accessor<'_>| {
        let format = (
            accessor.dimensions(),
            accessor.data_type(),
            accessor.normalized(),
        );
        match semantic {
            Semantic::Positions | Semantic::Normals => format == (Vec3, F32, false),
            Semantic::Tangents => format == (Vec4, F32, false),
            Semantic::TexCoords(_) => matches!(format, (Vec2, F32, false) | (Vec2, U8 | U16, true)),
            Semantic::Colors(_) => matches!(
                format,
                (Vec3 | Vec4, F32, false) | (Vec3 | Vec4, U8 | U16, true)
            ),
            Semantic::Joints(_) => matches!(format, (Vec4, U8 | U16, false)),
            Semantic::Weights(_) => matches!(format, (Vec4, F32, false) | (Vec4, U8 | U16, true)),
        }
    };
    if !p.attributes().all(|(s, a)| valid_attribute(s, a))
        || p.indices().is_some_and(|a| {
            !matches!(
                (a.dimensions(), a.data_type(), a.normalized()),
                (Scalar, U8 | U16 | U32, false)
            )
        })
    {
        return Err(BAD_GLB);
    }
    if p.mode() != Mode::Triangles
        || p.morph_targets().len() != 0
        || p.attributes().any(|(s, _)| {
            matches!(
                s,
                Semantic::Joints(2..) | Semantic::Weights(2..) | Semantic::TexCoords(2..)
            ) || (!skin8 && matches!(s, Semantic::Joints(1) | Semantic::Weights(1)))
        })
    {
        return Err(UNSUPPORTED);
    }
    let r = p.reader(|_| Some(blob));
    let positions = r.read_positions().ok_or(BAD_GLB)?;
    let mut vertices: Vec<_> = positions
        .map(|position| Vertex {
            position,
            color: [1.; 4],
            ..Vertex::default()
        })
        .collect();
    if !vertices
        .iter()
        .all(|v| v.position.into_iter().all(f32::is_finite))
    {
        return Err(BAD_GLB);
    }
    float_attribute!(&mut vertices, r.read_normals(), 1, *a, normal);
    float_attribute!(&mut vertices, r.read_tangents(), 2, *a, tangent);
    float_attribute!(
        &mut vertices,
        r.read_tex_coords(0).map(|uv| uv.into_f32()),
        4,
        *a,
        uv[0]
    );
    float_attribute!(
        &mut vertices,
        r.read_tex_coords(1).map(|uv| uv.into_f32()),
        8,
        *a,
        uv[1]
    );
    float_attribute!(
        &mut vertices,
        r.read_colors(0).map(|c| c.into_rgba_f32()),
        16,
        *a,
        color
    );
    let mut secondary = Vec::new();
    match (r.read_joints(1), r.read_weights(1)) {
        (Some(joints), Some(weights)) => {
            let joints = joints.into_u16();
            let weights = weights.into_f32();
            if joints.len() != vertices.len() || weights.len() != vertices.len() {
                return Err(BAD_GLB);
            }
            secondary.extend(
                joints
                    .zip(weights)
                    .map(|(joints, weights)| Influences { joints, weights }),
            );
            *a |= SKIN_SECOND_SET;
        }
        (None, None) => {}
        _ => return Err(BAD_GLB),
    }
    match (r.read_joints(0), r.read_weights(0)) {
        (Some(joints), Some(weights)) => {
            set_attribute(&mut vertices, joints.into_u16(), |v, x| {
                v.joints = x;
                true
            })?;
            set_attribute(&mut vertices, weights.into_f32(), |v, x| {
                v.weights = x;
                true
            })?;
            for (i, vertex) in vertices.iter_mut().enumerate() {
                let mut absent = Influences::default();
                let extra = secondary.get_mut(i).unwrap_or(&mut absent);
                let weights = vertex.weights.iter().chain(extra.weights.iter());
                if weights.clone().any(|w| *w < 0. || !w.is_finite()) {
                    return Err(BAD_GLB);
                }
                let sum: f32 = weights.clone().map(|w| *w).sum();
                if sum <= 0. || !sum.is_finite() {
                    return Err(BAD_GLB);
                }
                vertex
                    .weights
                    .iter_mut()
                    .chain(extra.weights.iter_mut())
                    .for_each(|w| *w /= sum);
            }
            *a |= SKIN;
        }
        (None, None) if secondary.is_empty() => {}
        _ => return Err(BAD_GLB),
    }
    let indices: Vec<_> = match r.read_indices() {
        Some(indices) => indices.into_u32().collect(),
        None => (0..vertices.len() as u32).collect(),
    };
    if indices.len() % 3 != 0 || !indices.iter().all(|&i| (i as usize) < vertices.len()) {
        return Err(BAD_GLB);
    }
    Ok(Geometry {
        vertices,
        indices,
        secondary,
    })
}

fn bind_names(names: &[CString], joints: &[Joint], targets: &[&CStr]) -> Result<Vec<u32>, i32> {
    let lookup = targets
        .iter()
        .enumerate()
        .try_fold(HashMap::new(), |mut map, (i, &name)| {
            if name.is_empty() || map.insert(name, i as u32).is_some() {
                return Err(SKELETON);
            }
            Ok(map)
        })?;
    let mut used = HashSet::new();
    joints
        .iter()
        .map(|j| {
            let i = *lookup
                .get(names[j.node as usize].as_c_str())
                .ok_or(SKELETON)?;
            used.insert(i).then_some(i).ok_or(SKELETON)
        })
        .collect()
}

impl Model {
    fn import(input: &[u8], skin8: bool) -> Result<Self, i32> {
        if !input.starts_with(b"glTF")
            || input.len() < 12
            || u32::from_le_bytes(input[8..12].try_into().unwrap()) as usize != input.len()
        {
            return Err(BAD_GLB);
        }
        let gltf::Gltf {
            document: doc,
            blob,
        } = gltf::Gltf::from_slice(input).map_err(|_| BAD_GLB)?;
        let blob = blob.ok_or(BAD_GLB)?;
        if doc.nodes().len() > MAX_NODES
            || doc.meshes().len() > MAX_NODES
            || doc.skins().len() > MAX_NODES
            || doc.materials().len() > MAX_NODES
            || doc.textures().len() > MAX_NODES
        {
            return Err(LIMIT);
        }
        validate_buffers(&doc, &blob)?;
        let mut parents = vec![NONE; doc.nodes().len()];
        for node in doc.nodes() {
            for child in node.children() {
                if parents[child.index()] != NONE {
                    return Err(BAD_GLB);
                }
                parents[child.index()] = node.index() as u32;
            }
        }
        for &parent in &parents {
            let mut next = parent;
            for step in 0..=parents.len() {
                if next == NONE {
                    break;
                }
                if step == parents.len() {
                    return Err(BAD_GLB);
                }
                next = parents[next as usize];
            }
        }
        let roots: Vec<_> = doc
            .default_scene()
            .or_else(|| doc.scenes().next())
            .ok_or(BAD_GLB)?
            .nodes()
            .map(|n| n.index() as u32)
            .collect();
        if roots.is_empty() || roots.iter().any(|&root| parents[root as usize] != NONE) {
            return Err(BAD_GLB);
        }
        let names = doc
            .nodes()
            .map(|node| CString::new(node.name().unwrap_or("")).map_err(|_| BAD_GLB))
            .collect::<Result<Vec<_>, _>>()?;
        let materials = doc
            .materials()
            .map(material)
            .collect::<Result<Vec<_>, _>>()?;
        let textures = doc
            .textures()
            .map(|t| texture(t, &blob))
            .collect::<Result<Vec<_>, _>>()?;
        let mut geometry_data = Vec::new();
        let mut primitives = Vec::new();
        let mut meshes = Vec::new();
        let mut total_vertices = 0;
        let mut total_indices = 0;
        for mesh in doc.meshes() {
            let first = primitives.len();
            for p in mesh.primitives() {
                let vertex_count = p.get(&Semantic::Positions).ok_or(BAD_GLB)?.count();
                let index_count = p.indices().map_or(vertex_count, |indices| indices.count());
                if vertex_count == 0 || index_count == 0 {
                    return Err(BAD_GLB);
                }
                total_vertices += vertex_count;
                total_indices += index_count;
                if total_vertices > MAX_VERTICES || total_indices > MAX_INDICES {
                    return Err(LIMIT);
                }
                let mut attributes = 0;
                let mesh = geometry(&p, &blob, &mut attributes, skin8)?;
                let material = p.material().index();
                if let Some(m) = material {
                    if materials[m]
                        .maps
                        .iter()
                        .any(|m| m.texture != NONE && attributes & (4 << m.uv) == 0)
                    {
                        return Err(BAD_GLB);
                    }
                }
                primitives.push(Primitive {
                    vertices: mesh.vertices.as_ptr(),
                    indices: mesh.indices.as_ptr(),
                    vertex_count: mesh.vertices.len() as u32,
                    index_count: mesh.indices.len() as u32,
                    material: index(material),
                    attributes,
                });
                geometry_data.push(mesh);
            }
            meshes.push((first, primitives.len() - first));
        }
        let mut joints = Vec::new();
        let mut skins = Vec::new();
        let mut total_joints = 0;
        for skin in doc.skins() {
            let count = skin.joints().len();
            total_joints += count;
            if count == 0 || total_joints > MAX_VERTICES {
                return Err(LIMIT);
            }
            if skin.inverse_bind_matrices().is_some_and(|a| {
                a.count() != count
                    || a.dimensions() != gltf::accessor::Dimensions::Mat4
                    || a.data_type() != gltf::accessor::DataType::F32
                    || a.normalized()
            }) {
                return Err(BAD_GLB);
            }
            let matrices: Vec<_> = skin
                .reader(|_| Some(&blob))
                .read_inverse_bind_matrices()
                .map_or_else(|| vec![IDENTITY; count], |r| r.collect());
            if matrices.len() != count
                || !matrices.iter().flatten().flatten().all(|x| x.is_finite())
            {
                return Err(BAD_GLB);
            }
            let data: Vec<_> = skin
                .joints()
                .zip(matrices)
                .map(|(node, inverse_bind)| Joint {
                    node: node.index() as u32,
                    inverse_bind,
                })
                .collect();
            let mut unique = HashSet::new();
            if !data.iter().all(|j| unique.insert(j.node)) {
                return Err(BAD_GLB);
            }
            skins.push(Skin {
                joints: data.as_ptr(),
                count: count as u32,
            });
            joints.push(data);
        }
        let mut nodes = Vec::new();
        for node in doc.nodes() {
            let local = node.transform().matrix();
            if !local.iter().flatten().all(|x| x.is_finite()) {
                return Err(BAD_GLB);
            }
            let (first, count) = node.mesh().map_or((0, 0), |mesh| meshes[mesh.index()]);
            let skin = node.skin().map(|s| s.index());
            let collider = node.name().is_some_and(|s| s.starts_with("COLLIDER_"));
            if collider && (count == 0 || skin.is_some()) {
                return Err(UNSUPPORTED);
            }
            for p in first..first + count {
                let skinned = primitives[p].attributes & SKIN != 0;
                if skinned != skin.is_some() {
                    return Err(BAD_GLB);
                }
                if let Some(skin) = skin {
                    if geometry_data[p]
                        .vertices
                        .iter()
                        .map(|v| &v.joints)
                        .chain(geometry_data[p].secondary.iter().map(|v| &v.joints))
                        .flatten()
                        .any(|&i| u32::from(i) >= skins[skin].count)
                    {
                        return Err(BAD_GLB);
                    }
                }
            }
            nodes.push(Node {
                name: names[node.index()].as_ptr(),
                local,
                parent: parents[node.index()],
                first_primitive: if count != 0 { first as u32 } else { NONE },
                primitive_count: count as u32,
                skin: index(skin),
                flags: if collider { COLLIDER } else { 0 },
            });
        }
        let view = View {
            nodes: nodes.as_ptr(),
            primitives: primitives.as_ptr(),
            skins: skins.as_ptr(),
            materials: materials.as_ptr(),
            textures: textures.as_ptr(),
            roots: roots.as_ptr(),
            node_count: nodes.len() as u32,
            primitive_count: primitives.len() as u32,
            skin_count: skins.len() as u32,
            material_count: materials.len() as u32,
            texture_count: textures.len() as u32,
            root_count: roots.len() as u32,
        };
        Ok(Self {
            view,
            nodes,
            primitives,
            skins,
            materials,
            textures,
            roots,
            names,
            geometry: geometry_data,
            joints,
            blob,
        })
    }
}

unsafe extern "C" fn load_glb(input: *const c_void, length: u32, out: *mut *const View) -> i32 {
    unsafe { load(input, length, out, false) }
}

unsafe extern "C" fn load_glb_skin8(
    input: *const c_void,
    length: u32,
    out: *mut *const View,
) -> i32 {
    unsafe { load(input, length, out, true) }
}

unsafe fn load(input: *const c_void, length: u32, out: *mut *const View, skin8: bool) -> i32 {
    if out.is_null() || input.is_null() || length == 0 {
        return INVALID;
    }
    if length as usize > MAX_FILE {
        return LIMIT;
    }
    let model = match Model::import(
        unsafe { slice::from_raw_parts(input.cast(), length as usize) },
        skin8,
    ) {
        Ok(model) => model,
        Err(code) => return code,
    };
    unsafe { out.write(Box::into_raw(Box::new(model)).cast()) };
    0
}

unsafe extern "C" fn secondary_influences(view: *const View, primitive: u32) -> *const Influences {
    unsafe { view.cast::<Model>().as_ref() }
        .and_then(|m| m.geometry.get(primitive as usize))
        .filter(|mesh| !mesh.secondary.is_empty())
        .map_or(ptr::null(), |mesh| mesh.secondary.as_ptr())
}

unsafe extern "C" fn release(view: *const View) {
    if !view.is_null() {
        drop(unsafe { Box::from_raw(view.cast_mut().cast::<Model>()) });
    }
}

unsafe extern "C" fn map_skin(
    view: *const View,
    skin: u32,
    targets: *const *const c_char,
    count: u32,
    out: *mut u32,
    capacity: u32,
) -> i32 {
    let Some(model) = (unsafe { view.cast::<Model>().as_ref() }) else {
        return INVALID;
    };
    let Some(joints) = model.joints.get(skin as usize) else {
        return INVALID;
    };
    if targets.is_null()
        || out.is_null()
        || count as usize > MAX_NODES
        || capacity < joints.len() as u32
    {
        return INVALID;
    }
    let pointers = unsafe { slice::from_raw_parts(targets, count as usize) };
    if pointers.iter().any(|p| p.is_null()) {
        return INVALID;
    }
    let names: Vec<_> = pointers
        .iter()
        .map(|&name| unsafe { CStr::from_ptr(name) })
        .collect();
    match bind_names(&model.names, joints, &names) {
        Ok(map) => {
            unsafe { ptr::copy_nonoverlapping(map.as_ptr(), out, map.len()) };
            0
        }
        Err(code) => code,
    }
}

fn pose_joint(
    model_to_mesh: &Matrix,
    posed_joint: &Matrix,
    inverse_bind: &Matrix,
) -> Option<Matrix> {
    let matrix = multiply(&multiply(model_to_mesh, posed_joint), inverse_bind);
    matrix
        .iter()
        .flatten()
        .all(|x| x.is_finite())
        .then_some(matrix)
}

fn multiply(a: &Matrix, b: &Matrix) -> Matrix {
    std::array::from_fn(|column| {
        std::array::from_fn(|row| (0..4).map(|k| a[k][row] * b[column][k]).sum())
    })
}

#[repr(C)]
pub(crate) struct ColliderTriangle {
    pub(crate) indices: [u32; 3],
    pub(crate) extrema: u32,
}

#[repr(C)]
pub(crate) struct ColliderView {
    pub(crate) vertices: *const [f32; 3],
    pub(crate) triangles: *const ColliderTriangle,
    pub(crate) vertex_count: u32,
    pub(crate) triangle_count: u32,
    pub(crate) min: [f32; 3],
    pub(crate) max: [f32; 3],
}

#[repr(C)]
struct Collider {
    view: ColliderView,
    vertices: Vec<[f32; 3]>,
    triangles: Vec<ColliderTriangle>,
}

impl Collider {
    fn cook(model: &Model, index: usize, basis: &Matrix) -> Result<Self, i32> {
        let node = model.nodes.get(index).ok_or(INVALID)?;
        if node.flags & COLLIDER == 0 {
            return Err(INVALID);
        }
        let mut transform = node.local;
        let mut parent = node.parent;
        while parent != NONE {
            let node = &model.nodes[parent as usize];
            transform = multiply(&node.local, &transform);
            parent = node.parent;
        }
        transform = multiply(basis, &transform);
        if !transform.iter().flatten().all(|v| v.is_finite())
            || transform.map(|column| column[3]) != [0., 0., 0., 1.]
        {
            return Err(INVALID);
        }
        let [a, b, c, _] = transform.map(|axis| axis.map(f64::from));
        let determinant = a[0] * (b[1] * c[2] - b[2] * c[1]) - a[1] * (b[0] * c[2] - b[2] * c[0])
            + a[2] * (b[0] * c[1] - b[1] * c[0]);
        if determinant == 0. {
            return Err(INVALID);
        }
        let start = node.first_primitive as usize;
        let mut vertices = Vec::new();
        let mut triangles = Vec::new();
        let mut min = [f32::INFINITY; 3];
        let mut max = [f32::NEG_INFINITY; 3];
        for geometry in &model.geometry[start..start + node.primitive_count as usize] {
            let base = vertices.len() as u32;
            for vertex in &geometry.vertices {
                let position = std::array::from_fn(|axis| {
                    let [x, y, z] = vertex.position;
                    transform[0][axis] * x
                        + transform[1][axis] * y
                        + transform[2][axis] * z
                        + transform[3][axis]
                });
                if !position.iter().all(|v| v.is_finite()) {
                    return Err(INVALID);
                }
                vertices.push(position);
            }
            for index in geometry.indices.chunks_exact(3) {
                let mut indices = [index[0] + base, index[1] + base, index[2] + base];
                if determinant < 0. {
                    indices.swap(1, 2);
                }
                let corners = indices.map(|i| vertices[i as usize]);
                let [a, b, c] = corners.map(|point| point.map(f64::from));
                let ab: [f64; 3] = std::array::from_fn(|axis| b[axis] - a[axis]);
                let ac: [f64; 3] = std::array::from_fn(|axis| c[axis] - a[axis]);
                if (0..3).all(|axis| {
                    let u = (axis + 1) % 3;
                    let v = (axis + 2) % 3;
                    ab[u] * ac[v] == ab[v] * ac[u]
                }) {
                    return Err(INVALID);
                }
                let mut extrema = 0;
                for axis in 0..3 {
                    let (mut lo, mut hi) = (0, 0);
                    for i in 1..3 {
                        if corners[i][axis] < corners[lo][axis] {
                            lo = i;
                        }
                        if corners[i][axis] > corners[hi][axis] {
                            hi = i;
                        }
                    }
                    min[axis] = min[axis].min(corners[lo][axis]);
                    max[axis] = max[axis].max(corners[hi][axis]);
                    extrema |= (lo as u32) << (axis * 2);
                    extrema |= (hi as u32) << ((axis + 3) * 2);
                }
                triangles.push(ColliderTriangle { indices, extrema });
            }
        }
        if triangles.is_empty() {
            return Err(INVALID);
        }
        let view = ColliderView {
            vertices: vertices.as_ptr(),
            triangles: triangles.as_ptr(),
            vertex_count: vertices.len() as u32,
            triangle_count: triangles.len() as u32,
            min,
            max,
        };
        Ok(Self {
            view,
            vertices,
            triangles,
        })
    }
}

unsafe extern "C" fn cook_collider(
    view: *const View,
    index: u32,
    basis: *const Matrix,
    out: *mut *const ColliderView,
) -> i32 {
    let Some(model) = (unsafe { view.cast::<Model>().as_ref() }) else {
        return INVALID;
    };
    if out.is_null() {
        return INVALID;
    }
    let basis = unsafe { basis.as_ref() }.unwrap_or(&IDENTITY);
    match Collider::cook(model, index as usize, basis) {
        Ok(mesh) => {
            unsafe { out.write(Box::into_raw(Box::new(mesh)).cast()) };
            0
        }
        Err(code) => code,
    }
}

unsafe extern "C" fn release_collider(view: *const ColliderView) {
    if !view.is_null() {
        drop(unsafe { Box::from_raw(view.cast_mut().cast::<Collider>()) });
    }
}

unsafe extern "C" fn skin_palette(
    view: *const View,
    skin: u32,
    mapping: *const u32,
    mapping_count: u32,
    target: *const Matrix,
    target_count: u32,
    model_to_mesh: *const Matrix,
    output: *mut Matrix,
    output_count: u32,
) -> i32 {
    let Some(model) = (unsafe { view.cast::<Model>().as_ref() }) else {
        return INVALID;
    };
    let Some(joints) = model.joints.get(skin as usize) else {
        return INVALID;
    };
    if mapping.is_null()
        || target.is_null()
        || model_to_mesh.is_null()
        || output.is_null()
        || mapping_count as usize != joints.len()
        || (output_count as usize) < joints.len()
        || target_count as usize > MAX_NODES
    {
        return INVALID;
    }
    let mapping = unsafe { slice::from_raw_parts(mapping, joints.len()) };
    let targets = unsafe { slice::from_raw_parts(target, target_count as usize) };
    let transform = unsafe { &*model_to_mesh };
    let palette = joints
        .iter()
        .zip(mapping)
        .map(|(joint, &index)| {
            let bone = targets.get(index as usize).ok_or(SKELETON)?;
            pose_joint(transform, bone, &joint.inverse_bind).ok_or(INVALID)
        })
        .collect::<Result<Vec<_>, _>>();
    match palette {
        Ok(palette) => {
            unsafe { ptr::copy_nonoverlapping(palette.as_ptr(), output, palette.len()) };
            0
        }
        Err(code) => code,
    }
}

#[cfg(feature = "compat-api")]
pub(super) fn test_import() -> bool {
    let mut blob = Vec::new();
    for value in [0_f32, 0., 0., 1., 0., 0., 0., 1., 0.] {
        blob.extend(value.to_le_bytes());
    }
    blob.extend([0, 1, 0, 0].repeat(3));
    for value in [0.25_f32, 0.75, 0., 0.].repeat(3) {
        blob.extend(value.to_le_bytes());
    }
    for value in [0_f32, 0., 1., 0., 0., 1.] {
        blob.extend(value.to_le_bytes());
    }
    blob.extend([0, 0, 1, 0, 2, 0, 0, 0]);
    let mut inverse = IDENTITY;
    inverse[3][0] = -2.;
    for value in [IDENTITY, inverse].into_iter().flatten().flatten() {
        blob.extend(value.to_le_bytes());
    }
    // A 1x1 RGBA image with one opaque pixel.
    blob.extend([
        0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0, 0, 0, 0x0d, 0x49, 0x48, 0x44, 0x52, 0,
        0, 0, 1, 0, 0, 0, 1, 8, 6, 0, 0, 0, 0x1f, 0x15, 0xc4, 0x89, 0, 0, 0, 0x0d, 0x49, 0x44,
        0x41, 0x54, 0x78, 0x9c, 0x63, 0xf8, 0xaf, 0xd0, 0xf0, 0x1f, 0, 6, 0x60, 2, 0x9f, 0x95,
        0xbc, 0xdb, 0xc7, 0, 0, 0, 0, 0x49, 0x45, 0x4e, 0x44, 0xae, 0x42, 0x60, 0x82,
    ]);
    blob.resize(blob.len().next_multiple_of(4), 0);

    let source = r#"{
      "asset":{"version":"2.0"},
      "buffers":[{"byteLength":326}],
      "bufferViews":[
        {"buffer":0,"byteOffset":0,"byteLength":36},
        {"buffer":0,"byteOffset":36,"byteLength":12},
        {"buffer":0,"byteOffset":48,"byteLength":48},
        {"buffer":0,"byteOffset":96,"byteLength":24},
        {"buffer":0,"byteOffset":120,"byteLength":6},
        {"buffer":0,"byteOffset":128,"byteLength":128},
        {"buffer":0,"byteOffset":256,"byteLength":70}
      ],
      "accessors":[
        {"bufferView":0,"componentType":5126,"count":3,"type":"VEC3","min":[0,0,0],"max":[1,1,0]},
        {"bufferView":1,"componentType":5121,"count":3,"type":"VEC4"},
        {"bufferView":2,"componentType":5126,"count":3,"type":"VEC4"},
        {"bufferView":3,"componentType":5126,"count":3,"type":"VEC2"},
        {"bufferView":4,"componentType":5123,"count":3,"type":"SCALAR"},
        {"bufferView":5,"componentType":5126,"count":2,"type":"MAT4"}
      ],
      "images":[{"bufferView":6,"mimeType":"image/png"}],
      "textures":[{"source":0}],
      "materials":[{"alphaMode":"MASK","pbrMetallicRoughness":{"baseColorTexture":{"index":0}}}],
      "meshes":[
        {"primitives":[{"attributes":{"POSITION":0,"JOINTS_0":1,"WEIGHTS_0":2,"TEXCOORD_0":3},"indices":4,"material":0}]},
        {"primitives":[{"attributes":{"POSITION":0},"indices":4}]}
      ],
      "skins":[{"joints":[1,2],"inverseBindMatrices":5}],
      "nodes":[
        {"name":"Custom","mesh":0,"skin":0},
        {"name":"Hip","translation":[2,0,0],"children":[2,3]},
        {"name":"Hand","translation":[2,0,0]},
        {"name":"COLLIDER_Hull","mesh":1}
      ],
      "scenes":[{"nodes":[0,1]}],"scene":0
    }"#;
    let pack = |source: &str| {
        let mut json = source.as_bytes().to_vec();
        json.resize(json.len().next_multiple_of(4), b' ');
        let mut input = b"glTF".to_vec();
        input.extend(2_u32.to_le_bytes());
        input.extend(((28 + json.len() + blob.len()) as u32).to_le_bytes());
        input.extend((json.len() as u32).to_le_bytes());
        input.extend(b"JSON");
        input.extend(json);
        input.extend((blob.len() as u32).to_le_bytes());
        input.extend(b"BIN\0");
        input.extend(&blob);
        input
    };
    let input = pack(source);
    let mut output = ptr::null();
    let code = unsafe { (API.load_glb)(input.as_ptr().cast(), input.len() as u32, &mut output) };
    if code != 0 {
        return false;
    }
    drop(input);
    let model = unsafe { &*output.cast::<Model>() };
    let mut map = [NONE; 2];
    let target = [c"Hand".as_ptr(), c"Hip".as_ptr()];
    let valid = unsafe { (API.map_skin)(output, 0, target.as_ptr(), 2, map.as_mut_ptr(), 2) } == 0;
    let missing =
        unsafe { (API.map_skin)(output, 0, target.as_ptr(), 1, map.as_mut_ptr(), 2) } == SKELETON;
    let mut hand = IDENTITY;
    hand[3][0] = 5.;
    let pose = [hand, IDENTITY];
    let mut palette = [IDENTITY; 2];
    let posed = unsafe {
        (API.skin_palette)(
            output,
            0,
            map.as_ptr(),
            2,
            pose.as_ptr(),
            2,
            &IDENTITY,
            palette.as_mut_ptr(),
            2,
        )
    } == 0;
    let mut basis = IDENTITY;
    basis[0][0] = -1.;
    let mut collider = ptr::null();
    let cooked = unsafe { (API.cook_collider)(output, 3, &basis, &mut collider) } == 0;
    let mut invalid_output = collider;
    let mut singular = IDENTITY;
    singular[0][0] = 0.;
    let rejected = unsafe {
        (API.cook_collider)(output, 0, &basis, &mut invalid_output) == INVALID
            && (API.cook_collider)(output, 3, &singular, &mut invalid_output) == INVALID
            && invalid_output == collider
    };
    let verified = valid
        && rejected
        && missing
        && posed
        && palette[1][3][0] == 3.
        && map == [1, 0]
        && model.view.root_count == 2
        && model.nodes[2].parent == 1
        && model.nodes[3].flags == COLLIDER
        && model.primitives[1].attributes & SKIN == 0
        && model.joints[0][1].inverse_bind[3][0] == -2.
        && model.geometry[0].vertices[0].weights == [0.25, 0.75, 0., 0.]
        && model.geometry[0].indices == [0, 1, 2]
        && model.materials[0].alpha_mode == 1
        && model.materials[0].maps[0].texture == 0
        && model.textures[0].format == 1
        && model.textures[0].length == 70;
    unsafe { (API.release)(output) };
    let collider_ok = cooked
        && unsafe {
            let mesh = &*collider;
            mesh.vertex_count == 3
                && mesh.triangle_count == 1
                && mesh.min == [-3., 0., 0.]
                && mesh.max == [-2., 1., 0.]
                && (*mesh.triangles).indices == [0, 2, 1]
                && (*mesh.triangles).extrema == 258
        };
    unsafe { (API.release_collider)(collider) };
    let verified = verified && collider_ok;
    let invalid = pack(&source.replace("\"componentType\":5123", "\"componentType\":5126"));
    let unsupported = pack(&source.replace("\"name\":\"Custom\"", "\"name\":\"COLLIDER_Bad\""));
    let eight = pack(&source.replace(
        "\"WEIGHTS_0\":2",
        "\"WEIGHTS_0\":2,\"JOINTS_1\":1,\"WEIGHTS_1\":2",
    ));
    let mut extended = ptr::null();
    let loaded =
        unsafe { (API.load_glb_skin8)(eight.as_ptr().cast(), eight.len() as u32, &mut extended) }
            == 0;
    let second_set = if loaded {
        let extra = unsafe { (API.secondary_influences)(extended, 0) };
        let model = unsafe { &*extended.cast::<Model>() };
        let primary = model.geometry[0].vertices[0].weights;
        let valid = !extra.is_null()
            && unsafe { (*extra).weights } == [0.125, 0.375, 0., 0.]
            && primary == [0.125, 0.375, 0., 0.]
            && unsafe { (API.secondary_influences)(extended, 1) }.is_null();
        unsafe { (API.release)(extended) };
        valid
    } else {
        false
    };
    verified
        && Model::import(&eight, true).is_ok_and(|model| player_replacement::test_deform(&model))
        && second_set
        && matches!(Model::import(&eight, false), Err(UNSUPPORTED))
        && matches!(Model::import(&invalid, true), Err(BAD_GLB))
        && matches!(Model::import(&unsupported, true), Err(UNSUPPORTED))
}

use super::{
    Collider, IDENTITY, INVALID, LIMIT, MAX_FILE, Model, UNSUPPORTED,
    player_replacement::Replacement,
};
use crate::{environment_collision::Cooked, environment_spawn, game};
use std::sync::{Arc, Mutex};

#[repr(C)]
pub(crate) struct Registration {
    carrier_key: u64,
    glb: *const u8,
    length: u32,
    collider_node: u32,
}

struct Asset {
    key: u64,
    carrier_key: u64,
    collider: Arc<Cooked>,
    render: Replacement,
}

static ASSETS: Mutex<Vec<Asset>> = Mutex::new(Vec::new());

pub(crate) unsafe extern "C" fn register(request: *const Registration, out: *mut u64) -> i32 {
    if !game::in_ready() || out.is_null() {
        return INVALID;
    }
    unsafe { out.write(0) };
    if !crate::d3d_events::scene_supported() {
        return UNSUPPORTED;
    }
    let Some(request) = (unsafe { request.as_ref() }) else {
        return INVALID;
    };
    if request.carrier_key == 0 || request.glb.is_null() || request.length == 0 {
        return INVALID;
    }
    if request.length as usize > MAX_FILE {
        return LIMIT;
    }
    let bytes = unsafe { std::slice::from_raw_parts(request.glb, request.length as usize) };
    let key = request
        .carrier_key
        .to_le_bytes()
        .into_iter()
        .chain(request.collider_node.to_le_bytes())
        .chain(bytes.iter().copied())
        .fold(0xcbf29ce484222325_u64, |hash, byte| {
            (hash ^ u64::from(byte)).wrapping_mul(0x100000001b3)
        })
        .max(1);
    let mut assets = ASSETS.lock().unwrap();
    let slot = assets.partition_point(|asset| asset.key < key);
    if assets.get(slot).is_some_and(|asset| asset.key == key) {
        unsafe { out.write(key) };
        return 0;
    }
    if assets.len() >= 16 {
        return LIMIT;
    }
    let prepared = Model::import(bytes, true).and_then(|model| {
        let render = Replacement::new(&model, 0, &[])?;
        let cooked = Collider::cook(&model, request.collider_node as usize, &IDENTITY)?;
        let collider = unsafe { Cooked::new(&cooked.view) }.ok_or(LIMIT)?;
        Ok(Asset {
            key,
            carrier_key: request.carrier_key,
            collider: Arc::new(collider),
            render,
        })
    });
    match prepared {
        Ok(asset) => {
            assets.insert(slot, asset);
            unsafe { out.write(key) };
            0
        }
        Err(code) => code,
    }
}

pub(crate) fn asset(key: u64) -> Option<(u64, Arc<Cooked>)> {
    ASSETS
        .lock()
        .unwrap()
        .iter()
        .find(|asset| asset.key == key)
        .map(|asset| (asset.carrier_key, Arc::clone(&asset.collider)))
}

pub(crate) fn keys() -> Vec<u64> {
    ASSETS
        .lock()
        .unwrap()
        .iter()
        .map(|asset| asset.key)
        .collect()
}

pub(crate) fn active() -> bool {
    !ASSETS.lock().unwrap().is_empty()
}

pub(crate) fn reset_device() {
    for asset in ASSETS.lock().unwrap().iter_mut() {
        asset.render.reset_textures();
    }
}

pub(crate) fn draw(device: usize, camera: &[f32; 16]) {
    if !active() {
        return;
    }
    let instances = environment_spawn::glb_transforms();
    let camera = std::array::from_fn(|i| std::array::from_fn(|j| camera[i * 4 + j]));
    let mut assets = ASSETS.lock().unwrap();
    for (key, matrix) in instances {
        if let Some(asset) = assets.iter_mut().find(|asset| asset.key == key) {
            asset.render.place(matrix);
            asset.render.render(device, &camera);
        }
    }
}

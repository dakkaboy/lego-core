use std::sync::atomic::{AtomicUsize, Ordering};
use std::{cell::Cell, ffi::c_void, mem, ptr};

use crate::events::{self, Message};

const VERTEX_SHADER: u32 = 1;
const PIXEL_SHADER: u32 = 2;
pub(crate) const NATIVE_SHADER_EVENT: u32 = 262144;

type CreateShader = unsafe extern "system" fn(usize, *const u32, *mut usize) -> i32;
static ORIGINAL_VERTEX: AtomicUsize = AtomicUsize::new(0);
static ORIGINAL_PIXEL: AtomicUsize = AtomicUsize::new(0);

thread_local! {
    static SCENE_DEVICE: Cell<usize> = const { Cell::new(0) };
}

pub(crate) fn scene_scope(device: usize, draw: impl FnOnce()) {
    let previous = SCENE_DEVICE.replace(device);
    draw();
    SCENE_DEVICE.set(previous);
}

type Draw = unsafe extern "C" fn(usize, *mut c_void) -> i32;

#[repr(C)]
pub(crate) struct Api {
    version: u32,
    size: u32,
    create_shader: unsafe extern "C" fn(usize, u32, *const u32, u32, *mut usize) -> i32,
    with_shaders: unsafe extern "C" fn(usize, usize, usize, Option<Draw>, *mut c_void) -> i32,
    release_shader: unsafe extern "C" fn(usize),
}

pub(crate) static API: Api = Api {
    version: 1,
    size: size_of::<Api>() as u32,
    create_shader,
    with_shaders,
    release_shader: release,
};

pub(crate) unsafe fn method<F: Copy>(object: usize, index: usize) -> F {
    let vtable = unsafe { *(object as *const *const usize) };
    let address = unsafe { *vtable.add(index) };
    unsafe { mem::transmute_copy(&address) }
}

#[repr(C)]
struct NativeShader {
    fingerprint: u64,
    stage: u32,
    original: *const u32,
    original_words: u32,
    replacement: *const u32,
    replacement_words: u32,
}

pub(crate) unsafe fn watch_native_shaders(device: usize) {
    if events::lego_core_events_wants(NATIVE_SHADER_EVENT) == 0 {
        return;
    }
    unsafe {
        crate::d3d_events::install(
            device,
            91,
            native_vertex as *const () as usize,
            &ORIGINAL_VERTEX,
        );
        crate::d3d_events::install(
            device,
            106,
            native_pixel as *const () as usize,
            &ORIGINAL_PIXEL,
        );
    }
}

unsafe extern "system" fn native_vertex(
    device: usize,
    code: *const u32,
    output: *mut usize,
) -> i32 {
    let native: CreateShader = unsafe { mem::transmute(ORIGINAL_VERTEX.load(Ordering::Acquire)) };
    unsafe { replace_native_shader(native, VERTEX_SHADER, device, code, output) }
}

unsafe extern "system" fn native_pixel(device: usize, code: *const u32, output: *mut usize) -> i32 {
    let native: CreateShader = unsafe { mem::transmute(ORIGINAL_PIXEL.load(Ordering::Acquire)) };
    unsafe { replace_native_shader(native, PIXEL_SHADER, device, code, output) }
}

unsafe fn replace_native_shader(
    native: CreateShader,
    stage: u32,
    device: usize,
    code: *const u32,
    output: *mut usize,
) -> i32 {
    let result = unsafe { native(device, code, output) };
    if result < 0 || output.is_null() || unsafe { *output } == 0 {
        return result;
    }
    let original = unsafe { *output };
    let get: unsafe extern "system" fn(usize, *mut c_void, *mut u32) -> i32 =
        unsafe { method(original, 4) };
    let mut bytes = 0;
    if unsafe { get(original, ptr::null_mut(), &mut bytes) } < 0
        || !(8..=262144).contains(&bytes)
        || bytes % 4 != 0
    {
        return result;
    }
    let mut original_code = vec![0u32; bytes as usize / 4];
    if unsafe { get(original, original_code.as_mut_ptr().cast(), &mut bytes) } < 0
        || bytes as usize != original_code.len() * 4
        || !shader_tokens(&original_code, stage)
    {
        return result;
    }
    let fingerprint = original_code
        .iter()
        .flat_map(|word| word.to_le_bytes())
        .fold(0xcbf29ce484222325_u64, |hash, byte| {
            (hash ^ u64::from(byte)).wrapping_mul(0x100000001b3)
        });
    let mut shader = NativeShader {
        fingerprint,
        stage,
        original: original_code.as_ptr(),
        original_words: original_code.len() as u32,
        replacement: ptr::null(),
        replacement_words: 0,
    };
    let message = Message {
        topic: c"clonewars.shader.create".as_ptr(),
        bytes: (&mut shader as *mut NativeShader).cast(),
        size: size_of::<NativeShader>() as u32,
    };
    if unsafe { events::lego_core_events_emit(NATIVE_SHADER_EVENT, device, &message) } == 0
        || !(2..=65536).contains(&shader.replacement_words)
        || !shader.replacement.is_aligned()
        || !crate::game_memory::accessible(
            shader.replacement as usize,
            shader.replacement_words as usize * 4,
            false,
        )
    {
        return result;
    }
    let replacement = unsafe {
        std::slice::from_raw_parts(shader.replacement, shader.replacement_words as usize)
    }
    .to_vec();
    if !shader_tokens(&replacement, stage) || replacement[0] != original_code[0] {
        return result;
    }
    let mut created = 0;
    if unsafe { native(device, replacement.as_ptr(), &mut created) } >= 0 && created != 0 {
        unsafe {
            output.write(created);
            release(original)
        };
    }
    result
}

pub(crate) struct StateBlock(usize);

impl StateBlock {
    pub(crate) unsafe fn capture(device: usize) -> Option<Self> {
        let create: unsafe extern "system" fn(usize, u32, *mut usize) -> i32 =
            unsafe { method(device, 59) };
        let mut block = 0;
        (unsafe { create(device, 1, &mut block) } >= 0 && block != 0).then_some(Self(block))
    }

    pub(crate) unsafe fn restore(self) -> bool {
        let apply: unsafe extern "system" fn(usize) -> i32 = unsafe { method(self.0, 5) };
        let result = unsafe { apply(self.0) };
        unsafe { release(self.0) };
        result >= 0
    }
}

unsafe extern "C" fn release(object: usize) {
    if object != 0 {
        let release: unsafe extern "system" fn(usize) -> u32 = unsafe { method(object, 2) };
        unsafe { release(object) };
    }
}

fn shader_tokens(tokens: &[u32], kind: u32) -> bool {
    let version = match kind {
        VERTEX_SHADER => 0xfffe0000,
        PIXEL_SHADER => 0xffff0000,
        _ => return false,
    };
    if !matches!(tokens.first(), Some(value) if *value == version | 0x0200 || *value == version | 0x0300)
    {
        return false;
    }
    let mut at = 1;
    while let Some(&token) = tokens.get(at) {
        let opcode = token & 0xffff;
        if opcode == 0xffff {
            return token == 0xffff && at == tokens.len() - 1;
        }
        let length = if opcode == 0xfffe {
            (token >> 16) & 0x7fff
        } else {
            (token >> 24) & 0xf
        };
        at += 1 + length as usize;
    }
    false
}

unsafe extern "C" fn create_shader(
    device: usize,
    kind: u32,
    bytecode: *const u32,
    words: u32,
    out: *mut usize,
) -> i32 {
    if out.is_null() {
        return 0;
    }
    unsafe { out.write(0) };
    if device == 0
        || device != SCENE_DEVICE.get()
        || bytecode.is_null()
        || !(2..=65536).contains(&words)
    {
        return 0;
    }
    if !shader_tokens(
        unsafe { std::slice::from_raw_parts(bytecode, words as usize) },
        kind,
    ) {
        return 0;
    }
    let (entry, original) = if kind == VERTEX_SHADER {
        (91, &ORIGINAL_VERTEX)
    } else {
        (106, &ORIGINAL_PIXEL)
    };
    let address = original.load(Ordering::Acquire);
    let create: CreateShader = if address == 0 {
        unsafe { method(device, entry) }
    } else {
        unsafe { mem::transmute(address) }
    };
    let mut shader = 0;
    if unsafe { create(device, bytecode, &mut shader) } < 0 || shader == 0 {
        return 0;
    }
    unsafe { out.write(shader) };
    1
}

unsafe extern "C" fn with_shaders(
    device: usize,
    vertex: usize,
    pixel: usize,
    draw: Option<Draw>,
    context: *mut c_void,
) -> i32 {
    if device == 0 || device != SCENE_DEVICE.get() {
        return 0;
    }
    let Some(draw) = draw else {
        return 0;
    };
    let Some(block) = (unsafe { StateBlock::capture(device) }) else {
        return 0;
    };
    let set_vertex: unsafe extern "system" fn(usize, usize) -> i32 = unsafe { method(device, 92) };
    let set_pixel: unsafe extern "system" fn(usize, usize) -> i32 = unsafe { method(device, 107) };
    let result = unsafe {
        if set_vertex(device, vertex) >= 0 && set_pixel(device, pixel) >= 0 {
            draw(device, context) != 0
        } else {
            false
        }
    };
    i32::from(unsafe { block.restore() } && result)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn checks_shader_boundaries_and_stage() {
        let pixel = [0xffff0200, 0x02000001, 0x800f0800, 0xa0e40000, 0xffff];
        assert!(shader_tokens(&pixel, PIXEL_SHADER));
        assert!(!shader_tokens(&pixel, VERTEX_SHADER));
        assert!(!shader_tokens(&pixel[..4], PIXEL_SHADER));
        assert!(!shader_tokens(
            &[0xffff0200, 0x0001fffe, 0xffff],
            PIXEL_SHADER
        ));
    }
}

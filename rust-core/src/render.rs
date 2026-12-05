use std::{cell::Cell, ffi::c_void, mem};

const VERTEX_SHADER: u32 = 1;
const PIXEL_SHADER: u32 = 2;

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
    let create: unsafe extern "system" fn(usize, *const u32, *mut usize) -> i32 =
        unsafe { method(device, if kind == VERTEX_SHADER { 91 } else { 106 }) };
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

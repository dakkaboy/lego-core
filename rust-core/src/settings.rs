use crate::loader::wide;
use std::mem::size_of;

const CURRENT_USER: isize = -2_147_483_647;
const DWORD_ONLY: u32 = 0x10;

#[link(name = "advapi32")]
unsafe extern "system" {
    fn RegGetValueW(
        key: isize,
        subkey: *const u16,
        name: *const u16,
        flags: u32,
        value_type: *mut u32,
        value: *mut u32,
        size: *mut u32,
    ) -> i32;
}

pub(crate) fn get(section: &str, name: &str, default: i32) -> i32 {
    let path = wide(format!(r"Software\LEGO Core\Star Wars III\{section}"));
    let name = wide(name);
    let mut value = 0;
    let mut size = size_of::<u32>() as u32;
    let status = unsafe {
        RegGetValueW(
            CURRENT_USER,
            path.as_ptr(),
            name.as_ptr(),
            DWORD_ONLY,
            std::ptr::null_mut(),
            &mut value,
            &mut size,
        )
    };
    if status == 0 { value as i32 } else { default }
}

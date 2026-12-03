use std::mem::{MaybeUninit, size_of};
use std::ptr;

#[repr(C)]
struct MemoryInfo {
    base: usize,
    allocation_base: usize,
    allocation_protection: u32,
    region_size: usize,
    state: u32,
    protection: u32,
    kind: u32,
}
const _: () = assert!(size_of::<MemoryInfo>() == 28);

#[link(name = "kernel32")]
unsafe extern "system" {
    fn VirtualQuery(address: usize, info: *mut MemoryInfo, length: usize) -> usize;
    pub(crate) fn VirtualProtect(
        address: usize,
        bytes: usize,
        protection: u32,
        previous: *mut u32,
    ) -> i32;
    fn GetCurrentProcess() -> usize;
    fn FlushInstructionCache(process: usize, address: usize, bytes: usize) -> i32;
}

pub(crate) const PAGE_READWRITE: u32 = 0x04;
pub(crate) const PAGE_EXECUTE_READWRITE: u32 = 0x40;

// Production requires the original executable image base. The console fixture
// maps synthetic game memory without occupying that process's OS-managed pages.
#[cfg(feature = "compat-api")]
pub(crate) static FIXTURE_OFFSET: std::sync::atomic::AtomicUsize =
    std::sync::atomic::AtomicUsize::new(0);

#[inline]
pub(crate) fn game_address(address: usize) -> usize {
    #[cfg(feature = "compat-api")]
    let address = address.wrapping_add(FIXTURE_OFFSET.load(std::sync::atomic::Ordering::Relaxed));
    address
}

pub(crate) fn accessible(address: usize, length: usize, write: bool) -> bool {
    let Some(end) = address.checked_add(length) else {
        return false;
    };
    if address == 0 {
        return false;
    }
    let mut cursor = address;
    let permitted = if write { 0xcc } else { 0xee };
    while cursor < end {
        let mut info = MaybeUninit::uninit();
        if unsafe { VirtualQuery(cursor, info.as_mut_ptr(), size_of::<MemoryInfo>()) }
            != size_of::<MemoryInfo>()
        {
            return false;
        }
        let info = unsafe { info.assume_init() };
        if info.state != 0x1000
            || info.protection & 0x101 != 0
            || info.protection & permitted == 0
            || cursor < info.base
            || cursor - info.base >= info.region_size
        {
            return false;
        }
        cursor += (end - cursor).min(info.region_size - (cursor - info.base));
    }
    true
}

#[repr(C, packed)]
struct Unaligned<T>(T);

/// A verified game address holding the Win32 representation of T.
pub(crate) unsafe fn load<T: Copy>(address: usize) -> T {
    unsafe { ptr::read_volatile(address as *const Unaligned<T>).0 }
}

/// A verified, writable game address holding the Win32 representation of T.
pub(crate) unsafe fn store<T: Copy>(address: usize, value: T) {
    unsafe { ptr::write_volatile(address as *mut Unaligned<T>, Unaligned(value)) };
}

pub(crate) fn flush(address: usize, bytes: usize) -> bool {
    unsafe { FlushInstructionCache(GetCurrentProcess(), address, bytes) != 0 }
}

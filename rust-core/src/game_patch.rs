use crate::game_memory::{self as memory, PAGE_EXECUTE_READWRITE, VirtualProtect};
use std::ptr;

pub(crate) struct Patch<const N: usize> {
    pub address: usize,
    pub expected: [u8; N],
    pub replacement: [u8; N],
}

impl Patch<5> {
    pub(crate) fn game_branch(address: usize, previous: usize, target: usize, opcode: u8) -> Self {
        Self::branch(
            memory::game_address(address),
            memory::game_address(previous),
            target,
            opcode,
        )
    }

    pub(crate) fn branch(address: usize, previous: usize, target: usize, opcode: u8) -> Self {
        let instruction = |destination: usize| {
            let displacement =
                (destination.wrapping_sub(address.wrapping_add(5)) as u32).to_le_bytes();
            [
                opcode,
                displacement[0],
                displacement[1],
                displacement[2],
                displacement[3],
            ]
        };
        Self {
            address,
            expected: instruction(previous),
            replacement: instruction(target),
        }
    }
}

/// Matches all original bytes before writing, and unwinds overlapping page protections
/// in reverse order. Call during installation on the game's main thread.
pub(crate) fn apply<const N: usize>(patches: &[Patch<N>]) -> bool {
    if patches.is_empty()
        || N == 0
        || !patches.iter().all(|patch| {
            memory::accessible(patch.address, N, false)
                && unsafe { *(patch.address as *const [u8; N]) == patch.expected }
        })
    {
        return false;
    }

    let mut protections = Vec::with_capacity(patches.len());
    for patch in patches {
        let mut previous = 0;
        if unsafe { VirtualProtect(patch.address, N, PAGE_EXECUTE_READWRITE, &mut previous) } == 0 {
            break;
        }
        protections.push(previous);
    }
    let mut success = protections.len() == patches.len();
    if success {
        for patch in patches {
            unsafe {
                ptr::copy_nonoverlapping(patch.replacement.as_ptr(), patch.address as *mut u8, N)
            };
            success &= memory::flush(patch.address, N);
        }
        if !success {
            for patch in patches {
                unsafe {
                    ptr::copy_nonoverlapping(patch.expected.as_ptr(), patch.address as *mut u8, N)
                };
                memory::flush(patch.address, N);
            }
        }
    }

    for (patch, previous) in patches.iter().zip(protections).rev() {
        let mut ignored = 0;
        success &= unsafe { VirtualProtect(patch.address, N, previous, &mut ignored) } != 0;
    }
    success
}

/// Attach at a complete native prologue without relative instructions.
/// The gateway and saved entry point live for the lifetime of the process.
pub(crate) fn entry_hook<const N: usize>(
    address: usize,
    expected: [u8; N],
    hook: usize,
    original: &std::sync::atomic::AtomicUsize,
) -> bool {
    use std::sync::atomic::Ordering;
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn VirtualAlloc(address: usize, length: usize, kind: u32, protection: u32) -> usize;
        fn VirtualFree(address: usize, length: usize, kind: u32) -> i32;
    }

    let address = memory::game_address(address);
    if N < 5
        || original.load(Ordering::Acquire) != 0
        || !memory::accessible(address, N, false)
        || unsafe { memory::load::<[u8; N]>(address) } != expected
    {
        return false;
    }
    let gateway = unsafe { VirtualAlloc(0, N + 5, 0x3000, memory::PAGE_READWRITE) };
    if gateway == 0 {
        return false;
    }
    let back = Patch::branch(gateway + N, 0, address + N, 0xe9).replacement;
    unsafe {
        memory::store(gateway, expected);
        memory::store(gateway + N, back);
    }
    let mut previous = 0;
    if unsafe { VirtualProtect(gateway, N + 5, 0x20, &mut previous) } == 0
        || !memory::flush(gateway, N + 5)
    {
        unsafe { VirtualFree(gateway, 0, 0x8000) };
        return false;
    }

    let mut replacement = [0x90; N];
    replacement[..5].copy_from_slice(&Patch::branch(address, 0, hook, 0xe9).replacement);
    original.store(gateway, Ordering::Release);
    if apply(&[Patch {
        address,
        expected,
        replacement,
    }]) {
        return true;
    }
    // A protection-restore error can leave the actual jump installed.
    if unsafe { memory::load::<[u8; N]>(address) } == replacement {
        return true;
    }
    original.store(0, Ordering::Release);
    unsafe { VirtualFree(gateway, 0, 0x8000) };
    false
}

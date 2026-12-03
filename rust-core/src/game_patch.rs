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

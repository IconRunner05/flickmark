//! Whether the allocator's wipe survives the release build: the field test is built with
//! flickmark.exe's release profile and installs the same allocator, so the blocks it frees
//! here are freed by the same code, optimised the same way.

use windows::Win32::Foundation::ERROR_PARTIAL_COPY;
use windows::Win32::System::Diagnostics::Debug::ReadProcessMemory;
use windows::Win32::System::Threading::GetCurrentProcess;

/// What every byte of a block is set to before it is freed.
const CANARY: u8 = 0xA5;
/// The first bytes of a freed block, which the heap may take for its own links.
const HEAP_HEADER: usize = 32;
/// The unit in which the heap gives a freed block's memory back to Windows.
const PAGE: usize = 4096;
/// Sizes the heap keeps in its free lists rather than giving back to Windows.
const SIZES: [usize; 3] = [256, 4096, 32 * 1024];

/// Why a freed block was not shown to reach the heap as zeros.
#[derive(Debug, thiserror::Error)]
pub enum FreedMemoryError {
    #[error("the {size}-byte block could not be read back: {error}")]
    Unreadable {
        size: usize,
        error: windows::core::Error,
    },
    #[error("the {size}-byte block did not hold the canary before it was freed")]
    NotFilled { size: usize },
    #[error("no page of the {size}-byte block {how} could be read back past the heap's header")]
    Unchecked { size: usize, how: &'static str },
    #[error("{left} canary bytes of the {size}-byte block {how} are still in memory")]
    Left {
        size: usize,
        how: &'static str,
        left: usize,
    },
}

/// Frees blocks filled with a canary, by drop and by moving them to a larger block, and reads
/// each back where it was. Every byte past the heap's header must be zero.
///
/// # Errors
///
/// [`FreedMemoryError`] naming the block that could not be read back, or that still holds
/// canary bytes.
pub fn freed_blocks_are_wiped() -> Result<(), FreedMemoryError> {
    for size in SIZES {
        let mut after = vec![0; size];
        let block = vec![CANARY; size].into_boxed_slice();
        let address = block.as_ptr() as usize;
        filled(address, size, &mut after)?;
        drop(block);
        left(address, size, &mut after, "freed")?;

        let mut grown = vec![CANARY; size];
        let address = grown.as_ptr() as usize;
        filled(address, size, &mut after)?;
        grown.reserve_exact(size * 4);
        left(address, size, &mut after, "moved")?;
    }
    Ok(())
}

/// Reads the block at `address` into `into`, through Windows, so the compiler cannot treat the
/// canary as written for nothing.
fn filled(address: usize, size: usize, into: &mut [u8]) -> Result<(), FreedMemoryError> {
    read(address, into).map_err(|error| FreedMemoryError::Unreadable { size, error })?;
    if into.iter().all(|&byte| byte == CANARY) {
        Ok(())
    } else {
        Err(FreedMemoryError::NotFilled { size })
    }
}

/// Reads the freed block back a page at a time, past the heap's header, and counts the canary
/// bytes still in it. A page the heap gave back to Windows holds none, but a block of which no
/// page could be read was not checked.
fn left(
    address: usize,
    size: usize,
    into: &mut [u8],
    how: &'static str,
) -> Result<(), FreedMemoryError> {
    let mut left = 0;
    let mut pages_read = 0;
    let mut at = HEAP_HEADER;
    while at < size {
        let end = ((address + at) / PAGE + 1) * PAGE - address;
        let end = end.min(size);
        let page = &mut into[at..end];
        match read(address + at, page) {
            Ok(()) => {
                pages_read += 1;
                left += page
                    .iter()
                    .map(|&byte| usize::from(byte == CANARY))
                    .sum::<usize>();
            }
            // The heap gave the page back, and Windows zeroes a page before it is used again.
            Err(error) if error.code() == ERROR_PARTIAL_COPY.to_hresult() => {}
            Err(error) => return Err(FreedMemoryError::Unreadable { size, error }),
        }
        at = end;
    }
    match (pages_read, left) {
        (0, _) => Err(FreedMemoryError::Unchecked { size, how }),
        (_, 0) => Ok(()),
        (_, left) => Err(FreedMemoryError::Left { size, how, left }),
    }
}

/// Copies this process's memory at `address` into `into`. Reading a freed block through Rust
/// would be undefined; through Windows it is a copy of whatever the page holds.
fn read(address: usize, into: &mut [u8]) -> windows::core::Result<()> {
    // SAFETY: `into` is writable for its whole length, and ReadProcessMemory fails, rather than
    // faulting, on a page that is not readable.
    unsafe {
        ReadProcessMemory(
            GetCurrentProcess(),
            address as *const _,
            into.as_mut_ptr().cast(),
            into.len(),
            None,
        )
    }
}

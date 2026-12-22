use std::alloc::{GlobalAlloc, Layout, System};
use std::ptr::write_volatile;
use std::sync::atomic::{Ordering, compiler_fence};

/// Flickmark's global allocator: it overwrites every block freed through Rust's heap with zeros
/// before handing it back to Windows, so a copy of a screenshot that Flickmark or a Rust library
/// frees does not stay in that heap. Memory Windows, Direct2D or the graphics driver hold is out
/// of its reach. A reallocation moves the block through a fresh allocation, so the old copy is
/// wiped as it is freed.
///
/// The inner allocator is a test seam; `flickmark.exe` uses [`WipingAllocator::SYSTEM`].
pub struct WipingAllocator<A = System>(A);

impl WipingAllocator {
    /// Wiping in front of the system heap.
    pub const SYSTEM: Self = Self(System);
}

// SAFETY: every call is passed to the inner allocator unchanged, which upholds the trait's
// contract; `dealloc` only writes the block it is given while that block is still allocated.
unsafe impl<A: GlobalAlloc> GlobalAlloc for WipingAllocator<A> {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        // SAFETY: the caller's guarantees for `layout` are passed on as they are.
        unsafe { self.0.alloc(layout) }
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        // SAFETY: as for `alloc`.
        unsafe { self.0.alloc_zeroed(layout) }
    }

    // One wipe for the whole exe: inlined at every drop, it added 2 MB to the release build.
    #[inline(never)]
    unsafe fn dealloc(&self, block: *mut u8, layout: Layout) {
        // SAFETY: the caller allocated `block` with `layout` here and has not freed it, so all
        // `layout.size()` bytes are ours to write until the inner allocator takes it back.
        unsafe {
            wipe(block, layout.size());
            self.0.dealloc(block, layout);
        }
    }

    // `realloc` is the trait's own: allocate, copy, then `dealloc` the old block, which wipes
    // it. The system heap's in-place resize would leave a moved block's old bytes unwiped.
}

/// Overwrites the `size` bytes at `block` with zeros, in word-sized writes the compiler may
/// neither remove nor move past the fence that follows.
///
/// # Safety
///
/// `block` is valid for writes of `size` bytes.
unsafe fn wipe(block: *mut u8, size: usize) {
    let head = block.align_offset(align_of::<usize>()).min(size);
    let words = (size - head) / size_of::<usize>();
    let tail = head + words * size_of::<usize>();
    // SAFETY: every offset written is below `size`, and the words start at an aligned address.
    unsafe {
        for offset in 0..head {
            write_volatile(block.add(offset), 0);
        }
        #[expect(
            clippy::cast_ptr_alignment,
            reason = "`head` ends at the block's first word boundary"
        )]
        let aligned = block.add(head).cast::<usize>();
        for word in 0..words {
            write_volatile(aligned.add(word), 0);
        }
        for offset in tail..size {
            write_volatile(block.add(offset), 0);
        }
    }
    compiler_fence(Ordering::SeqCst);
}

#[cfg(test)]
mod tests {
    use std::slice;
    use std::sync::atomic::AtomicUsize;

    use super::*;

    /// The system heap, counting the blocks that reach it still holding a nonzero byte.
    #[derive(Default)]
    struct Inspector {
        freed: AtomicUsize,
        dirty: AtomicUsize,
    }

    // SAFETY: every call goes to `System`; `dealloc` reads the block before freeing it.
    unsafe impl GlobalAlloc for Inspector {
        unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
            // SAFETY: passed on unchanged.
            unsafe { System.alloc(layout) }
        }

        unsafe fn dealloc(&self, block: *mut u8, layout: Layout) {
            // SAFETY: the block is still allocated, and was written in full before it came here.
            let bytes = unsafe { slice::from_raw_parts(block, layout.size()) };
            self.freed.fetch_add(1, Ordering::Relaxed);
            if bytes.iter().any(|&byte| byte != 0) {
                self.dirty.fetch_add(1, Ordering::Relaxed);
            }
            // SAFETY: passed on unchanged.
            unsafe { System.dealloc(block, layout) }
        }
    }

    fn counts(allocator: &WipingAllocator<Inspector>) -> (usize, usize) {
        let inspector = &allocator.0;
        (
            inspector.freed.load(Ordering::Relaxed),
            inspector.dirty.load(Ordering::Relaxed),
        )
    }

    #[test]
    fn a_freed_block_reaches_the_system_heap_as_zeros() {
        let allocator = WipingAllocator(Inspector::default());
        for size in [1, 13, 4096, 2 << 20] {
            let layout = Layout::from_size_align(size, 1).expect("a small layout is valid");
            // SAFETY: the layout is nonzero, and the block is written and freed once, in bounds.
            unsafe {
                let block = allocator.alloc(layout);
                assert!(!block.is_null(), "the heap gives {size} bytes");
                block.write_bytes(0xAB, size);
                allocator.dealloc(block, layout);
            }
        }
        assert_eq!(counts(&allocator), (4, 0));
    }

    #[test]
    fn a_reallocated_block_keeps_its_bytes_and_its_old_copy_is_wiped() {
        let allocator = WipingAllocator(Inspector::default());
        let small = Layout::from_size_align(64, 8).expect("a small layout is valid");
        // SAFETY: the block is written within its 64 bytes, grown once, read within its first
        // 64 bytes, written in full and freed with its grown layout.
        unsafe {
            let block = allocator.alloc(small);
            assert!(!block.is_null(), "the heap gives 64 bytes");
            block.write_bytes(0xCD, 64);
            let grown = allocator.realloc(block, small, 1 << 20);
            assert!(!grown.is_null(), "the heap gives 1 MiB");
            assert_eq!(counts(&allocator), (1, 0), "the old copy is freed as zeros");
            assert!(
                slice::from_raw_parts(grown, 64)
                    .iter()
                    .all(|&byte| byte == 0xCD)
            );
            grown.write_bytes(0xCD, 1 << 20);
            let layout = Layout::from_size_align(1 << 20, 8).expect("1 MiB is a valid layout");
            allocator.dealloc(grown, layout);
        }
    }

    #[test]
    fn a_wipe_zeroes_every_byte_of_an_unaligned_block_and_none_beyond_it() {
        let mut buffer = [0xFF_u8; 64];
        // SAFETY: bytes 3 to 52 lie inside the buffer.
        unsafe { wipe(buffer.as_mut_ptr().add(3), 50) };
        assert!(buffer[..3].iter().all(|&byte| byte == 0xFF));
        assert!(buffer[3..53].iter().all(|&byte| byte == 0));
        assert!(buffer[53..].iter().all(|&byte| byte == 0xFF));
    }
}

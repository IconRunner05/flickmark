use std::alloc::{GlobalAlloc, Layout, System};
use std::ptr::write_volatile;
use std::sync::atomic::{AtomicUsize, Ordering, compiler_fence};

use windows::Win32::System::ErrorReporting::{
    WerRegisterExcludedMemoryBlock, WerUnregisterExcludedMemoryBlock,
};

/// Blocks at least this big are left out of crash dumps while they are allocated: every buffer
/// holding more than a small region, with the most a capture and an open editor hold at once far
/// under the 512 blocks Windows keeps.
pub const LEFT_OUT_OF_DUMPS: usize = 64 * 1024;

/// Large blocks Windows Error Reporting would not leave out of dumps, since start.
static KEPT_IN_DUMPS: AtomicUsize = AtomicUsize::new(0);

/// Flickmark's global allocator: it overwrites every block freed through Rust's heap with zeros
/// before handing it back to Windows, so a copy of a screenshot that Flickmark or a Rust library
/// frees does not stay in that heap, and leaves every block of [`LEFT_OUT_OF_DUMPS`] or more out
/// of crash dumps while it is allocated. Memory Windows, Direct2D or the graphics driver hold is
/// out of its reach. A reallocation moves the block through a fresh allocation, so the old copy
/// is wiped as it is freed.
///
/// The inner allocator is a test seam; `flickmark.exe` uses [`WipingAllocator::system()`].
pub struct WipingAllocator<A = System> {
    inner: A,
    #[cfg(feature = "field-test")]
    large_allocations: AtomicUsize,
    /// The sizes of the latest [`SIZES_KEPT`] counted allocations, the nth at `n % SIZES_KEPT`.
    #[cfg(feature = "field-test")]
    large_sizes: [AtomicUsize; SIZES_KEPT],
}

/// How many of the latest counted allocations keep their size.
#[cfg(feature = "field-test")]
const SIZES_KEPT: usize = 64;

/// An allocation at least this big is one [`WipingAllocator::large_allocations`] counts: every
/// buffer of a capture or an image made from one, and few else.
#[cfg(feature = "field-test")]
const COUNTED: usize = 1 << 20;

impl WipingAllocator {
    /// Wiping in front of the system heap.
    #[must_use]
    pub const fn system() -> Self {
        Self::wrapping(System)
    }
}

impl<A> WipingAllocator<A> {
    const fn wrapping(inner: A) -> Self {
        Self {
            inner,
            #[cfg(feature = "field-test")]
            large_allocations: AtomicUsize::new(0),
            #[cfg(feature = "field-test")]
            large_sizes: [const { AtomicUsize::new(0) }; SIZES_KEPT],
        }
    }

    /// How many allocations of 1 MiB or more this allocator has made, in a field-test build;
    /// `None` in `flickmark.exe` as it ships, which counts nothing.
    #[must_use]
    pub fn large_allocations(&self) -> Option<usize> {
        #[cfg(feature = "field-test")]
        return Some(self.large_allocations.load(Ordering::Relaxed));
        #[cfg(not(feature = "field-test"))]
        None
    }

    /// The size of the allocation [`Self::large_allocations`] counted as its `nth`, from 0,
    /// while it is among the latest 64; `None` for an older or uncounted one, and in
    /// `flickmark.exe` as it ships.
    #[must_use]
    #[cfg_attr(
        not(feature = "field-test"),
        expect(unused_variables, reason = "only a field-test build keeps sizes")
    )]
    pub fn large_allocation_size(&self, nth: usize) -> Option<usize> {
        #[cfg(feature = "field-test")]
        {
            let counted = self.large_allocations.load(Ordering::Relaxed);
            (nth < counted && counted - nth <= SIZES_KEPT)
                .then(|| self.large_sizes[nth % SIZES_KEPT].load(Ordering::Relaxed))
        }
        #[cfg(not(feature = "field-test"))]
        None
    }

    #[cfg(feature = "field-test")]
    fn count(&self, size: usize) {
        if size >= COUNTED {
            let nth = self.large_allocations.fetch_add(1, Ordering::Relaxed);
            self.large_sizes[nth % SIZES_KEPT].store(size, Ordering::Relaxed);
        }
    }

    #[cfg(not(feature = "field-test"))]
    #[expect(clippy::unused_self, reason = "it counts only in a field-test build")]
    fn count(&self, _: usize) {}
}

/// How many blocks of [`LEFT_OUT_OF_DUMPS`] or more Windows Error Reporting has refused to
/// leave out of crash dumps since start; zero while every one is left out.
#[must_use]
pub fn large_blocks_kept_in_dumps() -> usize {
    KEPT_IN_DUMPS.load(Ordering::Relaxed)
}

// SAFETY: every call is passed to the inner allocator unchanged, which upholds the trait's
// contract; `dealloc` only writes the block it is given while that block is still allocated.
unsafe impl<A: GlobalAlloc> GlobalAlloc for WipingAllocator<A> {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        // SAFETY: the caller's guarantees for `layout` are passed on as they are.
        let block = unsafe { self.inner.alloc(layout) };
        self.count(layout.size());
        leave_out_of_dumps(block, layout.size());
        block
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        // SAFETY: as for `alloc`.
        let block = unsafe { self.inner.alloc_zeroed(layout) };
        self.count(layout.size());
        leave_out_of_dumps(block, layout.size());
        block
    }

    // One wipe for the whole exe: inlined at every drop, it added 2 MB to the release build.
    #[inline(never)]
    unsafe fn dealloc(&self, block: *mut u8, layout: Layout) {
        // SAFETY: the caller allocated `block` with `layout` here and has not freed it, so all
        // `layout.size()` bytes are ours to write until the inner allocator takes it back.
        unsafe {
            wipe(block, layout.size());
            put_back_in_dumps(block, layout.size());
            self.inner.dealloc(block, layout);
        }
    }

    // `realloc` is the trait's own: allocate, copy, then `dealloc` the old block, which wipes
    // it. The system heap's in-place resize would leave a moved block's old bytes unwiped.
}

/// Registers a block of [`LEFT_OUT_OF_DUMPS`] or more with Windows Error Reporting as left out
/// of its dumps, counting it in [`large_blocks_kept_in_dumps`] when Windows refuses. A null
/// block, from a failed allocation, is not registered.
pub(crate) fn leave_out_of_dumps(block: *mut u8, size: usize) {
    if block.is_null() || size < LEFT_OUT_OF_DUMPS {
        return;
    }
    let left_out = u32::try_from(size).is_ok_and(|size| {
        // SAFETY: the block is allocated for `size` bytes; Windows only records the range.
        unsafe { WerRegisterExcludedMemoryBlock(block.cast_const().cast(), size) }.is_ok()
    });
    if !left_out {
        KEPT_IN_DUMPS.fetch_add(1, Ordering::Relaxed);
    }
}

/// Takes a large block's registration back before the block is freed, so the range does not
/// stay left out once something else is allocated there.
pub(crate) fn put_back_in_dumps(block: *mut u8, size: usize) {
    if size < LEFT_OUT_OF_DUMPS {
        return;
    }
    // SAFETY: Windows only looks the address up among its registrations.
    let taken_back = unsafe { WerUnregisterExcludedMemoryBlock(block.cast_const().cast()) };
    // Nothing can act on a registration that will not go; only a refused one is expected.
    debug_assert!(
        taken_back.is_ok() || large_blocks_kept_in_dumps() > 0,
        "a block left out of dumps is put back before it is freed"
    );
}

/// Overwrites the `size` bytes at `block` with zeros, in word-sized writes the compiler may
/// neither remove nor move past the fence that follows.
///
/// # Safety
///
/// `block` is valid for writes of `size` bytes.
pub(crate) unsafe fn wipe(block: *mut u8, size: usize) {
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
        let inspector = &allocator.inner;
        (
            inspector.freed.load(Ordering::Relaxed),
            inspector.dirty.load(Ordering::Relaxed),
        )
    }

    /// Whether Windows Error Reporting holds `block` as left out of dumps: taking it off the
    /// list succeeds only then, and it is put back so the allocator's own free finds it.
    fn left_out_of_dumps(block: *mut u8) -> bool {
        // SAFETY: Windows only looks the address up in its list.
        let listed = unsafe { WerUnregisterExcludedMemoryBlock(block.cast_const().cast()) }.is_ok();
        if listed {
            let size = u32::try_from(LEFT_OUT_OF_DUMPS).expect("the threshold fits in u32");
            // SAFETY: as in leave_out_of_dumps; the block is still allocated.
            unsafe { WerRegisterExcludedMemoryBlock(block.cast_const().cast(), size) }
                .expect("Windows takes the block back");
        }
        listed
    }

    #[test]
    fn a_block_of_the_threshold_is_left_out_of_dumps_until_it_is_freed_and_a_smaller_one_never() {
        let allocator = WipingAllocator::system();
        let large = Layout::from_size_align(LEFT_OUT_OF_DUMPS, 8).expect("a valid layout");
        let small = Layout::from_size_align(LEFT_OUT_OF_DUMPS - 1, 8).expect("a valid layout");
        // SAFETY: each block is allocated and freed once with its own layout, and only its
        // address is passed to Windows in between.
        unsafe {
            let (large_block, small_block) = (allocator.alloc(large), allocator.alloc(small));
            assert!(
                !large_block.is_null() && !small_block.is_null(),
                "the heap gives both"
            );
            assert!(
                left_out_of_dumps(large_block),
                "the large block is left out"
            );
            assert!(!left_out_of_dumps(small_block), "the small block stays in");
            allocator.dealloc(large_block, large);
            allocator.dealloc(small_block, small);
            assert!(
                !left_out_of_dumps(large_block),
                "a freed block is back in dumps"
            );
        }
    }

    /// Allocates and frees one block of `size` bytes through `allocator`.
    fn allocate(allocator: &WipingAllocator<Inspector>, size: usize) {
        let layout = Layout::from_size_align(size, 8).expect("a valid layout");
        // SAFETY: the block is allocated and freed once with its own layout.
        unsafe {
            let block = allocator.alloc(layout);
            assert!(!block.is_null(), "the heap gives {size} bytes");
            allocator.dealloc(block, layout);
        }
    }

    #[cfg(feature = "field-test")]
    #[test]
    fn a_field_test_build_counts_each_allocation_of_a_mebibyte_or_more() {
        let allocator = WipingAllocator::wrapping(Inspector::default());
        allocate(&allocator, 1 << 20);
        allocate(&allocator, (1 << 20) - 1);
        allocate(&allocator, 4 << 20);
        assert_eq!(allocator.large_allocations(), Some(2));
        assert_eq!(
            [0, 1, 2].map(|nth| allocator.large_allocation_size(nth)),
            [Some(1 << 20), Some(4 << 20), None]
        );
    }

    #[cfg(not(feature = "field-test"))]
    #[test]
    fn a_build_without_the_field_test_counts_nothing() {
        let allocator = WipingAllocator::wrapping(Inspector::default());
        allocate(&allocator, 4 << 20);
        assert_eq!(allocator.large_allocations(), None);
        assert_eq!(allocator.large_allocation_size(0), None);
    }

    #[test]
    fn a_freed_block_reaches_the_system_heap_as_zeros() {
        let allocator = WipingAllocator::wrapping(Inspector::default());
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
        let allocator = WipingAllocator::wrapping(Inspector::default());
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

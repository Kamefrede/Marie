use core::ffi::{c_int, c_uint, c_void};
use std::time::Duration;

use texture_memory::{Kernel, NoRoom, Pool, TextureMemory};
use vitasdk_sys::{
    SCE_GXM_MEMORY_ATTRIB_READ, SCE_GXM_MEMORY_ATTRIB_RW, SCE_KERNEL_MEMBLOCK_TYPE_USER_CDRAM_RW,
    SCE_KERNEL_MEMBLOCK_TYPE_USER_MAIN_PHYCONT_NC_RW, SCE_KERNEL_MEMBLOCK_TYPE_USER_RW_UNCACHE,
    SceKernelFreeMemorySizeInfo, sceGxmMapFragmentUsseMemory, sceGxmMapMemory,
    sceGxmMapVertexUsseMemory, sceGxmUnmapFragmentUsseMemory, sceGxmUnmapMemory,
    sceGxmUnmapVertexUsseMemory, sceKernelAllocMemBlock, sceKernelFreeMemBlock,
    sceKernelGetFreeMemorySize, sceKernelGetMemBlockBase,
};

use crate::{Error, check};

// newlib's heap, which vitasdk-sys does not cover.
unsafe extern "C" {
    pub fn malloc(size: usize) -> *mut c_void;
    pub fn memalign(alignment: usize, size: usize) -> *mut c_void;
    pub fn free(pointer: *mut c_void);
    fn mallinfo() -> Mallinfo;
    /// malloc keeps `arena` up to date in it.
    static __malloc_current_mallinfo: Mallinfo;
    fn __malloc_lock(reent: *mut c_void);
    fn __malloc_unlock(reent: *mut c_void);
    /// newlib's malloc bins: two words, then a list head of two links for each bin. Bin 0's first link is the top
    /// chunk, which grows into the rest of the heap block.
    #[link_name = "__malloc_av_"]
    static mut MALLOC_BINS: [*mut Chunk; 2 + 2 * BINS];
}

/// newlib's `struct malloc_chunk`.
#[repr(C)]
struct Chunk {
    _previous_size: usize,
    size: usize,
    next: *mut Self,
    _previous: *mut Self,
}

const BINS: usize = 128;

impl Chunk {
    /// The size's two low bits are flags.
    const SIZE: usize = !3;
}

/// The largest free chunk, or the top chunk with the part of the heap block it has not taken yet.
pub fn largest_free_block() -> usize {
    // SAFETY: the bins are read under malloc's own lock, a recursive mutex that ignores its argument. A list head is
    // laid out so that a chunk two words before it has the head's links as its own.
    unsafe {
        __malloc_lock(core::ptr::null_mut());
        let bins = (&raw mut MALLOC_BINS).cast::<*mut Chunk>();
        let rest = HEAP_BYTES.saturating_sub(__malloc_current_mallinfo.arena);
        let top = ((**bins.add(2)).size & Chunk::SIZE) + rest;
        // The bins ascend by size, except bin 1, the last split's remainder.
        let largest = |bin: usize| {
            let head = bins.add(2 * bin).cast::<Chunk>();
            let mut chunk = (*head).next;
            let mut largest = 0;
            while chunk != head {
                largest = largest.max((*chunk).size & Chunk::SIZE);
                chunk = (*chunk).next;
            }
            largest
        };
        let free = (2..BINS).rev().map(largest).find(|&size| size > 0);
        let block = top.max(largest(1)).max(free.unwrap_or(0));
        __malloc_unlock(core::ptr::null_mut());
        block
    }
}

/// newlib's `struct mallinfo`.
#[repr(C)]
struct Mallinfo {
    arena: usize,
    _ordblks: usize,
    _smblks: usize,
    _hblks: usize,
    _hblkhd: usize,
    _usmblks: usize,
    _fsmblks: usize,
    uordblks: usize,
    _fordblks: usize,
    _keepcost: usize,
}

/// In bytes.
pub struct Free {
    /// Main memory, which also holds newlib's heap block.
    pub user: u32,
    pub cdram: u32,
    pub phycont: u32,
    /// What malloc took from newlib's heap block so far.
    pub heap_arena: usize,
    /// What is allocated through malloc now.
    pub heap_used: usize,
}

/// What newlib reserves for `malloc` at boot. A long skip needs about 50 MiB, and each MiB more here is one less for
/// pictures. It stands beside [`free_memory`], which every app calls, so that the linker keeps it.
#[unsafe(no_mangle)]
#[used]
static _newlib_heap_size_user: usize = HEAP_BYTES;

const HEAP_BYTES: usize = 80 << 20;

pub fn free_memory() -> Result<Free, Error> {
    let info = kernel_free()?;
    // SAFETY: mallinfo reads newlib's allocator state under its own lock and returns it by value.
    let heap = unsafe { mallinfo() };
    let bytes = |size: c_int| u32::try_from(size).unwrap_or(0);
    Ok(Free {
        user: bytes(info.size_user),
        cdram: bytes(info.size_cdram),
        phycont: bytes(info.size_phycont),
        heap_arena: heap.arena,
        heap_used: heap.uordblks,
    })
}

fn kernel_free() -> Result<SceKernelFreeMemorySizeInfo, Error> {
    let mut info = SceKernelFreeMemorySizeInfo {
        size: c_int::try_from(core::mem::size_of::<SceKernelFreeMemorySizeInfo>())
            .map_err(|_| Error::Invalid("free memory info size"))?,
        size_user: 0,
        size_cdram: 0,
        size_phycont: 0,
    };
    // SAFETY: `info` is a valid, writable struct whose size word is set, as the call requires.
    check("sceKernelGetFreeMemorySize", unsafe {
        sceKernelGetFreeMemorySize(&raw mut info)
    })?;
    Ok(info)
}

/// CDRAM comes in 256 KiB units, uncached main memory in 4 KiB and physically contiguous memory in 1 MiB. Video
/// decoder output needs the last.
#[derive(Clone, Copy)]
pub enum Kind {
    Cdram,
    Uncached,
    Phycont,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Mapping {
    Read,
    ReadWrite,
    VertexUsse,
    FragmentUsse,
}

/// Drop it while GXM is still initialised, and a texture's only once the GPU no longer reads it.
pub struct GpuBlock {
    uid: c_int,
    base: *mut c_void,
    size: usize,
    mapping: Mapping,
    /// The pool whose count in [`TEXTURES`] includes this block.
    counted: Option<Pool>,
    /// Only for the two USSE mappings.
    pub usse_offset: u32,
}

// SAFETY: the block is kernel memory owned by this value alone; mapping and freeing it are valid from any thread.
unsafe impl Send for GpuBlock {}

/// A block's size is a multiple of this.
pub const CDRAM_BLOCK: usize = 256 * 1024;

/// A block's size is a multiple of this.
pub const UNCACHED_BLOCK: usize = 4 * 1024;

static TEXTURES: TextureMemory<GpuBlock> = TextureMemory::new(usize::MAX);

/// About 30 frames. An evicted picture's memory comes back two frames after the last one that drew it.
const EVICTION_WAIT: Duration = Duration::from_secs(1);

/// Once textures take `bytes` of main memory, new ones go to CDRAM.
pub fn set_texture_budget(bytes: usize) {
    TEXTURES.set_budget(bytes);
}

pub fn take_wanted_texture_bytes() -> usize {
    TEXTURES.take_wanted()
}

/// The most memory the kernel takes for a texture of `bytes`, whichever pool it comes from.
#[must_use]
pub fn texture_block_bytes(bytes: usize) -> usize {
    Pool::Main
        .block_bytes(bytes)
        .max(Pool::Cdram.block_bytes(bytes))
}

/// In bytes as the kernel rounds them.
pub fn texture_stats() -> texture_memory::Stats {
    TEXTURES.stats()
}

/// Returns a few MiB of unused texture blocks to the kernel. Call it from the frame thread, once a frame.
pub fn tidy_texture_blocks() {
    TEXTURES.tidy(&Gpu);
}

/// Call it while GXM still runs.
pub fn give_back_texture_blocks() {
    TEXTURES.give_back_all(&Gpu);
}

/// What a request for texture memory does when neither pool has room.
#[derive(Clone, Copy)]
pub enum Patience {
    /// Waits for the frame thread to evict pictures, so never on the frame thread.
    Wait,
    /// Fails, and asks the frame thread for room.
    Ask,
    /// Fails, and evicts nothing.
    Spare,
}

struct Gpu;

impl Kernel for Gpu {
    type Block = GpuBlock;
    type Error = Error;

    fn free(&self, pool: Pool) -> usize {
        kernel_free().map_or(0, |free| {
            let bytes = match pool {
                Pool::Main => free.size_user,
                Pool::Cdram => free.size_cdram,
            };
            usize::try_from(bytes).unwrap_or(0)
        })
    }

    fn allocate(&self, pool: Pool, bytes: usize) -> Result<GpuBlock, Error> {
        let kind = match pool {
            Pool::Main => Kind::Uncached,
            Pool::Cdram => Kind::Cdram,
        };
        // Every texture's block is mapped for writing, because a block may later be used for a copy the GPU draws
        // into.
        GpuBlock::map(kind, bytes, Mapping::ReadWrite)
    }

    fn release(&self, block: GpuBlock) {
        drop(block);
    }
}

impl GpuBlock {
    /// The bytes are what the last texture left there.
    pub fn texture(bytes: usize, patience: Patience) -> Result<Self, Error> {
        let taken = match patience {
            Patience::Wait => TEXTURES.take_waiting(&Gpu, bytes, EVICTION_WAIT),
            Patience::Ask => TEXTURES.take(&Gpu, bytes),
            Patience::Spare => TEXTURES.take_spare(&Gpu, bytes),
        };
        let (mut block, pool) = taken.map_err(|NoRoom(refusal)| {
            refusal.unwrap_or(Error::Invalid("no memory left for a texture"))
        })?;
        block.counted = Some(pool);
        Ok(block)
    }

    /// A refused block returns the textures' kept blocks and asks again.
    pub fn new(kind: Kind, size: usize, mapping: Mapping) -> Result<Self, Error> {
        Self::map(kind, size, mapping).or_else(|_| {
            give_back_texture_blocks();
            Self::map(kind, size, mapping)
        })
    }

    fn map(kind: Kind, size: usize, mapping: Mapping) -> Result<Self, Error> {
        let (memblock_type, align) = match kind {
            Kind::Cdram => (SCE_KERNEL_MEMBLOCK_TYPE_USER_CDRAM_RW, CDRAM_BLOCK),
            Kind::Uncached => (SCE_KERNEL_MEMBLOCK_TYPE_USER_RW_UNCACHE, UNCACHED_BLOCK),
            Kind::Phycont => (
                SCE_KERNEL_MEMBLOCK_TYPE_USER_MAIN_PHYCONT_NC_RW,
                1024 * 1024,
            ),
        };
        let size = size.next_multiple_of(align);
        let size_arg =
            u32::try_from(size).map_err(|_| Error::Invalid("memory block over 4 GiB"))?;
        // SAFETY: the name is a NUL-terminated literal and a null option pointer is documented as "no options".
        let uid = check("sceKernelAllocMemBlock", unsafe {
            sceKernelAllocMemBlock(
                c"gxm".as_ptr(),
                memblock_type,
                size_arg,
                core::ptr::null_mut(),
            )
        })?;
        let mut block = Self {
            uid,
            base: core::ptr::null_mut(),
            size,
            mapping,
            counted: None,
            usse_offset: 0,
        };
        // SAFETY: `uid` is a block we own and `base` is a valid out-pointer.
        check("sceKernelGetMemBlockBase", unsafe {
            sceKernelGetMemBlockBase(uid, &raw mut block.base)
        })
        .inspect_err(|_| block.base = core::ptr::null_mut())?;
        let mut offset: c_uint = 0;
        // SAFETY: `base` and `size` describe the whole block, which stays mapped until Drop unmaps it.
        let mapped = unsafe {
            match mapping {
                Mapping::Read => sceGxmMapMemory(block.base, size_arg, SCE_GXM_MEMORY_ATTRIB_READ),
                Mapping::ReadWrite => {
                    sceGxmMapMemory(block.base, size_arg, SCE_GXM_MEMORY_ATTRIB_RW)
                }
                Mapping::VertexUsse => {
                    sceGxmMapVertexUsseMemory(block.base, size_arg, &raw mut offset)
                }
                Mapping::FragmentUsse => {
                    sceGxmMapFragmentUsseMemory(block.base, size_arg, &raw mut offset)
                }
            }
        };
        if let Err(error) = check("sceGxmMap*Memory", mapped) {
            block.base = core::ptr::null_mut();
            return Err(error);
        }
        block.usse_offset = offset;
        Ok(block)
    }

    pub const fn base(&self) -> *mut c_void {
        self.base
    }

    pub const fn size(&self) -> usize {
        self.size
    }

    pub fn write(&mut self, offset: usize, bytes: &[u8]) -> Result<(), Error> {
        if offset
            .checked_add(bytes.len())
            .is_none_or(|end| end > self.size)
        {
            return Err(Error::Invalid("data larger than its memory block"));
        }
        // SAFETY: the block is `size` bytes of mapped memory this value owns, and `bytes` fits from `offset` on.
        unsafe {
            core::ptr::copy_nonoverlapping(
                bytes.as_ptr(),
                self.base.cast::<u8>().add(offset),
                bytes.len(),
            );
        };
        Ok(())
    }

    pub fn read(&self, len: usize) -> Vec<u8> {
        let len = len.min(self.size);
        // SAFETY: the block is `size` >= `len` bytes of mapped memory this value owns.
        unsafe { core::slice::from_raw_parts(self.base.cast::<u8>(), len) }.to_vec()
    }
}

impl Drop for GpuBlock {
    fn drop(&mut self) {
        if let Some(pool) = self.counted.take() {
            // `TEXTURES` keeps the block for a later texture, and frees it with `counted` unset.
            TEXTURES.give(pool, self.size, Self { ..*self });
            return;
        }
        if !self.base.is_null() {
            // SAFETY: the block was mapped with this mapping in `new`, and is unmapped once.
            unsafe {
                match self.mapping {
                    Mapping::Read | Mapping::ReadWrite => sceGxmUnmapMemory(self.base),
                    Mapping::VertexUsse => sceGxmUnmapVertexUsseMemory(self.base),
                    Mapping::FragmentUsse => sceGxmUnmapFragmentUsseMemory(self.base),
                }
            };
        }
        // SAFETY: `uid` came from sceKernelAllocMemBlock and is freed once.
        unsafe { sceKernelFreeMemBlock(self.uid) };
    }
}

pub unsafe extern "C" fn patcher_alloc(_user: *mut c_void, size: c_uint) -> *mut c_void {
    // SAFETY: malloc accepts any size and returns null on failure, which the patcher handles.
    unsafe { malloc(size as usize) }
}

pub unsafe extern "C" fn patcher_free(_user: *mut c_void, pointer: *mut c_void) {
    // SAFETY: the patcher passes back only pointers `patcher_alloc` returned, or null.
    unsafe { free(pointer) };
}

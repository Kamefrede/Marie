//! Kernel memory blocks mapped for the GPU, and the C heap the SCE libraries call back into.

use core::ffi::{c_int, c_uint, c_void};

use vitasdk_sys::{
    SCE_GXM_MEMORY_ATTRIB_READ, SCE_GXM_MEMORY_ATTRIB_RW, SCE_KERNEL_MEMBLOCK_TYPE_USER_CDRAM_RW,
    SCE_KERNEL_MEMBLOCK_TYPE_USER_MAIN_PHYCONT_NC_RW, SCE_KERNEL_MEMBLOCK_TYPE_USER_RW_UNCACHE,
    sceGxmMapFragmentUsseMemory, sceGxmMapMemory, sceGxmMapVertexUsseMemory,
    sceGxmUnmapFragmentUsseMemory, sceGxmUnmapMemory, sceGxmUnmapVertexUsseMemory,
    sceKernelAllocMemBlock, sceKernelFreeMemBlock, sceKernelGetMemBlockBase,
};

use crate::{Error, check};

// newlib's heap. vitasdk-sys covers the SCE libraries only, not the C library.
unsafe extern "C" {
    pub fn malloc(size: usize) -> *mut c_void;
    pub fn memalign(alignment: usize, size: usize) -> *mut c_void;
    pub fn free(pointer: *mut c_void);
}

/// Where a block lives: video memory (256 KiB units), uncached main memory (4 KiB units) or physically contiguous
/// uncached main memory (1 MiB units), which video decoder output needs.
#[derive(Clone, Copy)]
pub enum Kind {
    Cdram,
    Uncached,
    Phycont,
}

/// How the GPU sees a block.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Mapping {
    Read,
    ReadWrite,
    VertexUsse,
    FragmentUsse,
}

/// A kernel memory block mapped for the GPU, unmapped and freed on drop. Drop it while GXM is still initialised.
pub struct GpuBlock {
    uid: c_int,
    base: *mut c_void,
    size: usize,
    mapping: Mapping,
    /// The block's offset in the USSE address space, for the two USSE mappings.
    pub usse_offset: u32,
}

// SAFETY: the block is kernel memory owned by this value alone; mapping and freeing it are valid from any thread.
unsafe impl Send for GpuBlock {}

impl GpuBlock {
    pub fn new(kind: Kind, size: usize, mapping: Mapping) -> Result<Self, Error> {
        let (memblock_type, align) = match kind {
            Kind::Cdram => (SCE_KERNEL_MEMBLOCK_TYPE_USER_CDRAM_RW, 256 * 1024),
            Kind::Uncached => (SCE_KERNEL_MEMBLOCK_TYPE_USER_RW_UNCACHE, 4 * 1024),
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

    /// The block's base address, as the GPU sees it too.
    pub const fn base(&self) -> *mut c_void {
        self.base
    }

    pub const fn size(&self) -> usize {
        self.size
    }

    /// Copies `bytes` into the block from byte `offset` on.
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

    /// Copies the start of the block into a new vector.
    pub fn read(&self, len: usize) -> Vec<u8> {
        let len = len.min(self.size);
        // SAFETY: the block is `size` >= `len` bytes of mapped memory this value owns.
        unsafe { core::slice::from_raw_parts(self.base.cast::<u8>(), len) }.to_vec()
    }
}

impl Drop for GpuBlock {
    fn drop(&mut self) {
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

/// The shader patcher's host allocation callback: the C heap.
pub unsafe extern "C" fn patcher_alloc(_user: *mut c_void, size: c_uint) -> *mut c_void {
    // SAFETY: malloc accepts any size and returns null on failure, which the patcher handles.
    unsafe { malloc(size as usize) }
}

/// The shader patcher's host free callback: the C heap.
pub unsafe extern "C" fn patcher_free(_user: *mut c_void, pointer: *mut c_void) {
    // SAFETY: the patcher passes back only pointers `patcher_alloc` returned, or null.
    unsafe { free(pointer) };
}

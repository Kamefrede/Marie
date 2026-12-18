//! Kernel memory blocks mapped for the GPU, and the C heap the SCE libraries call back into.

use core::ffi::{c_char, c_int, c_uint, c_void};

use crate::{Error, check};

unsafe extern "C" {
    fn sceKernelAllocMemBlock(
        name: *const c_char,
        kind: u32,
        size: u32,
        opt: *const c_void,
    ) -> c_int;
    fn sceKernelGetMemBlockBase(uid: c_int, base: *mut *mut c_void) -> c_int;
    fn sceKernelFreeMemBlock(uid: c_int) -> c_int;
    fn sceGxmMapMemory(base: *mut c_void, size: u32, attributes: u32) -> c_int;
    fn sceGxmUnmapMemory(base: *mut c_void) -> c_int;
    fn sceGxmMapVertexUsseMemory(base: *mut c_void, size: u32, offset: *mut c_uint) -> c_int;
    fn sceGxmUnmapVertexUsseMemory(base: *mut c_void) -> c_int;
    fn sceGxmMapFragmentUsseMemory(base: *mut c_void, size: u32, offset: *mut c_uint) -> c_int;
    fn sceGxmUnmapFragmentUsseMemory(base: *mut c_void) -> c_int;
    fn malloc(size: usize) -> *mut c_void;
    fn free(pointer: *mut c_void);
}

/// Where a block lives: video memory (256 KiB units) or uncached main memory (4 KiB units).
#[derive(Clone, Copy)]
pub enum Kind {
    Cdram,
    Uncached,
}

/// How the GPU sees a block.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Mapping {
    Read,
    ReadWrite,
    VertexUsse,
    FragmentUsse,
}

const MEMBLOCK_TYPE_USER_CDRAM_RW: u32 = 0x0940_8060;
const MEMBLOCK_TYPE_USER_RW_UNCACHE: u32 = 0x0C20_8060;
const GXM_MEMORY_ATTRIB_READ: u32 = 1;
const GXM_MEMORY_ATTRIB_RW: u32 = 3;

/// A kernel memory block mapped for the GPU, unmapped and freed on drop. Drop it while GXM is still initialised.
pub struct GpuBlock {
    uid: c_int,
    base: *mut c_void,
    size: usize,
    mapping: Mapping,
    /// The block's offset in the USSE address space, for the two USSE mappings.
    pub usse_offset: u32,
}

impl GpuBlock {
    pub fn new(kind: Kind, size: usize, mapping: Mapping) -> Result<Self, Error> {
        let (memblock_type, align) = match kind {
            Kind::Cdram => (MEMBLOCK_TYPE_USER_CDRAM_RW, 256 * 1024),
            Kind::Uncached => (MEMBLOCK_TYPE_USER_RW_UNCACHE, 4 * 1024),
        };
        let size = size.next_multiple_of(align);
        let size_arg =
            u32::try_from(size).map_err(|_| Error::Invalid("memory block over 4 GiB"))?;
        // SAFETY: the name is a NUL-terminated literal and a null option pointer is documented as "no options".
        let uid = check("sceKernelAllocMemBlock", unsafe {
            sceKernelAllocMemBlock(c"gxm".as_ptr(), memblock_type, size_arg, core::ptr::null())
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
                Mapping::Read => sceGxmMapMemory(block.base, size_arg, GXM_MEMORY_ATTRIB_READ),
                Mapping::ReadWrite => sceGxmMapMemory(block.base, size_arg, GXM_MEMORY_ATTRIB_RW),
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

    /// Copies `bytes` to the start of the block.
    pub const fn write(&mut self, bytes: &[u8]) -> Result<(), Error> {
        if bytes.len() > self.size {
            return Err(Error::Invalid("data larger than its memory block"));
        }
        // SAFETY: the block is `size` bytes of mapped memory this value owns, and `bytes` fits in it.
        unsafe {
            core::ptr::copy_nonoverlapping(bytes.as_ptr(), self.base.cast::<u8>(), bytes.len());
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

/// libshacccg's allocator callback: the C heap.
pub unsafe extern "C" fn heap_alloc(size: c_uint) -> *mut c_void {
    // SAFETY: malloc accepts any size and returns null on failure, which the caller handles.
    unsafe { malloc(size as usize) }
}

/// libshacccg's free callback: the C heap.
pub unsafe extern "C" fn heap_free(pointer: *mut c_void) {
    // SAFETY: libshacccg passes back only pointers `heap_alloc` returned, or null.
    unsafe { free(pointer) };
}

/// The shader patcher's host allocation callback: the C heap.
pub unsafe extern "C" fn patcher_alloc(_user: *mut c_void, size: c_uint) -> *mut c_void {
    // SAFETY: as in `heap_alloc`.
    unsafe { heap_alloc(size) }
}

/// The shader patcher's host free callback: the C heap.
pub unsafe extern "C" fn patcher_free(_user: *mut c_void, pointer: *mut c_void) {
    // SAFETY: as in `heap_free`.
    unsafe { heap_free(pointer) };
}

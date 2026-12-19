//! Sony's runtime Cg compiler, libshacccg.suprx, loaded from the user's own copy at run time.

use core::ffi::{CStr, c_char, c_int, c_uint, c_void};
use core::fmt::Write as _;
use core::mem::ManuallyDrop;
use core::sync::atomic::{AtomicPtr, Ordering};
use std::sync::Mutex;

use crate::memory::{free, malloc};
use crate::{Error, check};

#[repr(C)]
struct SourceFile {
    file_name: *const c_char,
    text: *const c_char,
    size: u32,
}

#[repr(C)]
struct SourceLocation {
    file: *const SourceFile,
    line_number: u32,
    column_number: u32,
}

/// `SceShaccCgCompileOptions`, 0x68 bytes, field for field.
#[repr(C)]
struct CompileOptions {
    main_source_file: *const c_char,
    target_profile: c_int,
    entry_function_name: *const c_char,
    search_path_count: u32,
    search_paths: *const *const c_char,
    macro_definition_count: u32,
    macro_definitions: *const *const c_char,
    include_file_count: u32,
    include_files: *const *const c_char,
    suppressed_warnings_count: u32,
    suppressed_warnings: *const u32,
    locale: c_int,
    use_fx: i32,
    no_stdlib: i32,
    optimization_level: i32,
    use_fastmath: i32,
    use_fastprecision: i32,
    use_fastint: i32,
    field_48: c_int,
    warnings_as_errors: i32,
    performance_warnings: i32,
    warning_level: i32,
    pedantic: i32,
    pedantic_error: i32,
    field_60: c_int,
    field_64: c_int,
}
const _: () = assert!(size_of::<CompileOptions>() == 0x68);

type OpenFile = unsafe extern "C" fn(
    *const c_char,
    *const SourceLocation,
    *const CompileOptions,
    *mut *const c_char,
) -> *const SourceFile;

/// `SceShaccCgCallbackList`: six callbacks, of which only `open_file` is replaced.
#[repr(C)]
struct CallbackList {
    open_file: Option<OpenFile>,
    others: [*const c_void; 5],
}
const _: () = assert!(size_of::<CallbackList>() == 0x18);

#[repr(C)]
struct DiagnosticMessage {
    level: c_int,
    code: u32,
    location: *const SourceLocation,
    message: *const c_char,
}

#[repr(C)]
struct CompileOutput {
    program_data: *const u8,
    program_size: u32,
    diagnostic_count: i32,
    diagnostics: *const DiagnosticMessage,
}

/// The source `open_file` serves. The compiler may hand the callback its own copy of the options, so the
/// source travels beside them, not inside; `COMPILE` keeps one compile at a time.
static SOURCE: AtomicPtr<SourceFile> = AtomicPtr::new(core::ptr::null_mut());
static COMPILE: Mutex<()> = Mutex::new(());

const CALLBACK_DEFAULTS_TRIVIAL: c_int = 1;
const OPTIMIZATION_LEVEL: i32 = 3;

unsafe extern "C" {
    fn sceKernelLoadStartModule(
        path: *const c_char,
        args: u32,
        argp: *mut c_void,
        flags: c_int,
        option: *mut c_void,
        status: *mut c_int,
    ) -> c_int;
    fn sceKernelStopUnloadModule(
        uid: c_int,
        args: u32,
        argp: *mut c_void,
        flags: c_int,
        option: *mut c_void,
        status: *mut c_int,
    ) -> c_int;
}

// Weak: the module is loaded at run time from the user's own copy, and an app without it still boots.
#[link(name = "SceShaccCg_stub_weak", kind = "static")]
unsafe extern "C" {
    fn sceShaccCgSetDefaultAllocator(
        alloc: unsafe extern "C" fn(c_uint) -> *mut c_void,
        free: unsafe extern "C" fn(*mut c_void),
    ) -> c_int;
    fn sceShaccCgInitializeCompileOptions(options: *mut CompileOptions) -> c_int;
    fn sceShaccCgInitializeCallbackList(callbacks: *mut CallbackList, defaults: c_int);
    fn sceShaccCgCompileProgram(
        options: *const CompileOptions,
        callbacks: *const CallbackList,
        unknown: c_int,
    ) -> *const CompileOutput;
    fn sceShaccCgDestroyCompileOutput(output: *const CompileOutput);
    fn sceShaccCgReleaseCompiler();
    fn sceShaccCgGetVersionString() -> *const c_char;
}

/// Which GPU stage a shader is for.
#[derive(Clone, Copy)]
pub enum Stage {
    Vertex,
    Fragment,
}

/// libshacccg, loaded and started. The `SceShaccCg` imports link weakly, so they resolve only while a value lives.
pub struct ShaderCompiler {
    module: c_int,
}

impl ShaderCompiler {
    /// Loads and starts the module at `path`, such as `ur0:data/libshacccg.suprx`.
    ///
    /// # Errors
    /// The module manager's code when the file is missing or not a loadable module.
    pub fn load(path: &CStr) -> Result<Self, Error> {
        // SAFETY: `path` is NUL-terminated, the module takes no arguments, and null option and status
        // pointers are documented as "none".
        let module = check("sceKernelLoadStartModule", unsafe {
            sceKernelLoadStartModule(
                path.as_ptr(),
                0,
                core::ptr::null_mut(),
                0,
                core::ptr::null_mut(),
                core::ptr::null_mut(),
            )
        })?;
        let compiler = Self { module };
        // SAFETY: the module is loaded, and both callbacks match the C heap's contract.
        check("sceShaccCgSetDefaultAllocator", unsafe {
            sceShaccCgSetDefaultAllocator(heap_alloc, heap_free)
        })?;
        Ok(compiler)
    }

    /// The compiler's own version string.
    #[must_use]
    pub fn version(&self) -> String {
        // SAFETY: the module is loaded; it returns null or a static NUL-terminated string.
        let version = unsafe { sceShaccCgGetVersionString() };
        if version.is_null() {
            return String::new();
        }
        // SAFETY: checked non-null above; the string is static in the loaded module.
        unsafe { CStr::from_ptr(version) }
            .to_string_lossy()
            .into_owned()
    }

    /// Compiles the Cg `source`, entry point `main`, to a GXP program. `precise` turns off the compiler's fast math
    /// and fast precision, whatever their defaults are.
    ///
    /// # Errors
    /// [`Error::Compile`] with the diagnostics when the compiler produced no program.
    pub fn compile(&self, source: &str, stage: Stage, precise: bool) -> Result<Vec<u8>, Error> {
        let size =
            u32::try_from(source.len()).map_err(|_| Error::Invalid("shader source over 4 GiB"))?;
        let source = SourceFile {
            file_name: c"<built-in>".as_ptr(),
            text: source.as_ptr().cast(),
            size,
        };
        // SAFETY: CompileOptions is plain integers and pointers, for which all-zero is valid; the
        // initialiser fills it next.
        let mut options: CompileOptions = unsafe { core::mem::zeroed() };
        // SAFETY: `options` is a valid, writable CompileOptions.
        check("sceShaccCgInitializeCompileOptions", unsafe {
            sceShaccCgInitializeCompileOptions(&raw mut options)
        })?;
        options.main_source_file = source.file_name;
        options.target_profile = match stage {
            Stage::Vertex => 0,
            Stage::Fragment => 1,
        };
        options.entry_function_name = c"main".as_ptr();
        options.use_fx = 1;
        options.optimization_level = OPTIMIZATION_LEVEL;
        if precise {
            options.use_fastmath = 0;
            options.use_fastprecision = 0;
        }
        let mut callbacks = CallbackList {
            open_file: None,
            others: [core::ptr::null(); 5],
        };
        // SAFETY: `callbacks` is a valid, writable CallbackList.
        unsafe { sceShaccCgInitializeCallbackList(&raw mut callbacks, CALLBACK_DEFAULTS_TRIVIAL) };
        callbacks.open_file = Some(open_file);
        let _one_at_a_time = COMPILE
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        SOURCE.store((&raw const source).cast_mut(), Ordering::Release);
        // SAFETY: options, callbacks and the source they point to outlive the call.
        let output =
            unsafe { sceShaccCgCompileProgram(&raw const options, &raw const callbacks, 0) };
        SOURCE.store(core::ptr::null_mut(), Ordering::Release);
        if output.is_null() {
            return Err(Error::Invalid(
                "sceShaccCgCompileProgram returned no output",
            ));
        }
        // SAFETY: a non-null output is valid until sceShaccCgDestroyCompileOutput below.
        let result = unsafe { read_output(&*output) };
        // SAFETY: `output` came from sceShaccCgCompileProgram and is destroyed once.
        unsafe { sceShaccCgDestroyCompileOutput(output) };
        result
    }

    /// Releases the compiler and stops and unloads the module.
    ///
    /// # Errors
    /// The module manager's code when the module would not stop or unload.
    pub fn unload(self) -> Result<(), Error> {
        let compiler = ManuallyDrop::new(self);
        compiler.stop()
    }

    fn stop(&self) -> Result<(), Error> {
        // SAFETY: the module is loaded; this frees the compiler's internal state.
        unsafe { sceShaccCgReleaseCompiler() };
        // SAFETY: `module` came from sceKernelLoadStartModule and is unloaded once, by `unload` or Drop.
        check("sceKernelStopUnloadModule", unsafe {
            sceKernelStopUnloadModule(
                self.module,
                0,
                core::ptr::null_mut(),
                0,
                core::ptr::null_mut(),
                core::ptr::null_mut(),
            )
        })
        .map(drop)
    }
}

impl Drop for ShaderCompiler {
    fn drop(&mut self) {
        let _ = self.stop();
    }
}

/// libshacccg's allocator callback: the C heap.
unsafe extern "C" fn heap_alloc(size: c_uint) -> *mut c_void {
    // SAFETY: malloc accepts any size and returns null on failure, which libshacccg handles.
    unsafe { malloc(size as usize) }
}

/// libshacccg's free callback: the C heap.
unsafe extern "C" fn heap_free(pointer: *mut c_void) {
    // SAFETY: libshacccg passes back only pointers `heap_alloc` returned, or null.
    unsafe { free(pointer) };
}

/// Copies the program out of a compile output, or gathers its diagnostics.
///
/// # Safety
/// `output` must be a live output of sceShaccCgCompileProgram.
unsafe fn read_output(output: &CompileOutput) -> Result<Vec<u8>, Error> {
    if !output.program_data.is_null() {
        // SAFETY: the compiler reports `program_size` bytes at `program_data`.
        let program = unsafe {
            core::slice::from_raw_parts(output.program_data, output.program_size as usize)
        };
        return Ok(program.to_vec());
    }
    let count = usize::try_from(output.diagnostic_count).unwrap_or(0);
    let mut diagnostics = String::new();
    for index in 0..count {
        // SAFETY: the compiler reports `diagnostic_count` messages at `diagnostics`.
        let message = unsafe { &*output.diagnostics.add(index) };
        if message.message.is_null() {
            continue;
        }
        // SAFETY: checked non-null; messages are NUL-terminated and live as long as the output.
        let text = unsafe { CStr::from_ptr(message.message) }.to_string_lossy();
        let line = if message.location.is_null() {
            0
        } else {
            // SAFETY: checked non-null; the location lives as long as the output.
            unsafe { (*message.location).line_number }
        };
        let _ = write!(diagnostics, "[line {line} code {}] {text}; ", message.code);
    }
    Err(Error::Compile(diagnostics))
}

/// Serves the one in-memory source file for any name the compiler asks for.
unsafe extern "C" fn open_file(
    _file_name: *const c_char,
    _included_from: *const SourceLocation,
    _options: *const CompileOptions,
    _error: *mut *const c_char,
) -> *const SourceFile {
    SOURCE.load(Ordering::Acquire)
}

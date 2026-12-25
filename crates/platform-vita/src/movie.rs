//! Movie playback through `SceAvPlayer`: the file read through a positioned reader, the player's blocks in the film pool
//! the GPU reads, one video frame taken per call, and audio frames fed to their own `sceAudioOut` port.
//!
//! The player's clock is its sound's: it runs as fast as the audio frames are taken. The system has one BGM-type port,
//! the mixer's, so a film's sound goes to a MAIN one, and a film no port takes has its sound taken at its own pace.
//!
//! The start follows the shipped ports: `autoStart` on, no event callback, no `EnableStream` or `Start`
//! (`research/vita-port-lessons.md` "Movies").

use core::ffi::{c_char, c_int, c_void};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};
use std::thread::JoinHandle;
use std::time::Duration;

use vitasdk_sys::{
    SCE_AUDIO_OUT_MODE_STEREO, SCE_AUDIO_OUT_PORT_TYPE_MAIN, SCE_AUDIO_VOLUME_0DB,
    SCE_AUDIO_VOLUME_FLAG_L_CH, SCE_AUDIO_VOLUME_FLAG_R_CH, SCE_SYSMODULE_AVPLAYER,
    SceAudioOutPortType, SceAvPlayerEventReplacement, SceAvPlayerFileReplacement,
    SceAvPlayerFrameInfo, SceAvPlayerHandle, SceAvPlayerMemReplacement, sceAudioOutOpenPort,
    sceAudioOutOutput, sceAudioOutReleasePort, sceAudioOutSetVolume, sceAvPlayerAddSource,
    sceAvPlayerClose, sceAvPlayerCurrentTime, sceAvPlayerGetAudioData, sceAvPlayerGetVideoData,
    sceAvPlayerIsActive, sceAvPlayerPause, sceAvPlayerResume, sceAvPlayerStop,
    sceSysmoduleLoadModule,
};

use codec::{Pcm, Resampler, at_screen_pace};
use texture_memory::{FILM_BLOCKS, FilmPool};

use crate::memory::{GpuBlock, Kind, Mapping, free, memalign};
use crate::{Error, check, log, process_time_us};

// vita-headers declares `autoStart` as a 4-byte SceBool, which puts `defaultLanguage` at 0x44. The firmware module
// reads `autoStart` as one byte at 0x3C and `defaultLanguage` at 0x40, inside a 0x44-byte struct: sceAvPlayerInit
// copies 0x44 bytes and passes the word at 0x40 on as the language (libsceavplayer.suprx text 0xd4e-0xd70). With
// the header's layout the firmware read the padding as the language pointer and crashed copying from it
// (hardware session 2, psp2core-1797640903). Vita3K implements SceAvPlayer itself, so it never ran this code.
#[repr(C)]
struct InitData {
    memory_replacement: SceAvPlayerMemReplacement,
    file_replacement: SceAvPlayerFileReplacement,
    event_replacement: SceAvPlayerEventReplacement,
    debug_level: i32,
    base_priority: u32,
    num_output_video_frame_buffers: i32,
    auto_start: u8,
    reserved: [u8; 3],
    default_language: *const c_char,
}

const _: () = assert!(core::mem::size_of::<InitData>() == 0x44);

unsafe extern "C" {
    #[link_name = "sceAvPlayerInit"]
    fn av_player_init(data: *mut InitData) -> SceAvPlayerHandle;
    // In libSceAvPlayer_stub.a but not in vitasdk-sys's bindings.
    #[link_name = "sceAvPlayerSetLooping"]
    fn av_player_set_looping(handle: SceAvPlayerHandle, looping: c_int) -> c_int;
}

/// Set while a [`Movie`] is open: `SceAvPlayer` keeps its state in module globals.
static OPEN: AtomicBool = AtomicBool::new(false);

/// The open movie's player, which the power callback pauses as the app is suspended ([`hold`]).
static PLAYER: Mutex<Option<Player>> = Mutex::new(None);

struct Player {
    handle: SceAvPlayerHandle,
    paused: bool,
    /// Paused by [`hold`], until the movie is paused or resumed.
    held: bool,
}

fn player() -> MutexGuard<'static, Option<Player>> {
    PLAYER.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Pauses the open movie's player where it stands, when it runs: a suspend may leave its clock running.
pub fn hold() {
    if let Some(player) = player().as_mut().filter(|player| !player.paused) {
        // SAFETY: the handle is live while it is in `PLAYER`.
        let paused = unsafe { sceAvPlayerPause(player.handle) };
        player.held = check("sceAvPlayerPause", paused).is_ok();
        player.paused = player.held;
    }
}

/// Decoder output buffers. Each take hands the previous frame back to the decoder while the GPU may still read the
/// two before it; lessons "Movies" asks for at least 4, and other ports use 5.
const VIDEO_BUFFERS: i32 = 5;
const BASE_PRIORITY: u32 = 0xA0;
/// AAC frames are 1,024 samples, and a port's grain is as long.
const AUDIO_GRAIN: u16 = 1024;
const AUDIO_POLL: Duration = Duration::from_millis(2);
/// `sceAvPlayerAddSource` refuses a name without a known extension; the file callbacks ignore the name.
const SOURCE_NAME: &core::ffi::CStr = c"movie.mp4";

/// Where a film's sound goes.
#[derive(Clone, Copy)]
pub struct SoundRoute {
    /// The port's type and rate, `None` for no port.
    port: Option<(SceAudioOutPortType, u32)>,
    /// Whether sound no port takes is still taken from the player at its own pace.
    is_paced: bool,
}

impl SoundRoute {
    /// A MAIN port, which takes 48 kHz alone.
    pub const FILM: Self = Self {
        port: Some((SCE_AUDIO_OUT_PORT_TYPE_MAIN, 48_000)),
        is_paced: true,
    };
    /// A BGM port, and the sound taken as fast as it comes when the system refuses one: the builds up to `b862882c`.
    #[cfg(feature = "film-bench")]
    pub const SECOND_BGM: Self = Self {
        port: Some((vitasdk_sys::SCE_AUDIO_OUT_PORT_TYPE_BGM, 44_100)),
        is_paced: false,
    };
    /// No port, at the sound's pace: what a refused port leaves.
    #[cfg(feature = "film-bench")]
    pub const NO_PORT: Self = Self {
        port: None,
        is_paced: true,
    };
}

/// The movie's bytes: `len` bytes from `offset` in archive `archive` of a positioned reader.
struct Files {
    storage: Box<dyn res::Storage + Send>,
    archive: u8,
    offset: u64,
    len: u64,
    read_errors: AtomicU32,
    /// The first read that failed, until [`Movie::take_read_error`].
    read_error: Mutex<Option<String>>,
}

/// The memory of every film's blocks, of which [`film_memory`] has the addresses.
static POOL: FilmPool = FilmPool::new();

/// Set for an emulator's run: its decoder asks for less than the Vita's ([`Movie::ask_vita_sizes`]).
static VITA_SIZES: AtomicBool = AtomicBool::new(false);

/// The decoder's work block, as `Vita3K`'s size query has it and as the Vita's does.
const EMULATED_DECODER: usize = 4 << 20;
const VITA_DECODER: usize = 15 << 20;

/// Where each of the pool's blocks lies.
type Addresses = [usize; FILM_BLOCKS.len()];

/// The film pool's addresses, once taken from the kernel.
static BLOCKS: OnceLock<Addresses> = OnceLock::new();

/// The film pool's addresses, its blocks taken from the kernel once and kept until the process ends.
fn film_memory() -> Result<Addresses, Error> {
    static TAKING: Mutex<()> = Mutex::new(());
    let _taking = TAKING.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(&addresses) = BLOCKS.get() {
        return Ok(addresses);
    }
    let mut blocks = Vec::with_capacity(FILM_BLOCKS.len());
    for size in FILM_BLOCKS {
        blocks.push(GpuBlock::new(Kind::Phycont, size, Mapping::Read)?);
    }
    let addresses = core::array::from_fn(|at| blocks[at].base() as usize);
    core::mem::forget(blocks);
    Ok(*BLOCKS.get_or_init(|| addresses))
}

/// One film's blocks in [`POOL`].
struct Frames {
    film: u32,
    /// The pool's blocks.
    addresses: Addresses,
    alloc_failures: AtomicU32,
}

impl Frames {
    fn new() -> Result<Self, Error> {
        static FILMS: AtomicU32 = AtomicU32::new(1);
        Ok(Self {
            film: FILMS.fetch_add(1, Ordering::Relaxed),
            addresses: film_memory()?,
            alloc_failures: AtomicU32::new(0),
        })
    }
}

impl Frames {
    /// The pool's block `address` lies in.
    fn block(&self, address: usize) -> Option<usize> {
        self.addresses
            .iter()
            .zip(FILM_BLOCKS)
            .position(|(&base, size)| (base..base + size).contains(&address))
    }
}

impl Drop for Frames {
    fn drop(&mut self) {
        POOL.forget(self.film);
    }
}

/// What the audio thread saw.
#[derive(Default)]
struct AudioStats {
    frames: AtomicU32,
    /// The timestamp of the audio frame last handed to the port, in the player's ms.
    position_ms: AtomicU64,
    /// Sample frames handed to the port.
    samples: AtomicU64,
    first: Mutex<Option<AudioFormat>>,
    error: Mutex<Option<String>>,
}

/// The format of the first audio frame the player returned.
#[derive(Clone, Copy, Debug)]
pub struct AudioFormat {
    pub channels: u16,
    pub rate: u32,
    /// `SceAvPlayerAudio::size` as the player filled it.
    pub size: u32,
}

/// The audio thread's counts so far.
#[derive(Clone, Debug)]
pub struct AudioReport {
    pub frames: u32,
    /// The timestamp of the audio frame last handed to the port, in the player's ms. A port holds at most one frame
    /// besides the one it plays, so the sound heard is at most two frames (2,048 samples) behind this.
    pub position_ms: u64,
    pub samples: u64,
    pub first: Option<AudioFormat>,
    pub error: Option<String>,
}

/// A decoded video frame: NV12 (`YVU420P2`), padded to 16-pixel multiples. It stays valid until the next
/// [`Movie::take_video`], and the GPU must be done reading it before the take after that.
pub struct VideoFrame {
    pub(crate) data: *mut u8,
    pub width: u32,
    pub height: u32,
    pub timestamp_ms: u64,
}

// SAFETY: `data` points into a film pool block the player owns, not into thread-local state; `Movie` bounds its life.
unsafe impl Send for VideoFrame {}

impl VideoFrame {
    /// The frame's height as the decoder lays it out: 600 lines become 608.
    #[must_use]
    pub const fn padded_height(&self) -> u32 {
        self.height.next_multiple_of(16)
    }

    #[must_use]
    pub const fn padded_width(&self) -> u32 {
        self.width.next_multiple_of(16)
    }
}

struct AudioFeed {
    stop: Arc<AtomicBool>,
    stats: Arc<AudioStats>,
    thread: Option<JoinHandle<()>>,
}

/// The one player, as a film that wants it finds it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlayerState {
    Free,
    /// It plays a film, or holds one opened ahead.
    Open,
    /// The last film's player closes, or frames that still show leave no room for another film.
    Closing,
}

/// The thread closing the last movie.
static CLOSING: Mutex<Option<JoinHandle<()>>> = Mutex::new(None);

fn closing() -> MutexGuard<'static, Option<JoinHandle<()>>> {
    CLOSING.lock().unwrap_or_else(PoisonError::into_inner)
}

/// One playing movie. Only one may be open at a time: `SceAvPlayer` keeps its state in module globals.
///
/// The block its frames show from lives until it drops, so drop it only once the GPU finished every frame that sampled one.
pub struct Movie {
    handle: SceAvPlayerHandle,
    audio: AudioFeed,
    closed: bool,
    // The player reads both through raw pointers until `sceAvPlayerClose`, which the closing thread's own hold outlasts.
    files: Arc<Files>,
    frames: Arc<Frames>,
}

impl Movie {
    /// Starts playing `len` bytes from `offset` of `archive` in `storage`, an H.264 MP4, its sound at linear `gain`.
    ///
    /// # Errors
    /// Another movie still open, no room for it in the film pool ([`Movie::player`]), loading the `SceAvPlayer` module, `sceAvPlayerInit` or `sceAvPlayerAddSource`
    /// failing.
    pub fn open<S: res::Storage + Send + 'static>(
        storage: S,
        archive: u8,
        offset: u64,
        len: u64,
        gain: f32,
    ) -> Result<Self, Error> {
        Self::open_on(SoundRoute::FILM, storage, archive, offset, len, gain)
    }

    /// [`Movie::open`] with its sound sent to `route`.
    ///
    /// # Errors
    /// As [`Movie::open`].
    pub fn open_on<S: res::Storage + Send + 'static>(
        route: SoundRoute,
        storage: S,
        archive: u8,
        offset: u64,
        len: u64,
        gain: f32,
    ) -> Result<Self, Error> {
        let last = closing().take();
        if let Some(closing) = last {
            // A panic there would have ended the process.
            let _ = closing.join();
        }
        if OPEN.swap(true, Ordering::AcqRel) {
            return Err(Error::Invalid("another movie is open"));
        }
        if !POOL.has_room() {
            OPEN.store(false, Ordering::Release);
            return Err(Error::Invalid("the film pool has no room"));
        }
        Self::start(route, storage, archive, offset, len, gain)
            .inspect_err(|_| OPEN.store(false, Ordering::Release))
    }

    fn start<S: res::Storage + Send + 'static>(
        route: SoundRoute,
        storage: S,
        archive: u8,
        offset: u64,
        len: u64,
        gain: f32,
    ) -> Result<Self, Error> {
        // SceAvPlayer is an optional system module: until it is loaded its imports stay unresolved, and
        // sceAvPlayerInit jumps to address 0 on hardware. Vita3K resolves them regardless.
        // SAFETY: no pointers, no preconditions.
        check("sceSysmoduleLoadModule", unsafe {
            sceSysmoduleLoadModule(SCE_SYSMODULE_AVPLAYER)
        })?;
        let files = Arc::new(Files {
            storage: Box::new(storage),
            archive,
            offset,
            len,
            read_errors: AtomicU32::new(0),
            read_error: Mutex::new(None),
        });
        let frames = Arc::new(Frames::new()?);
        let mut init = InitData {
            memory_replacement: SceAvPlayerMemReplacement {
                objectPointer: Arc::as_ptr(&frames).cast_mut().cast(),
                allocate: Some(memory_alloc),
                deallocate: Some(memory_free),
                allocateTexture: Some(frame_alloc),
                deallocateTexture: Some(frame_free),
            },
            file_replacement: SceAvPlayerFileReplacement {
                objectPointer: Arc::as_ptr(&files).cast_mut().cast(),
                open: Some(file_open),
                close: Some(file_close),
                readOffset: Some(file_read),
                size: Some(file_size),
            },
            event_replacement: SceAvPlayerEventReplacement {
                objectPointer: core::ptr::null_mut(),
                eventCallback: None,
            },
            debug_level: 0,
            base_priority: BASE_PRIORITY,
            num_output_video_frame_buffers: VIDEO_BUFFERS,
            auto_start: 1,
            reserved: [0; 3],
            default_language: c"en".as_ptr(),
        };
        // SAFETY: every callback matches its contract, and both object pointers are held by the returned Movie, then by
        // the thread that closes the player.
        let handle = unsafe { av_player_init(&raw mut init) };
        // The firmware module returns a pointer to its player, which is negative as an i32, and null on failure.
        if handle == 0 {
            return Err(Error::Invalid("sceAvPlayerInit returned no player"));
        }
        let stats = Arc::new(AudioStats::default());
        let mut movie = Self {
            handle,
            audio: AudioFeed {
                stop: Arc::new(AtomicBool::new(false)),
                stats: Arc::clone(&stats),
                thread: None,
            },
            closed: false,
            files,
            frames,
        };
        // SAFETY: the handle is live and the name is NUL-terminated.
        check("sceAvPlayerAddSource", unsafe {
            sceAvPlayerAddSource(handle, SOURCE_NAME.as_ptr())
        })?;
        *player() = Some(Player {
            handle,
            paused: false,
            held: false,
        });
        let stop = Arc::clone(&movie.audio.stop);
        movie.audio.thread = Some(std::thread::spawn(move || {
            feed_audio(handle, route, gain, &stop, &stats);
        }));
        Ok(movie)
    }

    /// The next decoded frame when one is due, handing the previous one back to the decoder.
    pub fn take_video(&mut self) -> Option<VideoFrame> {
        if self.closed {
            return None;
        }
        // SAFETY: SceAvPlayerFrameInfo is plain data the call fills.
        let mut info: SceAvPlayerFrameInfo = unsafe { core::mem::zeroed() };
        // SAFETY: the handle is live and `info` is writable.
        let got = unsafe { sceAvPlayerGetVideoData(self.handle, &raw mut info) };
        if got == 0 || info.pData.is_null() {
            return None;
        }
        if let Some(block) = self.frames.block(info.pData as usize) {
            POOL.show(block);
        }
        // SAFETY: a video frame fills the `video` member of the details union.
        let video = unsafe { info.details.video };
        Some(VideoFrame {
            data: info.pData,
            width: video.width,
            height: video.height,
            timestamp_ms: info.timeStamp,
        })
    }

    /// Plays the movie again from the start each time it ends.
    ///
    /// # Errors
    /// `sceAvPlayerSetLooping` failing.
    pub fn set_looping(&mut self, looping: bool) -> Result<(), Error> {
        if self.closed {
            return Ok(());
        }
        // SAFETY: the handle is live.
        check("sceAvPlayerSetLooping", unsafe {
            av_player_set_looping(self.handle, c_int::from(looping))
        })
        .map(drop)
    }

    /// Stops the player's clock: no new frame comes due until [`Movie::resume`].
    ///
    /// # Errors
    /// `sceAvPlayerPause` failing.
    pub fn pause(&mut self) -> Result<(), Error> {
        if self.closed {
            return Ok(());
        }
        let mut player = player();
        // SAFETY: the handle is live.
        check("sceAvPlayerPause", unsafe { sceAvPlayerPause(self.handle) })?;
        if let Some(player) = player.as_mut() {
            player.paused = true;
            player.held = false;
        }
        drop(player);
        Ok(())
    }

    /// Restarts the player's clock where [`Movie::pause`] stopped it.
    ///
    /// # Errors
    /// `sceAvPlayerResume` failing.
    pub fn resume(&mut self) -> Result<(), Error> {
        if self.closed {
            return Ok(());
        }
        let mut player = player();
        // SAFETY: the handle is live.
        check("sceAvPlayerResume", unsafe {
            sceAvPlayerResume(self.handle)
        })?;
        if let Some(player) = player.as_mut() {
            player.paused = false;
            player.held = false;
        }
        drop(player);
        Ok(())
    }

    /// Whether a suspend paused it and nothing has resumed it since.
    #[must_use]
    pub fn held(&self) -> bool {
        !self.closed && player().as_ref().is_some_and(|player| player.held)
    }

    /// The player's own time.
    #[must_use]
    pub fn time_ms(&self) -> u64 {
        if self.closed {
            return 0;
        }
        // SAFETY: the handle is live.
        unsafe { sceAvPlayerCurrentTime(self.handle) }
    }

    /// False once the player has played to the end or failed.
    #[must_use]
    pub fn is_active(&self) -> bool {
        // SAFETY: the handle is live until `closed`.
        !self.closed && unsafe { sceAvPlayerIsActive(self.handle) != 0 }
    }

    #[must_use]
    pub fn audio(&self) -> AudioReport {
        let stats = &self.audio.stats;
        AudioReport {
            frames: stats.frames.load(Ordering::Relaxed),
            position_ms: stats.position_ms.load(Ordering::Relaxed),
            samples: stats.samples.load(Ordering::Relaxed),
            first: *stats.first.lock().unwrap_or_else(PoisonError::into_inner),
            error: stats
                .error
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .clone(),
        }
    }

    /// File reads the positioned reader failed.
    #[must_use]
    pub fn read_errors(&self) -> u32 {
        self.files.read_errors.load(Ordering::Relaxed)
    }

    /// The movie's first failed read, once.
    #[must_use]
    pub fn take_read_error(&self) -> Option<String> {
        self.files
            .read_error
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take()
    }

    /// Why the film's sound is not heard, once.
    #[must_use]
    pub fn take_audio_error(&self) -> Option<String> {
        self.audio
            .stats
            .error
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take()
    }

    /// Decoder frame allocations that failed or came back misaligned.
    #[must_use]
    pub fn frame_alloc_failures(&self) -> u32 {
        self.frames.alloc_failures.load(Ordering::Relaxed)
    }
}

impl Movie {
    /// Takes the film pool from the kernel, before the pictures take its addresses.
    ///
    /// # Errors
    /// The kernel's refusal.
    pub fn reserve() -> Result<(), Error> {
        film_memory().map(drop)
    }

    /// Gives the decoder's block the size it has on the Vita, where an emulator's asks for less.
    pub fn ask_vita_sizes() {
        VITA_SIZES.store(true, Ordering::Relaxed);
    }

    /// What the next [`Movie::open`] would meet. It never waits.
    #[must_use]
    pub fn player() -> PlayerState {
        if OPEN.load(Ordering::Acquire) {
            return PlayerState::Open;
        }
        let closed = closing().as_ref().is_none_or(JoinHandle::is_finished);
        if closed && POOL.has_room() {
            PlayerState::Free
        } else {
            PlayerState::Closing
        }
    }

    /// The film pool's bytes no film holds, none before it is taken.
    #[must_use]
    pub fn free_pool_bytes() -> usize {
        BLOCKS.get().map_or(0, |_| POOL.free_bytes())
    }

    /// Closes the player, so another movie may open. The last frame taken stays readable until the movie drops.
    ///
    /// The audio thread's last wait and the player's own stop took 16 to 57 ms in `Vita3K`, so a thread of their own does
    /// them; [`Movie::player`] tells when it is done.
    pub fn close(&mut self) {
        if std::mem::replace(&mut self.closed, true) {
            return;
        }
        // From here the power callback finds no player to pause.
        *player() = None;
        self.audio.stop.store(true, Ordering::Release);
        let (handle, audio) = (self.handle, self.audio.thread.take());
        let held = (Arc::clone(&self.files), Arc::clone(&self.frames));
        *closing() = Some(std::thread::spawn(move || {
            let started = process_time_us();
            // The audio thread polls a decoder pointer that the stop clears, so it is joined first.
            if let Some(audio) = audio {
                let _ = audio.join();
            }
            // SAFETY: the handle is live, no other thread uses it now, and it is closed once.
            unsafe {
                sceAvPlayerStop(handle);
                sceAvPlayerClose(handle);
            }
            POOL.close(held.1.film);
            let took = process_time_us() - started;
            log(&format!("marie: film player closed in {took} us"));
            drop(held);
        }));
        OPEN.store(false, Ordering::Release);
    }
}

impl Drop for Movie {
    fn drop(&mut self) {
        self.close();
    }
}

/// A port's volume is linear, `SCE_AUDIO_VOLUME_0DB` at gain 1.
fn set_volume(port: c_int, gain: f32) -> Result<(), Error> {
    // In range: the gain is clamped to 0-1, so the volume to 0-32768.
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_precision_loss,
        reason = "0-32768, exact in f32"
    )]
    let volume = (gain.clamp(0.0, 1.0) * SCE_AUDIO_VOLUME_0DB as f32).round() as c_int;
    let mut volumes = [volume; 2];
    // SAFETY: an open port; the call reads one volume per flagged channel.
    check("sceAudioOutSetVolume", unsafe {
        sceAudioOutSetVolume(
            port,
            SCE_AUDIO_VOLUME_FLAG_L_CH | SCE_AUDIO_VOLUME_FLAG_R_CH,
            volumes.as_mut_ptr(),
        )
    })
    .map(drop)
}

/// An open port and what waits for it, at the port's rate. The film's sound is stretched to the screen's pace
/// ([`at_screen_pace`]): the player's clock follows its sound, so its pictures keep to the story's clock too.
struct FilmPort {
    port: c_int,
    resampler: Resampler,
    waiting: Vec<i16>,
}

impl FilmPort {
    fn open(kind: SceAudioOutPortType, rate: u32, gain: f32) -> Result<Self, Error> {
        let frequency = c_int::try_from(rate).map_err(|_| Error::Invalid("rate too large"))?;
        // SAFETY: plain values; the port is released in Drop.
        let port = check("sceAudioOutOpenPort", unsafe {
            sceAudioOutOpenPort(
                kind,
                AUDIO_GRAIN.into(),
                frequency,
                SCE_AUDIO_OUT_MODE_STEREO,
            )
        })?;
        let film = Self {
            port,
            resampler: Resampler::new(at_screen_pace(rate)),
            waiting: Vec::new(),
        };
        set_volume(port, gain)?;
        Ok(film)
    }

    /// Queues `samples`, 16-bit stereo at `rate`, and blocks while the port plays the grains before them.
    fn play(&mut self, samples: &[u8], rate: u32) -> Result<(), Error> {
        let floats: Vec<f32> = samples
            .as_chunks()
            .0
            .iter()
            .map(|&sample| f32::from(i16::from_le_bytes(sample)) / 32_768.0)
            .collect();
        let from = Pcm { rate, channels: 2 };
        self.waiting
            .extend_from_slice(self.resampler.process(from, &floats));
        let grain = usize::from(AUDIO_GRAIN) * 2;
        let whole = self.waiting.len() / grain * grain;
        for samples in self.waiting[..whole].chunks_exact(grain) {
            // SAFETY: `samples` is one stereo grain, which the call copies out before it returns.
            check("sceAudioOutOutput", unsafe {
                sceAudioOutOutput(self.port, samples.as_ptr().cast())
            })?;
        }
        self.waiting.drain(..whole);
        Ok(())
    }
}

impl Drop for FilmPort {
    fn drop(&mut self) {
        // SAFETY: the port was opened in `open` and is released once, here.
        unsafe { sceAudioOutReleasePort(self.port) };
    }
}

fn feed_audio(
    handle: SceAvPlayerHandle,
    route: SoundRoute,
    gain: f32,
    stop: &AtomicBool,
    stats: &AudioStats,
) {
    let mut port: Option<FilmPort> = None;
    // When the sound no port took would have played out.
    let mut unheard_until = 0;
    let fail = |error: String| {
        stats
            .error
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get_or_insert(error);
    };
    while !stop.load(Ordering::Acquire) {
        // SAFETY: SceAvPlayerFrameInfo is plain data the call fills.
        let mut info: SceAvPlayerFrameInfo = unsafe { core::mem::zeroed() };
        // SAFETY: the handle stays live until Drop joins this thread.
        let got = unsafe { sceAvPlayerGetAudioData(handle, &raw mut info) };
        if got == 0 || info.pData.is_null() {
            std::thread::sleep(AUDIO_POLL);
            continue;
        }
        stats.frames.fetch_add(1, Ordering::Relaxed);
        // SAFETY: an audio frame fills the `audio` member of the details union.
        let audio = unsafe { info.details.audio };
        stats
            .first
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get_or_insert(AudioFormat {
                channels: audio.channelCount,
                rate: audio.sampleRate,
                size: audio.size,
            });
        // SAFETY: a stereo frame holds 1,024 16-bit samples a channel and stays valid until the next GetAudioData.
        let samples = (audio.channelCount == 2).then(|| unsafe {
            core::slice::from_raw_parts(
                info.pData.cast_const(),
                usize::from(AUDIO_GRAIN) * 2 * size_of::<i16>(),
            )
        });
        let heard = samples
            .ok_or_else(|| format!("audio frame with {} channels", audio.channelCount))
            .and_then(|samples| {
                if port.is_none()
                    && let Some((kind, rate)) = route.port
                {
                    port =
                        Some(FilmPort::open(kind, rate, gain).map_err(|error| error.to_string())?);
                }
                let Some(port) = &mut port else {
                    return Err("no port".to_owned());
                };
                port.play(samples, audio.sampleRate)
                    .map_err(|error| error.to_string())
            });
        if let Err(error) = heard {
            fail(error);
            // A standby can end a port, so the next frame opens another.
            port = None;
            if route.is_paced {
                let frame_us =
                    u64::from(AUDIO_GRAIN) * 1_001_000 / u64::from(audio.sampleRate.max(1));
                let now = process_time_us();
                unheard_until = unheard_until.max(now) + frame_us;
                std::thread::sleep(Duration::from_micros(unheard_until - now));
            }
            continue;
        }
        stats.position_ms.store(info.timeStamp, Ordering::Relaxed);
        stats
            .samples
            .fetch_add(AUDIO_GRAIN.into(), Ordering::Relaxed);
    }
}

/// The player's general allocations: the C heap.
unsafe extern "C" fn memory_alloc(_object: *mut c_void, alignment: u32, size: u32) -> *mut c_void {
    // SAFETY: memalign takes any power-of-two alignment and returns null on failure, which the player handles.
    unsafe { memalign(alignment.max(8) as usize, size as usize) }
}

unsafe extern "C" fn memory_free(_object: *mut c_void, pointer: *mut c_void) {
    // SAFETY: the player frees only what `memory_alloc` returned, or null.
    unsafe { free(pointer) };
}

unsafe extern "C" fn frame_alloc(object: *mut c_void, alignment: u32, size: u32) -> *mut c_void {
    // SAFETY: the object pointer is the Movie's `Frames`, alive until the player closes.
    let frames = unsafe { &*object.cast::<Frames>() };
    let size = match size as usize {
        EMULATED_DECODER if VITA_SIZES.load(Ordering::Relaxed) => VITA_DECODER,
        size => size,
    };
    let address = POOL
        .take(frames.film, size)
        .map(|block| frames.addresses[block]);
    let Some(address) = address.filter(|address| address.is_multiple_of(alignment.max(1) as usize))
    else {
        frames.alloc_failures.fetch_add(1, Ordering::Relaxed);
        return core::ptr::null_mut();
    };
    address as *mut c_void
}

unsafe extern "C" fn frame_free(object: *mut c_void, pointer: *mut c_void) {
    // SAFETY: as in `frame_alloc`.
    let frames = unsafe { &*object.cast::<Frames>() };
    if let Some(block) = frames.block(pointer as usize) {
        POOL.give(block);
    }
}

const unsafe extern "C" fn file_open(_object: *mut c_void, _name: *const c_char) -> c_int {
    0
}

const unsafe extern "C" fn file_close(_object: *mut c_void) -> c_int {
    0
}

unsafe extern "C" fn file_read(
    object: *mut c_void,
    buffer: *mut u8,
    position: u64,
    length: u32,
) -> c_int {
    // SAFETY: the object pointer is the Movie's `Files` box, alive until the player closes.
    let files = unsafe { &*object.cast::<Files>() };
    let Some(rest) = files.len.checked_sub(position) else {
        return -1;
    };
    let Ok(len) = usize::try_from(u64::from(length).min(rest)) else {
        return -1;
    };
    if len == 0 {
        return 0;
    }
    // SAFETY: the player hands a buffer writable for `length` >= `len` bytes for the duration of the call.
    let buf = unsafe { core::slice::from_raw_parts_mut(buffer, len) };
    if let Err(error) = files
        .storage
        .read_at(files.archive, files.offset + position, buf)
    {
        if files.read_errors.fetch_add(1, Ordering::Relaxed) == 0 {
            *files
                .read_error
                .lock()
                .unwrap_or_else(PoisonError::into_inner) = Some(error);
        }
        return -1;
    }
    c_int::try_from(len).unwrap_or(c_int::MAX)
}

unsafe extern "C" fn file_size(object: *mut c_void) -> u64 {
    // SAFETY: as in `file_read`.
    unsafe { &*object.cast::<Files>() }.len
}

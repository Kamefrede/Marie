//! Marie on the Vita. A player's run reads `ux0:data/marie/dies-irae/` and writes only saves and `log.txt` there. When
//! `ux0:data/marie-bench/bench` exists, the run is a benchmark: it reads that folder instead, with its control files,
//! and writes its logs to `out/`.

#[cfg(any(target_os = "vita", test))]
mod error_log;
#[cfg(any(target_os = "vita", test))]
#[cfg(any(target_os = "vita", test))]
mod film_sync;
#[cfg(any(target_os = "vita", test))]
mod message_box;
#[cfg(any(target_os = "vita", test))]
mod one_player;
#[cfg(any(target_os = "vita", test))]
mod outage;
#[cfg(any(target_os = "vita", test))]
mod pad;
#[cfg(any(target_os = "vita", test))]
#[cfg(any(target_os = "vita", test))]
mod repeat;
#[cfg(any(target_os = "vita", test))]
mod screen_clock;
#[cfg(target_os = "vita")]
mod sound;
#[cfg(any(target_os = "vita", test))]
mod spool;
#[cfg(any(target_os = "vita", test))]
mod swap_bakes;
#[cfg(any(target_os = "vita", test))]
#[cfg(target_os = "vita")]
mod vita {
    use std::cell::Cell;
    use std::collections::HashMap;
    use std::ffi::CStr;
    use std::fs::{self, File};
    use std::io::{BufWriter, Write as _};
    use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering};
    use std::sync::{Arc, Mutex, PoisonError, mpsc};

    use crate::film_sync::{self, FilmSync};
    use engine::dialog::{Edit, Parsed};
    use engine::residency::{PICTURE_BUDGET, PICTURE_ESTIMATE, Residency};
    use engine::{Engine, Found, Input, MaskError, Pictures, StoryPicture, Upload};
    use format::dzi::Dzi;
    use format::exec::Exec;
    use format::libp::Entry;
    use format::pack::{BlockFormat, EMPTY, Tile as PackTile};
    use format::svg;
    use format::tf::{Aspect, Transform};
    use gfx::{HEIGHT, Renderer as _, Target, TextureId, WIDTH};
    use platform_vita::{
        Archives, Controls, Keyboard, Message, Movie, PlayerState, Renderer, SceIo, TexelFormat,
        TextureMemory, VideoFrame, exit_process, free_memory, log, place_background_thread,
        place_current_thread, process_time_us, site, vcount, wait_vblank,
    };
    use res::manifest::MANIFEST;
    use res::pack::PackLoad;
    use res::picture::{self, Kind};
    use res::{Chunk, Queue, Source as _, Storage, Vfs, next_chunk};
    use scene::page::{BAKES_AHEAD, Story};
    use scene::story::Fonts;
    use scene::text::{FONT, Labels};
    use scene::{Content, Layer, Tile, Tween};
    use trace::Writer;

    use crate::error_log::{self, Repeats};
    use crate::message_box;
    use crate::one_player::{self, OnePlayer, Turn};
    use crate::screen_clock::{Pace, ScreenClock};
    use crate::spool::{Spool, Spooled};

    const PLAYER_DIR: &str = "ux0:data/marie/dies-irae";
    const BENCH_DIR: &str = "ux0:data/marie-bench";
    const BENCH_MARKER: &str = "ux0:data/marie-bench/bench";
    const OUT: &str = "ux0:data/marie-bench/out";
    const SAVES: &str = "ux0:data/marie/dies-irae/saves";
    const DEFAULT_FRAMES: u64 = 3000;
    static BENCH: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    const ERROR_LOG: &str = "ux0:data/marie/dies-irae/log.txt";
    const VERSION: &str = env!("CARGO_PKG_VERSION");
    const FATAL: &str =
        "The game stopped on an error.\nIts details are in ux0:data/marie/dies-irae/log.txt.";
    const LEVEL: usize = 0;
    const CORE_0: i32 = 0x10000;
    const CORE_1: i32 = 0x20000;
    const CORE_2: i32 = 0x40000;
    const FRAME_PRIORITY: i32 = 96;
    const IO_PRIORITY: i32 = 140;
    const WORKER_PRIORITY: i32 = 160;
    /// Below the sound and the loads, whose delays a player would notice.
    const FILES_PRIORITY: i32 = 170;
    const SPOOL_PRIORITY: i32 = 180;
    /// Below every other thread, because a picture is already on the screen while its exact copy is made. An exact
    /// copy is the uncompressed version that replaces a block-compressed picture.
    const EXACT_PRIORITY: i32 = 190;
    /// One core alone takes longer over a background than the black screen of a load lasts.
    const EXACT_CORES: [i32; 3] = [CORE_2, CORE_1, CORE_0];
    const DZI_PITCH: u32 = 256;
    const CHUNK: u32 = 256 * 1024;
    const CHUNKS_AHEAD: usize = 2;
    /// The longest wait for a movie's first frame. The Vita shows it about 0.5 s after the open.
    const FIRST_FRAME_US: u64 = 2_000_000;
    const MOVIE_HEAD: usize = 64 * 1024;
    const FRAMES_HEAD: usize = 4096;

    #[global_allocator]
    static ALLOC: platform_vita::LoggingAlloc = platform_vita::LoggingAlloc;

    static MOVIE_GAIN: AtomicU32 = AtomicU32::new(audio::Volumes::PC.movie_gain().to_bits());

    fn bench() -> bool {
        *BENCH.get_or_init(|| fs::exists(BENCH_MARKER).unwrap_or(false))
    }

    fn dir() -> &'static str {
        if bench() { BENCH_DIR } else { PLAYER_DIR }
    }

    fn control(name: &str) -> Option<String> {
        bench().then(|| format!("{BENCH_DIR}/{name}"))
    }

    static REPORTED: Mutex<Option<Repeats>> = Mutex::new(None);

    enum ToLog {
        Line(String),
        Finish(mpsc::Sender<()>),
    }

    /// The thread that writes [`ERROR_LOG`], because writing a line to the card takes tens of ms.
    static LOG_THREAD: std::sync::OnceLock<mpsc::Sender<ToLog>> = std::sync::OnceLock::new();

    fn start_log_thread() {
        let (sender, lines) = mpsc::channel();
        std::thread::spawn(move || {
            place_files_thread();
            for message in lines {
                match message {
                    ToLog::Line(line) => write_error(&line),
                    ToLog::Finish(done) => drop(done.send(())),
                }
            }
        });
        drop(LOG_THREAD.set(sender));
    }

    fn finish_log() {
        let (done, finished) = mpsc::channel();
        if let Some(thread) = LOG_THREAD.get()
            && thread.send(ToLog::Finish(done)).is_ok()
        {
            let _ = finished.recv_timeout(std::time::Duration::from_secs(1));
        }
    }

    fn place_files_thread() {
        if let Err(error) = place_current_thread(CORE_1, FILES_PRIORITY) {
            log(&format!("marie: file thread placement: {error}"));
        }
    }

    fn write_error(line: &str) {
        drop(fs::create_dir_all(PLAYER_DIR));
        if let Err(error) = error_log::append(ERROR_LOG, &format!("marie {VERSION}: {line}")) {
            log(&format!("marie: {ERROR_LOG}: {error}"));
        }
    }

    pub fn report(line: &str) {
        let due = REPORTED
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get_or_insert_default()
            .due(line, process_time_us());
        if !due {
            return;
        }
        log(&format!("marie: {line}"));
        let unsent = LOG_THREAD
            .get()
            .is_none_or(|thread| thread.send(ToLog::Line(line.to_owned())).is_err());
        if unsent {
            write_error(line);
        }
    }

    fn report_store_errors(engine: &mut Engine<'_>) {
        for error in engine.run.store_errors.drain(..) {
            report(&error);
        }
    }

    static REPORTED_ONCE: Mutex<std::collections::BTreeSet<String>> =
        Mutex::new(std::collections::BTreeSet::new());

    /// Reports each key once a run, because the engine asks again on each frame the picture is drawn.
    fn report_load(key: &str, error: &str) {
        report_once(key, &format!("load {key}: {error}"));
    }

    /// [`report_load`], silent on a mask or a character no archive holds: the script misnames a few of each, and the
    /// PC game draws nothing for them either.
    fn report_picture(vfs: &Vfs<Archives>, key: &str, error: &str) {
        let lacks = |path: &str| vfs.lookup(path).is_none();
        let absent = key.strip_prefix("mask:").map_or_else(
            || key.starts_with("data/picture/chara/") && lacks(key),
            |name| lacks(&mask_path(name)),
        );
        if !absent {
            report_load(key, error);
        }
    }

    fn report_once(about: &str, line: &str) {
        let first = REPORTED_ONCE
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(about.to_owned());
        if first {
            report(line);
        }
    }

    pub fn main() {
        // Draws nothing, because the frame thread may hold the renderer in the middle of a frame. Ends the process
        // itself, because the abort that follows a panic shows the player a system error screen.
        std::panic::set_hook(Box::new(|info| {
            let line = format!("panic {info}");
            log(&format!("marie: {line}"));
            finish_log();
            write_error(&line);
            if bench() {
                drop(fs::write(
                    format!("{OUT}/panic.txt"),
                    format!("marie: {line}"),
                ));
            }
            exit_process();
        }));
        start_log_thread();
        log(&format!(
            "marie: {} run from {}",
            if bench() { "benchmark" } else { "player's" },
            dir()
        ));
        let mut spool = bench().then(|| {
            Spool::start(|| {
                if let Err(error) = place_current_thread(CORE_1, SPOOL_PRIORITY) {
                    log(&format!("marie: spool thread placement: {error}"));
                }
                site(c"spool");
            })
        });
        match run(&mut spool) {
            Ok(summary) => log(&format!("marie: end ok, {summary}")),
            Err(Fatal::Unshown(error)) => report(&format!("end fatal {error}")),
            Err(Fatal::Shown) => log("marie: end after the message box"),
        }
        if let Some(spool) = spool {
            if let Err(error) = spool.finish() {
                log(&format!("marie: output files: {error}"));
            }
            if let Err(error) = fs::write(format!("{OUT}/done.txt"), "done\n") {
                log(&format!("marie: done.txt: {error}"));
            }
        }
        finish_log();
        exit_process();
    }

    enum Decoded {
        Picture {
            memory: TextureMemory,
            layouts: Vec<(usize, u32, u32, TexelFormat)>,
            grid: Vec<u16>,
            cols: u32,
            picture: [u32; 2],
            scale: [f32; 2],
            offset: [f32; 2],
            standard: Option<scene::Reframe>,
            source: Option<(String, Option<f32>)>,
        },
        Fill {
            colour: [u8; 4],
            rect: [f32; 4],
            scale: [f32; 2],
            offset: [f32; 2],
        },
        Text(String),
        Dialog(&'static Parsed),
        Story(Option<Arc<StoryPicture>>),
        Movie(Movie, (u32, u32), u64, Vec<u64>),
        PlayerTaken,
        NotOpened(String),
        NoMemory(String),
        Upload(TextureMemory, [u32; 2]),
        Frames {
            memory: TextureMemory,
            frames: format::frames::Frames,
        },
        /// Padded by [`scene::pad_mask`], one texel wider and taller.
        Mask {
            memory: TextureMemory,
            size: [u32; 2],
        },
        Rgba {
            memory: TextureMemory,
            width: u32,
            height: u32,
            place: ([f32; 2], [f32; 2]),
        },
    }

    type Inflated = (
        TextureMemory,
        Vec<(usize, u32, u32, TexelFormat)>,
        Vec<u16>,
        u32,
    );

    type Exact = (TextureMemory, Vec<(usize, u32, u32, TexelFormat)>);

    enum NoCopy {
        Memory(String),
        Failed(String),
    }

    impl From<String> for NoCopy {
        fn from(error: String) -> Self {
            Self::Failed(error)
        }
    }

    impl From<&str> for NoCopy {
        fn from(error: &str) -> Self {
            Self::Failed(error.to_owned())
        }
    }

    struct ExactWait {
        since: u64,
        held: Option<(u64, &'static str)>,
    }

    struct ExactJob {
        key: String,
        dzi: String,
        blur: Option<f32>,
        bytes: usize,
        kept: Arc<Vec<bool>>,
    }

    struct ExactCutting {
        dzi: String,
        names: Vec<Option<String>>,
        cut: codec::tiles::ExactCut,
        memory: Mutex<TextureMemory>,
        heap_peak: AtomicUsize,
    }

    impl ExactCutting {
        fn run(&self, vfs: &Vfs<Archives>) -> Result<(), String> {
            let cell = |n: usize| -> Result<Option<codec::tiles::Level>, String> {
                let Some(Some(name)) = self.names.get(n) else {
                    return Ok(None);
                };
                let stem = format::dzi::tile_stem(&self.dzi, name);
                let mut rgba = Vec::new();
                let [width, height] = decode_tile(vfs, &stem, &mut rgba)?;
                self.heap_peak.fetch_max(heap_used(), Ordering::Relaxed);
                Ok(Some(codec::tiles::Level {
                    width,
                    height,
                    rgba,
                }))
            };
            self.cut.run(cell, |at, tile| {
                let mut memory = self.memory.lock().map_err(|error| error.to_string())?;
                put_tile(&mut memory, at, tile)
            })
        }
    }

    fn put_tile(memory: &mut TextureMemory, at: usize, tile: &[u8]) -> Result<(), String> {
        memory
            .bytes()
            .get_mut(at..at + tile.len())
            .ok_or("the exact tiles do not fit their texture memory")?
            .copy_from_slice(tile);
        Ok(())
    }

    struct ExactHelpers {
        cuttings: Vec<mpsc::Sender<Arc<ExactCutting>>>,
        done: mpsc::Receiver<Result<(), String>>,
    }

    impl ExactHelpers {
        fn start(vfs: &Arc<Vfs<Archives>>) -> Self {
            let (finished, done) = mpsc::channel();
            let cuttings = EXACT_CORES[1..]
                .iter()
                .map(|&core| {
                    let (cuttings, receiver) = mpsc::channel::<Arc<ExactCutting>>();
                    let (vfs, finished) = (Arc::clone(vfs), finished.clone());
                    std::thread::spawn(move || {
                        if let Err(error) = place_background_thread(core, EXACT_PRIORITY) {
                            log(&format!("marie: exact helper placement: {error}"));
                        }
                        while let Ok(cutting) = receiver.recv() {
                            let cut = cutting.run(&vfs);
                            drop(cutting);
                            if finished.send(cut).is_err() {
                                return;
                            }
                        }
                    });
                    cuttings
                })
                .collect();
            Self { cuttings, done }
        }

        fn cut(&self, vfs: &Vfs<Archives>, cutting: &Arc<ExactCutting>) -> Result<(), String> {
            let stopped = "an exact helper has stopped";
            for helper in &self.cuttings {
                helper.send(Arc::clone(cutting)).map_err(|_| stopped)?;
            }
            let own = cutting.run(vfs);
            self.cuttings.iter().try_fold(own, |done, _| {
                Ok::<_, String>(done.and(self.done.recv().map_err(|_| stopped)?))
            })?
        }
    }

    struct ExactSource {
        dzi: String,
        blur: Option<f32>,
        textures: Vec<TextureId>,
        bytes: usize,
        kept: Arc<Vec<bool>>,
    }

    enum Slot {
        Loading,
        Layer(Layer),
        Mask(scene::Mask),
        Text(String),
        Dialog(&'static Parsed),
        Story(Option<Arc<StoryPicture>>),
        Failed(String),
    }

    impl Slot {
        fn textures(&self) -> Vec<TextureId> {
            match self {
                Self::Layer(layer) => layer.tiles().iter().map(|tile| tile.texture).collect(),
                Self::Mask(mask) => vec![mask.texture],
                Self::Text(_)
                | Self::Dialog(_)
                | Self::Story(_)
                | Self::Loading
                | Self::Failed(_) => Vec::new(),
            }
        }
    }

    #[derive(Clone)]
    enum Job {
        Picture(String),
        Mask(String),
        Chara(String),
        Svg(String),
        Dialog(String, Edit),
        Screen(String),
        ScreenMovie(String),
        Story(String),
        StorySvg(String),
        Upload(Upload, [u32; 2], Vec<u8>),
    }

    const UPLOAD: &str = "upload:";

    fn upload_key(upload: Upload) -> String {
        format!("{UPLOAD}{}", upload.0)
    }

    impl Job {
        const fn site(&self) -> &'static CStr {
            match self {
                Self::Picture(_) => c"decode picture",
                Self::Mask(_) => c"decode mask",
                Self::Chara(_) => c"decode chara",
                Self::Svg(_) | Self::Dialog(..) => c"decode screen SVG",
                Self::Screen(_) => c"decode screen",
                Self::Story(_) => c"decode story picture",
                Self::ScreenMovie(_) => c"decode screen movie",
                Self::StorySvg(_) => c"decode story SVG",
                Self::Upload(..) => c"thumbnail",
            }
        }

        const fn estimate(&self) -> usize {
            match self {
                Self::Svg(_) | Self::Dialog(..) | Self::StorySvg(_) | Self::Upload(..) => 0,
                Self::Picture(_)
                | Self::Mask(_)
                | Self::Chara(_)
                | Self::Screen(_)
                | Self::Story(_)
                | Self::ScreenMovie(_) => PICTURE_ESTIMATE,
            }
        }

        fn key(&self) -> String {
            match self {
                Self::Picture(name) => format!("picture:{name}"),
                Self::Mask(name) => format!("mask:{name}"),
                Self::Dialog(path, edit) => format!("dialog:{edit:?}:{path}"),
                Self::StorySvg(name) => format!("story:{name}"),
                Self::ScreenMovie(path) => format!("movie:{path}"),
                Self::Upload(upload, ..) => upload_key(*upload),
                Self::Chara(path) | Self::Svg(path) | Self::Screen(path) | Self::Story(path) => {
                    path.clone()
                }
            }
        }
    }

    struct Playing {
        key: String,
        movie: Movie,
        started: bool,
        length: u64,
        packets: Vec<u64>,
        shown: u64,
        /// The player's timestamp of packet 0. The player stamps frames with their composition time, which the
        /// converter's edit list puts 67 ms past the packet times.
        first_ms: u64,
        empty_gap: u64,
        due: u64,
        sync: FilmSync,
    }

    impl Playing {
        fn keep_time(&mut self, clock: u64, once: bool, silent: bool) -> Result<bool, String> {
            let player_us = self.movie.time_ms().saturating_sub(self.first_ms) * 1000;
            let lead = film_sync::lead(player_us, clock, self.length, once);
            let act = self
                .sync
                .frame(process_time_us(), self.movie.held(), lead, silent);
            match act {
                Some(film_sync::Act::Pause) => {
                    log(&format!("marie: movie {} leads by {lead} us", self.key));
                    return Ok(true);
                }
                Some(film_sync::Act::Resume) => {
                    self.movie.resume().map_err(|error| error.to_string())?;
                }
                None => {}
            }
            Ok(false)
        }
    }

    struct Opening {
        movie: Movie,
        size: (u32, u32),
        length: u64,
        packets: Vec<u64>,
        first_ms: Option<u64>,
        reached: Option<(VideoFrame, u64)>,
        opened_us: u64,
        /// The time awake since the open. Each poll adds at most a frame, so a sleep does not use up
        /// [`FIRST_FRAME_US`].
        polled_us: u64,
        awake_us: u64,
    }

    impl Opening {
        fn opens(&mut self) -> Option<(VideoFrame, u64, u64)> {
            if let Some((video, shown)) = self.reached.take() {
                return Some((video, self.first_ms?, shown));
            }
            let video = self.movie.take_video()?;
            let first_ms = *self.first_ms.get_or_insert(video.timestamp_ms);
            let since = video.timestamp_ms.saturating_sub(first_ms) * 1000;
            let shown = film_sync::opens_on(&self.packets, since)?;
            let player = self.movie.time_ms().saturating_sub(first_ms) * 1000;
            if film_sync::just_reached(player, since) {
                self.reached = Some((video, shown));
                return None;
            }
            Some((video, first_ms, shown))
        }
    }

    struct Loader {
        renderer: Renderer,
        vfs: Arc<Vfs<Archives>>,
        slots: HashMap<String, Slot>,
        jobs: mpsc::Sender<Job>,
        done: mpsc::Receiver<(String, Result<Decoded, String>)>,
        finished: Vec<(String, Result<Decoded, String>)>,
        load_us: u64,
        residency: Residency,
        ahead: bool,
        /// Counts the frames of the run. [`Engine::frame`] goes back when an older save loads, which would stop
        /// evictions and frees until the story came that far again.
        frame: u64,
        /// The last frame drawn. The GPU has finished every frame before it.
        drawn: Option<u64>,
        movies: HashMap<TextureId, Playing>,
        one_player: OnePlayer,
        /// The keys of the movies in memory that have started or were closed. Once the engine leaves one, its player's
        /// memory is freed.
        played_movies: Vec<String>,
        frames: HashMap<TextureId, format::frames::Frames>,
        /// The frame thread polls these for their first frame, so the decode worker never waits for one.
        opening: HashMap<String, Opening>,
        uploads: HashMap<String, Option<Result<TextureId, String>>>,
        uploaded: u32,
        freed: Vec<(u64, TextureId)>,
        exact_jobs: mpsc::Sender<ExactJob>,
        exact_done: mpsc::Receiver<(String, Result<Exact, NoCopy>)>,
        exact_busy: Vec<String>,
        exact_sources: HashMap<String, ExactSource>,
        exact_shown: HashMap<String, Vec<TextureId>>,
        exact_changed: Vec<TextureId>,
        swap_bakes: crate::swap_bakes::SwapBakes,
        exact_waits: HashMap<String, ExactWait>,
        parts: Parts,
    }

    impl Loader {
        /// Runs every frame. `SceAvPlayer` plays from its open, so a movie opened ahead of the story must reach
        /// [`Loader::open_movies`] before its layer shows.
        fn receive_movies(&mut self) {
            while let Ok((key, decoded)) = self.done.try_recv() {
                if key.starts_with(UPLOAD) {
                    self.receive_upload(&key, decoded);
                    continue;
                }
                if matches!(decoded, Ok(Decoded::PlayerTaken)) {
                    self.slots.remove(&key);
                    self.residency.failed(&key);
                    self.one_player.refuse(key);
                    continue;
                }
                if let Ok(Decoded::NotOpened(error)) = &decoded {
                    self.no_first_frame(key, error);
                    continue;
                }
                if let Ok(Decoded::NoMemory(error)) = &decoded {
                    // Removed, so the engine's next request loads it anew.
                    report_load(&key, error);
                    self.slots.remove(&key);
                    self.residency.failed(&key);
                    continue;
                }
                let Ok(Decoded::Movie(movie, size, length, packets)) = decoded else {
                    self.finished.push((key, decoded));
                    continue;
                };
                let opened_us = process_time_us();
                self.opening.insert(
                    key,
                    Opening {
                        movie,
                        size,
                        length,
                        packets,
                        first_ms: None,
                        reached: None,
                        opened_us,
                        polled_us: opened_us,
                        awake_us: 0,
                    },
                );
            }
        }

        fn receive_upload(&mut self, key: &str, decoded: Result<Decoded, String>) {
            let Some(upload) = self.uploads.get_mut(key) else {
                return;
            };
            *upload = Some(match decoded {
                Ok(Decoded::Upload(memory, [width, height])) => {
                    let layout = (0, width, height, TexelFormat::A8B8G8R8Swizzled);
                    self.renderer
                        .upload_in(memory, &[layout])
                        .map(|textures| textures[0])
                        .and_then(|texture| {
                            // Level 1 follows level 0 in the memory.
                            self.renderer.sample_levels(texture, 2).map(|()| texture)
                        })
                        .map_err(|error| error.to_string())
                }
                Ok(Decoded::NoMemory(error)) | Err(error) => Err(error),
                Ok(_) => Err("an upload decoded as another kind".to_owned()),
            });
        }

        fn close_movies(&mut self) {
            for playing in self.movies.values_mut() {
                playing.movie.close();
                if !self.played_movies.contains(&playing.key) {
                    self.played_movies.push(playing.key.clone());
                }
            }
            for (key, _) in self.opening.drain() {
                self.slots.remove(&key);
                self.residency.failed(&key);
            }
        }

        fn receive(&mut self) {
            let started = process_time_us();
            self.receive_movies();
            for (key, decoded) in std::mem::take(&mut self.finished) {
                let slot = match decoded.and_then(|decoded| self.upload(&key, decoded)) {
                    Ok(slot) => slot,
                    Err(error) => {
                        report_picture(&self.vfs, &key, &error);
                        self.residency.failed(&key);
                        Slot::Failed(error)
                    }
                };
                self.slots.insert(key, slot);
            }
            self.load_us += process_time_us() - started;
        }

        fn poll(&mut self, job: Job) -> Option<&Slot> {
            self.receive();
            let key = job.key();
            if self.ahead {
                if !self.residency.admit_ahead(&key, PICTURE_ESTIMATE) {
                    return None;
                }
            } else {
                self.residency.ask(&key);
            }
            if !self.slots.contains_key(&key) {
                let player = match Movie::player() {
                    PlayerState::Free => one_player::Player::Free,
                    PlayerState::Open => one_player::Player::Open,
                    PlayerState::Closing => one_player::Player::Closing,
                };
                match self.one_player.ask(&key, self.ahead, player, self.frame) {
                    Turn::Open => {}
                    Turn::Wait => return None,
                    Turn::Close => {
                        self.close_movies();
                        return None;
                    }
                    Turn::GiveUp => {
                        let error = "the film before it left no memory".to_owned();
                        report_load(&key, &error);
                        self.residency.failed(&key);
                        self.slots.insert(key.clone(), Slot::Failed(error));
                        return self.slots.get(&key);
                    }
                }
                self.residency.request(&key, job.estimate());
                let slot = match self.jobs.send(job) {
                    Ok(()) => Slot::Loading,
                    Err(_) => Slot::Failed("the decode worker has stopped".to_owned()),
                };
                self.slots.insert(key.clone(), slot);
            }
            self.slots.get(&key)
        }

        fn slot_stats(&self) -> (usize, usize, usize, usize) {
            let mut stats = (self.slots.len(), 0, 0, 0);
            for slot in self.slots.values() {
                match slot {
                    Slot::Text(text) => {
                        stats.1 += 1;
                        stats.2 += text.len();
                    }
                    Slot::Loading => stats.3 += 1,
                    Slot::Dialog(_)
                    | Slot::Story(_)
                    | Slot::Layer(_)
                    | Slot::Mask(_)
                    | Slot::Failed(_) => {}
                }
            }
            stats
        }

        fn end_frame(
            &mut self,
            referenced: impl IntoIterator<Item = TextureId>,
        ) -> Result<(), String> {
            let mut evicted = self.residency.end_frame(self.frame, referenced);
            let wanted = platform_vita::take_wanted_texture_bytes();
            if wanted > 0 {
                evicted.extend(self.residency.make_room(wanted));
            }
            self.forget_evicted(evicted);
            let (slots, residency) = (&mut self.slots, &mut self.residency);
            self.played_movies.retain(|key| {
                let shown = slots.contains_key(key) && !residency.forget(key);
                if !shown {
                    slots.remove(key);
                }
                shown
            });
            self.frame += 1;
            self.free_fenced()?;
            platform_vita::tidy_texture_blocks();
            Ok(())
        }

        fn forget_evicted(&mut self, evicted: Vec<String>) {
            for key in evicted {
                self.slots.remove(&key);
                self.exact_sources.remove(&key);
                self.exact_shown.remove(&key);
                self.swap_bakes.forget(&key);
            }
        }

        fn submit(&mut self, list: &gfx::DrawList) -> Result<(), String> {
            for quad in list.passes.iter().flat_map(|pass| &pass.quads) {
                let (gfx::Program::Filtered { filter, .. }, gfx::Source::Texture(picture)) =
                    (quad.program, quad.source)
                else {
                    continue;
                };
                if let Some(bytes) = self
                    .renderer
                    .copy_bytes(picture)
                    .map_err(|error| error.to_string())?
                {
                    self.residency.copy(picture, filter, bytes);
                }
            }
            self.renderer
                .submit(list)
                .map_err(|error| error.to_string())?;
            self.drawn = self.frame.checked_sub(1);
            Ok(())
        }

        fn bake_ahead(&mut self, texture: TextureId, filter: gfx::Filter) -> Result<usize, String> {
            let Some(bytes) = self
                .renderer
                .copy_bytes(texture)
                .map_err(|error| error.to_string())?
            else {
                return Ok(0);
            };
            // When the bake ahead fails, the draw makes the copy.
            let baked = self.residency.admit_copy(texture, filter, bytes)
                && self.renderer.bake_ahead(texture, filter).is_ok();
            Ok(if baked { bytes } else { 0 })
        }

        /// Runs on every frame, drawn or not: a run of undrawn frames would otherwise hold memory the residency counts
        /// as free.
        fn free_fenced(&mut self) -> Result<(), String> {
            let Some(completed) = self.drawn.and_then(|drawn| drawn.checked_sub(1)) else {
                return Ok(());
            };
            let fenced = self.residency.fenced(completed);
            self.renderer
                .free_all(&fenced)
                .map_err(|error| error.to_string())?;
            for texture in fenced {
                self.movies.remove(&texture);
                self.frames.remove(&texture);
            }
            let (done, drawing) = std::mem::take(&mut self.freed)
                .into_iter()
                .partition(|(frame, _)| *frame <= completed);
            self.freed = drawing;
            for (_, texture) in done {
                self.renderer
                    .free(texture)
                    .map_err(|error| error.to_string())?;
            }
            Ok(())
        }

        /// The decoder takes a frame back on each call for the next, and the GPU may still read the shown one, so a
        /// second call in a frame waits for the GPU first.
        fn play_movies(
            &mut self,
            scene: &scene::Scene,
            frame: u64,
            movies: &mut Spooled,
        ) -> Result<(), String> {
            self.receive_movies();
            self.open_movies();
            for (texture, clock, once) in scene.movie_clocks(engine::frame_time(frame)) {
                if let Some(frames) = self.frames.get(&texture) {
                    let count = scene::movie_packet(&frames.times, frames.length, clock, once);
                    let shown =
                        scene::movie_packet_index(&frames.times, frames.length, clock, once);
                    self.renderer
                        .point_in_block(
                            texture,
                            frames.data_offset() + shown * frames.frame_bytes as usize,
                            u32::from(frames.width),
                            u32::from(frames.height),
                            TexelFormat::Bc1,
                        )
                        .map_err(|error| error.to_string())?;
                    writeln!(
                        movies,
                        "{frame},{},{clock},{count},{shown},,,,0,0",
                        process_time_us()
                    )
                    .map_err(|error| error.to_string())?;
                    continue;
                }
                let Some(playing) = self.movies.get_mut(&texture) else {
                    continue;
                };
                if !playing.started {
                    if !once {
                        playing
                            .movie
                            .set_looping(true)
                            .map_err(|error| error.to_string())?;
                    }
                    playing.movie.resume().map_err(|error| error.to_string())?;
                    playing.started = true;
                    if !self.played_movies.contains(&playing.key) {
                        self.played_movies.push(playing.key.clone());
                    }
                }
                let silent = playing.movie.audio().frames == 0;
                let pauses = playing.keep_time(clock, once, silent)?;
                if let Some(error) = playing.movie.take_read_error() {
                    report_load(&playing.key, &error);
                }
                if let Some(error) = playing.movie.take_audio_error() {
                    report_load(&format!("{}, its sound", playing.key), &error);
                }
                let count = scene::movie_packet(&playing.packets, playing.length, clock, once);
                let shown_before = playing.shown;
                let (mut video_ms, mut gpu_wait_us) = (None, 0);
                let trail = u64::from(silent);
                let (movie, renderer, first_ms) =
                    (&mut playing.movie, &mut self.renderer, playing.first_ms);
                let takes = scene::take_movie_frames::<String>(
                    &playing.packets,
                    count,
                    &mut playing.shown,
                    &mut playing.empty_gap,
                    trail,
                    |second| {
                        if second {
                            gpu_wait_us = renderer.wait_gpu_us();
                        }
                        let Some(video) = movie.take_video() else {
                            return Ok(None);
                        };
                        renderer
                            .point_movie(Some(texture), &video)
                            .map_err(|error| error.to_string())?;
                        video_ms = Some(video.timestamp_ms);
                        // The player may return the frame already shown.
                        Ok(Some(video.timestamp_ms.saturating_sub(first_ms) * 1000))
                    },
                )?;
                if pauses {
                    playing.movie.pause().map_err(|error| error.to_string())?;
                }
                self.one_player.stepped(
                    &playing.key,
                    playing.shown != shown_before,
                    count != std::mem::replace(&mut playing.due, count),
                );
                let audio = playing.movie.audio();
                writeln!(
                    movies,
                    "{frame},{},{clock},{count},{},{},{},{},{takes},{gpu_wait_us}",
                    process_time_us(),
                    playing.shown,
                    video_ms.map_or(String::new(), |ms| ms.to_string()),
                    audio.position_ms,
                    audio.samples
                )
                .map_err(|error| error.to_string())?;
            }
            Ok(())
        }

        fn resumed(&mut self) {
            for playing in self.movies.values_mut() {
                playing.sync.resumed();
            }
            for (key, opening) in &mut self.opening {
                if opening.movie.held()
                    && let Err(error) = opening.movie.resume()
                {
                    report_load(key, &error.to_string());
                }
            }
        }

        fn open_movies(&mut self) {
            let keys: Vec<String> = self.opening.keys().cloned().collect();
            for key in keys {
                let Some(mut opening) = self.opening.remove(&key) else {
                    continue;
                };
                let now = process_time_us();
                opening.awake_us += (now - opening.polled_us).min(engine::frame_time(1));
                opening.polled_us = now;
                let Some((first, first_ms, shown)) = opening.opens() else {
                    if opening.movie.is_active() && opening.awake_us <= FIRST_FRAME_US {
                        self.opening.insert(key, opening);
                    } else {
                        let why = opening.movie.take_read_error().unwrap_or_else(|| {
                            format!(
                                "{} ms after open, {} frame buffers refused",
                                opening.awake_us / 1000,
                                opening.movie.frame_alloc_failures()
                            )
                        });
                        self.no_first_frame(key, &why);
                    }
                    continue;
                };
                self.one_player.plays(&key);
                let started = process_time_us();
                log(&format!(
                    "marie: movie {key} first frame {}x{} at {} ms, packet {shown}, player at {} ms, {} us after open",
                    first.width,
                    first.height,
                    first.timestamp_ms,
                    opening.movie.time_ms(),
                    started - opening.opened_us
                ));
                let slot = opening
                    .movie
                    .pause()
                    .map_err(|error| error.to_string())
                    .and_then(|()| self.make_movie(&key, opening, &first, (first_ms, shown)))
                    .map(|(bytes, slot)| {
                        self.residency
                            .insert(&key, bytes, slot.textures(), self.frame);
                        slot
                    })
                    .unwrap_or_else(|error| {
                        report_picture(&self.vfs, &key, &error);
                        self.residency.failed(&key);
                        Slot::Failed(error)
                    });
                self.slots.insert(key, slot);
                self.load_us += process_time_us() - started;
            }
        }

        fn no_first_frame(&mut self, key: String, why: &str) {
            self.residency.failed(&key);
            if self.one_player.gave_none(&key) {
                log(&format!(
                    "marie: movie {key} opens again: no first frame, {why}"
                ));
                self.slots.remove(&key);
            } else {
                let error = "no first frame".to_owned();
                report_load(&key, &format!("{error}, {why}"));
                self.slots.insert(key, Slot::Failed(error));
            }
        }

        fn upload(&mut self, key: &str, decoded: Decoded) -> Result<Slot, String> {
            let source = match &decoded {
                Decoded::Picture {
                    source: Some(source),
                    layouts,
                    grid,
                    ..
                } if layouts
                    .iter()
                    .all(|layout| layout.3 != TexelFormat::A8B8G8R8Swizzled) =>
                {
                    let kept = grid.iter().map(|&slot| slot != EMPTY).collect();
                    Some((source.clone(), exact_bytes(layouts), Arc::new(kept)))
                }
                _ => None,
            };
            let (bytes, slot) = self.make(decoded)?;
            self.residency
                .insert(key, bytes, slot.textures(), self.frame);
            if let Some(((dzi, blur), exact_bytes, kept)) = source {
                let textures = slot.textures();
                let source = ExactSource {
                    dzi,
                    blur,
                    textures,
                    bytes: exact_bytes,
                    kept,
                };
                self.exact_sources.insert(key.to_owned(), source);
                self.residency.compressed(key);
            }
            Ok(slot)
        }

        fn exact(
            &mut self,
            list: &gfx::DrawList,
            skipping: bool,
            drawn: bool,
            covered: bool,
        ) -> Result<(), String> {
            // Pictures decoded ahead of the story otherwise wait in `finished` until a scene change polls them, and
            // their exact copies cannot start while the page stands still.
            if self.residency.exact() {
                self.receive();
            }
            self.residency.set_skipping(skipping);
            self.residency.view(list.textures(), drawn, covered);
            for key in self.residency.take_exact_dropped() {
                self.swap_bakes.forget(&key);
                if let Some(exact) = self.exact_shown.remove(&key) {
                    let in_view = self.swap(&key, &exact)?;
                    log(&format!(
                        "marie: exact back {key} at frame {}, in view {in_view}",
                        self.frame
                    ));
                }
            }
            while let Ok((key, decoded)) = self.exact_done.try_recv() {
                self.exact_busy.retain(|busy| *busy != key);
                self.exact_arrived(&key, decoded)?;
            }
            let copies = if covered {
                self.renderer.copies().map_err(|error| error.to_string())?
            } else {
                self.swap_bakes.clear();
                Vec::new()
            };
            let (sources, bakes) = (&self.exact_sources, &mut self.swap_bakes);
            let ready = self.residency.exact_to_show(|key, exact| {
                !covered
                    || sources
                        .get(key)
                        .is_none_or(|source| bakes.done(key, &source.textures, exact, &copies))
            });
            for (key, textures) in ready {
                self.swap_bakes.forget(&key);
                let in_view = self.swap(&key, &textures)?;
                log(&format!(
                    "marie: exact swap {key} at frame {}, in view {in_view}, covered {covered}",
                    self.frame
                ));
                self.exact_shown.insert(key, textures);
            }
            self.start_exact(covered)
        }

        /// Sends only while no block-compressed picture waits to load, so an exact copy never delays a picture.
        fn start_exact(&mut self, covered: bool) -> Result<(), String> {
            let wanted: Vec<String> = self
                .residency
                .exact_wanted()
                .into_iter()
                .filter(|key| self.exact_sources.contains_key(*key))
                .map(str::to_owned)
                .collect();
            let frame = self.frame;
            self.exact_waits
                .retain(|key, _| wanted.contains(key) || self.exact_busy.contains(key));
            for key in &wanted {
                self.exact_waits.entry(key.clone()).or_insert(ExactWait {
                    since: frame,
                    held: None,
                });
            }
            let loading = self
                .slots
                .values()
                .any(|slot| matches!(slot, Slot::Loading));
            let most_sent = if covered { 2 } else { 1 };
            let held = if self.exact_busy.len() >= most_sent {
                Some("worker")
            } else if loading {
                Some("bc load")
            } else {
                None
            };
            if let Some(held) = held {
                for key in &wanted {
                    if let Some(wait) = self.exact_waits.get_mut(key) {
                        wait.held = Some((frame, held));
                    }
                }
                return Ok(());
            }
            for key in wanted {
                // A copy cancelled and wanted again is still at the worker, so its result must come back first.
                if self.exact_busy.contains(&key) {
                    continue;
                }
                // Rounded as the kernel rounds a block: a copy reserved without the rounding finds no room once it is
                // made, and is made again.
                let bytes = platform_vita::texture_block_bytes(self.exact_sources[&key].bytes);
                let evicted = self.residency.make_exact_room(&key, bytes);
                if !evicted.is_empty() {
                    log(&format!(
                        "marie: exact room {key} at frame {frame}: {} evicted",
                        evicted.len()
                    ));
                    self.forget_evicted(evicted);
                }
                if !self.residency.admit_exact(&key, bytes) {
                    continue;
                }
                let source = &self.exact_sources[&key];
                let job = ExactJob {
                    key: key.clone(),
                    dzi: source.dzi.clone(),
                    blur: source.blur,
                    bytes: source.bytes,
                    kept: Arc::clone(&source.kept),
                };
                if self.exact_jobs.send(job).is_err() {
                    self.residency.exact_failed(&key);
                    return Err("the exact worker has stopped".to_owned());
                }
                if let Some(ExactWait { since, held }) = self.exact_waits.get(&key) {
                    log(&format!(
                        "marie: exact start {key} at frame {frame}, wanted since {since}, last held {held:?}"
                    ));
                }
                self.exact_busy.push(key);
                if self.exact_busy.len() >= most_sent {
                    break;
                }
            }
            Ok(())
        }

        fn exact_arrived(
            &mut self,
            key: &str,
            decoded: Result<Exact, NoCopy>,
        ) -> Result<(), String> {
            let made = decoded.and_then(|(memory, layouts)| {
                self.renderer
                    .upload_in(memory, &layouts)
                    .map_err(|error| NoCopy::Failed(error.to_string()))
            });
            let textures = match made {
                Ok(made) => made,
                Err(NoCopy::Memory(error)) => {
                    log(&format!(
                        "marie: exact refused {key} at frame {}: {error}",
                        self.frame
                    ));
                    self.residency.exact_refused(key);
                    return Ok(());
                }
                Err(NoCopy::Failed(error)) => {
                    report_picture(&self.vfs, key, &error);
                    self.exact_sources.remove(key);
                    self.residency.exact_failed(key);
                    return Ok(());
                }
            };
            let matches = self
                .exact_sources
                .get(key)
                .is_some_and(|source| source.textures.len() == textures.len());
            if !matches {
                report_load(key, "the exact copy's tiles differ from its pack's");
                self.exact_sources.remove(key);
                self.residency.exact_failed(key);
            }
            if !matches || !self.residency.exact_ready(key, textures.clone()) {
                for texture in textures {
                    self.renderer
                        .free(texture)
                        .map_err(|error| error.to_string())?;
                }
                return Ok(());
            }
            for &texture in &textures {
                self.renderer
                    .sample_levels(texture, PackTile::LEVELS)
                    .map_err(|error| error.to_string())?;
            }
            log(&format!(
                "marie: exact ready {key} at frame {}, {} B",
                self.frame,
                platform_vita::texture_block_bytes(self.exact_sources[key].bytes)
            ));
            Ok(())
        }

        fn bake_swap(&mut self) -> Result<Option<usize>, String> {
            let Some((texture, filter)) = self.swap_bakes.next_bake() else {
                return Ok(None);
            };
            drop(self.renderer.bake_ahead(texture, filter));
            let bytes = self.renderer.copy_bytes(texture);
            Ok(Some(bytes.map_err(|error| error.to_string())?.unwrap_or(0)))
        }

        fn swap(&mut self, key: &str, exact: &[TextureId]) -> Result<bool, String> {
            let Some(source) = self.exact_sources.get(key) else {
                return Ok(false);
            };
            for (&bc, &exact) in source.textures.iter().zip(exact) {
                self.renderer
                    .swap_textures(bc, exact)
                    .map_err(|error| error.to_string())?;
            }
            self.exact_changed.extend(&source.textures);
            Ok(self.residency.swapped(key))
        }

        fn make_movie(
            &mut self,
            key: &str,
            opening: Opening,
            first: &VideoFrame,
            (first_ms, shown): (u64, u64),
        ) -> Result<(usize, Slot), String> {
            let Opening {
                movie,
                size: (width, height),
                length,
                packets,
                ..
            } = opening;
            let (scale, offset) = engine::place_movie(to_f32(width), to_f32(height));
            let texture = self
                .renderer
                .point_movie(None, first)
                .map_err(|error| error.to_string())?;
            self.movies.insert(
                texture,
                Playing {
                    key: key.to_owned(),
                    movie,
                    started: false,
                    length,
                    packets,
                    shown,
                    first_ms,
                    empty_gap: 0,
                    due: 0,
                    sync: FilmSync::default(),
                },
            );
            // The tile spans the padded frame, placed by the movie's own size so its padding rows fall below it.
            let tile = Tile {
                texture,
                x: 0,
                y: 0,
                width: first.padded_width(),
                height: first.padded_height(),
                shown: [first.padded_width(), first.padded_height()],
                border: 0,
            };
            Ok((
                0,
                Slot::Layer(Layer {
                    content: Content::Movie {
                        tile,
                        start: 0,
                        length,
                        once: false,
                    },
                    scale,
                    turn: 0.0,
                    offset,
                    opacity: Tween::constant(1.0),
                    blend: gfx::Blend::Alpha,
                    filter: None,
                    standard: None,
                }),
            ))
        }

        fn make_frames(
            &mut self,
            mut memory: TextureMemory,
            frames: format::frames::Frames,
        ) -> Result<(usize, Slot), String> {
            let bytes = memory.bytes().len();
            let (width, height) = (u32::from(frames.width), u32::from(frames.height));
            let layout = (frames.data_offset(), width, height, TexelFormat::Bc1);
            let texture = self
                .renderer
                .upload_in(memory, &[layout])
                .map_err(|error| error.to_string())?[0];
            let (stored_width, stored_height) = TexelFormat::Bc1.stored_size(width, height);
            let tile = Tile {
                texture,
                x: 0,
                y: 0,
                width: stored_width,
                height: stored_height,
                shown: [width, height],
                border: 0,
            };
            let length = frames.length;
            let (scale, offset) = engine::place_movie(to_f32(width), to_f32(height));
            self.frames.insert(texture, frames);
            let content = Content::Movie {
                tile,
                start: 0,
                length,
                once: false,
            };
            Ok((bytes, layer_slot(content, scale, offset)))
        }

        fn make_picture(&mut self, decoded: Decoded) -> Result<(usize, Slot), String> {
            let Decoded::Picture {
                mut memory,
                layouts,
                grid,
                cols,
                picture,
                scale,
                offset,
                standard,
                source: _,
            } = decoded
            else {
                return Err("only a picture has tiles".to_owned());
            };
            let bytes = memory.bytes().len();
            let textures = self
                .renderer
                .upload_in(memory, &layouts)
                .map_err(|error| error.to_string())?;
            for &texture in &textures {
                self.renderer
                    .sample_levels(texture, PackTile::LEVELS)
                    .map_err(|error| error.to_string())?;
            }
            let mut tiles = Vec::new();
            for (cell, &slot) in (0..).zip(&grid) {
                if slot == EMPTY {
                    continue;
                }
                let slot = usize::from(slot);
                let (_, width, height, _) = layouts[slot];
                let at = [cell % cols, cell / cols].map(|at| at * codec::tiles::CONTENT);
                tiles.push(Tile {
                    texture: textures[slot],
                    x: at[0],
                    y: at[1],
                    width,
                    height,
                    shown: [0, 1].map(|axis| (picture[axis] - at[axis]).min(codec::tiles::CONTENT)),
                    border: codec::tiles::BORDER,
                });
            }
            let layer = Layer {
                standard,
                ..whole_layer(Content::Picture(tiles), scale, offset)
            };
            Ok((bytes, Slot::Layer(layer)))
        }

        fn make(&mut self, decoded: Decoded) -> Result<(usize, Slot), String> {
            match decoded {
                Decoded::Text(text) => Ok((0, Slot::Text(text))),
                Decoded::Dialog(parsed) => Ok((0, Slot::Dialog(parsed))),
                Decoded::Story(found) => Ok((0, Slot::Story(found))),
                Decoded::Fill {
                    colour,
                    rect,
                    scale,
                    offset,
                } => Ok((0, layer_slot(Content::Fill { colour, rect }, scale, offset))),
                Decoded::Movie(..)
                | Decoded::PlayerTaken
                | Decoded::NotOpened(_)
                | Decoded::Upload(..)
                | Decoded::NoMemory(_) => Err("receive_movies takes this decode".to_owned()),
                Decoded::Frames { memory, frames } => self.make_frames(memory, frames),
                Decoded::Mask { mut memory, size } => {
                    let bytes = memory.bytes().len();
                    let layout = (0, size[0] + 1, size[1] + 1, TexelFormat::A8B8G8R8);
                    let texture = self
                        .renderer
                        .upload_in(memory, &[layout])
                        .map_err(|error| error.to_string())?[0];
                    Ok((
                        bytes,
                        Slot::Mask(scene::Mask {
                            texture,
                            size,
                            aspect: Aspect::Wide,
                        }),
                    ))
                }
                Decoded::Rgba {
                    mut memory,
                    width,
                    height,
                    place,
                } => {
                    let bytes = memory.bytes().len();
                    let layout = (0, width, height, TexelFormat::A8B8G8R8);
                    let texture = self
                        .renderer
                        .upload_in(memory, &[layout])
                        .map_err(|error| error.to_string())?[0];
                    let (scale, offset) = place;
                    let tile = Tile {
                        texture,
                        x: 0,
                        y: 0,
                        width,
                        height,
                        shown: [width, height],
                        border: 0,
                    };
                    Ok((
                        bytes,
                        layer_slot(Content::Picture(vec![tile]), scale, offset),
                    ))
                }
                picture @ Decoded::Picture { .. } => self.make_picture(picture),
            }
        }
    }

    impl Loader {
        fn layer(&mut self, job: Job) -> Result<Option<Layer>, String> {
            let key = job.key();
            match self.poll(job) {
                None | Some(Slot::Loading) => Ok(None),
                Some(Slot::Layer(layer)) => Ok(Some(layer.clone())),
                Some(Slot::Mask(_)) => Err(format!("{key} decoded as a mask")),
                Some(Slot::Text(_) | Slot::Dialog(_) | Slot::Story(_)) => {
                    Err(format!("{key} decoded as text"))
                }
                Some(Slot::Failed(error)) => Err(error.clone()),
            }
        }
    }

    impl Pictures for Loader {
        fn picture(&mut self, name: &str) -> Result<Option<Layer>, String> {
            self.layer(Job::Picture(name.to_owned()))
        }

        fn mask(&mut self, name: &str) -> Result<Option<scene::Mask>, MaskError> {
            match self.poll(Job::Mask(name.to_owned())) {
                None | Some(Slot::Loading) => Ok(None),
                Some(Slot::Mask(mask)) => Ok(Some(*mask)),
                Some(Slot::Layer(_) | Slot::Text(_) | Slot::Dialog(_) | Slot::Story(_)) => Err(
                    MaskError::Failed(format!("mask {name} decoded as a picture")),
                ),
                Some(Slot::Failed(error)) => {
                    let error = error.clone();
                    if self.vfs.lookup(&mask_path(name)).is_none() {
                        Err(MaskError::Absent)
                    } else {
                        Err(MaskError::Failed(error))
                    }
                }
            }
        }

        fn chara(
            &mut self,
            name: &str,
            dress: &str,
            expression: &str,
        ) -> Result<Option<Layer>, String> {
            self.layer(Job::Chara(format!(
                "data/picture/chara/{name}/{dress}/{expression}.svg"
            )))
        }

        fn screen(&mut self, path: &str) -> Result<Option<String>, String> {
            let path = format!("data/{path}");
            match self.poll(Job::Svg(path.clone())) {
                None | Some(Slot::Loading) => Ok(None),
                Some(Slot::Text(text)) => Ok(Some(text.clone())),
                Some(Slot::Layer(_) | Slot::Mask(_) | Slot::Dialog(_) | Slot::Story(_)) => {
                    Err(format!("{path} decoded as a picture"))
                }
                Some(Slot::Failed(error)) => Err(error.clone()),
            }
        }

        fn dialog_ahead(&mut self, path: &str, edit: Edit) -> bool {
            !matches!(self.dialog(path, edit), Ok(None))
        }

        fn dialog(&mut self, path: &str, edit: Edit) -> Result<Option<&'static Parsed>, String> {
            match self.poll(Job::Dialog(path.to_owned(), edit)) {
                None | Some(Slot::Loading) => Ok(None),
                Some(Slot::Dialog(parsed)) => Ok(Some(parsed)),
                Some(Slot::Layer(_) | Slot::Mask(_) | Slot::Text(_) | Slot::Story(_)) => {
                    Err(format!("{path} decoded as another kind"))
                }
                Some(Slot::Failed(error)) => Err(error.clone()),
            }
        }

        fn screen_picture(&mut self, path: &str) -> Result<Option<Layer>, String> {
            self.layer(Job::Screen(format!("data/{path}")))
        }

        fn screen_movie(&mut self, path: &str) -> Result<Option<Layer>, String> {
            self.layer(Job::ScreenMovie(format!("data/{path}")))
        }

        fn story_svg(&mut self, src: &str) -> Result<Option<Found>, String> {
            let (name, _) = format::screen::split_query(src);
            // A picture that is no SVG takes the flat path at once, so its own load is requested on this call and not
            // one decode round trip later.
            let svg = picture::find(name, |path| self.vfs.lookup(path).is_some())
                .is_some_and(|(_, kind)| kind == Kind::Svg);
            if !svg {
                return Ok(Some(Found::Flat));
            }
            match self.poll(Job::StorySvg(src.to_owned())) {
                None | Some(Slot::Loading) => Ok(None),
                Some(Slot::Story(None)) => Ok(Some(Found::Flat)),
                Some(Slot::Story(Some(picture))) => Ok(Some(Found::Svg(Arc::clone(picture)))),
                Some(Slot::Layer(_) | Slot::Mask(_) | Slot::Text(_) | Slot::Dialog(_)) => {
                    Err(format!("story picture {name} decoded as another kind"))
                }
                Some(Slot::Failed(error)) => Err(error.clone()),
            }
        }

        fn story_picture(&mut self, path: &str) -> Result<Option<Layer>, String> {
            self.layer(Job::Story(path.to_owned()))
        }

        fn upload(&mut self, width: u32, height: u32, rgba: &[u8]) -> Upload {
            self.uploaded += 1;
            let upload = Upload(self.uploaded);
            let sent = self
                .jobs
                .send(Job::Upload(upload, [width, height], rgba.to_vec()));
            let failed = sent
                .is_err()
                .then(|| Err("the decode worker has stopped".to_owned()));
            self.uploads.insert(upload_key(upload), failed);
            upload
        }

        fn uploaded(&mut self, upload: Upload) -> Result<Option<TextureId>, String> {
            self.receive_movies();
            let made = self.uploads.get(&upload_key(upload));
            made.cloned().flatten().transpose()
        }

        fn free(&mut self, upload: Upload) {
            if let Some(Some(Ok(texture))) = self.uploads.remove(&upload_key(upload)) {
                self.freed.push((self.frame, texture));
            }
        }

        fn look_ahead(&mut self, on: bool) {
            if on {
                self.residency.begin_look_ahead();
            }
            self.ahead = on;
        }

        fn exact_pending(&mut self) -> bool {
            self.residency
                .exact_missing_on_screen()
                .into_iter()
                .any(|key| self.exact_sources.contains_key(key))
        }

        fn bakes_ahead(&self) -> bool {
            true
        }
    }

    struct Worker {
        vfs: Arc<Vfs<Archives>>,
        queue: Arc<Queue>,
        chunks: mpsc::Receiver<Chunk>,
        /// Each request takes a new tag, which tells a failed request's late chunks from the next request's.
        tag: Cell<u32>,
        refused: Cell<bool>,
    }

    impl Worker {
        fn memory(&self, bytes: usize) -> Result<TextureMemory, platform_vita::Error> {
            TextureMemory::new(bytes).inspect_err(|_| self.refused.set(true))
        }

        /// Tries once more after a failure, because a standby in the middle of a read invalidates the file's handle.
        fn run(&self, job: &Job) -> Result<Decoded, String> {
            let without_memory = |error| {
                if self.refused.take() {
                    Ok(Decoded::NoMemory(error))
                } else {
                    Err(error)
                }
            };
            self.decode(job)
                .or_else(without_memory)
                .or_else(|_| self.decode(job).or_else(without_memory))
        }

        fn decode(&self, job: &Job) -> Result<Decoded, String> {
            match job {
                Job::Picture(name) => self.picture(name),
                Job::Chara(path) => self.svg(path, None, false),
                Job::Mask(name) => self.mask(&mask_path(name)),
                Job::Svg(path) => String::from_utf8(read(&self.vfs, path)?)
                    .map(Decoded::Text)
                    .map_err(|error| format!("{path}: {error}")),
                Job::Dialog(path, edit) => {
                    let text = String::from_utf8(read(&self.vfs, &format!("data/{path}"))?)
                        .map_err(|error| format!("{path}: {error}"))?;
                    Parsed::read(path, &edit.apply(text)).map(Decoded::Dialog)
                }
                Job::Screen(path) => {
                    let (inflated, width, height) = self.dzi(path)?;
                    Ok(placed(
                        inflated,
                        [width, height],
                        ([1.0 / to_f32(width); 2], [0.0, 0.0]),
                    ))
                }
                Job::ScreenMovie(path) => {
                    let frames = format!("{}.frames", path.trim_end_matches(".webm"));
                    short_movie(self, &frames)
                }
                Job::Story(path) => self.unit(path),
                Job::StorySvg(src) => self.story_svg(src),
                Job::Upload(_, size, rgba) => self.whole(*size, rgba),
            }
        }

        fn whole(&self, [width, height]: [u32; 2], rgba: &[u8]) -> Result<Decoded, String> {
            let levels = codec::tiles::whole(width, height, rgba)?;
            let mut memory = self
                .memory(levels.iter().map(|level| level.rgba.len()).sum())
                .map_err(|error| error.to_string())?;
            let mut at = 0;
            for level in &levels {
                let swizzled = codec::tiles::swizzle_blocks(
                    &level.rgba,
                    4,
                    level.width as usize,
                    level.height as usize,
                );
                put_tile(&mut memory, at, &swizzled)?;
                at += swizzled.len();
            }
            let [level, _] = &levels;
            Ok(Decoded::Upload(memory, [level.width, level.height]))
        }

        fn mask(&self, path: &str) -> Result<Decoded, String> {
            let file = read(&self.vfs, path)?;
            let png = codec::Png::read(&file).map_err(|error| format!("{path}: {error}"))?;
            let size = [png.image.width, png.image.height];
            let pitch = (size[0] + 1).next_multiple_of(8) as usize * 4;
            let mut memory = self
                .memory(pitch * (size[1] as usize + 1))
                .map_err(|error| format!("{path}: {error}"))?;
            png.decode_into(memory.bytes(), pitch)
                .map_err(|error| format!("{path}: {error}"))?;
            scene::pad_mask(memory.bytes(), pitch, size);
            Ok(Decoded::Mask { memory, size })
        }

        fn png(&self, path: &str, page: bool) -> Result<Decoded, String> {
            let file = read(&self.vfs, path)?;
            let png = codec::Png::read(&file).map_err(|error| format!("{path}: {error}"))?;
            let image = png.image;
            let rows = image.width.next_multiple_of(8);
            let mut memory = self
                .memory(TexelFormat::A8B8G8R8.bytes(rows, image.height))
                .map_err(|error| format!("{path}: {error}"))?;
            png.decode_into(memory.bytes(), rows as usize * 4)
                .map_err(|error| format!("{path}: {error}"))?;
            Ok(Decoded::Rgba {
                memory,
                width: image.width,
                height: image.height,
                place: if page {
                    engine::place_picture(to_f32(image.width))
                } else {
                    (
                        [1.0 / to_f32(image.width), 1.0 / to_f32(image.height)],
                        [0.0; 2],
                    )
                },
            })
        }

        fn picture(&self, name: &str) -> Result<Decoded, String> {
            let (sharp, blur) = scene::filter::unblurred(name);
            let (path, kind) = picture::find(sharp, |path| self.vfs.lookup(path).is_some())
                .ok_or_else(|| format!("picture {name} not found"))?;
            if let Some(amount) = blur {
                let level = scene::filter::blurred(&LEVEL.to_string(), amount);
                return match kind {
                    Kind::Svg => self.svg(&path, blur, false),
                    Kind::Dzi => {
                        let (inflated, width, height) = self.dzi_level(&path, &level)?;
                        let decoded = placed(
                            inflated,
                            [width, height],
                            engine::place_picture(to_f32(width)),
                        );
                        Ok(with_source(decoded, &path, Some(amount)))
                    }
                    Kind::Png | Kind::Movie => {
                        Err(format!("picture {name}: {path} has no blurred pack"))
                    }
                };
            }
            match kind {
                Kind::Svg => self.svg(&path, None, false),
                Kind::Png => self.png(&path, true),
                Kind::Dzi => {
                    let (inflated, width, height) = self.dzi(&path)?;
                    let decoded = placed(
                        inflated,
                        [width, height],
                        engine::place_picture(to_f32(width)),
                    );
                    Ok(with_source(decoded, &path, None))
                }
                Kind::Movie => movie(self, &path).map_err(|error| format!("{path}: {error}")),
            }
        }

        fn story_svg(&self, src: &str) -> Result<Decoded, String> {
            let (name, _) = format::screen::split_query(src);
            let Some((path, Kind::Svg)) =
                picture::find(name, |path| self.vfs.lookup(path).is_some())
            else {
                return Ok(Decoded::Story(None));
            };
            let text = String::from_utf8(read(&self.vfs, &path)?)
                .map_err(|error| format!("{path}: {error}"))?;
            if !svg::story(&text) {
                return Ok(Decoded::Story(None));
            }
            let framing = picture::framing(
                &path,
                |path| self.vfs.lookup(path).is_some(),
                |path| read(&self.vfs, path),
            )?;
            let standard = framing.map(|framing| svg::framed(text.clone(), Some(framing.standard)));
            let text = svg::framed(text, framing.map(|framing| framing.wide));
            let dir = path.rsplit_once('/').map_or("", |(dir, _)| dir).to_owned();
            let picture = StoryPicture::read(src, dir, text, standard)?;
            Ok(Decoded::Story(Some(Arc::new(picture))))
        }

        fn svg(&self, path: &str, blur: Option<f32>, unit: bool) -> Result<Decoded, String> {
            let bytes = read(&self.vfs, path)?;
            let framing = if unit {
                None
            } else {
                picture::framing(
                    path,
                    |path| self.vfs.lookup(path).is_some(),
                    |path| read(&self.vfs, path),
                )?
            };
            let wide = framing.map_or(Transform::IDENTITY, |framing| framing.wide);
            let shape = svg::picture(&bytes, wide)
                .ok_or_else(|| format!("{path}: an SVG shape not read yet"))?;
            let (href, placement, size) = match shape {
                svg::Picture::Fill {
                    colour,
                    canvas,
                    rect,
                } => {
                    let (scale, offset) = engine::place_svg_canvas(unit, canvas);
                    return Ok(Decoded::Fill {
                        colour,
                        rect,
                        scale,
                        offset,
                    });
                }
                svg::Picture::Image {
                    href,
                    scale,
                    offset,
                    size,
                } => (href, (scale, offset), size),
            };
            let dir = path.rsplit_once('/').map_or("", |(dir, _)| dir);
            let image = format!("{dir}/{}", href.trim_start_matches("./"));
            let pack = blur.map_or_else(
                || LEVEL.to_string(),
                |amount| scene::filter::blurred(&LEVEL.to_string(), amount),
            );
            let (inflated, width, height) = self.dzi_level(&image, &pack)?;
            let texels = [width, height];
            let place = engine::place_svg_picture(unit, placement, size, texels);
            let mut decoded = placed(inflated, texels, place);
            if let Decoded::Picture { standard, .. } = &mut decoded {
                *standard =
                    framing.and_then(|framing| engine::reframe(&bytes, &framing, texels, place));
            }
            Ok(with_source(decoded, &image, blur))
        }

        fn unit(&self, path: &str) -> Result<Decoded, String> {
            let stem = path.rsplit_once('.').map_or(path, |(stem, _)| stem);
            let found = ["svg", "png", "dzi"]
                .into_iter()
                .map(|extension| format!("{stem}.{extension}"))
                .find(|candidate| self.vfs.lookup(candidate).is_some())
                .ok_or_else(|| format!("story picture {path} not found"))?;
            match found.rsplit_once('.').map(|(_, extension)| extension) {
                Some("svg") => self.svg(&found, None, true),
                Some("png") => self.png(&found, false),
                _ => {
                    let (inflated, width, height) = self.dzi(&found)?;
                    let scale = [1.0 / to_f32(width), 1.0 / to_f32(height)];
                    let decoded = placed(inflated, [width, height], (scale, [0.0; 2]));
                    Ok(with_source(decoded, &found, None))
                }
            }
        }

        fn dzi(&self, path: &str) -> Result<(Inflated, u32, u32), String> {
            self.dzi_level(path, &LEVEL.to_string())
        }

        fn dzi_level(&self, path: &str, pack: &str) -> Result<(Inflated, u32, u32), String> {
            let bytes = read(&self.vfs, path)?;
            let dzi = Dzi::parse(&bytes).map_err(|error| format!("{path}: {error}"))?;
            if dzi.levels.get(LEVEL).is_none() {
                return Err(format!("{path} has no level {LEVEL}"));
            }
            let stem = path.trim_end_matches(".dzi");
            let pack_path = format!("{stem}/{pack}.mpk");
            Ok((self.inflate(&pack_path)?, dzi.width, dzi.height))
        }

        fn inflate(&self, path: &str) -> Result<Inflated, String> {
            let entry = found(&self.vfs, path)?;
            let tag = self.tag.get().wrapping_add(1);
            self.tag.set(tag);
            let now = process_time_us();
            self.queue.request(tag, entry, now, 0, now);
            let inflated = self.receive(path, entry.size, tag);
            if inflated.is_err() {
                self.queue.cancel(tag);
            }
            inflated
        }

        fn receive(&self, path: &str, size: u32, tag: u32) -> Result<Inflated, String> {
            let size = usize::try_from(size).map_err(|error| error.to_string())?;
            let mut load = PackLoad::new(size);
            let mut head = Vec::new();
            let mut memory: Option<TextureMemory> = None;
            loop {
                let chunk = next_chunk(&self.chunks, tag)
                    .map_err(|_| "the I/O thread stopped".to_owned())?;
                let mut bytes = chunk.bytes.map_err(|error| format!("{path}: {error}"))?;
                if memory.is_none() {
                    head.append(&mut bytes);
                    if let Ok(header) = format::pack::Pack::parse(&head, size) {
                        let texels: usize = header
                            .tiles
                            .iter()
                            .map(|tile| tile.texture_len().next_multiple_of(16))
                            .sum();
                        let room = self.memory(texels.max(16));
                        memory = Some(room.map_err(|error| error.to_string())?);
                        bytes = std::mem::take(&mut head);
                    }
                }
                if let Some(memory) = memory.as_mut() {
                    load.push(&bytes, memory.bytes())
                        .map_err(|error| format!("{path}: {error}"))?;
                }
                if chunk.last {
                    break;
                }
            }
            let memory = memory.ok_or_else(|| format!("{path}: no pack header"))?;
            if !load.done() {
                return Err(format!("{path} ended before its last tile"));
            }
            let layouts = load
                .placed()
                .iter()
                .map(|placed| {
                    let format = match placed.tile.format {
                        BlockFormat::Bc1 => TexelFormat::Bc1,
                        BlockFormat::Bc3 => TexelFormat::Bc3,
                        BlockFormat::Rgba8 => TexelFormat::A8B8G8R8Swizzled,
                    };
                    (
                        placed.offset,
                        u32::from(placed.tile.width),
                        u32::from(placed.tile.height),
                        format,
                    )
                })
                .collect();
            let header = load
                .pack()
                .ok_or_else(|| format!("{path}: no pack header"))?;
            Ok((memory, layouts, header.grid.clone(), u32::from(header.cols)))
        }
    }

    fn movie(worker: &Worker, path: &str) -> Result<Decoded, String> {
        let stem = path.trim_end_matches(".webm");
        let frames = format!("{stem}.frames");
        if worker.vfs.lookup(&frames).is_some() {
            return short_movie(worker, &frames);
        }
        let mp4 = format!("{stem}.mp4");
        let entry = found(&worker.vfs, &mp4)?;
        let read = |from: usize, to: usize| {
            worker
                .vfs
                .read(entry, from as u64, to.saturating_sub(from))
                .map_err(|error| format!("{mp4}: {error}"))
        };
        let size = usize::try_from(entry.size).map_err(|error| error.to_string())?;
        let mut head = read(0, MOVIE_HEAD.min(size))?;
        let moov_end =
            format::mp4::moov_end(&head).ok_or_else(|| format!("{mp4}: no movie header"))?;
        head.extend(read(head.len(), moov_end.min(size))?);
        let size = format::mp4::video_size(&head)
            .ok_or_else(|| format!("{mp4}: no video track header"))?;
        let length = format::mp4::video_length(&head)
            .ok_or_else(|| format!("{mp4}: no video media header"))?;
        let packets = format::mp4::video_packet_times(&head)
            .filter(|packets| !packets.is_empty())
            .ok_or_else(|| format!("{mp4}: no video sample times"))?;
        let packs = format!("{}/{}", dir(), res::PACKS);
        let storage = Archives::open(SceIo, &[packs]).map_err(|error| error.to_string())?;
        if Movie::player() != PlayerState::Free {
            return Ok(Decoded::PlayerTaken);
        }
        let gain = f32::from_bits(MOVIE_GAIN.load(Ordering::Relaxed));
        Ok(
            match Movie::open(storage, 0, entry.offset, entry.size.into(), gain) {
                Ok(movie) => Decoded::Movie(movie, size, length, packets),
                Err(error) => Decoded::NotOpened(error.to_string()),
            },
        )
    }

    fn short_movie(worker: &Worker, path: &str) -> Result<Decoded, String> {
        let entry = found(&worker.vfs, path)?;
        let len = usize::try_from(entry.size).map_err(|error| error.to_string())?;
        let read = |from: usize, buf: &mut [u8]| {
            worker
                .vfs
                .read_into(entry, from as u64, buf)
                .map_err(|error| format!("{path}: {error}"))
        };
        let mut head = vec![0; FRAMES_HEAD.min(len)];
        read(0, &mut head)?;
        let frames = format::frames::Frames::parse(&head, len)
            .map_err(|error| format!("{path}: {error}"))?;
        let mut memory = worker
            .memory(len.max(16))
            .map_err(|error| error.to_string())?;
        let bytes = memory.bytes();
        bytes[..head.len()].copy_from_slice(&head);
        read(head.len(), &mut bytes[head.len()..len])?;
        Ok(Decoded::Frames { memory, frames })
    }

    const fn layer_slot(content: Content, scale: [f32; 2], offset: [f32; 2]) -> Slot {
        Slot::Layer(whole_layer(content, scale, offset))
    }

    const fn whole_layer(content: Content, scale: [f32; 2], offset: [f32; 2]) -> Layer {
        Layer {
            content,
            scale,
            turn: 0.0,
            offset,
            opacity: Tween::constant(1.0),
            blend: gfx::Blend::Alpha,
            filter: None,
            standard: None,
        }
    }

    fn placed(
        (memory, layouts, grid, cols): Inflated,
        picture: [u32; 2],
        (scale, offset): ([f32; 2], [f32; 2]),
    ) -> Decoded {
        Decoded::Picture {
            memory,
            layouts,
            grid,
            cols,
            picture,
            scale,
            offset,
            standard: None,
            source: None,
        }
    }

    fn with_source(mut decoded: Decoded, dzi: &str, blur: Option<f32>) -> Decoded {
        if let Decoded::Picture { source, .. } = &mut decoded {
            *source = Some((dzi.to_owned(), blur));
        }
        decoded
    }

    fn exact_picture(
        vfs: &Vfs<Archives>,
        helpers: &ExactHelpers,
        job: &ExactJob,
    ) -> Result<Exact, NoCopy> {
        let dzi = job.dzi.as_str();
        let text = read(vfs, dzi)?;
        let parsed = Dzi::parse(&text).map_err(|error| format!("{dzi}: {error}"))?;
        let level = parsed
            .levels
            .first()
            .ok_or_else(|| format!("{dzi} has no levels"))?;
        let mut memory = TextureMemory::spare(job.bytes.max(16))
            .map_err(|error| NoCopy::Memory(error.to_string()))?;
        let tiles = if let Some(amount) = job.blur {
            // The blur reads across tile edges, so a blurred picture is joined whole first.
            let mut picture = codec::tiles::Level {
                width: parsed.width,
                height: parsed.height,
                rgba: vec![0; parsed.width as usize * parsed.height as usize * 4],
            };
            let mut tile = Vec::new();
            for (cell, name) in (0..).zip(&level.tiles) {
                let Some(name) = name else { continue };
                let stem = format::dzi::tile_stem(dzi, name);
                let size = decode_tile(vfs, &stem, &mut tile)?;
                let at = [cell % level.cols, cell / level.cols].map(|at| at * DZI_PITCH);
                blit(&mut picture, at, &tile, size);
            }
            codec::blur(&mut picture.rgba, picture.width as usize, amount);
            let (cut, tiles) = codec::tiles::ExactCut::new(
                [picture.width, picture.height],
                picture.width.div_ceil(codec::tiles::SOURCE),
                &job.kept,
                job.bytes,
            )?;
            cut.run_joined(&picture, |at, tile| put_tile(&mut memory, at, tile))?;
            log(&format!(
                "marie: exact {dzi}: blurred, joined, heap {} B with it held",
                heap_used()
            ));
            tiles
        } else {
            let started = process_time_us();
            let (cut, tiles) = codec::tiles::ExactCut::new(
                [parsed.width, parsed.height],
                level.cols,
                &job.kept,
                job.bytes,
            )?;
            let cutting = Arc::new(ExactCutting {
                dzi: dzi.to_owned(),
                names: level
                    .tiles
                    .iter()
                    .map(|name| name.as_ref().map(ToString::to_string))
                    .collect(),
                cut,
                memory: Mutex::new(memory),
                heap_peak: AtomicUsize::new(0),
            });
            helpers.cut(vfs, &cutting)?;
            log(&format!(
                "marie: exact {dzi}: {} tiles, {} source tiles held at most, {} us, heap peak {} B",
                tiles.len(),
                cutting.cut.most_held(),
                process_time_us() - started,
                cutting.heap_peak.load(Ordering::Relaxed)
            ));
            memory = Arc::into_inner(cutting)
                .ok_or("an exact helper still holds the copy")?
                .memory
                .into_inner()
                .map_err(|error| error.to_string())?;
            tiles
        };
        let layouts = tiles
            .into_iter()
            .map(|(offset, width, height)| (offset, width, height, TexelFormat::A8B8G8R8Swizzled))
            .collect();
        Ok((memory, layouts))
    }

    fn heap_used() -> usize {
        free_memory().map_or(0, |free| free.heap_used)
    }

    fn decode_tile(
        vfs: &Vfs<Archives>,
        stem: &str,
        rgba: &mut Vec<u8>,
    ) -> Result<[u32; 2], String> {
        let webp = format!("{stem}.webp");
        let (path, size) = if vfs.lookup(&webp).is_some() {
            let size = platform_vita::decode_webp(&read(vfs, &webp)?, rgba);
            (webp, size)
        } else {
            let png = format!("{stem}.png");
            let size = platform_vita::decode_png(&read(vfs, &png)?, rgba);
            (png, size)
        };
        size.map(<[u32; 2]>::from)
            .map_err(|error| format!("{path}: {error}"))
    }

    fn blit(picture: &mut codec::tiles::Level, at: [u32; 2], tile: &[u8], size: [u32; 2]) {
        let columns = size[0].min(picture.width.saturating_sub(at[0])) as usize * 4;
        for row in 0..size[1].min(picture.height.saturating_sub(at[1])) {
            let from = (row * size[0]) as usize * 4;
            let to = ((at[1] + row) * picture.width + at[0]) as usize * 4;
            picture.rgba[to..to + columns].copy_from_slice(&tile[from..from + columns]);
        }
    }

    fn exact_bytes(layouts: &[(usize, u32, u32, TexelFormat)]) -> usize {
        layouts
            .iter()
            .map(|&(_, width, height, _)| {
                let (width, height) = TexelFormat::A8B8G8R8Swizzled.stored_size(width, height);
                let level0 = width as usize * height as usize * 4;
                let level1 = (width / 2).max(1) as usize * (height / 2).max(1) as usize * 4;
                level0.next_multiple_of(16) + level1.next_multiple_of(16)
            })
            .sum()
    }

    fn mask_path(name: &str) -> String {
        format!("data/picture/mask/{name}.png")
    }

    fn found(vfs: &Vfs<Archives>, path: &str) -> Result<Entry, String> {
        vfs.lookup(path)
            .ok_or_else(|| format!("{path} is in no archive"))
    }

    fn read(vfs: &Vfs<Archives>, path: &str) -> Result<Vec<u8>, String> {
        let entry = vfs
            .lookup(path)
            .ok_or_else(|| format!("{path} is not in the archives"))?;
        let len = usize::try_from(entry.read_len()).map_err(|error| error.to_string())?;
        vfs.read(entry, 0, len)
    }

    #[allow(clippy::cast_precision_loss, reason = "picture sizes stay below 2^24")]
    const fn to_f32(value: u32) -> f32 {
        value as f32
    }

    fn max_frames() -> u64 {
        let Some(path) = control("frames.txt") else {
            return u64::MAX;
        };
        fs::read_to_string(path)
            .ok()
            .and_then(|text| text.trim().parse().ok())
            .unwrap_or(DEFAULT_FRAMES)
    }

    static STOP_ASKED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

    /// On a thread of its own, because looking for the file takes tens of ms while the card is busy with a load.
    fn watch_for_stop() {
        let Some(path) = control("stop.txt") else {
            return;
        };
        std::thread::spawn(move || {
            place_files_thread();
            while !fs::exists(&path).unwrap_or(false) {
                std::thread::sleep(std::time::Duration::from_secs(3));
            }
            STOP_ASKED.store(true, Ordering::Relaxed);
        });
    }

    fn create(path: &str) -> Result<BufWriter<File>, String> {
        File::create(path)
            .map(BufWriter::new)
            .map_err(|error| format!("{path}: {error}"))
    }

    fn spooled(spool: &mut Option<Spool>, path: &str) -> Result<Spooled, String> {
        let Some(spool) = spool else {
            return Ok(Spooled::discard());
        };
        File::create(path)
            .map(|file| spool.file(file))
            .map_err(|error| format!("{path}: {error}"))
    }

    fn write_change(
        log: &mut impl std::io::Write,
        index: usize,
        started: u64,
        shown: u64,
        layers: usize,
        quads: usize,
        rgba: &[u8],
    ) -> Result<(), String> {
        writeln!(
            log,
            "change {index} at frame {started}: shown frame {shown}, {layers} layers, {quads} display quads, \
             rgba fnv {:016x}",
            trace::fnv1a64(rgba)
        )
        .map_err(|error| error.to_string())?;
        write_ppm(&format!("{OUT}/change-{index}.ppm"), rgba)
    }

    /// Streams the frame a row at a time: a whole-file buffer would take 1.5 MB of heap on top of the 2 MB of pixels.
    fn write_ppm(path: &str, rgba: &[u8]) -> Result<(), String> {
        let fail = |error: std::io::Error| format!("{path}: {error}");
        let mut ppm = create(path)?;
        write!(ppm, "P6\n{WIDTH} {HEIGHT}\n255\n").map_err(fail)?;
        let mut row = Vec::with_capacity(WIDTH as usize * 3);
        for pixels in rgba.chunks(WIDTH as usize * 4) {
            row.clear();
            row.extend(
                pixels
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .flat_map(|pixel| &pixel[..3]),
            );
            ppm.write_all(&row).map_err(fail)?;
        }
        ppm.flush().map_err(fail)
    }

    fn dump_copy(
        renderer: &mut platform_vita::Renderer,
        picture: TextureId,
        filter: gfx::Filter,
    ) -> Result<(), String> {
        let texels = renderer
            .copy_texels(picture, filter)
            .map_err(|error| error.to_string())?;
        let filter = match filter {
            gfx::Filter::Inv { weight } => format!("inv {weight}"),
            gfx::Filter::Col {
                weight,
                hls: [hue, lightness, saturation],
            } => {
                format!("col {weight} {hue} {lightness} {saturation}")
            }
        };
        let mut bytes = format!(
            "{:?} {} {} {} {filter}\n",
            texels.format, texels.levels, texels.width, texels.height
        )
        .into_bytes();
        bytes.extend_from_slice(&texels.picture);
        bytes.extend_from_slice(&texels.copy);
        fs::write(format!("{OUT}/copy-{}.bin", picture.0), bytes).map_err(|error| error.to_string())
    }

    #[derive(Default)]
    struct CopyDump {
        listed: Vec<(TextureId, gfx::Filter)>,
        dumped: Vec<gfx::Filter>,
    }

    impl CopyDump {
        fn asked() -> Option<Self> {
            let asked =
                control("dump-copies.txt").is_some_and(|path| fs::exists(path).unwrap_or(false));
            asked.then(Self::default)
        }

        fn write_new(&mut self, renderer: &mut platform_vita::Renderer) -> Result<(), String> {
            for (picture, filter) in std::mem::take(&mut self.listed) {
                if !self.dumped.contains(&filter) {
                    dump_copy(renderer, picture, filter)?;
                    self.dumped.push(filter);
                }
            }
            self.listed = renderer.copies().map_err(|error| error.to_string())?;
            Ok(())
        }
    }

    /// The line `waits` instead writes the first frame of each key wait or choice. Frame numbers differ between runs,
    /// so only a script event places a shot at the same moment in two runs.
    fn shots() -> Result<Shots, String> {
        let Some(path) = control("shots.txt") else {
            return Ok(Shots::Frames(Vec::new()));
        };
        match fs::read_to_string(&path) {
            Ok(text) if text.trim() == "waits" => Ok(Shots::Waits(0)),
            Ok(text) => text
                .trim()
                .split(',')
                .map(|frame| {
                    frame
                        .trim()
                        .parse()
                        .map_err(|_| format!("{path}: not a frame: {frame}"))
                })
                .collect::<Result<_, _>>()
                .map(Shots::Frames),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                Ok(Shots::Frames(Vec::new()))
            }
            Err(error) => Err(format!("{path}: {error}")),
        }
    }

    enum Shots {
        Frames(Vec<u64>),
        Waits(u32),
    }

    impl Shots {
        fn resting(&self, engine: &Engine<'_>) -> bool {
            matches!(self, Self::Waits(_)) && engine.save().is_ok()
        }

        fn take(&mut self, frame: u64, resting: bool, engine: &Engine<'_>) -> Option<String> {
            match self {
                Self::Frames(frames) => frames.contains(&frame).then(|| format!("shot-{frame}")),
                Self::Waits(waits) => (!resting && engine.save().is_ok()).then(|| {
                    *waits += 1;
                    format!("wait-{waits}")
                }),
            }
        }
    }

    fn skips() -> Result<Option<u64>, String> {
        let Some(path) = control("skips.txt") else {
            return Ok(None);
        };
        match fs::read_to_string(&path) {
            Ok(text) => match text.trim().parse() {
                Ok(every) if every >= 2 => Ok(Some(every)),
                _ => Err(format!(
                    "{path}: not a period of 2 frames or more: {}",
                    text.trim()
                )),
            },
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(format!("{path}: {error}")),
        }
    }

    const CONVERTER: &str = "Run the converter again and copy its output.";

    const INCOMPLETE: &str =
        "The converted files are incomplete.\nRun the converter again and copy all of its output.";

    type Unfit = (String, String);

    fn black() -> gfx::DrawList {
        gfx::DrawList {
            passes: vec![gfx::Pass {
                target: Target::Display,
                clear: [0, 0, 0, 255],
                quads: Vec::new(),
            }],
        }
    }

    fn check_folder() -> Result<(), Unfit> {
        let dir = dir();
        let started = process_time_us();
        let missing = |file: &str| {
            let message = format!("{file} is missing from {dir}.\n{CONVERTER}");
            (message.clone(), message)
        };
        let size =
            |file| platform_vita::file_size(&format!("{dir}/{file}")).map_err(|_| missing(file));
        let sizes = [size(res::GAME)?, size(res::PACKS)?];
        let manifest = fs::read(format!("{dir}/{MANIFEST}")).map_err(|_| missing(MANIFEST))?;
        let end = |file: &str, from: u64, len: usize| {
            let archive = Archives::open(SceIo, &[format!("{dir}/{file}")])
                .map_err(|error| error.to_string())?;
            let mut end = vec![0; len];
            archive.read_at(0, from, &mut end)?;
            Ok(end)
        };
        res::manifest::check(&String::from_utf8_lossy(&manifest), sizes, end)
            .map_err(|problem| (problem, INCOMPLETE.to_owned()))?;
        log(&format!(
            "marie: install check: {} us",
            process_time_us() - started
        ));
        Ok(())
    }

    fn mount_archives() -> Result<Vfs<Archives>, String> {
        let dir = dir();
        let files = [res::GAME, res::PACKS];
        let unreadable = |error: &dyn std::fmt::Display| {
            format!(
                "{} or {} in {dir} cannot be read ({error}).\n{CONVERTER}",
                res::GAME,
                res::PACKS
            )
        };
        let archives = Archives::open(SceIo, &files.map(|file| format!("{dir}/{file}")))
            .map_err(|error| unreadable(&error))?;
        Vfs::mount(archives, [Some(res::GAME_KEY), None]).map_err(|error| unreadable(&error))
    }

    struct OverBlack<'a>(&'a mut Renderer);

    impl message_box::System for OverBlack<'_> {
        type Box = Message;

        fn open(&mut self, text: &str) -> Result<Message, String> {
            Message::open(text).map_err(|error| format!("{error:?}"))
        }

        fn gone(&mut self, message: &mut Message) -> Result<bool, String> {
            message.poll().map_err(|error| format!("{error:?}"))
        }

        fn frame(&mut self) -> Result<(), String> {
            self.0
                .submit(&black())
                .map_err(|error| format!("{error:?}"))
        }
    }

    fn tell(renderer: &mut Renderer, text: &str) {
        renderer.set_dialog(true);
        if let Err(error) = message_box::tell(&mut OverBlack(renderer), text) {
            report(&format!("message box: {error}"));
        }
        renderer.set_dialog(false);
    }

    fn new_loader(
        mut renderer: Renderer,
        vfs: Vfs<Archives>,
    ) -> Result<(Loader, TextureId, Arc<Vfs<Archives>>), String> {
        let vfs = Arc::new(vfs);
        let white = renderer
            .upload(1, 1, &[255; 4])
            .map_err(|error| error.to_string())?;
        renderer
            .make_captures(engine::CAPTURE_SLOTS)
            .map_err(|error| error.to_string())?;
        let queue = Arc::new(Queue::new(CHUNK));
        let (chunk_sender, chunks) = mpsc::sync_channel(CHUNKS_AHEAD);
        {
            let (queue, vfs) = (Arc::clone(&queue), Arc::clone(&vfs));
            std::thread::spawn(move || {
                if let Err(error) = place_current_thread(CORE_1, IO_PRIORITY) {
                    log(&format!("marie: I/O thread placement: {error}"));
                }
                site(c"I/O thread");
                queue.serve(&*vfs, process_time_us, |chunk| {
                    drop(chunk_sender.send(chunk));
                });
            });
        }
        let (jobs, job_receiver) = mpsc::channel::<Job>();
        let (finished, done) = mpsc::channel();
        let worker = Worker {
            vfs: Arc::clone(&vfs),
            queue,
            chunks,
            tag: Cell::new(0),
            refused: Cell::new(false),
        };
        std::thread::spawn(move || {
            if let Err(error) = place_current_thread(CORE_2, WORKER_PRIORITY) {
                log(&format!("marie: decode worker placement: {error}"));
            }
            while let Ok(job) = job_receiver.recv() {
                site(job.site());
                if finished.send((job.key(), worker.run(&job))).is_err() {
                    return;
                }
            }
        });
        let (exact_jobs, exact_receiver) = mpsc::channel::<ExactJob>();
        let (exact_finished, exact_done) = mpsc::channel();
        {
            let vfs = Arc::clone(&vfs);
            std::thread::spawn(move || {
                if let Err(error) = place_background_thread(EXACT_CORES[0], EXACT_PRIORITY) {
                    log(&format!("marie: exact worker placement: {error}"));
                }
                let helpers = ExactHelpers::start(&vfs);
                while let Ok(job) = exact_receiver.recv() {
                    site(c"decode exact picture");
                    let decoded = exact_picture(&vfs, &helpers, &job);
                    if exact_finished.send((job.key, decoded)).is_err() {
                        return;
                    }
                }
            });
        }
        let budget = control("budget.txt")
            .and_then(|path| fs::read_to_string(path).ok())
            .and_then(|bytes| bytes.trim().parse().ok())
            .unwrap_or(PICTURE_BUDGET);
        let exact = control("exact.txt")
            .and_then(|path| fs::read_to_string(path).ok())
            .map_or(engine::residency::EXACT_PICTURES, |text| {
                text.trim() == "on"
            });
        platform_vita::set_texture_budget(budget);
        let loader = Loader {
            renderer,
            vfs: Arc::clone(&vfs),
            slots: HashMap::new(),
            jobs,
            done,
            finished: Vec::new(),
            load_us: 0,
            residency: Residency::new(budget).with_exact(exact),
            ahead: false,
            frame: 0,
            drawn: None,
            movies: HashMap::new(),
            one_player: OnePlayer::default(),
            played_movies: Vec::new(),
            frames: HashMap::new(),
            opening: HashMap::new(),
            uploads: HashMap::new(),
            uploaded: 0,
            freed: Vec::new(),
            exact_jobs,
            exact_done,
            exact_busy: Vec::new(),
            exact_sources: HashMap::new(),
            exact_shown: HashMap::new(),
            exact_changed: Vec::new(),
            swap_bakes: crate::swap_bakes::SwapBakes::default(),
            exact_waits: HashMap::new(),
            parts: Parts::default(),
        };
        Ok((loader, white, vfs))
    }

    fn prepare() -> Result<(), String> {
        let placed =
            place_current_thread(CORE_0, FRAME_PRIORITY).map_err(|error| error.to_string())?;
        log(&format!(
            "marie: frame thread at mask {:#x}, priority {}",
            placed.0, placed.1
        ));
        let made = if bench() { fs::create_dir(OUT) } else { Ok(()) };
        match made {
            Err(error) if error.kind() != std::io::ErrorKind::AlreadyExists => {
                return Err(format!("mkdir {OUT}: {error}"));
            }
            _ => {}
        }
        platform_vita::listen_for_resumes().map_err(|error| error.to_string())
    }

    fn write_defects(out: &mut impl std::io::Write, engine: &Engine<'_>) -> Result<(), String> {
        for (frame, error) in &engine.run.missing {
            writeln!(out, "missing at frame {frame}: {error}")
                .map_err(|error| error.to_string())?;
        }
        for late in &engine.run.late_starts {
            writeln!(
                out,
                "late start: change {} at frame {}, {} frames late",
                late.change, late.frame, late.frames
            )
            .map_err(|error| error.to_string())?;
        }
        for (frame, what, frames) in &engine.run.late_layers {
            writeln!(
                out,
                "late layer at frame {frame}: {what}, {frames} frames late"
            )
            .map_err(|error| error.to_string())?;
        }
        Ok(())
    }

    const MEMORY_EVERY: u64 = 100;
    const MEMORY_HEADER: &str = "frame,user,cdram,phycont,heap_arena,heap_used,rust_small,rust_large,large_count,slots,text_slots,text_bytes,loading,small_1k,small_16k,small_64k,small_256k,tex_main,tex_cdram,tex_blocks,tex_main_peak,tex_cdram_peak,tex_blocks_peak,tex_main_refused,tex_waits,tex_failed,heap_free_block_low,tex_main_kept,tex_cdram_kept,tex_reused,tex_returned";

    fn write_memory(
        out: &mut impl std::io::Write,
        frame: &str,
        loader: Option<&Loader>,
    ) -> Result<(), String> {
        let free = free_memory().map_err(|error| error.to_string())?;
        let textures = platform_vita::texture_stats();
        let (small, large, large_count) = platform_vita::heap_split();
        let (slots, text_slots, text_bytes, loading) =
            loader.map_or((0, 0, 0, 0), Loader::slot_stats);
        let row = format!(
            "{frame},{},{},{},{},{},{},{large},{large_count},{slots},{text_slots},{text_bytes},{loading},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{}",
            free.user,
            free.cdram,
            free.phycont as usize + Movie::free_pool_bytes(),
            free.heap_arena,
            free.heap_used,
            small.iter().sum::<usize>(),
            small.map(|bytes| bytes.to_string()).join(","),
            textures.main,
            textures.cdram,
            textures.blocks,
            textures.main_peak,
            textures.cdram_peak,
            textures.blocks_peak,
            textures.main_refused,
            textures.waits,
            textures.failed,
            platform_vita::least_free_block(),
            textures.main_kept,
            textures.cdram_kept,
            textures.reused,
            textures.returned,
        );
        log(&format!("marie: memory {row}"));
        // Flushed per row: a run stopped from outside still leaves every row written so far.
        writeln!(out, "{row}")
            .and_then(|()| out.flush())
            .map_err(|error| error.to_string())
    }

    fn memory_csv(spool: &mut Option<Spool>) -> Result<Spooled, String> {
        let mut memory = spooled(spool, &format!("{OUT}/memory.csv"))?;
        writeln!(memory, "{MEMORY_HEADER}").map_err(|error| error.to_string())?;
        write_memory(&mut memory, "boot", None)?;
        Ok(memory)
    }

    fn sample_memory(memory: &mut Spooled, loader: &Loader) -> Result<(), String> {
        let frame = loader.frame;
        if !frame.is_multiple_of(MEMORY_EVERY) {
            return Ok(());
        }
        write_memory(memory, &frame.to_string(), Some(loader))
    }

    fn close_memory(mut memory: Spooled, frame: u64) -> Result<(), String> {
        write_memory(&mut memory, &frame.to_string(), None)?;
        memory.flush().map_err(|error| error.to_string())
    }

    fn trace_writer(spool: &mut Option<Spool>, exec: &Exec) -> Result<Writer<Spooled>, String> {
        let data_len = exec.data.len().to_string();
        Ok(Writer::new(
            spooled(spool, &format!("{OUT}/trace.jsonl"))?,
            &[
                ("producer", "marie-vita"),
                ("mode", "compare"),
                ("title", "dies-irae"),
                ("edition", "data4"),
                ("archives", res::GAME),
                ("vm_data_len", &data_len),
                ("start", "label:main"),
            ],
        ))
    }

    fn frames_csv(spool: &mut Option<Spool>) -> Result<Spooled, String> {
        let mut times = spooled(spool, &format!("{OUT}/frames.csv"))?;
        writeln!(
            times,
            "frame,step_us,load_us,text_us,typeset_us,upload_us,update_waits,update_wait_us,update_write_us,submit_us,submit_gpu_wait_us,submit_display_wait_us,submit_vertex_us,submit_draw_us,resident_bytes,underruns,vm_us,apply_us,ahead_us,draw_us,stage_us,dialogs_us,at_us,flipped_vcount,commands,layouts,letters,baked,files_us,settle_us,exact_us,movies_us,writing"
        )
        .map_err(|error| error.to_string())?;
        Ok(times)
    }

    fn compares() -> Result<bool, String> {
        let Some(path) = control("compare.txt") else {
            return Ok(false);
        };
        fs::exists(&path).map_err(|error| format!("{path}: {error}"))
    }

    fn write_ended_changes(
        changes: &mut Spooled,
        written: &mut Option<usize>,
        frame: u64,
        engine: &Engine,
        loader: &mut Loader,
        list: &gfx::DrawList,
    ) -> Result<(), String> {
        let Some(written) = written else {
            return Ok(());
        };
        let time = engine::frame_time(frame);
        let ended = engine
            .run
            .changes
            .since(*written)
            .iter()
            .take_while(|change| change.end <= time && change.frame < frame)
            .count();
        if ended == 0 {
            return Ok(());
        }
        let rgba = loader
            .renderer
            .read_frame()
            .map_err(|error| error.to_string())?;
        let quads: usize = list
            .passes
            .iter()
            .filter(|pass| pass.target == Target::Display)
            .map(|pass| pass.quads.len())
            .sum();
        let layers = engine.scene.layers.len() + engine.scene.window.len();
        for change in &engine.run.changes.since(*written)[..ended] {
            write_change(changes, *written, change.frame, frame, layers, quads, &rgba)?;
            *written += 1;
        }
        Ok(())
    }

    fn type_text(
        inputs: Vec<Input>,
        (keyboard, pad): (&mut Option<Keyboard>, &mut crate::pad::Pad),
        engine: &mut Engine<'_>,
        renderer: &mut Renderer,
    ) -> Vec<Input> {
        if let Some(open) = keyboard {
            let answer = match open.poll() {
                Ok(None) => return Vec::new(),
                Ok(Some(answer)) => answer,
                Err(error) => {
                    report(&format!("keyboard: {error:?}"));
                    None
                }
            };
            *keyboard = None;
            renderer.set_dialog(false);
            engine.give_text(answer);
            pad.forget();
            return Vec::new();
        }
        let Some((start, limit)) = engine.text_wanted() else {
            return inputs;
        };
        match Keyboard::open(start, limit) {
            Ok(open) => {
                *keyboard = Some(open);
                renderer.set_dialog(true);
                Vec::new()
            }
            Err(error) => {
                report(&format!("keyboard: {error:?}"));
                engine.give_text(None);
                inputs
            }
        }
    }

    struct Player {
        controls: Option<Controls>,
        last: crate::pad::Sample,
        script: Vec<(u64, Input)>,
        script_r: Vec<(u64, bool)>,
        scripted_r: bool,
        pad: crate::pad::Pad,
        started: std::time::Instant,
    }

    impl Player {
        const fn skip_held(&self) -> bool {
            self.pad.r_down() || self.scripted_r
        }
    }

    impl Player {
        fn start() -> Result<Self, String> {
            let (script, script_r) =
                match control("inputs.txt").map(|path| (fs::read_to_string(&path), path)) {
                    None => (Vec::new(), Vec::new()),
                    Some((Ok(text), path)) => {
                        let (rest, holds) = engine::r_hold::split(&text)
                            .map_err(|error| format!("{path}: {error}"))?;
                        let inputs = Input::parse_script(&rest)
                            .map_err(|error| format!("{path}: {error}"))?;
                        (inputs, holds)
                    }
                    Some((Err(error), _)) if error.kind() == std::io::ErrorKind::NotFound => {
                        (Vec::new(), Vec::new())
                    }
                    Some((Err(error), path)) => return Err(format!("{path}: {error}")),
                };
            let controls = Controls::start()
                .inspect_err(|error| report(&format!("no pad or touch: {error}")))
                .ok();
            let circle_confirms = platform_vita::circle_confirms()
                .inspect_err(|error| log(&format!("marie: enter button: {error}")))
                .unwrap_or(false);
            Ok(Self {
                controls,
                last: crate::pad::Sample::default(),
                script,
                script_r,
                scripted_r: false,
                pad: crate::pad::Pad::new(circle_confirms),
                started: std::time::Instant::now(),
            })
        }

        fn scripted(&mut self, frame: u64) -> Vec<Input> {
            let mut inputs: Vec<Input> = self
                .script
                .iter()
                .filter(|(at, _)| *at == frame)
                .map(|(_, input)| *input)
                .collect();
            let held_before = self.skip_held();
            for &(_, down) in self.script_r.iter().filter(|(at, _)| *at == frame) {
                self.scripted_r = down;
            }
            if !held_before && self.scripted_r {
                inputs.extend(engine::r_hold::R_PRESS);
            }
            inputs
        }

        fn take(
            &mut self,
            frame: u64,
            keyboard: &mut Option<Keyboard>,
            engine: &mut Engine<'_>,
            renderer: &mut Renderer,
        ) -> Vec<Input> {
            let inputs = self.inputs(frame, engine.reading());
            type_text(inputs, (keyboard, &mut self.pad), engine, renderer)
        }

        fn inputs(&mut self, frame: u64, reading: bool) -> Vec<Input> {
            let mut inputs = self.scripted(frame);
            let Some(controls) = &mut self.controls else {
                return inputs;
            };
            let buttons = controls.buttons().unwrap_or_else(|error| {
                log(&format!("marie: pad sample: {error}"));
                Vec::new()
            });
            let touches = controls.touches().unwrap_or_else(|error| {
                log(&format!("marie: touch sample: {error}"));
                Vec::new()
            });
            let buttons: Vec<u32> = buttons.into_iter().map(|held| held.0).collect();
            let touches: Vec<crate::pad::Touch> = touches
                .into_iter()
                .map(|touch| (touch.first, touch.fingers))
                .collect();
            let samples = crate::pad::samples(self.last, &buttons, &touches);
            self.last = samples.last().copied().unwrap_or(self.last);
            let now_ms = u64::try_from(self.started.elapsed().as_millis()).unwrap_or(u64::MAX);
            inputs.extend(self.pad.frame(now_ms, &samples, reading));
            inputs
        }
    }

    /// Tells the engine whether the voice channel sounds for the next step. A voice still to open counts as sounding.
    fn hand_sound(
        sound: Option<&crate::sound::Sound>,
        engine: &mut Engine,
        frame: u64,
    ) -> Result<(), String> {
        let audio = std::mem::take(&mut engine.audio);
        if let Some(volumes) = audio.iter().rev().find_map(|command| match command {
            engine::Audio::Volumes(volumes) => Some(volumes),
            _ => None,
        }) {
            MOVIE_GAIN.store(volumes.movie_gain().to_bits(), Ordering::Relaxed);
        }
        let Some(sound) = sound else {
            return Ok(());
        };
        let frame = u32::try_from(frame).map_err(|error| error.to_string())?;
        sound.play(frame, audio);
        engine.sounding.voice = sound.voice();
        engine.sounding.voice_clock = sound.voice_clock();
        engine.sounding.music = sound.music();
        for problem in sound.problems() {
            report_once(&problem.about, &problem.line);
        }
        Ok(())
    }

    fn load_global(engine: &mut Engine) -> Result<(), String> {
        let Some(path) = control("global.dat") else {
            return Ok(());
        };
        let bytes = match fs::read(&path) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Err(error) => return Err(format!("{path}: {error}")),
        };
        engine
            .load_global(&bytes)
            .map_err(|error| format!("{path}: {error}"))
    }

    #[derive(Default)]
    struct Parts {
        files_us: u64,
        settle_us: u64,
        exact_us: u64,
        movies_us: u64,
        writing: bool,
    }

    struct FrameReport {
        times: Spooled,
        underruns: Spooled,
        counted: [usize; 3],
    }

    impl FrameReport {
        fn new(spool: &mut Option<Spool>) -> Result<Self, String> {
            Ok(Self {
                times: frames_csv(spool)?,
                underruns: underruns_csv(spool)?,
                counted: [0; 3],
            })
        }

        fn write(
            &mut self,
            frame: u64,
            loader: &mut Loader,
            engine: &Engine<'_>,
            text: &Text,
            sound: Option<&mut crate::sound::Sound>,
            marks: [u64; 5],
        ) -> Result<(), String> {
            let [at_us, stepped, typeset, texted, submitted] = marks;
            let Parts {
                files_us,
                settle_us,
                exact_us,
                movies_us,
                writing,
            } = std::mem::take(&mut loader.parts);
            let step_us = stepped - at_us - loader.load_us;
            let (text_us, typeset_us) = (texted - stepped, typeset - stepped);
            let (upload_us, submit_us) = (texted - typeset, submitted - texted);
            let underrun_frames = sound.as_deref().map_or(0, crate::sound::Sound::underruns);
            let now = text.work(engine);
            let work: [usize; 3] = std::array::from_fn(|kind| now[kind] - self.counted[kind]);
            self.counted = now;
            let updates = std::mem::take(&mut loader.renderer.updates);
            for early in &updates.early_frees {
                log(&format!(
                    "marie: freed while drawn, before frame {}: {early:?}, last drawn on {:?}",
                    loader.frame, loader.drawn
                ));
            }
            let submits = loader.renderer.submits;
            writeln!(
                self.times,
                "{frame},{step_us},{},{text_us},{typeset_us},{upload_us},{},{},{},{submit_us},{},{},{},{},{},\
             {underrun_frames},{},{},{},{},{},{},{at_us},{},{},{},{},{},{files_us},{settle_us},{exact_us},{movies_us},{}",
                loader.load_us,
                updates.waited,
                updates.wait_us,
                updates.write_us,
                submits.gpu_wait,
                submits.display_wait,
                submits.vertex,
                submits.draw,
                loader.residency.resident(),
                engine.times.vm_us,
                engine.times.apply_us,
                engine.times.ahead_us,
                engine.times.draw_us,
                engine.times.stage_us,
                engine.times.dialogs_us,
                platform_vita::flipped_at(),
                engine.times.commands,
                work[0],
                work[1],
                work[2],
                u8::from(writing)
            )
            .map_err(|error| error.to_string())?;
            sound.map_or(Ok(()), |sound| {
                sound
                    .log_underruns(&mut self.underruns, frame, step_us, submit_us)
                    .map_err(|error| error.to_string())
            })
        }
    }

    fn movies_csv(spool: &mut Option<Spool>) -> Result<Spooled, String> {
        let mut movies = spooled(spool, &format!("{OUT}/movies.csv"))?;
        writeln!(
            movies,
            "frame,at_us,clock_us,count,shown,video_ms,audio_ms,audio_samples,takes,gpu_wait_us"
        )
        .map_err(|error| error.to_string())?;
        Ok(movies)
    }

    fn underruns_csv(spool: &mut Option<Spool>) -> Result<Spooled, String> {
        let mut underruns = spooled(spool, &format!("{OUT}/underruns.csv"))?;
        writeln!(
            underruns,
            "frame,channel,starved_frames,queued,step_us,submit_us"
        )
        .map_err(|error| error.to_string())?;
        Ok(underruns)
    }

    /// The thumbnail reaches `store` once a later frame finds it drawn. A save waits for it meanwhile.
    fn capture_and_file_io(
        engine: &mut Engine,
        store: &mut saves::behind::Behind,
        loader: &mut Loader,
    ) -> Result<(), String> {
        if std::mem::take(&mut engine.wants_thumbnail) {
            loader
                .renderer
                .request_thumbnail(
                    u32::from(saves::slot::THUMB_WIDTH),
                    u32::from(saves::slot::THUMB_HEIGHT),
                )
                .map_err(|error| error.to_string())?;
            store.dir.frame_due = true;
            log(&format!("marie: thumbnail asked at frame {}", loader.frame));
        }
        if store.dir.frame_due {
            let started = process_time_us();
            let taken = loader
                .renderer
                .take_thumbnail()
                .map_err(|error| error.to_string())?;
            if let Some(rgba) = taken {
                store.dir.frame = Some(saves::slot::Thumbnail(rgba));
                store.dir.frame_due = false;
                log(&format!(
                    "marie: thumbnail read at frame {} in {} us",
                    loader.frame,
                    process_time_us() - started
                ));
            }
        }
        let left = platform_vita::take_left();
        if left {
            engine.leave_app();
        }
        file_io(engine, store, loader);
        if left {
            // The system may end the app from here on, and nobody sees the frame that waits.
            saves::slot::Store::wait(store);
        }
        Ok(())
    }

    fn file_io(engine: &mut Engine, store: &mut saves::behind::Behind, loader: &mut Loader) {
        let started = process_time_us();
        engine.file_io(store, loader);
        loader.parts.files_us += process_time_us() - started;
        loader.parts.writing = saves::slot::Store::writing(store);
    }

    fn settle_frame(
        engine: &mut Engine<'_>,
        loader: &mut Loader,
        list: &gfx::DrawList,
        (frame, drawn): (u64, bool),
        movies: &mut Spooled,
    ) -> Result<(), String> {
        let started = process_time_us();
        // `file_io` can load a save after the step built `list`, which still draws what stood before it.
        loader.end_frame(engine.textures().chain(list.textures()))?;
        let settled = process_time_us();
        loader.exact(
            list,
            engine.skip.on,
            drawn,
            engine.load_covers(engine::frame_time(frame)),
        )?;
        engine.forget_bakes(&std::mem::take(&mut loader.exact_changed));
        let copied = process_time_us();
        loader.play_movies(&engine.scene, frame, movies)?;
        loader.parts.settle_us = settled - started;
        loader.parts.exact_us = copied - settled;
        loader.parts.movies_us = process_time_us() - copied;
        Ok(())
    }

    fn write_shot(loader: &mut Loader, name: &str) -> Result<(), String> {
        let rgba = loader
            .renderer
            .read_frame()
            .map_err(|error| error.to_string())?;
        write_ppm(&format!("{OUT}/{name}.ppm"), &rgba)
    }

    fn plays(player: &Player) -> Result<bool, String> {
        let play = match control("play.txt") {
            Some(path) => fs::exists(&path).map_err(|error| format!("{path}: {error}"))?,
            None => false,
        };
        Ok(player.script.is_empty() || play)
    }

    struct Text {
        story: Story,
        labels: Labels,
    }

    impl Text {
        fn new(
            vfs: &Vfs<Archives>,
            engine: &mut Engine<'_>,
            renderer: &mut Renderer,
        ) -> Result<Self, String> {
            let font: Arc<[u8]> = read(vfs, FONT)?.into();
            let pictures = scene::text::pictures(|path| {
                let file = read(vfs, &format!("data/{path}")).ok()?;
                let mut rgba = Vec::new();
                let image = codec::decode_png(&file, &mut rgba).ok()?;
                Some(scene::text::picture(image.width, image.height, &rgba))
            });
            engine.run.fonts = Some(
                Fonts::new(Arc::clone(&font), Arc::clone(&pictures))
                    .map_err(|error| format!("{FONT}: {error}"))?,
            );
            Ok(Self {
                story: Story::new(Arc::clone(&font), pictures, renderer)?,
                labels: Labels::new(font, renderer)?,
            })
        }

        fn open_backlog(&mut self, exec: &Exec, engine: &mut Engine<'_>) -> Result<(), String> {
            let Some(entries) = engine.backlog_wanted() else {
                return Ok(());
            };
            let laid = self.story.open_log(
                exec,
                entries.map(engine::backlog::logged),
                engine.backlog_moves(),
            )?;
            engine.show_backlog(&laid.heights, &laid.lines, &laid.items, laid.missing);
            Ok(())
        }

        fn work(&self, engine: &Engine<'_>) -> [usize; 3] {
            let drawn = self.story.work();
            let split = engine.run.fonts.as_ref().map_or_default(|fonts| fonts.work);
            let bakes = self.story.bakes;
            [
                drawn.layouts + split.layouts,
                drawn.letters + split.letters,
                bakes.ahead + bakes.late,
            ]
        }

        fn typeset(
            &mut self,
            exec: &Exec,
            engine: &Engine<'_>,
            renderer: &mut Renderer,
        ) -> Result<(), String> {
            self.story.show(
                exec,
                &engine.shown(),
                engine.screen().unwrap_or(0..usize::MAX),
            )?;
            let log = engine.run.backlog.entries().map(engine::backlog::logged);
            self.story
                .prepare(exec, &engine.ahead, log, BAKES_AHEAD, renderer)
        }

        fn show(
            &mut self,
            engine: &Engine<'_>,
            list: &mut gfx::DrawList,
            renderer: &mut Renderer,
        ) -> Result<(), String> {
            self.story.colour = engine.text_colour();
            self.story.open_face = engine.open_face();
            self.story.hurries = engine.skip.on;
            self.story.cursor = engine.cursor();
            let shown = (engine.reveal(), engine.text_alpha());
            self.story
                .draw(list, &engine.marks, shown, &mut self.labels, renderer)
                .map(drop)
        }
    }

    fn start_sound(
        vfs: &Arc<Vfs<Archives>>,
        spool: &mut Option<Spool>,
    ) -> Result<Option<crate::sound::Sound>, String> {
        let grains = match control("grains.txt") {
            Some(path) => fs::exists(&path).map_err(|error| format!("{path}: {error}"))?,
            None => false,
        };
        if !grains {
            return Ok(crate::sound::Sound::start(Arc::clone(vfs), None::<Spooled>)
                .inspect_err(|error| report(&format!("no sound: {error}")))
                .ok());
        }
        let grains = spooled(spool, &format!("{OUT}/grains.bin"))?;
        crate::sound::Sound::start(Arc::clone(vfs), Some(grains))
            .map(Some)
            .map_err(|error| {
                format!("grains.txt asks for the mixer's log, and there is no sound: {error}")
            })
    }

    fn saves_dir() -> saves::dir::Dir {
        saves::dir::Dir::new(SAVES, platform_vita::local_seconds)
    }

    fn saves_behind() -> saves::behind::Behind {
        let slow_ms = control("slow-card.txt")
            .and_then(|path| fs::read_to_string(path).ok())
            .and_then(|text| text.trim().parse().ok())
            .unwrap_or(0);
        let mut placed = false;
        saves::behind::Behind::start(saves_dir(), move || {
            if !placed {
                place_files_thread();
                placed = true;
            }
            std::thread::sleep(std::time::Duration::from_millis(slow_ms));
        })
    }

    fn start_label(exec: &Exec) -> Result<Option<String>, String> {
        let Some(path) = control("label.txt") else {
            return Ok(None);
        };
        let label = match fs::read_to_string(&path) {
            Ok(text) => text.trim().to_owned(),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(format!("{path}: {error}")),
        };
        if !exec.labels.iter().any(|known| known.name == label) {
            return Err(format!("{path}: exec.dat has no label {label}"));
        }
        Ok(Some(label))
    }

    fn start_engine<'a>(
        exec: &'a Exec,
        white: TextureId,
        player: &Player,
        loader: &mut Loader,
    ) -> Result<Engine<'a>, String> {
        let mut engine = Engine::new(exec, Vec::new(), white)?;
        engine.pad = engine::Pad::Vita;
        match read(&loader.vfs, engine::translation::PATH) {
            Ok(table) => engine.run.translation = table,
            Err(error) => engine.run.missing.push((0, error)),
        }
        match read(&loader.vfs, audio::system_se::INI) {
            Ok(ini) => {
                let ini = String::from_utf8_lossy(&ini);
                engine.run.characters = engine::config::characters(&ini);
            }
            Err(error) => engine.run.missing.push((0, error)),
        }
        let (gallery, errors) = engine::extra::Gallery::read(
            |path| loader.vfs.lookup(path).is_some(),
            |path| read(&loader.vfs, path),
        );
        engine.run.gallery = gallery;
        engine
            .run
            .missing
            .extend(errors.into_iter().map(|error| (0, error)));
        if engine.load_system(&mut saves_dir())? {
            load_global(&mut engine)?;
        }
        report_store_errors(&mut engine);
        if plays(player)? {
            engine.run.mode = engine::Mode::Play;
            engine.show_marks(loader);
        }
        engine.run.jump = start_label(exec)?;
        let Some(path) = control("load.dat") else {
            return Ok(engine);
        };
        match fs::read(&path) {
            Ok(bytes) => {
                let save =
                    saves::Save::from_bytes(&bytes).map_err(|error| format!("{path}: {error}"))?;
                engine.load(save, loader)?;
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(format!("{path}: {error}")),
        }
        Ok(engine)
    }

    fn ready_boot(
        vfs: &Vfs<Archives>,
        engine: &mut Engine<'_>,
        loader: &mut Loader,
    ) -> Result<(Text, u64), String> {
        let start = process_time_us();
        engine::boot_ready(loader)?;
        let text = Text::new(vfs, engine, &mut loader.renderer)?;
        while !engine::boot_ready(loader)? {
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        Ok((text, (process_time_us() - start) / 1000))
    }

    fn save_at() -> Result<Option<u64>, String> {
        let Some(path) = control("save.txt") else {
            return Ok(None);
        };
        match fs::read_to_string(&path) {
            Ok(text) => text
                .trim()
                .parse()
                .map(Some)
                .map_err(|_| format!("{path}: not a frame")),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(format!("{path}: {error}")),
        }
    }

    fn try_save(engine: &Engine<'_>, save_at: &mut Option<u64>) -> Result<(), String> {
        if save_at.is_none_or(|at| engine.frame < at) {
            return Ok(());
        }
        let Ok(save) = engine.save() else {
            return Ok(());
        };
        fs::write(format!("{OUT}/save.dat"), save.to_bytes()?)
            .map_err(|error| format!("{OUT}/save.dat: {error}"))?;
        log(&format!("marie: saved at frame {}", engine.frame));
        *save_at = None;
        Ok(())
    }

    /// Without a usable table, auto mode times each screen by its number of letters, so the run goes on.
    fn take_voice_pauses(vfs: &Vfs<Archives>, engine: &mut Engine<'_>) {
        let start = process_time_us();
        let taken =
            read(vfs, engine::voice_pauses::FILE).map(|file| engine.take_voice_pauses(&file));
        log(&match taken {
            Ok(true) => format!(
                "marie: {} voice pauses, {} us",
                engine.run.voice_pauses.len(),
                process_time_us() - start
            ),
            Ok(false) => "marie: the voice pauses are of another script".to_owned(),
            Err(error) => format!("marie: no voice pauses: {error}"),
        });
    }

    fn load_exec(vfs: &Vfs<Archives>) -> Result<Exec, String> {
        site(c"exec");
        Exec::parse(&read(vfs, "data/system/exec.dat")?).map_err(|error| error.to_string())
    }

    /// Whether to draw `frame`, after waiting for it when it is early. A jump of the clock that is longer than the
    /// last frame's step and loads (`worked`) is a suspend, and restarts the clock at `frame`.
    fn draws(
        (clock, skips): &mut (ScreenClock, Option<u64>),
        loader: &mut Loader,
        pad: &mut crate::pad::Pad,
        frame: u64,
        worked: u64,
    ) -> bool {
        if platform_vita::take_resumed() {
            log(&format!(
                "marie: resumed before frame {frame} at process time {} us, vblank {}, wall {:?}",
                process_time_us(),
                vcount(),
                std::time::SystemTime::now()
            ));
            clock.resumed();
            pad.forget();
            loader.resumed();
        }
        let paced = match clock.pace(frame, vcount(), worked) {
            Pace::Wait(until) => {
                while vcount().wrapping_sub(until) < 0 {
                    wait_vblank();
                }
                true
            }
            Pace::Draw => true,
            Pace::Skip => false,
        };
        paced && skips.is_none_or(|every| !frame.is_multiple_of(every))
    }

    enum Fatal {
        Shown,
        Unshown(String),
    }

    impl From<String> for Fatal {
        fn from(error: String) -> Self {
            Self::Unshown(error)
        }
    }

    fn end_shown(renderer: &mut Renderer, problem: &str, message: &str) -> Fatal {
        report(&format!("end fatal {problem}"));
        finish_log();
        tell(renderer, message);
        Fatal::Shown
    }

    fn run(spool: &mut Option<Spool>) -> Result<String, Fatal> {
        prepare()?;
        let memory = memory_csv(spool)?;
        site(c"renderer");
        let mut renderer = Renderer::new().map_err(|error| error.to_string())?;
        Movie::reserve().map_err(|error| format!("film memory: {error}"))?;
        if control("vita-films.txt").is_some_and(|path| fs::exists(path).unwrap_or(false)) {
            Movie::ask_vita_sizes();
        }
        site(c"archive index");
        let vfs = match check_folder()
            .and_then(|()| mount_archives().map_err(|problem| (problem.clone(), problem)))
        {
            Ok(vfs) => vfs,
            Err((problem, message)) => return Err(end_shown(&mut renderer, &problem, &message)),
        };
        let (mut loader, white, vfs) = new_loader(renderer, vfs)?;
        play(spool, memory, &mut loader, white, &vfs)
            .map_err(|error| end_shown(&mut loader.renderer, &error, FATAL))
    }

    /// Keeps the Vita from dimming and sleeping while the story runs by itself, with a tick a second. While the story
    /// waits for the reader, the system's own settings apply.
    fn stay_awake(engine: &Engine<'_>, ticked: &mut Option<u64>) {
        let now = process_time_us();
        let due = ticked.is_none_or(|at| now.saturating_sub(at) >= 1_000_000);
        if !due || !engine.runs_by_itself() {
            return;
        }
        if let Err(error) = platform_vita::keep_awake() {
            log(&format!("marie: stay awake: {error}"));
        }
        *ticked = Some(now);
    }

    /// Clears `pages`, which only the desktop's log reads and which would otherwise grow all run.
    fn step(
        engine: &mut Engine<'_>,
        writer: &mut Writer<Spooled>,
        loader: &mut Loader,
    ) -> Result<gfx::DrawList, String> {
        let list = engine.step(writer, loader)?;
        engine.pages.clear();
        Ok(list)
    }

    fn play(
        spool: &mut Option<Spool>,
        mut memory: Spooled,
        loader: &mut Loader,
        white: TextureId,
        vfs: &Arc<Vfs<Archives>>,
    ) -> Result<String, String> {
        let exec = load_exec(vfs)?;
        site(c"trace and text");
        let mut writer = trace_writer(spool, &exec)?;
        let mut changes = spooled(spool, &format!("{OUT}/changes.txt"))?;
        let (mut report, mut movies) = (FrameReport::new(spool)?, movies_csv(spool)?);
        site(c"engine and load");
        let mut player = Player::start()?;
        let mut engine = start_engine(&exec, white, &player, loader)?;
        take_voice_pauses(vfs, &mut engine);
        let (mut text, boot_ms) = ready_boot(vfs, &mut engine, loader)?;
        let (mut save_at, mut shots, skips) = (save_at()?, shots()?, skips()?);
        let mut copy_dump = CopyDump::asked();
        site(c"sound");
        let mut sound = start_sound(vfs, spool)?;
        site(c"frame loop");
        let (max_frames, mut ppms) = (max_frames(), compares()?.then_some(0));
        let mut clock = (ScreenClock::start(engine.frame, vcount()), skips);
        let (mut worked, mut store, mut keyboard) = (0, saves_behind(), None);
        watch_for_stop();
        let mut ticked = None;
        report.counted = text.work(&engine);
        loader.frame = engine.frame;
        let end = loop {
            if loader.frame >= max_frames {
                break "frame limit".to_owned();
            }
            let frame = engine.frame;
            if STOP_ASKED.load(Ordering::Relaxed) {
                break "stop.txt".to_owned();
            }
            writer.set_time(engine::frame_time(frame) / 1000, frame);
            if let Some(end) = &engine.end {
                break format!("{end:?}");
            }
            let draw = draws(&mut clock, loader, &mut player.pad, frame, worked) || ppms.is_some();
            let resting = shots.resting(&engine);
            sample_memory(&mut memory, loader)?;
            try_save(&engine, &mut save_at)?;
            for input in player.take(
                loader.frame,
                &mut keyboard,
                &mut engine,
                &mut loader.renderer,
            ) {
                engine.input(input, &mut writer)?;
            }
            engine.skip.held = player.skip_held();
            capture_and_file_io(&mut engine, &mut store, loader)?;
            text.open_backlog(&exec, &mut engine)?;
            loader.load_us = 0;
            let started = process_time_us();
            let mut list = step(&mut engine, &mut writer, loader)?;
            file_io(&mut engine, &mut store, loader);
            report_store_errors(&mut engine);
            let shot = shots.take(frame, resting, &engine);
            let draw = draw || shot.is_some() || engine.scene.captures(engine::frame_time(frame));
            settle_frame(&mut engine, loader, &list, (frame, draw), &mut movies)?;
            let stepped = process_time_us();
            worked = stepped - started;
            hand_sound(sound.as_ref(), &mut engine, frame)?;
            stay_awake(&engine, &mut ticked);
            text.typeset(&exec, &engine, &mut loader.renderer)?;
            let typeset = process_time_us();
            if draw {
                text.show(&engine, &mut list, &mut loader.renderer)?;
            }
            let texted = process_time_us();
            if draw {
                bake_ahead(&mut engine, loader, started)?;
                submit_listing_unbaked(&mut engine, loader, &mut copy_dump, frame, &list)?;
            }
            let submitted = process_time_us();
            let marks = [started, stepped, typeset, texted, submitted];
            report.write(frame, loader, &engine, &text, sound.as_mut(), marks)?;
            if let Some(name) = &shot {
                write_shot(loader, name)?;
            }
            if draw {
                write_ended_changes(&mut changes, &mut ppms, frame, &engine, loader, &list)?;
            }
        };
        engine.close_system(&mut store);
        report_store_errors(&mut engine);
        finish_trace(writer)?;
        write_defects(&mut changes, &engine)?;
        close_memory(memory, loader.frame)?;
        flush([
            &mut report.times,
            &mut report.underruns,
            &mut movies,
            &mut changes,
        ])?;
        log_exact_views(loader);
        Ok(format!(
            "{}; pictures shown of due {:?}; {:?}",
            summary(&engine, &end, boot_ms),
            loader.one_player.pictures,
            text.story.bakes
        ))
    }

    fn log_exact_views(loader: &Loader) {
        let views = loader.residency.views();
        log(&format!(
            "marie: exact views: {} exact from the first frame, {} compressed, {} copies late, {} swaps in view",
            views.exact, views.compressed, views.late, views.swaps_in_view
        ));
    }

    fn bake_ahead(
        engine: &mut Engine<'_>,
        loader: &mut Loader,
        started: u64,
    ) -> Result<(), String> {
        let mut bytes = 0;
        let has_time = |bytes| engine::time_to_bake(process_time_us() - started, bytes);
        while let Some((texture, filter)) = engine.bake_ahead() {
            bytes += loader.bake_ahead(texture, filter)?;
            if !engine.page_awaits_bakes() || !has_time(bytes) {
                break;
            }
        }
        while has_time(bytes)
            && let Some(baked) = loader.bake_swap()?
        {
            bytes += baked;
        }
        Ok(())
    }

    fn submit_listing_unbaked(
        engine: &mut Engine<'_>,
        loader: &mut Loader,
        copy_dump: &mut Option<CopyDump>,
        frame: u64,
        list: &gfx::DrawList,
    ) -> Result<(), String> {
        loader.submit(list)?;
        let unbaked = loader
            .renderer
            .take_unbaked()
            .map_err(|error| error.to_string())?;
        engine
            .run
            .missing
            .extend(unbaked.into_iter().map(|(picture, filter, error)| {
                let picture = picture.0;
                let gap = format!("texture {picture} drawn without its {filter:?} copy: {error}");
                (frame, gap)
            }));
        copy_dump
            .as_mut()
            .map_or(Ok(()), |dump| dump.write_new(&mut loader.renderer))
    }

    fn finish_trace(writer: Writer<Spooled>) -> Result<(), String> {
        writer
            .finish()
            .and_then(|mut out| out.flush())
            .map_err(|error| error.to_string())
    }

    fn flush<const N: usize>(logs: [&mut Spooled; N]) -> Result<(), String> {
        logs.into_iter()
            .try_for_each(std::io::Write::flush)
            .map_err(|error| error.to_string())
    }

    fn summary(engine: &Engine<'_>, end: &str, boot_ms: u64) -> String {
        format!(
            "stopped at frame {}: {end}; {} picture changes, {} missing, {} late starts, {} late layers; boot loads {boot_ms} ms",
            engine.frame,
            engine.run.changes.count(),
            engine.run.missing.len(),
            engine.run.late_starts.len(),
            engine.run.late_layers.len()
        )
    }
}

#[cfg(target_os = "vita")]
fn main() {
    vita::main();
}

#[cfg(not(target_os = "vita"))]
fn main() {
    eprintln!("vita-app runs on the Vita only");
}

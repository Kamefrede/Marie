//! The mixer: one stereo output fed by seven channels (BGM, the BGM fading out under it, sound effects, the effect
//! fading out under them, voice, the voice fading out under it), each with its own volume and fade, and by a pool of one-shots: short
//! [`Clip`]s decoded whole before the mixer is made, which overlap
//! and cut nothing. The platform pushes decoded PCM into a channel through a [`Feeder`] and pulls mixed grains out of
//! the [`Mixer`]. Each channel's PCM waits in a fixed ring, so sound memory is set when the mixer is made. The mixer
//! does no I/O, starts no threads and reads no clock: a channel's position is the number of frames mixed since it
//! started.

mod streamed;
pub mod system_se;

use std::fmt;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering, fence};

pub use streamed::{Fed, Streamed, feed_step, next_feed};

/// The sound kinds the script addresses, one mixer channel each.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Channel {
    Bgm,
    Se,
    Voice,
    /// A music track set aside by [`Feeder::set_music_aside`]: it plays its own fade-out to the end under the new
    /// [`Channel::Bgm`] track, as the PC's play list keeps a fading track while the next one starts.
    FadingBgm,
    /// A sound effect set aside by [`Feeder::set_effect_aside`]: it fades out under the new [`Channel::Se`] effect.
    FadingSe,
    /// A voice set aside by [`Feeder::set_voice_aside`]: it plays its cut's fade-out to the end under the new
    /// [`Channel::Voice`].
    FadingVoice,
    /// Config's movie preview's sound, at the movies' linear gain ([`Volumes::movie_gain`]).
    Preview,
}

/// Every channel, in lane order but for the music, effect and voice pairs.
pub const CHANNELS: [Channel; LANES] = [
    Channel::Bgm,
    Channel::Se,
    Channel::Voice,
    Channel::FadingBgm,
    Channel::FadingSe,
    Channel::FadingVoice,
    Channel::Preview,
];
const LANES: usize = 7;
/// The two music lanes: [`Channel::Bgm`] uses one, [`Channel::FadingBgm`] the other.
const MUSIC_LANES: [usize; 2] = [0, 3];
/// The two effect lanes: [`Channel::Se`] uses one, [`Channel::FadingSe`] the other.
const EFFECT_LANES: [usize; 2] = [1, 4];
/// The two voice lanes: [`Channel::Voice`] uses one, [`Channel::FadingVoice`] the other.
const VOICE_LANES: [usize; 2] = [2, 5];
const PREVIEW_LANE: usize = 6;

#[derive(Debug, PartialEq, Eq)]
pub enum Error {
    /// The PCM's sample rate differs from the output's. The mixer does not resample: `codec` decodes at the output
    /// rate.
    Rate { pcm: u32, output: u32 },
    /// Only mono and stereo PCM is mixed.
    Channels(u16),
    /// This many frames do not fit in the channel's ring now.
    Full(usize),
    /// No clip has this index.
    Clip(usize),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Rate { pcm, output } => write!(f, "audio: {pcm} Hz PCM into a {output} Hz mixer"),
            Self::Channels(count) => write!(f, "audio: {count}-channel PCM"),
            Self::Full(frames) => write!(f, "audio: {frames} frames overflow the ring"),
            Self::Clip(index) => write!(f, "audio: no clip {index}"),
        }
    }
}

impl std::error::Error for Error {}

/// How long a steady track fades out under the next one: the PC's play call's `0x627850(ch, 0x12c)` (`0x6277e3`).
pub const MUSIC_CUT_MS: u32 = 300;

/// The ms `frames` last at `rate`.
#[must_use]
pub fn frames_millis(frames: u64, rate: u32) -> u64 {
    frames * 1000 / u64::from(rate)
}

/// Converts a duration in milliseconds to output frames.
#[must_use]
pub fn millis_frames(ms: u32, rate: u32) -> u32 {
    let frames = u64::from(ms) * u64::from(rate) / 1000;
    u32::try_from(frames).unwrap_or(u32::MAX)
}

/// Converts a script `fade-time` to output frames.
///
/// **Assumption**: the unit is seconds. The PC's `volume=0.3 fade-time=5` ran 5,000 engine ms (sound-volume run 1).
#[must_use]
pub fn fade_frames(fade_time: f32, rate: u32) -> u32 {
    let frames = (f64::from(fade_time.max(0.0)) * f64::from(rate)).round();
    // The cast saturates; a fade of more than a day at any rate is no fade the script asks for.
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "rounded, non-negative, saturating"
    )]
    let frames = frames as u32;
    frames
}

/// The gain of the PC's sound volume `volume` (0-100).
///
/// `malie_fabula.exe` `0x535a40` and `0x696c50` hand `DirectSound` `-0.4 * (100 - volume)^2` hundredths of a dB, and
/// silence at 0. The PC's volume is an integer; a fade here passes the fractions between.
#[must_use]
pub fn pc_gain(volume: f32) -> f32 {
    let volume = volume.clamp(0.0, 100.0);
    if volume == 0.0 {
        return 0.0;
    }
    let attenuation = (100.0 - volume).powi(2);
    10_f32.powf(-attenuation * 0.4 / 2000.0)
}

/// The kind volumes (0-100) a channel's play volume is scaled by before [`pc_gain`]: the PC's
/// `v = play volume * kind volume / 100` (`0x64a7d0`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Volumes {
    pub bgm: f32,
    pub se: f32,
    /// The voice playing now: its character's.
    pub voice: f32,
    /// The voice a cut fades out under it ([`Channel::FadingVoice`]): its own character's, as the PC's callback
    /// (`0x626ac0`) asks each buffer's own key.
    pub fading_voice: f32,
    /// The one-shots'.
    pub system_se: f32,
    /// The movies', taken as linear gain: [`Self::movie_gain`].
    pub movie: f32,
}

impl Volumes {
    /// The PC's on a fresh install, measured on the running PC (sound-volume run 1): BGM 45, SE 70, voice 72 (voice 90
    /// times 80, for a character `malie.ini` gives no volume). System SE 40 is read from the exe only.
    pub const PC: Self = Self {
        bgm: 45.0,
        se: 70.0,
        voice: 72.0,
        fading_voice: 72.0,
        system_se: 40.0,
        movie: 80.0,
    };

    /// Every kind at 100: a channel at play volume 1 passes its samples through.
    pub const FULL: Self = Self {
        bgm: 100.0,
        se: 100.0,
        voice: 100.0,
        fading_voice: 100.0,
        system_se: 100.0,
        movie: 100.0,
    };

    /// A movie's sound gain: its kind volume as linear gain `v / 100`, not [`pc_gain`]'s curve. The PC's movie player
    /// sets its buffer to `2000 * log10(v / 100)` hundredths of a dB and writes the file's samples unscaled
    /// (sound-volume-6: `SetVolume` -193 on `mv_01e`'s buffer at a fresh install's 80).
    #[must_use]
    pub const fn movie_gain(&self) -> f32 {
        self.movie / 100.0
    }
}

/// Whose kind volume a [`Clip`] plays at.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ClipKind {
    /// [`Volumes::system_se`].
    System,
    /// [`Volumes::se`]: the effect Config's SE speaker tests.
    Effect,
}

/// A short sound decoded whole, for the one-shot pool.
#[derive(Debug)]
pub struct Clip {
    kind: ClipKind,
    channels: u16,
    samples: Box<[i16]>,
}

impl Clip {
    /// # Errors
    ///
    /// When `format` is not `rate`, or not mono or stereo.
    pub fn new(
        kind: ClipKind,
        format: codec::Pcm,
        samples: Vec<i16>,
        rate: u32,
    ) -> Result<Self, Error> {
        if format.rate != rate {
            return Err(Error::Rate {
                pcm: format.rate,
                output: rate,
            });
        }
        if !matches!(format.channels, 1 | 2) {
            return Err(Error::Channels(format.channels));
        }
        Ok(Self {
            kind,
            channels: format.channels,
            samples: samples.into_boxed_slice(),
        })
    }

    fn frames(&self) -> usize {
        self.samples.len() / usize::from(self.channels)
    }

    fn frame(&self, index: usize) -> [i16; 2] {
        match self.channels {
            1 => [self.samples[index]; 2],
            _ => [self.samples[index * 2], self.samples[index * 2 + 1]],
        }
    }
}

/// One-shots that play at once.
///
/// The PC's system sounds last up to 176 ms (`focus`); at a press every 100 ms two
/// focus sounds overlap, with a hover and a click on top. Config's SE test lasts 1.9 s and plays over itself at each
/// press (reader-11). One more takes the lane of the oldest.
pub const ONE_SHOT_LANES: usize = 8;
/// One-shot plays the feeder may queue between two grains.
const SHOT_QUEUE: usize = 16;

/// Frames each channel's ring holds: about 1.49 s at 44.1 kHz, 256 KiB of packed stereo frames. A power of two, so a
/// position maps to its slot with a mask.
pub const RING_FRAMES: usize = 1 << 16;

/// One channel's state shared by the feeder and the mixer. The PCM ring is single-producer, single-consumer: the
/// feeder alone moves `tail`, the mixer alone moves `head`. Positions count frames and wrap.
#[derive(Debug)]
struct Lane {
    /// Stereo frames, left in the low 16 bits.
    slots: Box<[AtomicU32]>,
    head: AtomicUsize,
    tail: AtomicUsize,
    /// Bumped after `begin` and `open` change on start or stop, so the mixer drops what came before `begin`.
    generation: AtomicU32,
    begin: AtomicUsize,
    /// More samples may come. Cleared on end and stop.
    open: AtomicBool,
    /// Set on start: the mixer neither plays nor counts the channel until the feeder has queued its first samples.
    held: AtomicBool,
    /// A place the feeder noted, kept from being overwritten while `marked`: the next hold takes the mixer back to it.
    mark: AtomicUsize,
    marked: AtomicBool,
    /// A sequence lock over `target`, `fade_frames` and `rise`: odd while the feeder writes them.
    fade_sequence: AtomicU32,
    target: AtomicU32,
    fade_frames: AtomicU32,
    /// The fade starts from silence rather than from where play volume is.
    rise: AtomicBool,
    /// The kind volume (0-100) as `f32` bits, which the mixer takes up at its next grain.
    kind: AtomicU32,
}

impl Lane {
    fn new(kind: f32) -> Self {
        Self {
            kind: AtomicU32::new(kind.to_bits()),
            slots: (0..RING_FRAMES).map(|_| AtomicU32::new(0)).collect(),
            head: AtomicUsize::new(0),
            tail: AtomicUsize::new(0),
            generation: AtomicU32::new(0),
            begin: AtomicUsize::new(0),
            open: AtomicBool::new(false),
            held: AtomicBool::new(false),
            mark: AtomicUsize::new(0),
            marked: AtomicBool::new(false),
            fade_sequence: AtomicU32::new(0),
            target: AtomicU32::new(1.0_f32.to_bits()),
            fade_frames: AtomicU32::new(0),
            rise: AtomicBool::new(false),
        }
    }

    /// Frames between the mixer and the tail, stale ones included: the slots the feeder may not overwrite.
    fn used(&self) -> usize {
        let tail = self.tail.load(Ordering::Relaxed);
        let from = if self.marked.load(Ordering::Acquire) {
            self.mark.load(Ordering::Relaxed)
        } else {
            self.head.load(Ordering::Acquire)
        };
        tail.wrapping_sub(from)
    }

    /// Frames the channel will still play. Until the mixer takes up a start or stop, what lies before `begin` is
    /// stale and does not count.
    fn queued(&self) -> usize {
        let tail = self.tail.load(Ordering::Relaxed);
        let since_begin = tail.wrapping_sub(self.begin.load(Ordering::Relaxed));
        self.used().min(since_begin)
    }

    /// Frames of the file on the channel already mixed.
    fn played(&self) -> usize {
        let tail = self.tail.load(Ordering::Relaxed);
        let since_begin = tail.wrapping_sub(self.begin.load(Ordering::Relaxed));
        since_begin.saturating_sub(self.used())
    }

    fn sounds(&self) -> bool {
        self.open.load(Ordering::Relaxed) || self.queued() > 0
    }

    /// Moves the mixer to the current tail: `open` true starts the channel held, false stops it.
    fn restart(&self, open: bool) {
        self.begin
            .store(self.tail.load(Ordering::Relaxed), Ordering::Relaxed);
        self.open.store(open, Ordering::Relaxed);
        self.held.store(open, Ordering::Relaxed);
        self.marked.store(false, Ordering::Relaxed);
        self.generation.fetch_add(1, Ordering::Release);
    }
}

#[derive(Debug)]
struct Shared {
    rate: u32,
    lanes: [Lane; LANES],
    /// The lane [`Channel::Bgm`] uses, one of [`MUSIC_LANES`]; [`Channel::FadingBgm`] uses the other.
    music: AtomicUsize,
    /// The lane [`Channel::Se`] uses, one of [`EFFECT_LANES`]; [`Channel::FadingSe`] uses the other.
    effects: AtomicUsize,
    /// The lane [`Channel::Voice`] uses, one of [`VOICE_LANES`]; [`Channel::FadingVoice`] uses the other.
    voices: AtomicUsize,
    underruns: AtomicU64,
    /// Per lane: output frames where it was open and empty.
    starved: [AtomicU64; LANES],
    clips: Box<[Clip]>,
    /// The one-shots' gain by [`ClipKind`], as `f32` bits: play volume 100.
    clip_gains: [AtomicU32; 2],
    /// Clip indices to start, single-producer, single-consumer like a lane's ring.
    shots: [AtomicUsize; SHOT_QUEUE],
    shot_head: AtomicUsize,
    shot_tail: AtomicUsize,
}

impl Shared {
    fn index(&self, channel: Channel) -> usize {
        let music = self.music.load(Ordering::Relaxed);
        let effects = self.effects.load(Ordering::Relaxed);
        let voices = self.voices.load(Ordering::Relaxed);
        match channel {
            Channel::Bgm => music,
            Channel::FadingBgm => MUSIC_LANES[0] + MUSIC_LANES[1] - music,
            Channel::Se => effects,
            Channel::FadingSe => EFFECT_LANES[0] + EFFECT_LANES[1] - effects,
            Channel::Voice => voices,
            Channel::FadingVoice => VOICE_LANES[0] + VOICE_LANES[1] - voices,
            Channel::Preview => PREVIEW_LANE,
        }
    }
}

/// Each [`ClipKind`]'s gain at play volume 100, as `f32` bits.
fn clip_gains(volumes: Volumes) -> [u32; 2] {
    [volumes.system_se, volumes.se].map(|volume| pc_gain(volume).to_bits())
}

/// Makes a mixer and the feeder that fills it, with `clips` for [`Feeder::one_shot`] and the kind `volumes`. Each may
/// live on its own thread: they share no lock, and neither allocates after this call.
#[must_use]
pub fn mixer(rate: u32, clips: Vec<Clip>, volumes: Volumes) -> (Feeder, Mixer) {
    let shared = Arc::new(Shared {
        rate,
        lanes: [
            Lane::new(volumes.bgm),
            Lane::new(volumes.se),
            Lane::new(volumes.voice),
            Lane::new(volumes.bgm),
            Lane::new(volumes.se),
            Lane::new(volumes.fading_voice),
            Lane::new(volumes.movie),
        ],
        music: AtomicUsize::new(MUSIC_LANES[0]),
        effects: AtomicUsize::new(EFFECT_LANES[0]),
        voices: AtomicUsize::new(VOICE_LANES[0]),
        underruns: AtomicU64::new(0),
        starved: [const { AtomicU64::new(0) }; LANES],
        clips: clips.into_boxed_slice(),
        clip_gains: clip_gains(volumes).map(AtomicU32::new),
        shots: [const { AtomicUsize::new(0) }; SHOT_QUEUE],
        shot_head: AtomicUsize::new(0),
        shot_tail: AtomicUsize::new(0),
    });
    let mixer = Mixer {
        shared: Arc::clone(&shared),
        tracks: [
            Track::new(volumes.bgm),
            Track::new(volumes.se),
            Track::new(volumes.voice),
            Track::new(volumes.bgm),
            Track::new(volumes.se),
            Track::new(volumes.fading_voice),
            Track::linear(volumes.movie),
        ],
        voices: [None; ONE_SHOT_LANES],
        shots_started: 0,
    };
    (
        Feeder {
            shared,
            fading_out: [None; LANES],
            volumes,
            music_track: None,
            voice: None,
        },
        mixer,
    )
}

/// The decoding side: starts, fills, ends and fades channels. Its writes take `&mut self`, so one thread feeds.
#[derive(Debug)]
pub struct Feeder {
    shared: Arc<Shared>,
    /// Per lane during a fade-out: the frames the lane still takes before it ends.
    fading_out: [Option<usize>; LANES],
    /// The kind volumes last set: a voice set aside takes [`Volumes::fading_voice`], the voice after it
    /// [`Volumes::voice`].
    volumes: Volumes,
    /// The track [`Self::set_music_aside`] last started: naming it again restarts it.
    music_track: Option<Box<str>>,
    /// The voice [`Self::set_voice_aside`] last started: naming it again restarts it.
    voice: Option<Box<str>>,
}

impl Feeder {
    #[must_use]
    pub fn rate(&self) -> u32 {
        self.shared.rate
    }

    /// Starts `channel` from position 0, dropping what it was playing. Its volume carries over. The channel stays
    /// silent, and counts no underrun, until [`Self::play`] or [`Self::end`]: a file's start is not a dry run.
    pub fn start(&mut self, channel: Channel) {
        self.fading_out[self.shared.index(channel)] = None;
        self.lane(channel).restart(true);
    }

    /// Lets the mixer play a started `channel` from what is queued. Call it once a fill pass has queued the file's
    /// first samples. On a playing channel it does nothing.
    pub fn play(&mut self, channel: Channel) {
        self.lane(channel).held.store(false, Ordering::Release);
    }

    /// Holds `channel` silent where it is, its queue kept, or lets it play on from there: a paused track keeps its
    /// place. A fade runs on while it is held.
    pub fn hold(&mut self, channel: Channel, held: bool) {
        let lane = self.lane(channel);
        if !held {
            lane.marked.store(false, Ordering::Release);
        }
        lane.held.store(held, Ordering::Release);
    }

    /// Notes where `channel` now plays: its next [`Self::hold`] takes it back there, so it plays on from this place
    /// and not from where a fade since then left it. The frames from the place on stay queued until then.
    pub fn mark(&mut self, channel: Channel) {
        let lane = self.lane(channel);
        lane.mark
            .store(lane.head.load(Ordering::Acquire), Ordering::Relaxed);
        lane.marked.store(true, Ordering::Release);
    }

    /// Appends decoded PCM to `channel`. Mono is spread to both sides. During a fade-out, frames past its end are
    /// dropped, and the channel ends with the fade's last frame.
    ///
    /// # Errors
    ///
    /// When `format` is not this mixer's rate, or not mono or stereo, or the frames do not fit in [`Self::free`].
    pub fn push(
        &mut self,
        channel: Channel,
        format: codec::Pcm,
        samples: &[i16],
    ) -> Result<(), Error> {
        if format.rate != self.shared.rate {
            return Err(Error::Rate {
                pcm: format.rate,
                output: self.shared.rate,
            });
        }
        let frames = match format.channels {
            1 | 2 => samples.len() / usize::from(format.channels),
            count => return Err(Error::Channels(count)),
        };
        if frames > self.free(channel) {
            return Err(Error::Full(frames));
        }
        let mut taken = frames;
        if let Some(left) = &mut self.fading_out[self.shared.index(channel)] {
            taken = frames.min(*left);
            *left -= taken;
        }
        let samples = &samples[..taken * usize::from(format.channels)];
        let lane = self.lane(channel);
        let mut tail = lane.tail.load(Ordering::Relaxed);
        for frame in samples.chunks_exact(usize::from(format.channels)) {
            let [left, right] = match *frame {
                [mono] => [mono, mono],
                [left, right] => [left, right],
                _ => unreachable!("chunks of 1 or 2"),
            };
            let packed = u32::from(left.cast_unsigned()) | u32::from(right.cast_unsigned()) << 16;
            lane.slots[tail & (RING_FRAMES - 1)].store(packed, Ordering::Relaxed);
            tail = tail.wrapping_add(1);
        }
        lane.tail.store(tail, Ordering::Release);
        if self.fading_out[self.shared.index(channel)] == Some(0) {
            self.end(channel);
        }
        Ok(())
    }

    /// Marks `channel`'s PCM complete and plays it: once its queue runs out it stops, with no underrun counted.
    pub fn end(&mut self, channel: Channel) {
        let lane = self.lane(channel);
        lane.open.store(false, Ordering::Release);
        lane.held.store(false, Ordering::Release);
    }

    /// Stops `channel` now.
    pub fn stop(&mut self, channel: Channel) {
        self.fading_out[self.shared.index(channel)] = None;
        self.lane(channel).restart(false);
    }

    /// Fades `channel` to silence over `frames` output frames, then ends it: it takes only the frames the fade
    /// still needs beyond its queue. Frames already queued past the fade play at volume 0.
    ///
    /// A channel already fading out keeps its fade: the PC's stop (`0x627850`) drops the channel's handle, so a second
    /// one finds nothing to fade (main-13 run `end`: a 3 s fade ran on to 2,999 ms through the scenario's end).
    pub fn fade_out(&mut self, channel: Channel, frames: u32) {
        if self.fading_out[self.shared.index(channel)].is_some() {
            return;
        }
        self.fade(channel, 0.0, frames);
        let fade = usize::try_from(frames).unwrap_or(usize::MAX);
        let left = fade.saturating_sub(self.queued(channel));
        self.fading_out[self.shared.index(channel)] = Some(left);
        if left == 0 {
            self.end(channel);
        }
    }

    /// Makes way for music track `track`: call it before the new track's volume and [`Self::start`]. Returns whether
    /// the playing track went aside as [`Channel::FadingBgm`], where it sounds on under the new one, with
    /// [`Channel::Bgm`] pointed at the other lane and what still faded there cut: two tracks sound at most.
    ///
    /// - A track fading out that still sounds, as after message 141, goes aside with its own fade.
    /// - Another steady track goes aside fading out over [`MUSIC_CUT_MS`]; the new track takes its play volume.
    /// - The same steady track, or none, stays: the start cuts and restarts it.
    ///
    /// The PC's play call (`0x6277d0`) fades the channel's handle out over 300 ms (`0x627850(ch, 0x12c)`) before
    /// every start, and keeps every fading track in its play list (`0x64aa60`) until its fade ends (main-4 run
    /// `track`: 297 ms). The same file opens the same cached buffer (`0x535cb0`), which the play call stops and
    /// restarts (main-2 run `track`). Message 141 drops the handle (`0x627850`), so the next start fades nothing
    /// (sound-volume-6, overlap-2.txt).
    pub fn set_music_aside(&mut self, track: &str) -> bool {
        let same = self.music_track.as_deref() == Some(track);
        self.music_track = Some(track.into());
        if self.set_fading_aside(Channel::Bgm, Channel::FadingBgm) {
            return true;
        }
        let playing = self.shared.index(Channel::Bgm);
        if same || !self.shared.lanes[playing].sounds() {
            return false;
        }
        let volume = f32::from_bits(self.shared.lanes[playing].target.load(Ordering::Relaxed));
        let other = self.shared.index(Channel::FadingBgm);
        self.fading_out[other] = None;
        self.shared.lanes[other].restart(false);
        self.shared.music.store(other, Ordering::Relaxed);
        self.fade_out(
            Channel::FadingBgm,
            millis_frames(MUSIC_CUT_MS, self.shared.rate),
        );
        self.fade(Channel::Bgm, volume, 0);
        true
    }

    /// Makes way for voice file `voice`, as [`Self::set_music_aside`] does for a track: a voice fading out after a
    /// cut that still sounds goes aside as [`Channel::FadingVoice`] with its own fade, another steady voice goes aside
    /// fading out over [`MUSIC_CUT_MS`], and the same steady voice, or none, stays for the start to cut and restart.
    /// Then sets `volumes`, the next voice's, when given. Returns whether it set the voice aside. Call it before
    /// [`Self::start`].
    ///
    /// The voice set aside takes [`Volumes::fading_voice`] before the lanes swap, so no grain the mixer takes between
    /// the two plays it at the next voice's volume.
    ///
    /// On the PC a voice that starts within a cut's 300 ms plays over the fading one (script-fixes-34, voice-1.txt).
    /// Every voice, the backlog's replay too (`0x64e4d0`), starts through the play call `0x6277d0` on channel 9, which
    /// fades the channel's handle over 300 ms first (`0x627850(9, 0x12c)` -> `0x64a9f0`); the same file reopens the
    /// cached buffer and restarts it (backlog-14 run 2: a second click on one entry).
    pub fn set_voice_aside(&mut self, voice: &str, volumes: Option<Volumes>) -> bool {
        let same = self.voice.as_deref() == Some(voice);
        self.voice = Some(voice.into());
        let playing = self.shared.index(Channel::Voice);
        let fading = self.fading_out[playing].is_some();
        let steady = !fading && !same && self.shared.lanes[playing].sounds();
        if let Some(volumes) = volumes
            && (fading || steady)
        {
            self.shared.lanes[playing]
                .kind
                .store(volumes.fading_voice.to_bits(), Ordering::Relaxed);
        }
        let aside = if steady {
            let other = self.shared.index(Channel::FadingVoice);
            self.fading_out[other] = None;
            self.shared.lanes[other].restart(false);
            self.shared.voices.store(other, Ordering::Relaxed);
            self.fade_out(
                Channel::FadingVoice,
                millis_frames(MUSIC_CUT_MS, self.shared.rate),
            );
            true
        } else {
            self.set_fading_aside(Channel::Voice, Channel::FadingVoice)
        };
        self.set_volumes(volumes.unwrap_or(self.volumes));
        aside
    }

    fn set_fading_aside(&mut self, current: Channel, fading: Channel) -> bool {
        let playing = self.shared.index(current);
        if self.fading_out[playing].is_none() || !self.shared.lanes[playing].sounds() {
            return false;
        }
        let other = self.shared.index(fading);
        self.fading_out[other] = None;
        self.shared.lanes[other].restart(false);
        let select = if current == Channel::Bgm {
            &self.shared.music
        } else {
            &self.shared.voices
        };
        select.store(other, Ordering::Relaxed);
        true
    }

    /// When an effect sounds, sets it aside as [`Channel::FadingSe`], fading out over `frames`, and points
    /// [`Channel::Se`] at the other lane, cutting what still faded there. Returns whether it did. Call it before the
    /// new effect's volume and [`Self::start`].
    ///
    /// The PC's play call (`0x6277d0`) fades what the channel plays over 300 ms (`0x627850(ch, 0x12c)`) as the new
    /// file starts on it.
    pub fn set_effect_aside(&mut self, frames: u32) -> bool {
        let effects = self.shared.index(Channel::Se);
        let lane = &self.shared.lanes[effects];
        if !(lane.open.load(Ordering::Relaxed) || lane.queued() > 0) {
            return false;
        }
        let other = self.shared.index(Channel::FadingSe);
        self.fading_out[other] = None;
        self.shared.lanes[other].restart(false);
        self.shared.effects.store(other, Ordering::Relaxed);
        self.fade_out(Channel::FadingSe, frames);
        true
    }

    /// Whether `channel` takes no more PCM: it ended, was stopped, or finished its fade-out. Its decoder can go.
    #[must_use]
    pub fn closed(&self, channel: Channel) -> bool {
        !self.lane(channel).open.load(Ordering::Relaxed)
    }

    /// Sets the kind volumes as Config's sliders move them: what plays takes them at the mixer's next grain, and what
    /// starts later plays at them. A new voice's volumes go with it, through [`Self::set_voice_aside`].
    pub fn set_volumes(&mut self, volumes: Volumes) {
        self.volumes = volumes;
        let shared = &self.shared;
        let kinds = [
            (shared.index(Channel::Bgm), volumes.bgm),
            (shared.index(Channel::FadingBgm), volumes.bgm),
            (shared.index(Channel::Se), volumes.se),
            (shared.index(Channel::FadingSe), volumes.se),
            (shared.index(Channel::Voice), volumes.voice),
            (shared.index(Channel::FadingVoice), volumes.fading_voice),
            (shared.index(Channel::Preview), volumes.movie),
        ];
        for (lane, kind) in kinds {
            shared.lanes[lane]
                .kind
                .store(kind.to_bits(), Ordering::Relaxed);
        }
        for (gain, bits) in shared.clip_gains.iter().zip(clip_gains(volumes)) {
            gain.store(bits, Ordering::Relaxed);
        }
    }

    /// Moves `channel`'s play volume to `volume` (1 = the PC's 100) over `frames` output frames, in a straight line.
    /// The gain follows [`pc_gain`] of play volume times the channel's kind volume.
    pub fn fade(&mut self, channel: Channel, volume: f32, frames: u32) {
        self.set_fade(channel, volume, frames, false);
    }

    /// Moves `channel`'s play volume from silence to `volume` over `frames` output frames, as the PC's play call fades
    /// a sound in (`0x64a970`'s fade-in ms), whatever the channel played before.
    pub fn rise(&mut self, channel: Channel, volume: f32, frames: u32) {
        self.set_fade(channel, volume, frames, true);
    }

    fn set_fade(&self, channel: Channel, volume: f32, frames: u32, rise: bool) {
        let lane = self.lane(channel);
        lane.fade_sequence.fetch_add(1, Ordering::Relaxed);
        fence(Ordering::Release);
        lane.target.store(volume.to_bits(), Ordering::Relaxed);
        lane.fade_frames.store(frames, Ordering::Relaxed);
        lane.rise.store(rise, Ordering::Relaxed);
        lane.fade_sequence.fetch_add(1, Ordering::Release);
    }

    /// Whether `channel` sounds: started and not yet ended, or with frames still to mix.
    #[must_use]
    pub fn sounds(&self, channel: Channel) -> bool {
        self.lane(channel).sounds()
    }

    /// Frames of `channel`'s file already mixed.
    #[must_use]
    pub fn played(&self, channel: Channel) -> usize {
        self.lane(channel).played()
    }

    /// Frames of `channel` pushed and not yet mixed, so a feeder can keep a channel ahead.
    #[must_use]
    pub fn queued(&self, channel: Channel) -> usize {
        self.lane(channel).queued()
    }

    /// Plays clip `index` once from the next grain, over whatever plays. An empty clip plays nothing and takes no lane.
    ///
    /// # Errors
    ///
    /// When no clip has this index, or [`SHOT_QUEUE`] plays already wait for the next grain.
    pub fn one_shot(&mut self, index: usize) -> Result<(), Error> {
        let shared = &self.shared;
        let Some(clip) = shared.clips.get(index) else {
            return Err(Error::Clip(index));
        };
        if clip.frames() == 0 {
            return Ok(());
        }
        let tail = shared.shot_tail.load(Ordering::Relaxed);
        if tail.wrapping_sub(shared.shot_head.load(Ordering::Acquire)) == SHOT_QUEUE {
            return Err(Error::Full(1));
        }
        shared.shots[tail % SHOT_QUEUE].store(index, Ordering::Relaxed);
        shared
            .shot_tail
            .store(tail.wrapping_add(1), Ordering::Release);
        Ok(())
    }

    /// Frames `channel`'s ring can take now.
    #[must_use]
    pub fn free(&self, channel: Channel) -> usize {
        RING_FRAMES - self.lane(channel).used()
    }

    /// Output frames where an open channel had no samples ready, since the mixer was made.
    #[must_use]
    pub fn underruns(&self) -> u64 {
        self.shared.underruns.load(Ordering::Relaxed)
    }

    /// A handle that reads the underrun count from another thread.
    #[must_use]
    pub fn meter(&self) -> Meter {
        Meter {
            shared: Arc::clone(&self.shared),
        }
    }

    fn lane(&self, channel: Channel) -> &Lane {
        &self.shared.lanes[self.shared.index(channel)]
    }
}

/// Reads the mixer's underrun count from any thread.
#[derive(Clone, Debug)]
pub struct Meter {
    shared: Arc<Shared>,
}

impl Meter {
    /// Output frames where an open channel had no samples ready, since the mixer was made.
    #[must_use]
    pub fn underruns(&self) -> u64 {
        self.shared.underruns.load(Ordering::Relaxed)
    }

    /// Per lane, the channel using it now and the output frames where it was open and empty. The counts stay with
    /// their lane when a pair of channels swaps lanes, so a caller that keeps the last counts can subtract them.
    #[must_use]
    pub fn starved(&self) -> [(Channel, u64); LANES] {
        let mut lanes = [(Channel::Bgm, 0); LANES];
        for channel in CHANNELS {
            let index = self.shared.index(channel);
            lanes[index] = (channel, self.shared.starved[index].load(Ordering::Relaxed));
        }
        lanes
    }

    /// Frames of `channel` pushed and not yet mixed.
    #[must_use]
    pub fn queued(&self, channel: Channel) -> usize {
        self.shared.lanes[self.shared.index(channel)].queued()
    }

    /// Whether `channel` sounds: started and not yet ended, or with frames still to mix.
    #[must_use]
    pub fn sounds(&self, channel: Channel) -> bool {
        self.shared.lanes[self.shared.index(channel)].sounds()
    }

    /// Frames of `channel`'s file already mixed.
    #[must_use]
    pub fn played(&self, channel: Channel) -> usize {
        self.shared.lanes[self.shared.index(channel)].played()
    }
}

/// The mixer's own view of a channel.
#[derive(Debug)]
struct Track {
    generation: u32,
    fade_sequence: u32,
    /// Frames mixed since the track started.
    position: u64,
    /// The kind volume, 0-100.
    kind: f32,
    /// The play volume, 1 = the PC's 100.
    play: f32,
    target: f32,
    /// Play volume added per frame while `fade_left` frames of a fade remain.
    step: f32,
    fade_left: u32,
    /// The gain of `play` on the PC's curve.
    gain: f32,
    /// Whether the gain is `play * kind / 100` itself, as a movie's, and not on the PC's curve.
    linear: bool,
}

impl Track {
    fn linear(kind: f32) -> Self {
        Self {
            linear: true,
            gain: kind / 100.0,
            ..Self::new(kind)
        }
    }

    /// The gain of volume `volume` (0-100): the PC's curve, or the movies' linear gain.
    fn curve(&self, volume: f32) -> f32 {
        if self.linear {
            volume / 100.0
        } else {
            pc_gain(volume)
        }
    }

    fn new(kind: f32) -> Self {
        Self {
            generation: 0,
            fade_sequence: 0,
            position: 0,
            kind,
            play: 1.0,
            target: 1.0,
            step: 0.0,
            fade_left: 0,
            gain: pc_gain(kind),
            linear: false,
        }
    }

    /// Takes up a fade the feeder finished writing since the last grain.
    fn sync_fade(&mut self, lane: &Lane) {
        let sequence = lane.fade_sequence.load(Ordering::Acquire);
        if sequence == self.fade_sequence || sequence % 2 == 1 {
            return;
        }
        let target = f32::from_bits(lane.target.load(Ordering::Relaxed));
        let frames = lane.fade_frames.load(Ordering::Relaxed);
        let rise = lane.rise.load(Ordering::Relaxed);
        fence(Ordering::Acquire);
        if lane.fade_sequence.load(Ordering::Relaxed) != sequence {
            return;
        }
        self.fade_sequence = sequence;
        self.target = target;
        self.fade_left = frames;
        if rise {
            self.play = 0.0;
            self.gain = self.curve(0.0);
        }
        if frames == 0 {
            self.play = target;
            self.gain = self.curve(self.play * self.kind);
            return;
        }
        // Lossy only past 2^24 frames (six minutes), where a step's rounding is inaudible.
        #[expect(clippy::cast_precision_loss, reason = "see above")]
        let frames = frames as f32;
        self.step = (target - self.play) / frames;
    }

    /// Takes up a kind volume the feeder set since the last grain: the gain jumps to it (assumed: how the PC moves a
    /// playing buffer on a slider's move is unread).
    fn sync_kind(&mut self, lane: &Lane) {
        let kind = f32::from_bits(lane.kind.load(Ordering::Relaxed));
        if kind.to_bits() == self.kind.to_bits() {
            return;
        }
        self.kind = kind;
        self.gain = self.curve(self.play * self.kind);
    }

    /// The frames up to the gain's next corner, at most `frames`: the curve is computed at a grain's end and at a
    /// fade's end, and the gain moves in a straight line between.
    fn segment(&self, frames: usize) -> usize {
        if self.fade_left == 0 {
            return frames;
        }
        frames.min(usize::try_from(self.fade_left).unwrap_or(usize::MAX))
    }

    /// Moves play volume `frames` along the fade, at most [`Self::segment`]'s, and returns the gain added per frame
    /// to reach the curve at the end.
    fn advance(&mut self, frames: usize) -> f32 {
        if self.fade_left == 0 || frames == 0 {
            return 0.0;
        }
        self.fade_left = self
            .fade_left
            .saturating_sub(u32::try_from(frames).unwrap_or(u32::MAX));
        // Lossy only past 2^24 frames, see `sync_fade`.
        #[expect(clippy::cast_precision_loss, reason = "see above")]
        let length = frames as f32;
        self.play = if self.fade_left == 0 {
            self.target
        } else {
            self.step.mul_add(length, self.play)
        };
        let from = self.gain;
        self.gain = self.curve(self.play * self.kind);
        (self.gain - from) / length
    }
}

/// A one-shot playing in a lane.
#[derive(Clone, Copy, Debug)]
struct Voice {
    clip: usize,
    position: usize,
    /// The count of one-shots started before this one, so the oldest gives way.
    order: u64,
}

/// The output side: mixes up to seven channels and the one-shots into interleaved stereo 16-bit frames at one sample
/// rate.
#[derive(Debug)]
pub struct Mixer {
    shared: Arc<Shared>,
    tracks: [Track; LANES],
    voices: [Option<Voice>; ONE_SHOT_LANES],
    shots_started: u64,
}

impl Mixer {
    #[must_use]
    pub fn rate(&self) -> u32 {
        self.shared.rate
    }

    /// Frames of `channel` mixed since it started.
    #[must_use]
    pub fn position(&self, channel: Channel) -> u64 {
        self.tracks[self.shared.index(channel)].position
    }

    /// One-shots playing now.
    #[must_use]
    pub fn one_shots(&self) -> usize {
        self.voices.iter().flatten().count()
    }

    /// Fills `out` (interleaved stereo) with the next `out.len() / 2` frames of the mix. Sums clamp to 16 bits.
    pub fn mix(&mut self, out: &mut [i16]) {
        self.start_shots();
        let mut sums = [[0_i32; 2]; 1024];
        let mut underruns = 0;
        for chunk in out.chunks_mut(sums.len() * 2) {
            let frames = chunk.len() / 2;
            let sums = &mut sums[..frames];
            sums.fill([0; 2]);
            let mut starved = [false; 1024];
            for ((track, lane), count) in self
                .tracks
                .iter_mut()
                .zip(&self.shared.lanes)
                .zip(&self.shared.starved)
            {
                let dry = mix_track(track, lane, sums, &mut starved[..frames]);
                if dry > 0 {
                    count.fetch_add(dry as u64, Ordering::Relaxed);
                }
            }
            self.mix_voices(sums);
            underruns += starved[..frames].iter().filter(|&&starved| starved).count();
            for (frame, sum) in chunk.as_chunks_mut::<2>().0.iter_mut().zip(sums.iter()) {
                for (slot, side) in frame.iter_mut().zip(sum) {
                    *slot = i16::try_from((*side).clamp(i32::from(i16::MIN), i32::from(i16::MAX)))
                        .unwrap_or_default();
                }
            }
        }
        self.shared
            .underruns
            .fetch_add(underruns as u64, Ordering::Relaxed);
    }

    /// Gives each queued play a free lane, or the oldest one's.
    fn start_shots(&mut self) {
        let shared = &self.shared;
        let tail = shared.shot_tail.load(Ordering::Acquire);
        let mut head = shared.shot_head.load(Ordering::Relaxed);
        while head != tail {
            let clip = shared.shots[head % SHOT_QUEUE].load(Ordering::Relaxed);
            head = head.wrapping_add(1);
            // `None` orders before any `Some`, so a free lane wins over the oldest.
            let lane = (0..ONE_SHOT_LANES)
                .min_by_key(|&lane| self.voices[lane].map(|voice| voice.order))
                .unwrap_or(0);
            self.voices[lane] = Some(Voice {
                clip,
                position: 0,
                order: self.shots_started,
            });
            self.shots_started += 1;
        }
        shared.shot_head.store(head, Ordering::Release);
    }

    fn mix_voices(&mut self, sums: &mut [[i32; 2]]) {
        let shared = &self.shared;
        for slot in &mut self.voices {
            let Some(voice) = slot else {
                continue;
            };
            let clip = &shared.clips[voice.clip];
            let gain =
                f32::from_bits(shared.clip_gains[clip.kind as usize].load(Ordering::Relaxed));
            let end = clip.frames().min(voice.position + sums.len());
            for (sum, index) in sums.iter_mut().zip(voice.position..end) {
                for (side, sample) in sum.iter_mut().zip(clip.frame(index)) {
                    *side += scale(sample, gain);
                }
            }
            voice.position = end;
            if end == clip.frames() {
                *slot = None;
            }
        }
    }
}

/// Adds one channel's next `sums.len()` frames to `sums`, marking frames where it was open but empty, and returns
/// how many there were.
fn mix_track(track: &mut Track, lane: &Lane, sums: &mut [[i32; 2]], starved: &mut [bool]) -> usize {
    let generation = lane.generation.load(Ordering::Acquire);
    let mut head = if generation == track.generation {
        lane.head.load(Ordering::Relaxed)
    } else {
        track.generation = generation;
        track.position = 0;
        lane.begin.load(Ordering::Relaxed)
    };
    track.sync_fade(lane);
    track.sync_kind(lane);
    if lane.held.load(Ordering::Acquire) {
        if lane.marked.load(Ordering::Acquire) {
            head = lane.mark.load(Ordering::Relaxed);
            lane.head.store(head, Ordering::Release);
            lane.marked.store(false, Ordering::Release);
        }
        let mut done = 0;
        while done < sums.len() {
            let length = track.segment(sums.len() - done);
            track.advance(length);
            done += length;
        }
        lane.head.store(head, Ordering::Release);
        return 0;
    }
    let open = lane.open.load(Ordering::Acquire);
    let tail = lane.tail.load(Ordering::Acquire);
    let mut dry = 0;
    let mut done = 0;
    while done < sums.len() {
        let length = track.segment(sums.len() - done);
        let mut gain = track.gain;
        let step = track.advance(length);
        let frames = sums[done..done + length]
            .iter_mut()
            .zip(&mut starved[done..done + length]);
        for (index, (sum, starved)) in frames.enumerate() {
            gain = if index + 1 == length {
                track.gain
            } else {
                gain + step
            };
            if head == tail {
                *starved |= open;
                dry += usize::from(open);
                continue;
            }
            let packed = lane.slots[head & (RING_FRAMES - 1)].load(Ordering::Relaxed);
            head = head.wrapping_add(1);
            #[expect(clippy::cast_possible_truncation, reason = "unpacks two 16-bit halves")]
            let sides = [packed as u16, (packed >> 16) as u16];
            for (side, sample) in sum.iter_mut().zip(sides) {
                *side += scale(sample.cast_signed(), gain);
            }
            track.position += 1;
        }
        done += length;
    }
    lane.head.store(head, Ordering::Release);
    dry
}

/// `sample * gain`, rounded. At gain 1 the sample passes through unchanged.
fn scale(sample: i16, gain: f32) -> i32 {
    #[expect(
        clippy::cast_possible_truncation,
        reason = "|sample * gain| stays far inside i32 for any sane gain"
    )]
    let scaled = (f32::from(sample) * gain).round() as i32;
    scaled
}

#[cfg(test)]
mod tests {
    use super::*;

    const RATE: u32 = 44_100;

    #[test]
    fn a_channel_counts_the_frames_played_of_its_own_file() {
        let (mut feeder, mut mixer) = mixer(RATE, Vec::new(), Volumes::PC);
        let format = codec::Pcm {
            rate: RATE,
            channels: 2,
        };
        let mut out = [0; 200];
        feeder.start(Channel::Voice);
        feeder.push(Channel::Voice, format, &[1; 600]).unwrap();
        assert_eq!(feeder.played(Channel::Voice), 0);
        feeder.play(Channel::Voice);
        mixer.mix(&mut out);
        assert_eq!(feeder.played(Channel::Voice), 100);
        assert_eq!(feeder.meter().played(Channel::Voice), 100);

        // The file before it is still queued: none of it counts for the one that starts.
        feeder.start(Channel::Voice);
        feeder.push(Channel::Voice, format, &[1; 600]).unwrap();
        assert_eq!(feeder.played(Channel::Voice), 0);
        feeder.play(Channel::Voice);
        mixer.mix(&mut out);
        assert_eq!(feeder.played(Channel::Voice), 100);
    }
    const MONO: codec::Pcm = codec::Pcm {
        rate: RATE,
        channels: 1,
    };
    const STEREO: codec::Pcm = codec::Pcm {
        rate: RATE,
        channels: 2,
    };

    fn mix(mixer: &mut Mixer, frames: usize) -> Vec<i16> {
        let mut out = vec![0; frames * 2];
        mixer.mix(&mut out);
        out
    }

    #[test]
    fn one_channel_at_full_volume_passes_through_exactly() {
        let (mut feeder, mut mixer) = mixer(RATE, Vec::new(), Volumes::FULL);
        feeder.start(Channel::Voice);
        feeder
            .push(Channel::Voice, STEREO, &[1, -1, 32_767, -32_768, 7, 9])
            .unwrap();
        feeder.end(Channel::Voice);
        assert_eq!(mix(&mut mixer, 4), [1, -1, 32_767, -32_768, 7, 9, 0, 0]);
        assert_eq!(mixer.position(Channel::Voice), 3);
        assert_eq!(feeder.underruns(), 0);
    }

    #[test]
    fn a_hold_after_a_mark_plays_on_from_the_marked_place() {
        let (mut feeder, mut mixer) = mixer(RATE, Vec::new(), Volumes::FULL);
        feeder.start(Channel::Bgm);
        feeder
            .push(Channel::Bgm, MONO, &[1, 2, 3, 4, 5, 6])
            .unwrap();
        feeder.play(Channel::Bgm);
        assert_eq!(mix(&mut mixer, 1), [1, 1]);
        feeder.mark(Channel::Bgm);
        let free = feeder.free(Channel::Bgm);
        assert_eq!(mix(&mut mixer, 2), [2, 2, 3, 3]);
        assert_eq!(feeder.free(Channel::Bgm), free);
        feeder.hold(Channel::Bgm, true);
        assert_eq!(mix(&mut mixer, 1), [0, 0]);
        feeder.hold(Channel::Bgm, false);
        assert_eq!(mix(&mut mixer, 2), [2, 2, 3, 3]);
        assert_eq!(feeder.free(Channel::Bgm), RING_FRAMES - 3);
    }

    #[test]
    fn mono_spreads_to_both_sides() {
        let (mut feeder, mut mixer) = mixer(RATE, Vec::new(), Volumes::FULL);
        feeder.start(Channel::Se);
        feeder.push(Channel::Se, MONO, &[5, -6]).unwrap();
        feeder.play(Channel::Se);
        assert_eq!(mix(&mut mixer, 2), [5, 5, -6, -6]);
    }

    #[test]
    fn channels_sum_and_clamp() {
        let (mut feeder, mut mixer) = mixer(RATE, Vec::new(), Volumes::FULL);
        for channel in CHANNELS {
            feeder.start(channel);
        }
        feeder
            .push(Channel::Bgm, STEREO, &[30_000, -30_000, 100, 100])
            .unwrap();
        feeder
            .push(Channel::Se, STEREO, &[10_000, -10_000, 20, -20])
            .unwrap();
        feeder.push(Channel::Voice, MONO, &[1, 3]).unwrap();
        for channel in CHANNELS {
            feeder.play(channel);
        }
        assert_eq!(mix(&mut mixer, 2), [32_767, -32_768, 123, 83]);
    }

    #[test]
    fn volume_scales_and_rounds() {
        let (mut feeder, mut mixer) = mixer(RATE, Vec::new(), Volumes::FULL);
        feeder.start(Channel::Bgm);
        feeder.fade(Channel::Bgm, 0.5, 0);
        feeder
            .push(Channel::Bgm, STEREO, &[1_000, -1_000, 3, -3])
            .unwrap();
        feeder.play(Channel::Bgm);
        // Play volume 50 at kind 100: -10 dB.
        assert_eq!(mix(&mut mixer, 2), [316, -316, 1, -1]);
    }

    #[test]
    fn a_fade_out_takes_only_the_frames_it_needs_then_ends_the_channel() {
        let (mut feeder, mut mixer) = mixer(RATE, Vec::new(), Volumes::FULL);
        feeder.start(Channel::Bgm);
        feeder.push(Channel::Bgm, MONO, &[1000; 2]).unwrap();
        feeder.fade_out(Channel::Bgm, 4);
        assert!(!feeder.closed(Channel::Bgm));
        feeder.push(Channel::Bgm, MONO, &[1000; 10]).unwrap();
        assert!(feeder.closed(Channel::Bgm));
        assert_eq!(feeder.queued(Channel::Bgm), 4);
        let left: Vec<i16> = mix(&mut mixer, 6).chunks(2).map(|frame| frame[0]).collect();
        assert_eq!(left, [750, 500, 250, 0, 0, 0]);
        assert_eq!(feeder.underruns(), 0);
        feeder.start(Channel::Bgm);
        feeder.push(Channel::Bgm, MONO, &[1000; 3]).unwrap();
        assert_eq!(feeder.queued(Channel::Bgm), 3);
        assert!(!feeder.closed(Channel::Bgm));
    }

    #[test]
    fn a_fade_out_shorter_than_the_queue_ends_the_channel_at_once() {
        let (mut feeder, _mixer) = mixer(RATE, Vec::new(), Volumes::FULL);
        feeder.start(Channel::Bgm);
        feeder.push(Channel::Bgm, MONO, &[1000; 8]).unwrap();
        feeder.fade_out(Channel::Bgm, 4);
        assert!(feeder.closed(Channel::Bgm));
        feeder.push(Channel::Bgm, MONO, &[1000; 8]).unwrap();
        assert_eq!(feeder.queued(Channel::Bgm), 8);
    }

    #[test]
    fn a_fade_ramps_linearly_and_lands_on_its_target() {
        let (mut feeder, mut mixer) = mixer(RATE, Vec::new(), Volumes::FULL);
        feeder.start(Channel::Bgm);
        feeder.push(Channel::Bgm, MONO, &[10_000; 6]).unwrap();
        feeder.play(Channel::Bgm);
        feeder.fade(Channel::Bgm, 0.0, 4);
        let left: Vec<i16> = mix(&mut mixer, 6).into_iter().step_by(2).collect();
        assert_eq!(left, [7_500, 5_000, 2_500, 0, 0, 0]);

        feeder.push(Channel::Bgm, MONO, &[10_000; 2]).unwrap();
        feeder.fade(Channel::Bgm, 1.0, 2);
        let left: Vec<i16> = mix(&mut mixer, 2).into_iter().step_by(2).collect();
        assert_eq!(left, [5_000, 10_000]);
    }

    /// The PC's play call fades a new sound in from silence (`0x64a970`'s fade-in ms): a rise starts at 0 even when
    /// the channel played loud and no grain mixed since.
    #[test]
    fn a_rise_starts_from_silence_whatever_played_before() {
        let (mut feeder, mut mixer) = mixer(RATE, Vec::new(), Volumes::FULL);
        feeder.start(Channel::Bgm);
        feeder.push(Channel::Bgm, MONO, &[10_000; 6]).unwrap();
        feeder.play(Channel::Bgm);
        assert_eq!(mix(&mut mixer, 1), [10_000, 10_000]);
        feeder.rise(Channel::Bgm, 1.0, 4);
        let left: Vec<i16> = mix(&mut mixer, 5).into_iter().step_by(2).collect();
        assert_eq!(left, [2_500, 5_000, 7_500, 10_000, 10_000]);
    }

    #[test]
    fn an_open_channel_that_runs_dry_counts_underruns() {
        let (mut feeder, mut mixer) = mixer(RATE, Vec::new(), Volumes::FULL);
        feeder.start(Channel::Bgm);
        feeder.push(Channel::Bgm, MONO, &[1]).unwrap();
        feeder.play(Channel::Bgm);
        mix(&mut mixer, 3);
        assert_eq!(feeder.underruns(), 2);
        assert_eq!(feeder.meter().starved()[0], (Channel::Bgm, 2));
        assert_eq!(feeder.meter().starved()[2], (Channel::Voice, 0));
        feeder.end(Channel::Bgm);
        mix(&mut mixer, 3);
        assert_eq!(feeder.underruns(), 2);
    }

    #[test]
    fn start_restarts_and_stop_silences() {
        let (mut feeder, mut mixer) = mixer(RATE, Vec::new(), Volumes::FULL);
        feeder.start(Channel::Voice);
        feeder.push(Channel::Voice, MONO, &[4, 4, 4]).unwrap();
        feeder.play(Channel::Voice);
        mix(&mut mixer, 2);
        feeder.start(Channel::Voice);
        feeder.push(Channel::Voice, MONO, &[6]).unwrap();
        feeder.play(Channel::Voice);
        assert_eq!(mix(&mut mixer, 1), [6, 6]);
        assert_eq!(mixer.position(Channel::Voice), 1);
        assert_eq!(feeder.queued(Channel::Voice), 0);
        feeder.push(Channel::Voice, MONO, &[8]).unwrap();
        feeder.stop(Channel::Voice);
        assert_eq!(mix(&mut mixer, 1), [0, 0]);
        assert_eq!(feeder.underruns(), 0);
    }

    #[test]
    fn a_grain_between_start_and_the_first_push_plays_and_counts_nothing() {
        let (mut feeder, mut mixer) = mixer(RATE, Vec::new(), Volumes::FULL);
        feeder.start(Channel::Voice);
        assert_eq!(mix(&mut mixer, 512), vec![0; 1024]);
        assert_eq!(mixer.position(Channel::Voice), 0);
        assert_eq!(feeder.underruns(), 0);
        assert!(!feeder.closed(Channel::Voice));
        feeder.push(Channel::Voice, MONO, &[7, 8]).unwrap();
        feeder.play(Channel::Voice);
        assert_eq!(mix(&mut mixer, 2), [7, 7, 8, 8]);
        assert_eq!(mixer.position(Channel::Voice), 2);
    }

    #[test]
    fn a_short_first_packet_waits_for_the_fill_pass_and_counts_nothing() {
        let (mut feeder, mut mixer) = mixer(RATE, Vec::new(), Volumes::FULL);
        feeder.start(Channel::Bgm);
        feeder.push(Channel::Bgm, MONO, &[1; 128]).unwrap();
        assert_eq!(mix(&mut mixer, 512), vec![0; 1024]);
        assert_eq!(feeder.queued(Channel::Bgm), 128);
        feeder.push(Channel::Bgm, MONO, &[2; 512]).unwrap();
        feeder.play(Channel::Bgm);
        let left: Vec<i16> = mix(&mut mixer, 512).into_iter().step_by(2).collect();
        assert_eq!(left[0], 1);
        assert_eq!(left[128], 2);
        assert_eq!(feeder.underruns(), 0);
    }

    #[test]
    fn a_file_that_ends_in_its_first_fill_pass_plays() {
        let (mut feeder, mut mixer) = mixer(RATE, Vec::new(), Volumes::FULL);
        feeder.start(Channel::Se);
        feeder.push(Channel::Se, MONO, &[3]).unwrap();
        feeder.end(Channel::Se);
        assert_eq!(mix(&mut mixer, 2), [3, 3, 0, 0]);
        assert_eq!(feeder.underruns(), 0);
    }

    #[test]
    fn pcm_at_another_rate_or_layout_is_refused() {
        let (mut feeder, _mixer) = mixer(RATE, Vec::new(), Volumes::FULL);
        let other = codec::Pcm {
            rate: 48_000,
            channels: 2,
        };
        assert_eq!(
            feeder.push(Channel::Bgm, other, &[0, 0]),
            Err(Error::Rate {
                pcm: 48_000,
                output: RATE
            })
        );
        let surround = codec::Pcm {
            rate: RATE,
            channels: 6,
        };
        assert_eq!(
            feeder.push(Channel::Bgm, surround, &[0; 6]),
            Err(Error::Channels(6))
        );
    }

    #[test]
    fn a_restart_counts_only_the_new_file_as_queued() {
        let (mut feeder, mut mixer) = mixer(RATE, Vec::new(), Volumes::FULL);
        feeder.start(Channel::Voice);
        feeder.push(Channel::Voice, MONO, &[1; 10]).unwrap();
        feeder.stop(Channel::Voice);
        feeder.start(Channel::Voice);
        feeder.push(Channel::Voice, MONO, &[2; 3]).unwrap();
        feeder.play(Channel::Voice);
        assert_eq!(feeder.queued(Channel::Voice), 3);
        assert_eq!(feeder.free(Channel::Voice), RING_FRAMES - 13);
        assert_eq!(mix(&mut mixer, 2), [2, 2, 2, 2]);
        assert_eq!(feeder.queued(Channel::Voice), 1);
        assert_eq!(feeder.free(Channel::Voice), RING_FRAMES - 1);
    }

    #[test]
    fn the_ring_refuses_what_does_not_fit_and_wraps_around() {
        let (mut feeder, mut mixer) = mixer(RATE, Vec::new(), Volumes::FULL);
        feeder.start(Channel::Bgm);
        let full = vec![1; RING_FRAMES * 2];
        feeder.push(Channel::Bgm, STEREO, &full).unwrap();
        feeder.play(Channel::Bgm);
        assert_eq!(feeder.free(Channel::Bgm), 0);
        assert_eq!(feeder.push(Channel::Bgm, MONO, &[2]), Err(Error::Full(1)));
        mix(&mut mixer, RING_FRAMES - 1);
        feeder.push(Channel::Bgm, MONO, &[2, 3]).unwrap();
        assert_eq!(mix(&mut mixer, 4), [1, 1, 2, 2, 3, 3, 0, 0]);
        assert_eq!(feeder.underruns(), 1);
    }

    #[test]
    fn a_feeder_thread_and_a_mixer_thread_pass_every_sample_in_order() {
        let (mut feeder, mut mixer) = mixer(RATE, Vec::new(), Volumes::FULL);
        let total: i16 = 30_000;
        feeder.start(Channel::Bgm);
        let producer = std::thread::spawn(move || {
            let mut next = 0;
            while next < total {
                let end = (next + 100).min(total);
                let packet: Vec<i16> = (next..end).collect();
                if feeder.free(Channel::Bgm) < packet.len() {
                    std::thread::yield_now();
                    continue;
                }
                feeder.push(Channel::Bgm, MONO, &packet).unwrap();
                feeder.play(Channel::Bgm);
                next = end;
            }
            feeder.end(Channel::Bgm);
            feeder
        });
        let mut heard: Vec<i16> = Vec::new();
        while heard.len() < usize::from(total.cast_unsigned()) {
            let out = mix(&mut mixer, 64);
            let position = usize::try_from(mixer.position(Channel::Bgm)).unwrap();
            heard.extend(out.iter().step_by(2).take(position - heard.len()));
        }
        let feeder = producer.join().unwrap();
        assert!(heard.iter().copied().eq(0..total));
        assert_eq!(
            mixer.position(Channel::Bgm),
            u64::from(total.cast_unsigned())
        );
        drop(feeder);
    }

    fn clips(lengths: &[usize]) -> Vec<Clip> {
        lengths
            .iter()
            .zip(1..)
            .map(|(&frames, value)| {
                Clip::new(ClipKind::System, MONO, vec![value; frames], RATE).unwrap()
            })
            .collect()
    }

    #[test]
    fn one_shots_overlap_and_cut_no_channel() {
        let (mut feeder, mut mixer) = mixer(RATE, clips(&[3, 2]), Volumes::FULL);
        feeder.start(Channel::Se);
        feeder.push(Channel::Se, MONO, &[100; 4]).unwrap();
        feeder.end(Channel::Se);
        feeder.one_shot(0).unwrap();
        feeder.one_shot(1).unwrap();
        let left: Vec<i16> = mix(&mut mixer, 4).into_iter().step_by(2).collect();
        assert_eq!(left, [103, 103, 101, 100]);
        feeder.one_shot(1).unwrap();
        assert_eq!(mix(&mut mixer, 3), [2, 2, 2, 2, 0, 0]);
        assert_eq!(mixer.one_shots(), 0);
        assert_eq!(feeder.underruns(), 0);
    }

    #[test]
    fn a_play_with_every_lane_busy_takes_the_oldest_lane() {
        let (mut feeder, mut mixer) = mixer(RATE, clips(&[10, 10]), Volumes::FULL);
        feeder.one_shot(1).unwrap();
        mix(&mut mixer, 1);
        for _ in 1..ONE_SHOT_LANES {
            feeder.one_shot(0).unwrap();
        }
        mix(&mut mixer, 1);
        feeder.one_shot(0).unwrap();
        let left: Vec<i16> = mix(&mut mixer, 1).into_iter().step_by(2).collect();
        let lanes = i16::try_from(ONE_SHOT_LANES).unwrap();
        assert_eq!(left, [lanes]);
        assert_eq!(mixer.one_shots(), ONE_SHOT_LANES);
    }

    #[test]
    fn one_shots_play_at_the_pool_gain_and_refuse_an_unknown_clip() {
        let loud = Clip::new(ClipKind::System, MONO, vec![10_000; 2], RATE).unwrap();
        let (mut feeder, mut mixer) = mixer(RATE, vec![loud], Volumes::PC);
        assert_eq!(feeder.one_shot(1), Err(Error::Clip(1)));
        feeder.one_shot(0).unwrap();
        assert_eq!(mix(&mut mixer, 1), [1_905, 1_905]);
    }

    /// The SE test plays at the effects' volume, a second press over the first, and leaves the effect channel alone.
    #[test]
    fn an_effect_clip_plays_at_the_effects_volume_over_itself() {
        let clip = Clip::new(ClipKind::Effect, MONO, vec![10_000; 3], RATE).unwrap();
        let (mut feeder, mut mixer) = mixer(RATE, vec![clip], Volumes::PC);
        let one = scale(10_000, pc_gain(Volumes::PC.se));
        assert_ne!(one, scale(10_000, pc_gain(Volumes::PC.system_se)));
        let heard = |mixer: &mut Mixer| i32::from(mix(mixer, 1)[0]);
        feeder.one_shot(0).unwrap();
        assert_eq!(heard(&mut mixer), one);
        feeder.one_shot(0).unwrap();
        assert_eq!(heard(&mut mixer), 2 * one);
        assert!(!feeder.sounds(Channel::Se));
    }

    #[test]
    fn the_pc_volume_curve_is_quadratic_in_decibels() {
        assert!((pc_gain(40.0) - 0.190_546).abs() < 1e-6);
        assert!((pc_gain(70.0) - 0.660_693).abs() < 1e-6);
        assert!((pc_gain(100.0) - 1.0).abs() < f32::EPSILON);
        assert!(pc_gain(0.0).abs() < f32::EPSILON);
    }

    #[test]
    fn a_movie_plays_at_the_pcs_movie_buffer_volume() {
        // The PC's SetVolume on `mv_01e`'s buffer, in hundredths of a dB, truncated as dsound's integer takes it.
        #[expect(
            clippy::cast_possible_truncation,
            reason = "the PC truncates to an integer"
        )]
        let hundredths = (2_000.0 * Volumes::PC.movie_gain().log10()) as i32;
        assert_eq!(hundredths, -193);
    }

    /// Config's preview sounds at the movies' linear gain, and a Movie slider's move reaches it at the next grain.
    #[test]
    fn the_preview_plays_at_the_movie_gain_and_takes_the_slider_at_once() {
        let (mut feeder, mut mixer) = mixer(RATE, Vec::new(), Volumes::PC);
        feeder.start(Channel::Preview);
        feeder.push(Channel::Preview, MONO, &[10_000; 4]).unwrap();
        feeder.play(Channel::Preview);
        assert_eq!(mix(&mut mixer, 1), [8_000, 8_000]);
        feeder.set_volumes(Volumes {
            movie: 50.0,
            ..Volumes::PC
        });
        assert_eq!(mix(&mut mixer, 1), [5_000, 5_000]);
        feeder.stop(Channel::Preview);
        assert_eq!(mix(&mut mixer, 1), [0, 0]);
        assert!(!feeder.sounds(Channel::Preview));
    }

    #[test]
    fn each_kind_plays_at_the_pcs_default_volume() {
        let (mut feeder, mut mixer) = mixer(RATE, Vec::new(), Volumes::PC);
        let mut heard = Vec::new();
        for channel in [Channel::Bgm, Channel::Se, Channel::Voice] {
            feeder.start(channel);
            feeder.push(channel, MONO, &[10_000]).unwrap();
            feeder.end(channel);
            heard.push(mix(&mut mixer, 1)[0]);
        }
        // -12.1 dB, -3.6 dB, -3.136 dB: the PC's SetVolume -1210, -360, -313.
        assert_eq!(heard, [2_483, 6_607, 6_969]);
    }

    #[test]
    fn a_fade_moves_play_volume_linearly_and_the_gain_on_the_pcs_curve() {
        let (mut feeder, mut mixer) = mixer(RATE, Vec::new(), Volumes::PC);
        feeder.start(Channel::Bgm);
        feeder.push(Channel::Bgm, MONO, &[10_000; 1_000]).unwrap();
        feeder.play(Channel::Bgm);
        // `<sound volume='0.3' fade-time=..>`: play volume 100 -> 30.
        feeder.fade(Channel::Bgm, 0.3, 1_000);
        let left: Vec<i16> = mix(&mut mixer, 500).into_iter().step_by(2).collect();
        // Halfway, play volume 65: v = 65 x 45 / 100 = 29.25, -20.02 dB.
        assert_eq!(left[499], 997);
        let right: Vec<i16> = mix(&mut mixer, 500).into_iter().step_by(2).collect();
        // At the end, v = 13.5: -29.92 dB.
        assert_eq!(right[499], 319);
    }

    #[test]
    fn a_track_started_during_a_fade_out_sounds_with_the_old_one_to_the_fades_end() {
        let (mut feeder, mut mixer) = mixer(RATE, Vec::new(), Volumes::FULL);
        feeder.start(Channel::Bgm);
        feeder.push(Channel::Bgm, MONO, &[1_000; 2]).unwrap();
        feeder.play(Channel::Bgm);
        feeder.fade_out(Channel::Bgm, 4);
        assert!(feeder.set_music_aside("b"));
        feeder.fade(Channel::Bgm, 1.0, 0);
        feeder.start(Channel::Bgm);
        feeder.push(Channel::Bgm, MONO, &[10; 6]).unwrap();
        feeder.play(Channel::Bgm);
        // The old track's fade takes the two frames it still lacks on its own lane.
        feeder.push(Channel::FadingBgm, MONO, &[1_000; 8]).unwrap();
        assert!(feeder.closed(Channel::FadingBgm));
        let left: Vec<i16> = mix(&mut mixer, 6).into_iter().step_by(2).collect();
        assert_eq!(left, [760, 510, 260, 10, 10, 10]);
        assert_eq!(mixer.position(Channel::Bgm), 6);
        assert_eq!(feeder.underruns(), 0);
    }

    #[test]
    fn a_voice_started_during_a_cut_sounds_over_the_fading_one_as_the_sum_of_both_alone() {
        let old: Vec<i16> = (0_i16..600).map(|i| i * 37 % 4_000 - 2_000).collect();
        let new: Vec<i16> = (0_i16..600).map(|i| i * 53 % 3_000 - 1_500).collect();
        let start_old = |feeder: &mut Feeder, channel| {
            feeder.start(channel);
            feeder.push(channel, MONO, &old).unwrap();
            feeder.play(channel);
            feeder.fade_out(channel, 400);
        };
        let start_new = |feeder: &mut Feeder| {
            feeder.fade(Channel::Voice, 1.0, 0);
            feeder.start(Channel::Voice);
            feeder.push(Channel::Voice, MONO, &new).unwrap();
            feeder.play(Channel::Voice);
        };

        let (mut feeder, mut both) = mixer(RATE, Vec::new(), Volumes::PC);
        start_old(&mut feeder, Channel::Voice);
        let before = mix(&mut both, 100);
        assert!(feeder.set_voice_aside("new", None));
        start_new(&mut feeder);
        let after = mix(&mut both, 500);

        let (mut feeder_old, mut mixer_old) = mixer(RATE, Vec::new(), Volumes::PC);
        start_old(&mut feeder_old, Channel::Voice);
        let mut old_alone = mix(&mut mixer_old, 100);
        old_alone.extend(mix(&mut mixer_old, 500));
        let (mut feeder_new, mut mixer_new) = mixer(RATE, Vec::new(), Volumes::PC);
        start_new(&mut feeder_new);
        let new_alone = mix(&mut mixer_new, 500);

        assert_eq!(before, old_alone[..200]);
        let sum: Vec<i32> = old_alone[200..]
            .iter()
            .zip(&new_alone)
            .map(|(old, new)| i32::from(*old) + i32::from(*new))
            .collect();
        let off = after
            .iter()
            .zip(&sum)
            .filter(|(mixed, sum)| i32::from(**mixed) != **sum)
            .count();
        assert_eq!(off, 0);
        assert!(feeder.sounds(Channel::Voice));
        assert_eq!(feeder.underruns(), 0);
    }

    #[test]
    fn a_second_stop_leaves_a_running_fade_alone() {
        for channel in [Channel::Bgm, Channel::Se, Channel::Voice] {
            let rest = |second: Option<u32>| {
                let (mut feeder, mut mixer) = mixer(RATE, Vec::new(), Volumes::FULL);
                feeder.start(channel);
                feeder.push(channel, MONO, &[10_000; 20]).unwrap();
                feeder.play(channel);
                feeder.fade_out(channel, 10);
                mix(&mut mixer, 5);
                if let Some(frames) = second {
                    feeder.fade_out(channel, frames);
                }
                mix(&mut mixer, 6)
            };
            let alone = rest(None);
            assert!(alone[0] > 0 && alone[8] == 0, "{channel:?} {alone:?}");
            assert_eq!(rest(Some(0)), alone, "{channel:?}");
            assert_eq!(rest(Some(2)), alone, "{channel:?}");
        }
    }

    #[test]
    fn a_silent_or_restarted_track_is_not_set_aside_and_a_third_cuts_the_oldest() {
        let (mut feeder, mut mixer) = mixer(RATE, Vec::new(), Volumes::FULL);
        assert!(!feeder.set_music_aside("a"), "nothing plays");
        feeder.start(Channel::Bgm);
        feeder.push(Channel::Bgm, MONO, &[1; 8]).unwrap();
        feeder.play(Channel::Bgm);
        assert!(!feeder.set_music_aside("a"), "the same track restarts");
        feeder.fade_out(Channel::Bgm, 8);
        assert!(feeder.set_music_aside("b"));
        feeder.start(Channel::Bgm);
        feeder.push(Channel::Bgm, MONO, &[100; 8]).unwrap();
        feeder.play(Channel::Bgm);
        feeder.fade_out(Channel::Bgm, 8);
        assert!(feeder.set_music_aside("c"));
        assert_eq!(
            feeder.queued(Channel::FadingBgm),
            8,
            "the second track fades on"
        );
        feeder.fade(Channel::Bgm, 1.0, 0);
        feeder.start(Channel::Bgm);
        feeder.push(Channel::Bgm, MONO, &[10_000; 1]).unwrap();
        feeder.end(Channel::Bgm);
        let left: Vec<i16> = mix(&mut mixer, 1).into_iter().step_by(2).collect();
        // The first track gave way: 10,000 + 100 at play volume 87.5 (-0.63 dB).
        assert_eq!(left, [10_093]);
    }

    /// A backlog replay over a voice still sounding: another voice fades the old one out over 300 ms under it, as the
    /// PC's play call does on channel 9 (`0x6277d0`); the same voice cuts and restarts (backlog-14 run 2).
    #[test]
    fn a_new_voice_fades_a_steady_one_out_over_300_ms_and_the_same_one_restarts() {
        let cut = usize::try_from(millis_frames(MUSIC_CUT_MS, RATE)).unwrap();
        let (mut feeder, mut mixer) = mixer(RATE, Vec::new(), Volumes::FULL);
        let start = |feeder: &mut Feeder, voice: &str, sample: i16| {
            let aside = feeder.set_voice_aside(voice, None);
            feeder.fade(Channel::Voice, 1.0, 0);
            feeder.start(Channel::Voice);
            feeder
                .push(Channel::Voice, MONO, &vec![sample; 2 * cut])
                .unwrap();
            feeder.play(Channel::Voice);
            aside
        };
        assert!(!start(&mut feeder, "a", 1_000), "nothing plays");
        mix(&mut mixer, 10);
        assert!(!start(&mut feeder, "a", 1_000), "the same voice restarts");
        mix(&mut mixer, 10);
        assert!(start(&mut feeder, "b", 0));
        feeder
            .push(Channel::FadingVoice, MONO, &vec![1_000; cut])
            .unwrap();
        let left: Vec<i16> = mix(&mut mixer, cut + 10).into_iter().step_by(2).collect();
        assert!(left[0] > 0, "the old voice sounds on under the new");
        assert!(left[cut / 2] < left[0], "fading");
        assert_eq!(left[cut + 5], 0, "and gone after 300 ms");
    }

    /// main-4 run `track`: the old buffer steps from 45 to 0 over 297 ms after the new start, the new one starts at
    /// -1210 (45) with no rise.
    #[test]
    fn a_new_track_fades_a_steady_one_out_over_300_ms_on_the_pcs_curve() {
        let cut = usize::try_from(millis_frames(MUSIC_CUT_MS, RATE)).unwrap();
        let (mut feeder, mut mixer) = mixer(RATE, Vec::new(), Volumes::FULL);
        assert!(!feeder.set_music_aside("a"), "nothing plays");
        feeder.fade(Channel::Bgm, 0.45, 0);
        feeder.start(Channel::Bgm);
        feeder
            .push(Channel::Bgm, MONO, &vec![10_000; cut + 200])
            .unwrap();
        feeder.play(Channel::Bgm);
        mix(&mut mixer, 10);

        assert!(feeder.set_music_aside("b"));
        feeder.start(Channel::Bgm);
        feeder.push(Channel::Bgm, MONO, &vec![0; 2 * cut]).unwrap();
        feeder.play(Channel::Bgm);

        assert!(
            feeder.closed(Channel::FadingBgm),
            "the queue covers the fade"
        );
        // The Vita's grains: the mixer puts the gain on the curve at each grain's end and at the fade's.
        let grain = 512;
        let mut left = Vec::new();
        while left.len() < cut + 100 {
            left.extend(mix(&mut mixer, grain).into_iter().step_by(2));
        }
        #[expect(clippy::cast_precision_loss, reason = "frame counts far under 2^24")]
        let curve = |frame: usize| scale(10_000, pc_gain(45.0 * (1.0 - frame as f32 / cut as f32)));
        for end in (grain..cut).step_by(grain) {
            let heard = i32::from(left[end - 1]);
            assert!(
                (curve(end) - 1..=curve(end - 1) + 1).contains(&heard),
                "grain end {end}: {heard} off the curve's {}",
                curve(end)
            );
        }
        assert!(
            left[..cut].windows(2).all(|pair| pair[1] <= pair[0]),
            "a fall"
        );
        assert!(
            left[cut..].iter().all(|&heard| heard == 0),
            "silent after the fade"
        );
        assert_eq!(feeder.underruns(), 0);
    }

    #[test]
    fn a_new_track_takes_the_steady_ones_play_volume_and_a_restart_cuts() {
        let (mut feeder, mut mixer) = mixer(RATE, Vec::new(), Volumes::FULL);
        assert!(!feeder.set_music_aside("a"), "nothing plays");
        feeder.fade(Channel::Bgm, 0.45, 0);
        feeder.start(Channel::Bgm);
        feeder.push(Channel::Bgm, MONO, &[0; 100]).unwrap();
        feeder.play(Channel::Bgm);
        mix(&mut mixer, 10);

        assert!(!feeder.set_music_aside("a"), "the same track restarts");
        feeder.start(Channel::Bgm);
        feeder.push(Channel::Bgm, MONO, &[10_000; 100]).unwrap();
        feeder.play(Channel::Bgm);
        assert!(
            !feeder.sounds(Channel::FadingBgm),
            "nothing fades under a restart"
        );
        let restarted: Vec<i16> = mix(&mut mixer, 1).into_iter().step_by(2).collect();

        assert!(feeder.set_music_aside("b"));
        feeder.start(Channel::Bgm);
        feeder.push(Channel::Bgm, MONO, &[10_000; 100]).unwrap();
        feeder.play(Channel::Bgm);
        let fresh: Vec<i16> = mix(&mut mixer, 1).into_iter().step_by(2).collect();
        let at_45 = i16::try_from(scale(10_000, pc_gain(45.0))).unwrap();
        assert_eq!(restarted[0], at_45);
        // The new track's 10,000 at 45 over the steady one's first fade frame, a step under 45.
        assert!(
            (2 * at_45 - 2..=2 * at_45).contains(&fresh[0]),
            "{}",
            fresh[0]
        );
    }

    /// Message 143 over a playing effect: the new one starts at once at full volume while the old fades to silence on
    /// its own lane, and the old is closed once its fade has what it needs.
    #[test]
    fn an_effect_set_aside_fades_out_under_the_next_one() {
        let (mut feeder, mut mixer) = mixer(RATE, Vec::new(), Volumes::FULL);
        assert!(!feeder.set_effect_aside(4), "nothing plays");
        feeder.start(Channel::Se);
        feeder.push(Channel::Se, MONO, &[1_000; 2]).unwrap();
        feeder.play(Channel::Se);
        assert!(feeder.set_effect_aside(4));
        feeder.fade(Channel::Se, 1.0, 0);
        feeder.start(Channel::Se);
        feeder.push(Channel::Se, MONO, &[10; 6]).unwrap();
        feeder.play(Channel::Se);
        feeder.push(Channel::FadingSe, MONO, &[1_000; 8]).unwrap();
        assert!(feeder.closed(Channel::FadingSe));
        let left: Vec<i16> = mix(&mut mixer, 6).into_iter().step_by(2).collect();
        assert_eq!(left, [760, 510, 260, 10, 10, 10]);
        assert_eq!(feeder.underruns(), 0);
    }

    #[test]
    fn a_lane_keeps_its_starved_count_when_the_channels_swap() {
        let (mut feeder, mut mixer) = mixer(RATE, Vec::new(), Volumes::FULL);
        feeder.start(Channel::Se);
        feeder.play(Channel::Se);
        mix(&mut mixer, 3);
        assert_eq!(feeder.meter().starved()[1], (Channel::Se, 3));

        assert!(feeder.set_effect_aside(4));

        let lanes = feeder.meter().starved();
        assert_eq!(lanes[1], (Channel::FadingSe, 3));
        assert_eq!(lanes[4], (Channel::Se, 0));
    }

    #[test]
    fn a_track_that_finished_its_fade_out_is_not_set_aside() {
        let (mut feeder, mut mixer) = mixer(RATE, Vec::new(), Volumes::FULL);
        feeder.start(Channel::Bgm);
        feeder.push(Channel::Bgm, MONO, &[1; 2]).unwrap();
        feeder.fade_out(Channel::Bgm, 2);
        mix(&mut mixer, 4);
        assert!(!feeder.set_music_aside("b"));
    }

    #[test]
    fn fade_time_is_taken_as_seconds() {
        assert_eq!(fade_frames(5.0, RATE), 220_500);
        assert_eq!(fade_frames(-1.0, RATE), 0);
    }
}

//! The run's sound: the engine's audio commands drive an `audio::Mixer`, and each frame's 1/30 s of the mix is
//! written to `audio.wav`. The audio clock is the frame clock, as in compare mode. `audio.csv` gives, per command,
//! the WAV frame it starts on, so a segment can be checked against another decode of the same file.

mod track;

use std::fs::File;
use std::io::{BufWriter, Seek as _, SeekFrom, Write as _};
use std::path::Path;
use std::sync::Arc;

use std::borrow::Cow;

use audio::{Channel, Fed, Feeder, Mixer, Streamed};
use engine::{Audio, SystemSe};
use format::libp::Entry;
use res::{Source as _, Vfs};

use crate::archives::Archives;
use crate::movie::EntryReader;
use track::Track;

/// `audio.wav`'s rate. All SE files and all but 17 BGM and voice files are 44.1 kHz; the rest are resampled to it.
const WAV_RATE: u32 = 44_100;
/// One engine frame's sample frames in `audio.wav`.
pub const WAV_FRAME: usize = WAV_RATE as usize / 30;
/// How much of its track a movie's sound starts with at least, so the lane does not run dry behind the decoder.
const MOVIE_LEAD_MS: u32 = 250;
/// BGM is read in chunks of this size, a new one whenever its decoder runs out of whole pages.
const BGM_CHUNK: u64 = 64 * 1024;

struct Bgm {
    entry: Entry,
    track: Streamed,
}

impl Bgm {
    /// The track moved to the channel a fading track plays on.
    const fn aside(mut self) -> Self {
        self.track.channel = Channel::FadingBgm;
        self
    }
}

/// A sound effect or voice decoded whole at its command, entering its channel's ring as room frees up. A looping one
/// goes back to its first sample at its last, and never ends.
struct Pending {
    channel: Channel,
    format: codec::Pcm,
    samples: Vec<i16>,
    pushed: usize,
    looping: bool,
}

/// The sound of the movie shown.
enum MovieSound {
    /// Its thread has not decoded past the movie's clock yet: the track starts there once it has. Holds the clock's
    /// sample frame the track is at.
    Opening(Track, usize),
    /// On the movie lane, with what is not in the lane's ring yet.
    Playing(Option<Track>),
    /// Without a track, or stopped.
    Silent,
}

pub struct Sound<W> {
    /// Whether a movie's start waits for its whole track, so a run gives the same sound and `audio.csv` every time.
    /// The window does not: its movie's sound comes in at the movie's clock once decoded.
    pub waits: bool,
    /// The mix rate, which every file is resampled to.
    rate: u32,
    vfs: Arc<Vfs<Archives>>,
    feeder: Feeder,
    mixer: Mixer,
    bgm: Option<Bgm>,
    /// The track set aside on [`Channel::FadingBgm`], decoded until its fade-out ends.
    fading: Option<Bgm>,
    pending: Vec<Pending>,
    wav: W,
    events: W,
    frames: u64,
    grain: Vec<i16>,
    missing: Vec<String>,
    /// The movie last shown: its file, its clock then, and its own track on the movie lane.
    movie: Option<(String, u64, MovieSound)>,
    /// Config's preview playing on the movie lane, by its file: its movie's track is the preview's sound already.
    preview: Option<String>,
}

impl Sound<BufWriter<File>> {
    pub fn new(out: &Path, vfs: Arc<Vfs<Archives>>) -> Result<Self, String> {
        let wav_path = out.join("audio.wav");
        let mut wav = BufWriter::new(
            File::create(&wav_path).map_err(|error| format!("{}: {error}", wav_path.display()))?,
        );
        wav.write_all(&wav_header(0))
            .map_err(|error| error.to_string())?;
        let csv_path = out.join("audio.csv");
        let events = BufWriter::new(
            File::create(&csv_path).map_err(|error| format!("{}: {error}", csv_path.display()))?,
        );
        Self::start(WAV_RATE, wav, events, vfs)
    }

    /// Finishes the WAV header and prints the run's sound summary.
    pub fn finish(mut self) -> Result<(), String> {
        let data_bytes = u32::try_from(self.frames * 4).map_err(|error| error.to_string())?;
        self.wav
            .seek(SeekFrom::Start(0))
            .map_err(|error| error.to_string())?;
        self.wav
            .write_all(&wav_header(data_bytes))
            .map_err(|error| error.to_string())?;
        self.wav.flush().map_err(|error| error.to_string())?;
        self.events.flush().map_err(|error| error.to_string())?;
        for path in &self.missing {
            println!("sound missing: {path}");
        }
        println!(
            "audio.wav: {} frames at {WAV_RATE} Hz, {} underrun frames, {} sound files missing",
            self.frames,
            self.feeder.underruns(),
            self.missing.len()
        );
        Ok(())
    }
}

impl<W: std::io::Write> Sound<W> {
    /// Sound mixed at `rate` into `wav`, its header written already, with `audio.csv`'s lines in `events`.
    pub fn start(
        rate: u32,
        wav: W,
        mut events: W,
        vfs: Arc<Vfs<Archives>>,
    ) -> Result<Self, String> {
        writeln!(
            events,
            "frame,wav_frame,channel,path,volume,fade_frames,decoded_frames"
        )
        .map_err(|error| error.to_string())?;
        let keys = SystemSe::ALL.map(SystemSe::key);
        let (clips, missing) = audio::system_se::load(&keys, rate, |path| {
            let entry = vfs
                .lookup(path)
                .ok_or_else(|| format!("{path} is not mounted"))?;
            whole(&vfs, entry)
        });
        let (feeder, mixer) = audio::mixer(rate, clips, audio::Volumes::PC);
        Ok(Self {
            waits: true,
            rate,
            vfs,
            feeder,
            mixer,
            bgm: None,
            fading: None,
            pending: Vec::new(),
            wav,
            events,
            frames: 0,
            grain: Vec::new(),
            missing,
            movie: None,
            preview: None,
        })
    }

    /// Applies `commands` and sounds `movie`, the movie shown ([`Self::movie`]), then mixes `mixed` sample frames into
    /// the WAV. Returns which channels still sound, for the next step: with [`WAV_FRAME`] every frame, the answer is the
    /// same on every run.
    pub fn frame(
        &mut self,
        frame: u64,
        movie: Option<(String, u64)>,
        commands: Vec<Audio>,
        mixed: usize,
    ) -> Result<engine::Sounding, String> {
        self.movie(frame, movie)?;
        for command in commands {
            if let Audio::Volumes(volumes) = command {
                self.feeder.set_volumes(volumes);
                continue;
            }
            if let Audio::MusicHold { held } = command {
                self.feeder.hold(Channel::Bgm, held);
                continue;
            }
            if command == Audio::MusicMark {
                self.feeder.mark(Channel::Bgm);
                continue;
            }
            self.apply(frame, command)?;
        }
        feed_music(self.rate, &self.vfs, &mut self.feeder, &mut self.bgm)?;
        feed_music(self.rate, &self.vfs, &mut self.feeder, &mut self.fading)?;
        self.feed_pending()?;
        self.feed_movie()?;
        self.grain.resize(mixed * 2, 0);
        self.mixer.mix(&mut self.grain);
        let bytes: Vec<u8> = self
            .grain
            .iter()
            .flat_map(|sample| sample.to_le_bytes())
            .collect();
        self.wav
            .write_all(&bytes)
            .map_err(|error| error.to_string())?;
        self.frames += mixed as u64;
        Ok(engine::Sounding {
            voice: self.feeder.sounds(Channel::Voice),
            music: self.feeder.sounds(Channel::Bgm),
        })
    }

    /// The last [`Self::frame`]'s mix, interleaved stereo.
    pub fn mix(&self) -> &[i16] {
        &self.grain
    }

    /// Sounds `shown` (a movie's file and its clock this frame) on the movie lane: the movie's own Vorbis track from
    /// that clock, as the Vita's player sounds the movie it shows, one at a time. The track stops once the movie leaves
    /// the scene or its clock stands (its last frame held, or a skip), and does not start again until another shows.
    fn movie(&mut self, frame: u64, shown: Option<(String, u64)>) -> Result<(), String> {
        let shown = shown.filter(|(path, _)| self.preview.as_ref() != Some(path));
        let was = self.movie.take();
        let was_playing = matches!(was, Some((_, _, MovieSound::Playing(_))));
        let Some((path, clock)) = shown else {
            if was_playing {
                self.stop(frame, Channel::Preview, 0)?;
            }
            return Ok(());
        };
        if let Some((_, at, sound)) = was.filter(|(was_path, ..)| *was_path == path) {
            let stands = clock == at;
            if was_playing && stands {
                self.stop(frame, Channel::Preview, 0)?;
            }
            let sound = match sound {
                _ if stands => MovieSound::Silent,
                MovieSound::Opening(track, from) => {
                    self.open_movie(frame, &path, clock, track, from)?
                }
                sound => sound,
            };
            self.movie = Some((path, clock, sound));
            return Ok(());
        }
        if was_playing {
            self.stop(frame, Channel::Preview, 0)?;
        }
        let sound = self.start_movie(frame, &path, clock)?;
        self.movie = Some((path, clock, sound));
        Ok(())
    }

    /// Starts decoding movie `path`'s Vorbis track from `clock` (us), played once: a looping movie's second round is
    /// silent. A movie with no sound track sounds nothing.
    fn start_movie(&mut self, frame: u64, path: &str, clock: u64) -> Result<MovieSound, String> {
        let Some(entry) = self.vfs.lookup(path) else {
            self.missing.push(path.to_owned());
            return Ok(MovieSound::Silent);
        };
        let file = EntryReader::new(Arc::clone(&self.vfs), entry);
        let from = self.clock_frames(clock)?;
        let track = Track::start(file, self.rate, from, self.waits);
        self.open_movie(frame, path, clock, track, from)
    }

    /// Puts `track`, decoded from sample frame `from` on, on the movie lane at `clock` (us), once it holds
    /// [`MOVIE_LEAD_MS`] from there or its end.
    fn open_movie(
        &mut self,
        frame: u64,
        path: &str,
        clock: u64,
        mut track: Track,
        from: usize,
    ) -> Result<MovieSound, String> {
        let lead = audio::millis_frames(MOVIE_LEAD_MS, self.rate) as usize;
        let passed = self.clock_frames(clock)?.saturating_sub(from);
        // `audio.csv` gives the whole track's length, so a run that waits decodes it all.
        let wanted = if self.waits {
            usize::MAX
        } else {
            passed + lead
        };
        let ready = track
            .hold(wanted)
            .map_err(|error| format!("{path}: {error}"))?;
        let from = from + track.drop_first(passed);
        if !ready {
            return Ok(MovieSound::Opening(track, from));
        }
        if track.held() == 0 {
            return Ok(MovieSound::Silent);
        }
        self.feeder.fade(Channel::Preview, 1.0, 0);
        self.feeder.start(Channel::Preview);
        self.pending
            .retain(|pending| pending.channel != Channel::Preview);
        writeln!(
            self.events,
            "{frame},{},Movie,{path},1,0,{}",
            self.frames,
            track.held()
        )
        .map_err(|error| error.to_string())?;
        Ok(MovieSound::Playing(Some(track)))
    }

    /// The sample frame a movie's `clock` (us) stands at.
    fn clock_frames(&self, clock: u64) -> Result<usize, String> {
        usize::try_from(clock * u64::from(self.rate) / 1_000_000).map_err(|error| error.to_string())
    }

    /// Pushes as much of the movie's track as its ring takes, ending the lane once all of it is in.
    fn feed_movie(&mut self) -> Result<(), String> {
        let Some((path, _, MovieSound::Playing(playing))) = &mut self.movie else {
            return Ok(());
        };
        let Some(track) = playing else {
            return Ok(());
        };
        let room = self.feeder.free(Channel::Preview);
        track
            .hold(room)
            .map_err(|error| format!("{path}: {error}"))?;
        if let Some(format) = track.format {
            let samples = track.first(room);
            self.feeder
                .push(Channel::Preview, format, samples)
                .map_err(|error| error.to_string())?;
            track.drop_first(room);
        }
        self.feeder.play(Channel::Preview);
        if track.ended() {
            self.feeder.end(Channel::Preview);
            *playing = None;
        }
        Ok(())
    }

    /// Hands the mixer a new voice's `volumes`, setting the voice before aside first when a file `starts`.
    fn make_way_for_voice(&mut self, starts: Option<&str>, volumes: Option<audio::Volumes>) {
        let Some(path) = starts else {
            if let Some(volumes) = volumes {
                self.feeder.set_volumes(volumes);
            }
            return;
        };
        if self.feeder.set_voice_aside(path, volumes) {
            self.set_pending_aside(Channel::Voice, Channel::FadingVoice);
        }
    }

    fn apply(&mut self, frame: u64, command: Audio) -> Result<(), String> {
        if command == Audio::PreviewStop {
            self.preview = None;
        }
        if let Some((channel, fade)) = command.stop(self.rate) {
            return self.stop(frame, channel, fade);
        }
        let (looping, rises) = (command.loops(), command.rises());
        if let Audio::Se { cut_ms, .. } = command {
            self.make_way_for_effect(cut_ms);
        }
        let (channel, path, volume, fade) = match command {
            Audio::Volumes(_)
            | Audio::MusicHold { .. }
            | Audio::MusicMark
            | Audio::MusicStop { .. }
            | Audio::SeStop { .. }
            | Audio::VoiceStop { .. }
            | Audio::PreviewStop => return Ok(()),
            Audio::System(sound) => {
                self.feeder
                    .one_shot(sound as usize)
                    .map_err(|error| error.to_string())?;
                return writeln!(
                    self.events,
                    "{frame},{},System,{},,0,0",
                    self.frames,
                    sound.name()
                )
                .map_err(|error| error.to_string());
            }
            // The test's clip comes after the screen sounds' (`audio::system_se::load`).
            Audio::SeTest => {
                return self
                    .feeder
                    .one_shot(SystemSe::ALL.len())
                    .map_err(|error| error.to_string());
            }
            // Its sound is the `WebM`'s own Vorbis track, read out of the file.
            Audio::Preview { path } => {
                let path = format!("data/{path}");
                self.preview = Some(path.clone());
                (Channel::Preview, Some(path), Some(1.0), 0)
            }
            // A new effect plays at full volume after a <sestop> faded the channel to 0.
            Audio::Picture { path } => (Channel::Se, Some(path), Some(1.0), 0),
            Audio::Se {
                src,
                volume,
                rise_ms,
                ..
            } => (
                Channel::Se,
                Some(format!("data/se/{src}.ogg")),
                Some(volume),
                audio::millis_frames(rise_ms, self.rate),
            ),
            // A voice plays at full volume after a key wait's cut faded the channel to 0.
            Audio::Voice { name, volumes } => {
                let path = voice_path(&name);
                self.make_way_for_voice(path.as_deref(), volumes);
                (Channel::Voice, path, Some(1.0), 0)
            }
            Audio::Music {
                src,
                volume,
                fade,
                rise_ms,
                ..
            } => (
                Channel::Bgm,
                src.map(|src| format!("data/bgm/{src}.ogg")),
                volume,
                if rise_ms > 0 {
                    audio::millis_frames(rise_ms, self.rate)
                } else {
                    audio::fade_frames(fade, self.rate)
                },
            ),
        };
        if channel == Channel::Bgm
            && let Some(path) = &path
            && self.feeder.set_music_aside(path)
        {
            self.fading = self.bgm.take().map(Bgm::aside);
        }
        if let Some(volume) = volume {
            if rises {
                self.feeder.rise(channel, volume, fade);
            } else {
                self.feeder.fade(channel, volume, fade);
            }
        }
        let decoded = match &path {
            Some(path) => self.open(channel, path, looping)?,
            None => 0,
        };
        writeln!(
            self.events,
            "{frame},{},{channel:?},{},{},{fade},{decoded}",
            self.frames,
            path.unwrap_or_default(),
            volume.map_or_else(String::new, |volume| volume.to_string()),
        )
        .map_err(|error| error.to_string())
    }

    /// Fades `channel` to silence over `fade` output frames, then ends it.
    fn stop(&mut self, frame: u64, channel: Channel, fade: u32) -> Result<(), String> {
        self.feeder.fade_out(channel, fade);
        if channel == Channel::Bgm && self.feeder.closed(channel) {
            self.bgm = None;
        }
        writeln!(
            self.events,
            "{frame},{},{channel:?},,0,{fade},0",
            self.frames
        )
        .map_err(|error| error.to_string())
    }

    /// Pushes as much of each pending sound as its ring takes, ending the channel once all of it is in.
    fn feed_pending(&mut self) -> Result<(), String> {
        for pending in &mut self.pending {
            feed(&mut self.feeder, pending)?;
        }
        self.pending
            .retain(|pending| pending.pushed < pending.samples.len());
        Ok(())
    }

    /// Starts file `path` on `channel`: the music streams, any other sound is decoded whole. Returns the frames
    /// decoded now.
    fn open(&mut self, channel: Channel, path: &str, looping: bool) -> Result<usize, String> {
        let Some(entry) = self.vfs.lookup(path) else {
            self.missing.push(path.to_owned());
            return Ok(0);
        };
        if channel == Channel::Bgm {
            self.feeder.start(Channel::Bgm);
            self.bgm = Some(Bgm {
                entry,
                track: Streamed::new(Channel::Bgm, u64::from(entry.size), looping, self.rate),
            });
            return Ok(0);
        }
        if channel == Channel::Preview
            && let Some((_, _, MovieSound::Playing(playing))) = &mut self.movie
        {
            *playing = None;
        }
        let file = whole(&self.vfs, entry)?;
        let mut pcm = Vec::new();
        let format =
            codec::decode_vorbis(&file, self.rate, |samples| pcm.extend_from_slice(samples))
                .map_err(|error| format!("{path}: {error}"))?;
        self.feeder.start(channel);
        let decoded = pcm.len() / usize::from(format.channels);
        self.pending.retain(|pending| pending.channel != channel);
        self.pending.push(Pending {
            channel,
            format,
            samples: pcm,
            pushed: 0,
            looping,
        });
        Ok(decoded)
    }

    /// Readies the `<se>` channel for a new effect: when `cut_ms` is set, the playing effect moves to
    /// [`Channel::FadingSe`] to fade out under the new one.
    fn make_way_for_effect(&mut self, cut_ms: u32) {
        let set_aside = cut_ms > 0
            && self
                .feeder
                .set_effect_aside(audio::millis_frames(cut_ms, self.rate));
        if set_aside {
            self.set_pending_aside(Channel::Se, Channel::FadingSe);
        }
    }

    /// Follows the mixer's swap of `current` to `fading`: the sound left on `fading` goes, the one on `current`
    /// moves there.
    fn set_pending_aside(&mut self, current: Channel, fading: Channel) {
        self.pending.retain(|pending| pending.channel != fading);
        for pending in &mut self.pending {
            if pending.channel == current {
                pending.channel = fading;
            }
        }
    }
}

/// Pushes as much of `pending` as its ring takes. All of it in, the channel ends, or a looping sound starts over
/// from its first sample, so the ring holds the seam with no gap.
fn feed(feeder: &mut Feeder, pending: &mut Pending) -> Result<(), String> {
    let width = usize::from(pending.format.channels);
    let room = feeder.free(pending.channel) * width;
    let end = (pending.pushed + room).min(pending.samples.len());
    feeder
        .push(
            pending.channel,
            pending.format,
            &pending.samples[pending.pushed..end],
        )
        .map_err(|error| error.to_string())?;
    pending.pushed = end;
    feeder.play(pending.channel);
    if end < pending.samples.len() {
        return Ok(());
    }
    if pending.looping && !feeder.closed(pending.channel) {
        pending.pushed = 0;
    } else {
        feeder.end(pending.channel);
    }
    Ok(())
}

/// Keeps the track in `slot` a second ahead of the mixer, a [`BGM_CHUNK`] read whenever its decoder runs out of whole
/// pages; the slot empties when the track ends.
fn feed_music(
    rate: u32,
    vfs: &Vfs<Archives>,
    feeder: &mut Feeder,
    slot: &mut Option<Bgm>,
) -> Result<(), String> {
    let Some(bgm) = slot else {
        return Ok(());
    };
    let entry = bgm.entry;
    let fed = bgm.track.feed(feeder, rate as usize, |offset| {
        let len = BGM_CHUNK.min(entry.read_len() - offset);
        let chunk = vfs.read(
            entry,
            offset,
            usize::try_from(len).map_err(|error| error.to_string())?,
        )?;
        Ok(Cow::Owned(chunk))
    })?;
    match fed {
        Fed::Queued => feeder.play(bgm.track.channel),
        Fed::Hollow => {
            println!("BGM at {} holds no samples, ending it", entry.offset);
            *slot = None;
        }
        Fed::Ended => *slot = None,
    }
    Ok(())
}

/// A voice `v_xx1234` lives in `data/voice/xx/`.
fn voice_path(name: &str) -> Option<String> {
    let folder = name.get(2..4)?;
    Some(format!("data/voice/{folder}/{name}.ogg"))
}

fn whole(vfs: &Vfs<Archives>, entry: Entry) -> Result<Vec<u8>, String> {
    let len = usize::try_from(entry.read_len()).map_err(|error| error.to_string())?;
    let mut file = vfs.read(entry, 0, len)?;
    file.truncate(entry.size as usize);
    Ok(file)
}

/// A 44-byte WAV header for 16-bit stereo PCM at [`WAV_RATE`].
fn wav_header(data_bytes: u32) -> [u8; 44] {
    let mut header = [0; 44];
    header[0..4].copy_from_slice(b"RIFF");
    header[4..8].copy_from_slice(&(data_bytes + 36).to_le_bytes());
    header[8..16].copy_from_slice(b"WAVEfmt ");
    header[16..20].copy_from_slice(&16_u32.to_le_bytes());
    header[20..22].copy_from_slice(&1_u16.to_le_bytes());
    header[22..24].copy_from_slice(&2_u16.to_le_bytes());
    header[24..28].copy_from_slice(&WAV_RATE.to_le_bytes());
    header[28..32].copy_from_slice(&(WAV_RATE * 4).to_le_bytes());
    header[32..34].copy_from_slice(&4_u16.to_le_bytes());
    header[34..36].copy_from_slice(&16_u16.to_le_bytes());
    header[36..40].copy_from_slice(b"data");
    header[40..44].copy_from_slice(&data_bytes.to_le_bytes());
    header
}

#[cfg(test)]
mod tests {
    use audio::{Channel, Volumes};

    use super::{Pending, feed};

    /// A looping effect plays its last sample, then its first, with no silent frame between, round after round, and
    /// a `<sestop>` ends it.
    #[test]
    fn a_looping_effect_crosses_its_seam_with_no_gap() {
        let rate = 44_100;
        let (mut feeder, mut mixer) = audio::mixer(rate, Vec::new(), Volumes::FULL);
        let mut effect = Pending {
            channel: Channel::Se,
            format: codec::Pcm { rate, channels: 1 },
            samples: vec![1_000, 2_000, 3_000],
            pushed: 0,
            looping: true,
        };
        feeder.start(Channel::Se);
        for _ in 0..4 {
            feed(&mut feeder, &mut effect).unwrap();
        }
        let mut grain = vec![0_i16; 24];
        mixer.mix(&mut grain);
        let heard: Vec<i16> = grain.into_iter().step_by(2).collect();
        assert_eq!(heard, [1_000, 2_000, 3_000].repeat(4));
        assert_eq!(feeder.underruns(), 0);

        feeder.fade_out(Channel::Se, 0);
        feed(&mut feeder, &mut effect).unwrap();
        assert!(feeder.closed(Channel::Se));
        assert_eq!(effect.pushed, effect.samples.len(), "the loop is over");
    }
}

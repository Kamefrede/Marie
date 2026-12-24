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
/// A sound file is read in chunks of this size, a new one whenever its decoder runs out of whole pages.
const CHUNK: u64 = 64 * 1024;

/// A music, effect or voice file decoded as its channel plays, so its start costs a second of it at most.
struct Playing {
    path: String,
    entry: Entry,
    track: Streamed,
}

/// The sound of a movie: the one shown, or Config's preview.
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
    /// Whether a movie's start waits for its whole track, so a run gives the same sound every time, and `audio.csv`
    /// gives each sound's length, which takes a decode of the whole file. The window does neither: its movie's sound
    /// comes in at the movie's clock once decoded.
    pub waits: bool,
    /// The mix rate, which every file is resampled to.
    rate: u32,
    vfs: Arc<Vfs<Archives>>,
    feeder: Feeder,
    mixer: Mixer,
    /// What plays, at most one a channel. One set aside decodes on until its fade-out ends.
    playing: Vec<Playing>,
    /// The length in ms of the voice last started, by its file: 0 when that does not tell.
    voice_ms: u64,
    wav: W,
    events: W,
    frames: u64,
    grain: Vec<i16>,
    missing: Vec<String>,
    /// The movie last shown: its file, its clock then, and its own track on the movie lane.
    movie: Option<(String, u64, MovieSound)>,
    /// Config's preview, by its file, and its track on the movie lane: its movie's track is the preview's sound already.
    preview: Option<(String, MovieSound)>,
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
            playing: Vec::new(),
            voice_ms: 0,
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
        self.open_preview(frame)?;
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
        let mut playing = Vec::with_capacity(self.playing.len());
        for mut sound in self.playing.drain(..) {
            if feed(self.rate, &*self.vfs, &mut self.feeder, &mut sound)? {
                playing.push(sound);
            }
        }
        self.playing = playing;
        if let Some((path, _, sound)) = &mut self.movie {
            feed_movie(&mut self.feeder, path, sound)?;
        }
        if let Some((path, sound)) = &mut self.preview {
            feed_movie(&mut self.feeder, path, sound)?;
        }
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
            voice_clock: Some(engine::VoiceClock {
                played_ms: audio::frames_millis(
                    self.feeder.played(Channel::Voice) as u64,
                    self.rate,
                ),
                length_ms: self.voice_ms,
            }),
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
        let shown = shown.filter(|(path, _)| {
            self.preview
                .as_ref()
                .is_none_or(|(preview, _)| preview != path)
        });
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
                    self.open_movie(frame, "Movie", &path, clock, (track, from))?
                }
                sound => sound,
            };
            self.movie = Some((path, clock, sound));
            return Ok(());
        }
        if was_playing {
            self.stop(frame, Channel::Preview, 0)?;
        }
        let sound = self.start_movie(frame, "Movie", &path, clock)?;
        self.movie = Some((path, clock, sound));
        Ok(())
    }

    /// Starts Config's preview `path` (below `data/`): its sound is the `WebM`'s own Vorbis track, on the movie lane.
    fn start_preview(&mut self, frame: u64, path: &str) -> Result<(), String> {
        let path = format!("data/{path}");
        // The preview's picture shows from this frame on: left as the movie shown, its end next frame would stop the lane.
        self.movie = None;
        let sound = self.start_movie(frame, "Preview", &path, 0)?;
        self.preview = Some((path, sound));
        Ok(())
    }

    /// Starts the preview's sound from its first sample once its thread has it ready.
    fn open_preview(&mut self, frame: u64) -> Result<(), String> {
        let Some((path, sound)) = self.preview.take() else {
            return Ok(());
        };
        let sound = match sound {
            MovieSound::Opening(track, from) => {
                self.open_movie(frame, "Preview", &path, 0, (track, from))?
            }
            sound => sound,
        };
        self.preview = Some((path, sound));
        Ok(())
    }

    /// Starts decoding movie `path`'s Vorbis track from `clock` (us), played once: a looping movie's second round is
    /// silent. A movie with no sound track sounds nothing. `label` names its line in `audio.csv`.
    fn start_movie(
        &mut self,
        frame: u64,
        label: &str,
        path: &str,
        clock: u64,
    ) -> Result<MovieSound, String> {
        let Some(entry) = self.vfs.lookup(path) else {
            self.missing.push(path.to_owned());
            return Ok(MovieSound::Silent);
        };
        let file = EntryReader::new(Arc::clone(&self.vfs), entry);
        let from = self.clock_frames(clock)?;
        let track = Track::start(file, self.rate, from, self.waits);
        self.open_movie(frame, label, path, clock, (track, from))
    }

    /// Puts `track`, decoded from sample frame `from` on, on the movie lane at `clock` (us), once it holds
    /// [`MOVIE_LEAD_MS`] from there or its end.
    fn open_movie(
        &mut self,
        frame: u64,
        label: &str,
        path: &str,
        clock: u64,
        (mut track, from): (Track, usize),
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
        writeln!(
            self.events,
            "{frame},{},{label},{path},1,0,{}",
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

    /// Hands the mixer a new voice's `volumes`, setting the voice before aside first when a file `starts`.
    fn make_way_for_voice(&mut self, starts: Option<&str>, volumes: Option<audio::Volumes>) {
        let Some(path) = starts else {
            if let Some(volumes) = volumes {
                self.feeder.set_volumes(volumes);
            }
            return;
        };
        if self.feeder.set_voice_aside(path, volumes) {
            self.set_playing_aside(Channel::Voice, Channel::FadingVoice);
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
            Audio::Preview { path } => return self.start_preview(frame, &path),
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
            self.set_playing_aside(Channel::Bgm, Channel::FadingBgm);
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
            self.playing
                .retain(|sound| sound.track.channel != Channel::Bgm);
        }
        writeln!(
            self.events,
            "{frame},{},{channel:?},,0,{fade},0",
            self.frames
        )
        .map_err(|error| error.to_string())
    }

    /// Starts file `path` on `channel`. Returns its length in frames for `audio.csv`: 0 for the music, and where no one
    /// reads it.
    fn open(&mut self, channel: Channel, path: &str, looping: bool) -> Result<usize, String> {
        let Some(entry) = self.vfs.lookup(path) else {
            self.missing.push(path.to_owned());
            return Ok(0);
        };
        let length = if self.waits && channel != Channel::Bgm {
            let file = whole(&self.vfs, entry)?;
            let mut samples = 0;
            let format = codec::decode_vorbis(&file, self.rate, |packet| samples += packet.len())
                .map_err(|error| format!("{path}: {error}"))?;
            samples / usize::from(format.channels)
        } else {
            0
        };
        if channel == Channel::Voice {
            let file = whole(&self.vfs, entry)?;
            self.voice_ms = codec::vorbis_ms(&file, &file).unwrap_or(0);
        }
        self.feeder.start(channel);
        self.playing.retain(|sound| sound.track.channel != channel);
        self.playing.push(Playing {
            path: path.to_owned(),
            entry,
            track: Streamed::new(channel, u64::from(entry.size), looping, self.rate),
        });
        Ok(length)
    }

    /// Readies the `<se>` channel for a new effect: when `cut_ms` is set, the playing effect moves to
    /// [`Channel::FadingSe`] to fade out under the new one.
    fn make_way_for_effect(&mut self, cut_ms: u32) {
        let set_aside = cut_ms > 0
            && self
                .feeder
                .set_effect_aside(audio::millis_frames(cut_ms, self.rate));
        if set_aside {
            self.set_playing_aside(Channel::Se, Channel::FadingSe);
        }
    }

    /// Follows the mixer's swap of `current` to `fading`: the sound left on `fading` goes, the one on `current`
    /// moves there.
    fn set_playing_aside(&mut self, current: Channel, fading: Channel) {
        self.playing.retain(|sound| sound.track.channel != fading);
        for sound in &mut self.playing {
            if sound.track.channel == current {
                sound.track.channel = fading;
            }
        }
    }
}

/// Pushes as much of a movie's `sound` as its ring takes, ending the lane once all of it is in.
fn feed_movie(feeder: &mut Feeder, path: &str, sound: &mut MovieSound) -> Result<(), String> {
    let MovieSound::Playing(playing) = sound else {
        return Ok(());
    };
    let Some(track) = playing else {
        return Ok(());
    };
    let room = feeder.free(Channel::Preview);
    track
        .hold(room)
        .map_err(|error| format!("{path}: {error}"))?;
    if let Some(format) = track.format {
        feeder
            .push(Channel::Preview, format, track.first(room))
            .map_err(|error| error.to_string())?;
        track.drop_first(room);
    }
    feeder.play(Channel::Preview);
    if track.ended() {
        feeder.end(Channel::Preview);
        *playing = None;
    }
    Ok(())
}

/// Keeps `sound` a second ahead of the mixer, a [`CHUNK`] read whenever its decoder runs out of whole pages. Returns
/// whether it goes on: false once its last sample is in.
fn feed(
    rate: u32,
    files: &impl res::Source,
    feeder: &mut Feeder,
    sound: &mut Playing,
) -> Result<bool, String> {
    let entry = sound.entry;
    let fed = sound
        .track
        .feed(feeder, rate as usize, |offset| {
            let len = CHUNK.min(entry.read_len() - offset);
            let len = usize::try_from(len).map_err(|error| error.to_string())?;
            Ok(Cow::Owned(files.read(entry, offset, len)?))
        })
        .map_err(|error| format!("{}: {error}", sound.path))?;
    match fed {
        Fed::Queued => feeder.play(sound.track.channel),
        Fed::Hollow => println!("{} holds no samples, ending it", sound.path),
        Fed::Full | Fed::Ended => {}
    }
    Ok(matches!(fed, Fed::Queued | Fed::Full))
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
    use std::path::Path;
    use std::process::Command;

    use audio::{Channel, Streamed, Volumes};
    use format::libp::Entry;

    use super::{Playing, feed};

    const RATE: u32 = 48_000;

    struct Memory(Vec<u8>);

    impl res::Source for Memory {
        fn read(&self, _: Entry, start: u64, len: usize) -> Result<Vec<u8>, String> {
            let start = usize::try_from(start).map_err(|error| error.to_string())?;
            let mut bytes = self.0[start..self.0.len().min(start + len)].to_vec();
            bytes.resize(len, 0);
            Ok(bytes)
        }
    }

    fn ogg(name: &str, seconds: &str) -> Vec<u8> {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/test-scratch/sound");
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join(name);
        let made = Command::new("ffmpeg")
            .args(["-v", "error", "-y", "-f", "lavfi", "-i"])
            .arg("sine=frequency=440:sample_rate=44100")
            .args(["-t", seconds, "-c:a", "libvorbis"])
            .arg(&file)
            .status()
            .expect("ffmpeg runs");
        assert!(made.success());
        std::fs::read(file).unwrap()
    }

    /// The frame that starts a long voice decodes a second of it and at most one packet more, and the voice still plays
    /// to its last sample with no gap.
    #[test]
    fn a_long_voices_start_decodes_a_second_of_it() {
        let file = ogg("voice.ogg", "30");
        let mut whole = Vec::new();
        codec::decode_vorbis(&file, RATE, |packet| whole.extend_from_slice(packet)).unwrap();
        let size = u32::try_from(file.len()).unwrap();
        let mut voice = Playing {
            path: "voice.ogg".to_owned(),
            entry: Entry {
                archive: 0,
                offset: 0,
                size,
            },
            track: Streamed::new(Channel::Voice, u64::from(size), false, RATE),
        };
        let files = Memory(file);
        let (mut feeder, mut mixer) = audio::mixer(RATE, Vec::new(), Volumes::FULL);
        feeder.start(Channel::Voice);

        assert!(feed(RATE, &files, &mut feeder, &mut voice).unwrap());
        // A resampled packet is 9% longer than the file's.
        let most = RATE as usize + codec::MAX_PACKET_FRAMES * 48_000 / 44_100 + 1;
        let started = feeder.queued(Channel::Voice);
        assert!(
            started <= most,
            "{started} frames in the voice's first frame"
        );

        let mut heard = Vec::new();
        let mut grain = vec![0_i16; RATE as usize / 30 * 2];
        while feeder.sounds(Channel::Voice) {
            mixer.mix(&mut grain);
            heard.extend(grain.iter().step_by(2).copied());
            if !feeder.closed(Channel::Voice) {
                feed(RATE, &files, &mut feeder, &mut voice).unwrap();
            }
        }
        heard.truncate(whole.len());
        assert!(whole == heard, "the voice's samples differ");
        assert_eq!(feeder.underruns(), 0);
    }
}

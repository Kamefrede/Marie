//! A movie's own Vorbis track, decoded on a thread of its own: the movie's file keeps its sound between the pictures,
//! where [`audio::Streamed`]'s Ogg pages do not exist, and a movie shown again mid-way starts far into it.

use std::ops::ControlFlow;
use std::sync::mpsc::{Receiver, TryRecvError, sync_channel};
use std::thread;

use codec::{MediaSource, Pcm};

/// Decoded packets the thread keeps ready, about 1.4 s of 1,024-frame ones. Then it waits for the mixer.
const READY: usize = 64;

/// One packet's samples and their format, or why the decode failed.
type Packet = Result<(Pcm, Vec<i16>), String>;

pub struct Track {
    packets: Receiver<Packet>,
    /// Whether a take waits for the thread, so the same frame gets the same samples on every run.
    waits: bool,
    ended: bool,
    /// The first packet's format.
    pub format: Option<Pcm>,
    /// Samples taken from the thread, interleaved.
    samples: Vec<i16>,
    /// The sample frames of [`Self::samples`] dropped already.
    passed: usize,
}

impl Track {
    /// The track of the `WebM` in `file` from sample frame `from`, at `rate`. A movie with no sound gives no sample.
    pub fn start(file: impl MediaSource + 'static, rate: u32, from: usize, waits: bool) -> Self {
        let (ready, packets) = sync_channel(READY);
        thread::spawn(move || {
            let mut skip = from;
            let decoded = codec::decode_webm_sound(file, rate, |format, samples| {
                let width = usize::from(format.channels);
                let skipped = skip.min(samples.len() / width);
                skip -= skipped;
                let heard = &samples[skipped * width..];
                if heard.is_empty() || ready.send(Ok((format, heard.to_vec()))).is_ok() {
                    ControlFlow::Continue(())
                } else {
                    ControlFlow::Break(())
                }
            });
            match decoded {
                Ok(_) | Err(codec::Error::Unsupported(_)) => {}
                // A track no longer listened to has nobody to tell.
                Err(error) => drop(ready.send(Err(error.to_string()))),
            }
        });
        Self {
            packets,
            waits,
            ended: false,
            format: None,
            samples: Vec::new(),
            passed: 0,
        }
    }

    /// Takes packets until `frames` sample frames are held or the track ends, or, without [`Self::waits`], the thread
    /// has none ready. Returns whether the first two came.
    pub fn hold(&mut self, frames: usize) -> Result<bool, String> {
        while !self.ended && self.held() < frames {
            let packet = if self.waits {
                self.packets.recv().map_err(|_| TryRecvError::Disconnected)
            } else {
                self.packets.try_recv()
            };
            match packet {
                Ok(packet) => {
                    let (format, samples) = packet?;
                    self.format = Some(format);
                    self.samples
                        .drain(..self.passed * usize::from(format.channels));
                    self.passed = 0;
                    self.samples.extend_from_slice(&samples);
                }
                Err(TryRecvError::Empty) => return Ok(false),
                Err(TryRecvError::Disconnected) => self.ended = true,
            }
        }
        Ok(true)
    }

    /// Whether the last sample is taken from here.
    pub fn ended(&self) -> bool {
        self.ended && self.held() == 0
    }

    /// The sample frames held.
    pub fn held(&self) -> usize {
        self.samples.len() / self.width() - self.passed
    }

    /// The first `frames` sample frames held, or all of them.
    pub fn first(&self, frames: usize) -> &[i16] {
        let end = self.passed + frames.min(self.held());
        &self.samples[self.passed * self.width()..end * self.width()]
    }

    /// Drops the first `frames` sample frames held, or all of them. Returns how many went.
    pub fn drop_first(&mut self, frames: usize) -> usize {
        let dropped = frames.min(self.held());
        self.passed += dropped;
        dropped
    }

    fn width(&self) -> usize {
        self.format.map_or(1, |format| usize::from(format.channels))
    }
}

#[cfg(test)]
mod tests {
    use std::io::{self, Cursor, Read, Seek, SeekFrom};
    use std::path::Path;
    use std::process::Command;
    use std::sync::{Arc, Mutex};

    use codec::MediaSource;

    use super::{READY, Track};

    const RATE: u32 = 48_000;
    /// Vorbis's largest packet at 44.1 kHz, resampled to [`RATE`].
    const PACKET: usize = codec::MAX_PACKET_FRAMES * 48_000 / 44_100 + 1;

    /// A 20 s sine at 44.1 kHz beside a picture, as the game's movies carry both.
    fn movie(name: &str) -> Vec<u8> {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/test-scratch/track");
        std::fs::create_dir_all(&dir).unwrap();
        let webm = dir.join(name);
        let made = Command::new("ffmpeg")
            .args(["-v", "error", "-y", "-f", "lavfi", "-i"])
            .arg("testsrc=size=64x48:rate=30")
            .args(["-f", "lavfi", "-i", "sine=frequency=440:sample_rate=44100"])
            .args([
                "-t",
                "20",
                "-ac",
                "2",
                "-c:v",
                "libvpx",
                "-c:a",
                "libvorbis",
            ])
            .arg(&webm)
            .status()
            .expect("ffmpeg runs");
        assert!(made.success());
        std::fs::read(webm).unwrap()
    }

    fn whole(file: &[u8]) -> Vec<i16> {
        let mut samples = Vec::new();
        codec::decode_vorbis(file, RATE, |packet| samples.extend_from_slice(packet)).unwrap();
        samples
    }

    /// A file no read of which returns while its gate is shut.
    struct Gated(Cursor<Vec<u8>>, Arc<Mutex<()>>);

    impl Read for Gated {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            let _open = self.1.lock().unwrap();
            self.0.read(buf)
        }
    }

    impl Seek for Gated {
        fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
            self.0.seek(to)
        }
    }

    impl MediaSource for Gated {
        fn is_seekable(&self) -> bool {
            true
        }

        fn byte_len(&self) -> Option<u64> {
            Some(self.0.get_ref().len() as u64)
        }
    }

    /// The frame that starts a movie in the window decodes none of its track and does not wait for it, and each frame
    /// after takes at most what it asked for and one packet. All the takes together are the whole track from the clock.
    #[test]
    fn a_movies_start_waits_for_no_sample_and_a_frame_takes_only_its_share() {
        let file = movie("share.webm");
        let expected = whole(&file);
        let gate = Arc::new(Mutex::new(()));
        let shut = gate.lock().unwrap();
        let from = 12_345;
        let mut track = Track::start(
            Gated(Cursor::new(file), Arc::clone(&gate)),
            RATE,
            from,
            false,
        );
        assert!(!track.hold(1).unwrap(), "nothing is decoded yet");
        assert_eq!(track.held(), 0);
        drop(shut);

        let share = RATE as usize / 30;
        let mut heard = Vec::new();
        while !track.ended() {
            let ready = track.hold(share).unwrap();
            assert!(track.held() < share + PACKET, "{} held", track.held());
            if ready {
                heard.extend_from_slice(track.first(share));
                track.drop_first(share);
            } else {
                std::thread::yield_now();
            }
        }
        assert!(expected[from * 2..] == heard, "the samples differ");
    }

    /// A run that waits holds the whole track in the frame that starts it.
    #[test]
    fn a_waiting_run_holds_the_whole_track_at_once() {
        let file = movie("waiting.webm");
        let expected = whole(&file);
        assert!(expected.len() / 2 > READY * PACKET, "longer than the queue");
        let mut track = Track::start(Cursor::new(file), RATE, 0, true);
        assert!(track.hold(usize::MAX).unwrap());
        assert!(expected == track.first(usize::MAX), "the samples differ");
    }

    /// A movie shown past the end of its sound sounds nothing.
    #[test]
    fn a_track_with_nothing_to_sound_ends_empty() {
        let file = movie("past.webm");
        let mut track = Track::start(Cursor::new(file), RATE, 21 * RATE as usize, true);
        assert!(track.hold(1).unwrap());
        assert!(track.ended());
    }
}

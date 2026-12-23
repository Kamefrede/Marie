//! Output files written on their own thread, so the frame thread never waits on the memory card. On hardware, the
//! frames that flushed `trace.jsonl`'s 8 KiB buffer took a median 8.5 ms and up to 92.8 ms, every one of the 7 frames
//! over 33.3 ms among them; frames with trace events and no flush took at most 1.9 ms (step-profile).

use std::io::{self, Write};
use std::mem;
use std::sync::mpsc::{self, Sender};
use std::thread::{self, JoinHandle};

/// Bytes a file gathers before they go to the thread.
const CHUNK: usize = 8 * 1024;

enum Message {
    Open(Box<dyn Write + Send>),
    Write(usize, Vec<u8>),
    Close,
}

/// The thread that writes every [`Spooled`] file.
pub struct Spool {
    sender: Sender<Message>,
    files: usize,
    thread: JoinHandle<io::Result<()>>,
}

impl Spool {
    /// Starts the thread, which runs `place` first.
    pub fn start(place: impl FnOnce() + Send + 'static) -> Self {
        let (sender, received) = mpsc::channel();
        let thread = thread::spawn(move || {
            place();
            let mut files: Vec<Box<dyn Write + Send>> = Vec::new();
            let mut result = Ok(());
            while let Ok(message) = received.recv() {
                match message {
                    Message::Open(file) => files.push(file),
                    Message::Write(id, bytes) => {
                        if result.is_ok() {
                            result = files[id].write_all(&bytes);
                        }
                    }
                    Message::Close => break,
                }
            }
            result
        });
        Self {
            sender,
            files: 0,
            thread,
        }
    }

    /// A file the thread writes to `out`.
    pub fn file(&mut self, out: impl Write + Send + 'static) -> Spooled {
        drop(self.sender.send(Message::Open(Box::new(out))));
        let id = self.files;
        self.files += 1;
        Spooled {
            id,
            buffer: Vec::new(),
            sender: Some(self.sender.clone()),
        }
    }

    /// Waits until the thread has written everything flushed or dropped before this call.
    ///
    /// # Errors
    /// The first write that failed.
    pub fn finish(self) -> io::Result<()> {
        drop(self.sender.send(Message::Close));
        self.thread
            .join()
            .unwrap_or_else(|_| Err(io::Error::other("the spool thread panicked")))
    }
}

/// A file written through a [`Spool`]: writes gather here, and a flush, a full chunk or the drop hands them to the
/// thread without waiting for the card.
pub struct Spooled {
    id: usize,
    buffer: Vec<u8>,
    /// `None` for a log a player's run keeps: its writes go nowhere.
    sender: Option<Sender<Message>>,
}

impl Spooled {
    /// A log that drops every write, for a run with no spool.
    pub const fn discard() -> Self {
        Self {
            id: 0,
            buffer: Vec::new(),
            sender: None,
        }
    }
}

impl Write for Spooled {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        if self.sender.is_none() {
            return Ok(bytes.len());
        }
        self.buffer.extend_from_slice(bytes);
        if self.buffer.len() >= CHUNK {
            self.flush()?;
        }
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        if self.buffer.is_empty() {
            return Ok(());
        }
        let Some(sender) = &self.sender else {
            return Ok(());
        };
        let bytes = mem::take(&mut self.buffer);
        sender
            .send(Message::Write(self.id, bytes))
            .map_err(|_| io::Error::other("the spool thread has stopped"))
    }
}

impl Drop for Spooled {
    fn drop(&mut self) {
        drop(self.flush());
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};
    use std::time::{Duration, Instant};

    use super::*;

    /// A card that takes `delay` per write.
    #[derive(Clone)]
    struct SlowCard {
        written: Arc<Mutex<Vec<u8>>>,
        delay: Duration,
    }

    impl Write for SlowCard {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            thread::sleep(self.delay);
            self.written
                .lock()
                .map_err(|_| io::Error::other("poisoned"))?
                .extend_from_slice(bytes);
            Ok(bytes.len())
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    fn card(delay: Duration) -> SlowCard {
        SlowCard {
            written: Arc::new(Mutex::new(Vec::new())),
            delay,
        }
    }

    #[test]
    fn a_discarded_log_takes_every_write_and_keeps_nothing() {
        let mut log = Spooled::discard();
        for _ in 0..3 {
            log.write_all(&[b'x'; CHUNK]).unwrap();
        }
        log.flush().unwrap();
        assert_eq!(log.buffer, Vec::<u8>::new());
    }

    #[test]
    fn a_frame_that_fills_a_chunk_does_not_wait_for_a_slow_card() {
        let slow = card(Duration::from_millis(200));
        let mut spool = Spool::start(|| {});
        let mut trace = spool.file(slow.clone());
        let row = [b'x'; 100];
        let rows = 3 * CHUNK / row.len();
        let started = Instant::now();
        for _ in 0..rows {
            trace.write_all(&row).unwrap();
        }
        trace.flush().unwrap();
        let frame = started.elapsed();
        assert!(
            frame < Duration::from_millis(100),
            "the frame waited {frame:?}"
        );
        drop(trace);
        spool.finish().unwrap();
        assert_eq!(slow.written.lock().unwrap().len(), rows * row.len());
    }

    #[test]
    fn each_file_keeps_its_order_and_dropped_files_are_written_by_finish() {
        let frames = card(Duration::ZERO);
        let trace = card(Duration::from_millis(1));
        let mut spool = Spool::start(|| {});
        let mut frames_csv = spool.file(frames.clone());
        let mut trace_jsonl = spool.file(trace.clone());
        let mut expected = (Vec::new(), Vec::new());
        for frame in 0..3000 {
            let row = format!("{frame},1,2\n");
            let event = format!("{{\"f\":{frame}}}\n");
            frames_csv.write_all(row.as_bytes()).unwrap();
            trace_jsonl.write_all(event.as_bytes()).unwrap();
            expected.0.extend_from_slice(row.as_bytes());
            expected.1.extend_from_slice(event.as_bytes());
        }
        drop((frames_csv, trace_jsonl));
        spool.finish().unwrap();
        assert_eq!(*frames.written.lock().unwrap(), expected.0);
        assert_eq!(*trace.written.lock().unwrap(), expected.1);
    }
}

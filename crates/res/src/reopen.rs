//! Archives that outlive their handles: a standby may kill every open one, so a read that fails opens its file again by
//! its path and goes on from there, once.

use std::fmt::Display;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

/// The system's files. Dropping a handle closes it.
pub trait FileSystem: Sync {
    type Handle: Send + Sync;
    type Error: Display;

    /// Opens the file at `path` read-only.
    ///
    /// # Errors
    /// What the system says.
    fn open(&self, path: &str) -> Result<Self::Handle, Self::Error>;

    /// Reads into `buf` from offset `at` and returns the bytes read, 0 at the file's end.
    ///
    /// # Errors
    /// What the system says.
    fn read(&self, handle: &Self::Handle, at: u64, buf: &mut [u8]) -> Result<usize, Self::Error>;

    /// How many times the device has come back from a standby.
    fn wakes(&self) -> u32;
}

struct Opened<H> {
    handle: Arc<H>,
    /// [`FileSystem::wakes`] when it was opened.
    wakes: u32,
}

struct Archive<H> {
    path: String,
    /// Held to open the file, never through a read: threads read through their own `Arc`, so a handle one of them
    /// replaces closes only once the last read on it returns.
    opened: Mutex<Opened<H>>,
}

/// The open archives, in mount order.
pub struct Reopening<F: FileSystem> {
    files: F,
    archives: Vec<Archive<F::Handle>>,
}

impl<F: FileSystem> Reopening<F> {
    /// Opens every path.
    ///
    /// # Errors
    /// The first path that does not open.
    pub fn open(files: F, paths: &[String]) -> Result<Self, F::Error> {
        let archives = paths
            .iter()
            .map(|path| {
                let wakes = files.wakes();
                let handle = Arc::new(files.open(path)?);
                Ok(Archive {
                    path: path.clone(),
                    opened: Mutex::new(Opened { handle, wakes }),
                })
            })
            .collect::<Result<_, F::Error>>()?;
        Ok(Self { files, archives })
    }

    /// The archive's handle, a new one after a standby. One that does not open leaves the old one: the read tells.
    fn handle(&self, archive: &Archive<F::Handle>) -> Arc<F::Handle> {
        let mut opened = lock(archive);
        if opened.wakes != self.files.wakes() {
            drop(self.renew(archive, &mut opened));
        }
        Arc::clone(&opened.handle)
    }

    /// A handle in place of `failed`: the one another thread has opened since, or a new one.
    fn replace(
        &self,
        archive: &Archive<F::Handle>,
        failed: &Arc<F::Handle>,
    ) -> Result<Arc<F::Handle>, F::Error> {
        let mut opened = lock(archive);
        if Arc::ptr_eq(&opened.handle, failed) {
            self.renew(archive, &mut opened)?;
        }
        Ok(Arc::clone(&opened.handle))
    }

    fn renew(
        &self,
        archive: &Archive<F::Handle>,
        opened: &mut Opened<F::Handle>,
    ) -> Result<(), F::Error> {
        let wakes = self.files.wakes();
        let handle = Arc::new(self.files.open(&archive.path)?);
        *opened = Opened { handle, wakes };
        Ok(())
    }
}

fn lock<H>(archive: &Archive<H>) -> MutexGuard<'_, Opened<H>> {
    archive
        .opened
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
}

impl<F: FileSystem> crate::Storage for Reopening<F> {
    fn read_at(&self, archive: u8, offset: u64, buf: &mut [u8]) -> Result<(), String> {
        let file = self
            .archives
            .get(usize::from(archive))
            .ok_or_else(|| format!("archive {archive} is not open"))?;
        let mut handle = self.handle(file);
        let mut reopened = false;
        let mut done = 0;
        while done < buf.len() {
            let at = offset + done as u64;
            let error = match self.files.read(&handle, at, &mut buf[done..]) {
                Ok(0) => format!("archive {archive} ends before {at}"),
                Ok(read) => {
                    done += read;
                    continue;
                }
                Err(error) => format!("archive {archive} at {at}: {error}"),
            };
            if reopened {
                return Err(error);
            }
            reopened = true;
            handle = self
                .replace(file, &handle)
                .map_err(|again| format!("{error}, and opening it again: {again}"))?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use super::{FileSystem, Reopening};
    use crate::Storage as _;

    /// One 100-byte file read 10 bytes at a time. Handles are numbered from 1 as they open.
    #[derive(Default)]
    struct Fake {
        opens: u32,
        /// Handles up to this one fail each read.
        dead: u32,
        /// The reads left before every handle opened so far dies.
        dies_after: Option<u32>,
        gone: bool,
        wakes: u32,
        /// The handle of each read.
        reads: Vec<u32>,
    }

    impl FileSystem for &Mutex<Fake> {
        type Handle = u32;
        type Error = &'static str;

        fn open(&self, _path: &str) -> Result<u32, &'static str> {
            let mut fake = self.lock().unwrap();
            if fake.gone {
                return Err("no file");
            }
            fake.opens += 1;
            Ok(fake.opens)
        }

        fn read(&self, handle: &u32, at: u64, buf: &mut [u8]) -> Result<usize, &'static str> {
            let mut fake = self.lock().unwrap();
            fake.reads.push(*handle);
            if fake.dies_after == Some(0) {
                fake.dies_after = None;
                fake.dead = fake.opens;
            }
            fake.dies_after = fake.dies_after.map(|reads| reads - 1);
            let dead = *handle <= fake.dead;
            drop(fake);
            if dead {
                return Err("bad handle");
            }
            let len = buf.len().min(10).min(100 - usize::try_from(at).unwrap());
            for (at, byte) in (at..).zip(&mut buf[..len]) {
                *byte = u8::try_from(at).unwrap();
            }
            Ok(len)
        }

        fn wakes(&self) -> u32 {
            self.lock().unwrap().wakes
        }
    }

    fn archives(fake: &Mutex<Fake>) -> Reopening<&Mutex<Fake>> {
        Reopening::open(fake, &["game.dat".to_owned()]).unwrap()
    }

    #[test]
    fn a_handle_that_dies_in_a_read_is_opened_again_and_the_read_goes_on() {
        let fake = Mutex::new(Fake {
            dies_after: Some(2),
            ..Fake::default()
        });
        let archives = archives(&fake);
        let mut buf = [0; 40];
        assert_eq!(archives.read_at(0, 5, &mut buf), Ok(()));
        assert!(buf.iter().copied().eq(5..45));
        assert_eq!(archives.read_at(0, 0, &mut buf[..10]), Ok(()));
        assert_eq!(fake.lock().unwrap().reads, [1, 1, 1, 2, 2, 2]);
    }

    #[test]
    fn a_file_that_fails_twice_is_the_error_and_the_next_read_tries_again() {
        let fake = Mutex::new(Fake::default());
        let archives = archives(&fake);
        fake.lock().unwrap().dead = 2;
        let mut buf = [0; 40];
        assert_eq!(
            archives.read_at(0, 0, &mut buf),
            Err("archive 0 at 0: bad handle".to_owned())
        );
        assert_eq!(fake.lock().unwrap().reads, [1, 2]);
        assert_eq!(archives.read_at(0, 0, &mut buf), Ok(()));
    }

    #[test]
    fn a_file_that_does_not_open_again_is_the_error() {
        let fake = Mutex::new(Fake::default());
        let archives = archives(&fake);
        fake.lock().unwrap().dead = 1;
        fake.lock().unwrap().gone = true;
        assert_eq!(
            archives.read_at(0, 0, &mut [0; 10]),
            Err("archive 0 at 0: bad handle, and opening it again: no file".to_owned())
        );
    }

    #[test]
    fn a_wake_renews_the_handle_before_the_first_read_alone() {
        let fake = Mutex::new(Fake::default());
        let archives = archives(&fake);
        fake.lock().unwrap().wakes = 1;
        fake.lock().unwrap().dead = 1;
        for _ in 0..2 {
            assert_eq!(archives.read_at(0, 0, &mut [0; 10]), Ok(()));
        }
        assert_eq!(fake.lock().unwrap().reads, [2, 2]);
    }

    #[test]
    fn a_read_past_the_end_is_an_error() {
        let fake = Mutex::new(Fake::default());
        assert_eq!(
            archives(&fake).read_at(0, 95, &mut [0; 10]),
            Err("archive 0 ends before 100".to_owned())
        );
    }
}

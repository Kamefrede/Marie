//! The whole install as one run: what a player's converter and `tools vita-install` both call, so both write the same
//! folder.

use std::fs;
use std::path::Path;

use res::{Storage, Vfs};

use crate::game::Layout;
use crate::movie::{self, Encoder};
use crate::packs::{Alone, Packs, Plan};
use crate::{Job, Progress, Summary};

/// The parts of a run, in order, for the caller to name.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    /// `game.dat`.
    Game,
    Pictures,
    Movies,
    /// The manifest, which reads every file written.
    Manifest,
}

/// The bytes a run will still write, estimated.
#[derive(Debug, Clone, Copy)]
pub struct Left {
    pub game: u64,
    pub pictures: u64,
    pub movies: u64,
}

impl Left {
    #[must_use]
    pub const fn total(self) -> u64 {
        self.game + self.pictures + self.movies
    }
}

/// What [`Install::write`] did.
pub struct Written {
    /// Whether anything was missing; when not, every file was already whole.
    pub is_new: bool,
    /// Whether `game.dat` was written, not kept as whole.
    pub game: bool,
    pub pictures: Summary,
    /// The movies' summary lines.
    pub movies: String,
    /// The bytes the folder holds, which the memory card needs free.
    pub card_bytes: u64,
}

/// The player's archives opened, and everything to make of them.
pub struct Install<S> {
    pub vfs: Vfs<S>,
    pub game: Layout,
    pub pictures: Vec<Job>,
    pub movies: Vec<String>,
    packs: Plan,
}

/// Opens the archives as [`crate::mount`] does and makes the list of what to convert, over `threads` threads.
///
/// `pictures` lists the only DZIs and movies to take, by archive path; empty takes every `stride`-th DZI and every movie
/// the game plays. `game.dat` always holds the spliced script and the voices' pauses.
///
/// # Errors
/// When an archive is missing or not the one its place needs, or a file in one cannot be read.
pub fn open(
    steam_dir: &Path,
    data4: &Path,
    stride: usize,
    pictures: &[String],
    threads: usize,
) -> Result<Install<impl Storage + use<>>, String> {
    let vfs = crate::mount(steam_dir, data4)?;
    let script = crate::script(&vfs)?;
    let pauses = crate::voice_pauses::table(&crate::voice_pauses::find(&vfs, &script, threads)?);
    let own = vec![
        (crate::EXEC, script.to_bytes()?),
        (engine::voice_pauses::FILE, pauses.to_bytes(&script)),
    ];
    let game = Layout::of(vfs.index().iter(), own)?;
    let mut jobs = crate::jobs(&vfs, stride, pictures)?;
    jobs.extend(crate::blur::blurred_jobs(&vfs, pictures)?);
    let movies = movie::movie_paths(&vfs, pictures)?;
    let names = jobs
        .iter()
        .map(Job::pack_name)
        .chain(movies.iter().flat_map(|path| movie::names(path)));
    let packs = Plan::new(&vfs, names.collect());
    Ok(Install {
        packs,
        vfs,
        game,
        pictures: jobs,
        movies,
    })
}

impl<S: Storage + Sync> Install<S> {
    /// The bytes [`Self::write`] will still write into `folder`.
    ///
    /// # Errors
    /// When a DZI cannot be read or parsed.
    pub fn left(&self, folder: &Path) -> Result<Left, String> {
        let game = if self.game.is_written(folder) {
            0
        } else {
            self.game.bytes()
        };
        let held = self.packs.held(folder);
        let is_there = |name: &str| held.contains(name) || folder.join(name).is_file();
        Ok(Left {
            game,
            pictures: crate::estimate(&self.vfs, &self.pictures, &[], is_there)?,
            movies: crate::estimate(&self.vfs, &[], &self.movies, is_there)?,
        })
    }

    /// Writes into `folder` what the Vita reads: `game.dat`, `packs.dat` and, last, the manifest. The disk is checked for
    /// room first. What a stopped run finished is kept, and what a build before converted.
    ///
    /// # Errors
    /// When another run is writing into `folder`, the disk has too little room, or a file cannot be read, converted or written; no manifest is there then.
    pub fn write(
        &self,
        folder: &Path,
        encoder: &Encoder,
        threads: usize,
        progress: impl Fn(Step, Progress) + Sync,
    ) -> Result<Written, String> {
        fs::create_dir_all(folder).map_err(|error| crate::io_error(folder, &error))?;
        let _alone = Alone::in_folder(folder)?;
        crate::begin(folder)?;
        let packs = Packs::open(folder, &self.packs)?;
        let left = self.left(folder)?.total();
        crate::reserve(folder, left)?;
        let game = self
            .game
            .write(&self.vfs, folder, |now| progress(Step::Game, now))?;
        let pictures = crate::convert(&self.vfs, &self.pictures, folder, &packs, threads, |now| {
            progress(Step::Pictures, now);
        });
        if let Some(first) = pictures.failed.first() {
            return Err(format!("A picture could not be converted. {first}"));
        }
        let movies = movie::movies(encoder, &self.vfs, &self.movies, folder, &packs, |now| {
            progress(Step::Movies, now);
        })?;
        packs.finish()?;
        crate::clear_old_layout(&folder.join("data"))?;
        crate::write_manifest(folder, |now| {
            progress(Step::Manifest, now);
        })?;
        Ok(Written {
            is_new: left > 0,
            game,
            pictures,
            movies,
            card_bytes: crate::card_needs(folder)?,
        })
    }
}

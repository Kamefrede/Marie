use std::fs;
use std::path::Path;

use res::{Storage, Vfs};

use crate::game::Layout;
use crate::movie::{self, Encoder};
use crate::packs::{Alone, Packs, Plan};
use crate::{Job, Progress, Summary};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    Game,
    Pictures,
    Movies,
    Manifest,
}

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

pub struct Written {
    pub is_new: bool,
    pub game: bool,
    pub pictures: Summary,
    pub movies: String,
    pub card_bytes: u64,
}

pub struct Install<S> {
    pub vfs: Vfs<S>,
    pub game: Layout,
    pub pictures: Vec<Job>,
    pub movies: Vec<String>,
    packs: Plan,
}

/// `pictures` lists the only DZIs and movies to take. When it is empty, every `stride`-th DZI and every movie the game
/// plays is taken.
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

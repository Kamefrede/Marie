//! `game.dat` against the game's own archives, which stay out of git. Run with
//! `MARIE_DATA_DIR=<dir with data1.dat..data4.dat> MARIE_VITA_GAME=<folder holding game.dat>
//! cargo test -p install --release --test game_data -- --ignored --nocapture`.
//!
//! Every lookup the Vita makes is a path in the merged index: the script's pictures through `res::picture::find`, the
//! screens, sound tables and masks by their paths. So the test compares every path of the four archives' merged
//! index with `game.dat`'s, and `find` over every name a picture folder holds.

use std::collections::BTreeSet;
use std::path::PathBuf;

use install::game::{self, Kept};
use res::picture;

fn dir(var: &str) -> PathBuf {
    std::env::var_os(var)
        .unwrap_or_else(|| panic!("set {var}; see the file comment"))
        .into()
}

fn read(source: &impl res::Source, entry: format::libp::Entry) -> Vec<u8> {
    source
        .read(entry, 0, usize::try_from(entry.read_len()).unwrap())
        .unwrap()
}

#[test]
#[ignore = "needs the game's archives in MARIE_DATA_DIR and game.dat in MARIE_VITA_GAME"]
fn every_path_the_vita_asks_for_resolves_in_game_dat_as_in_the_archives() {
    let data = dir("MARIE_DATA_DIR");
    let archives = install::mount(&data, &data.join("data4.dat")).unwrap();
    let game = game::mount(&dir("MARIE_VITA_GAME")).unwrap();

    let dzi_folders: BTreeSet<&str> = archives
        .index()
        .iter()
        .filter(|(path, _)| {
            path.rsplit_once('.')
                .is_some_and(|(_, extension)| extension == "dzi")
        })
        .filter_map(|(path, _)| path.rsplit_once('/').map(|(folder, _)| folder))
        .collect();
    let mut kinds = [0_usize; 3];
    let mut sampled = 0;
    for (n, (path, entry)) in archives.index().iter().enumerate() {
        let kept = game::kept(path);
        let found = game.lookup(path);
        match kept {
            Kept::Dropped => {
                assert!(found.is_none(), "dropped path {n} is in game.dat");
                let (folder, _) = path.split_once("/tex/").unwrap();
                assert!(
                    dzi_folders.contains(folder),
                    "path {n}: a tex/ folder no DZI owns, so no pack replaces it"
                );
            }
            Kept::Name => assert_eq!(found.map(|entry| entry.size), Some(0), "path {n}"),
            Kept::Whole => {
                let found = found.unwrap_or_else(|| panic!("path {n} is missing from game.dat"));
                if path == install::EXEC {
                    let script = install::script(&archives).unwrap().to_bytes().unwrap();
                    assert!(read(&game, found) == script, "not the spliced script");
                    kinds[kept as usize] += 1;
                    continue;
                }
                assert_eq!(found.size, entry.size, "path {n}");
                if n % 50 == 0 {
                    assert!(
                        read(&archives, entry) == read(&game, found),
                        "path {n}: bytes differ"
                    );
                    sampled += 1;
                }
            }
        }
        kinds[kept as usize] += 1;
    }
    assert_eq!(game.index().len(), kinds[0] + kinds[1] + 1);

    let mut names = BTreeSet::new();
    for (path, _) in archives.index().iter() {
        let Some(rest) = path.strip_prefix("data/picture/") else {
            continue;
        };
        let Some((_, file)) = rest.split_once('/') else {
            continue;
        };
        names.insert(
            file.rsplit_once('.')
                .map_or(file, |(stem, _)| stem)
                .to_owned(),
        );
    }
    let mut changed = 0;
    for name in &names {
        let before = picture::find(name, |path| archives.lookup(path).is_some());
        let after = picture::find(name, |path| game.lookup(path).is_some());
        changed += usize::from(before != after);
    }
    println!(
        "whole, name only, dropped: {kinds:?}; {sampled} files byte-identical, {} picture names, {changed} resolve differently",
        names.len()
    );
    assert_eq!(changed, 0);
}

/// The Vita decodes a picture's exact texels from its DZI's full-size tiles, so `game.dat` holds every one of them a BC
/// pack stands for, and no tile of a smaller level.
#[test]
#[ignore = "needs the game's archives in MARIE_DATA_DIR"]
fn game_dat_keeps_every_full_size_tile_a_bc_pack_stands_for() {
    let data = dir("MARIE_DATA_DIR");
    let archives = install::mount(&data, &data.join("data4.dat")).unwrap();
    let mut full_size = BTreeSet::new();
    let mut smaller = BTreeSet::new();
    for (path, entry) in archives.index().iter() {
        let is_dzi = path
            .rsplit_once('.')
            .is_some_and(|(_, extension)| extension == "dzi");
        if !is_dzi || path.starts_with("data/screen/") {
            continue;
        }
        let text = read(&archives, entry);
        let dzi = format::dzi::Dzi::parse(&text).unwrap();
        for (n, level) in dzi.levels.iter().enumerate() {
            for name in level.tiles.iter().flatten() {
                let stem = format::dzi::tile_stem(path, name).to_lowercase();
                if n == 0 {
                    full_size.insert(stem);
                } else {
                    smaller.insert(stem);
                }
            }
        }
    }
    let [mut named, mut unnamed] = [(0_usize, 0_u64); 2];
    for (n, (path, entry)) in archives.index().iter().enumerate() {
        let stem = path.rsplit_once('.').map_or(path, |(stem, _)| stem);
        let kept = game::kept(path);
        if full_size.contains(stem) {
            assert_eq!(kept, Kept::Whole, "path {n}");
            named.0 += 1;
            named.1 += u64::from(entry.size);
        } else if smaller.contains(stem) {
            assert_eq!(kept, Kept::Dropped, "path {n}");
        } else if kept == Kept::Whole && path.contains("/tex/") {
            unnamed.0 += 1;
            unnamed.1 += u64::from(entry.size);
        }
    }
    println!("full-size tiles kept: {} files, {} B", named.0, named.1);
    println!(
        "kept by the rule, named by no DZI: {} files, {} B",
        unnamed.0, unnamed.1
    );
    let layout = game::Layout::of(archives.index().iter(), Vec::new()).unwrap();
    println!("game.dat: {} B", layout.bytes());
}

//! `tools extra-lists <data dir>` counts what Extra's lists hold, no names printed: `cg.csv`'s rows with an empty
//! variant before a later one and their repeated variants (the PC's `0x647e00` skips empty names), the CG tab's rows,
//! pages and variants as built from both editions and those with no file, where each of
//! `movie.csv`'s movies resolves in the archives, and how many of `music.csv`'s tracks resolve as `bgm/<nn>.ogg`.
//! `scene.csv`'s rows are printed past their first field (a word the same in every row, counted): ids and the order.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use crate::archives::Archives;

pub fn run(dir: &Path) -> Result<(), String> {
    let archives = Archives::open(dir)?;
    let text = |path: &str| {
        archives.read(path).map(|bytes| {
            String::from_utf8_lossy(&bytes)
                .trim_start_matches('\u{feff}')
                .to_owned()
        })
    };
    let cgs = text(engine::extra::CG_LIST)?;
    let (mut rows, mut gapped, mut repeated, mut long) = (0, Vec::new(), Vec::new(), Vec::new());
    for line in cgs.lines().filter(|line| !line.trim().is_empty()) {
        let fields: Vec<&str> = line.split(',').map(str::trim).skip(1).collect();
        let last = fields.iter().rposition(|field| !field.is_empty());
        let gaps = last.map_or(0, |last| {
            fields[..last]
                .iter()
                .filter(|field| field.is_empty())
                .count()
        });
        let names: Vec<&&str> = fields.iter().filter(|field| !field.is_empty()).collect();
        let unique: BTreeSet<&&str> = names.iter().copied().collect();
        if names.len() > 8 {
            long.push((rows, names.len()));
        }
        if gaps > 0 {
            gapped.push((rows, gaps));
        }
        if unique.len() < names.len() {
            repeated.push((rows, names.len() - unique.len()));
        }
        rows += 1;
    }
    println!("cg rows {rows}");
    println!("rows with an empty variant before a later one (row, empties): {gapped:?}");
    println!("rows with a repeated variant (row, repeats): {repeated:?}");
    println!("rows with more than 8 variants (row, variants): {long:?}");

    let (gallery, errors) =
        engine::extra::Gallery::read(|path| archives.exists(path), |path| archives.read(path));
    let untiled: Vec<usize> = gallery
        .cgs
        .iter()
        .enumerate()
        .filter(|(_, row)| !archives.exists(&engine::extra_screen::thumbnail(&row[0])))
        .map(|(at, _)| at)
        .collect();
    let unviewed = gallery
        .cgs
        .iter()
        .flatten()
        .filter(|cg| !archives.exists(&format!("data/picture/event/{cg}.dzi")))
        .count();
    println!(
        "CG tab: {} rows, {} pages, {} variants, {unviewed} with no picture, rows with no thumbnail: {untiled:?}, lists not read: {errors:?}",
        gallery.cgs.len(),
        gallery.cgs.len().div_ceil(engine::extra_grid::PER_PAGE),
        gallery.cgs.iter().flatten().count(),
    );

    let movies = text(engine::extra::MOVIE_LIST)?;
    let names: Vec<&str> = movies
        .lines()
        .filter_map(|line| line.split(',').next().map(str::trim))
        .filter(|name| !name.is_empty())
        .collect();
    let paths: Vec<&str> = archives.paths().collect();
    let mut dirs: BTreeMap<String, usize> = BTreeMap::new();
    let mut unresolved = Vec::new();
    for (at, name) in names.iter().enumerate() {
        let found: Vec<&&str> = paths
            .iter()
            .filter(|path| {
                Path::new(path)
                    .file_stem()
                    .is_some_and(|stem| stem.eq_ignore_ascii_case(name))
            })
            .collect();
        if found.is_empty() {
            unresolved.push(at);
        }
        for path in found {
            let place = Path::new(path);
            let key = format!(
                "{}/*.{}",
                place
                    .parent()
                    .map_or(String::new(), |parent| parent.display().to_string()),
                place
                    .extension()
                    .map_or(String::new(), |ext| ext.to_string_lossy().into_owned())
            );
            *dirs.entry(key).or_default() += 1;
        }
        let story = res::picture::find(name, |path| paths.contains(&path));
        if story.is_some() {
            *dirs
                .entry("story lookup (picture/bg, picture/event)".to_owned())
                .or_default() += 1;
        }
    }
    println!("movies {}", names.len());
    for (dir, count) in dirs {
        println!("  {dir}: {count}");
    }
    println!("movies with no file (row): {unresolved:?}");

    let tracks = engine::extra_music::tracks(&text(engine::extra::MUSIC_LIST)?);
    let missing: Vec<usize> = tracks
        .iter()
        .enumerate()
        .filter(|(_, track)| {
            let wanted = format!("data/bgm/{track}.ogg");
            !paths.iter().any(|path| path.eq_ignore_ascii_case(&wanted))
        })
        .map(|(at, _)| at)
        .collect();
    println!(
        "music tracks {}, resolved {}, with no file (row): {missing:?}",
        tracks.len(),
        tracks.len() - missing.len()
    );

    let scenes = text(engine::extra::SCENE_LIST)?;
    let rows: Vec<Vec<&str>> = scenes
        .lines()
        .filter(|line| !line.trim().is_empty())
        .map(|line| line.split(',').map(str::trim).collect())
        .collect();
    let words: BTreeSet<&str> = rows.iter().filter_map(|row| row.first().copied()).collect();
    println!(
        "scene rows {}, distinct first fields {}",
        rows.len(),
        words.len()
    );
    for (at, row) in rows.iter().enumerate() {
        println!(
            "  scene row {}: {:?}",
            at + 1,
            row.get(1..).unwrap_or_default()
        );
    }
    Ok(())
}

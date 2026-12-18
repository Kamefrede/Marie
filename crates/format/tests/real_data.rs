//! The format flows against the game archives, which stay out of git. Run with
//! `MARIE_DATA_DIR=<dir with data1.dat..data4.dat> MARIE_REFERENCE_DIR=<malie-extract output>
//! cargo test -p format --release --test real_data -- --ignored --nocapture`.
//! `MARIE_DUMP_DIR`, when set, receives every decrypted file checked, for an outside SHA-256 comparison.

use std::collections::{BTreeMap, BTreeSet};
use std::fs::File;
use std::os::unix::fs::FileExt;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use format::cfi::RotateKey;
use format::dzi::{self, Dzi};
use format::libp::{Entry, Header, IndexBuilder, MergedIndex};
use format::tf::{Frame, Framing};

const KEYS: [RotateKey; 4] = [
    RotateKey::AMANTES_AMENTES,
    RotateKey::AMANTES_AMENTES,
    RotateKey::AMANTES_AMENTES,
    RotateKey::ACTA_EST_FABULA,
];
const PICTURES: [&str; 5] = [
    "data/picture/event/02_a.dzi",
    "data/picture/event/h01_a.dzi",
    "data/picture/event/01_a.dzi",
    "data/picture/bg/bg_01a.dzi",
    "data/picture/chara/be/ss/niyari.dzi",
];
const BGM: &str = "data/bgm/67.ogg";
const CHUNK: u64 = 64 * 1024;

fn env_dir(name: &str) -> PathBuf {
    std::env::var_os(name).map_or_else(|| panic!("set {name}; see the file comment"), PathBuf::from)
}

struct Archives {
    files: Vec<File>,
    index: MergedIndex,
}

impl Archives {
    /// Reads `entry` in chunks of at most [`CHUNK`], decrypting each in place as the engine's reader will.
    fn read(&self, entry: Entry) -> Vec<u8> {
        let file = &self.files[usize::from(entry.archive)];
        let key = KEYS[usize::from(entry.archive)];
        let mut bytes = vec![0; usize::try_from(entry.read_len()).unwrap()];
        let mut at = 0u64;
        for chunk in bytes.chunks_mut(usize::try_from(CHUNK).unwrap()) {
            file.read_exact_at(chunk, entry.offset + at).unwrap();
            key.decrypt(entry.offset + at, chunk);
            at += chunk.len() as u64;
        }
        bytes.truncate(entry.size as usize);
        bytes
    }

    fn read_path(&self, path: &str) -> Vec<u8> {
        self.read(
            self.index
                .lookup(path)
                .unwrap_or_else(|| panic!("{path} is not in the merged index")),
        )
    }
}

fn open() -> Archives {
    let dir = env_dir("MARIE_DATA_DIR");
    let mut builder = IndexBuilder::new();
    let mut files = Vec::new();
    let mut read_time = Duration::ZERO;
    let mut parse_time = Duration::ZERO;
    for (number, key) in (1..).zip(KEYS) {
        let file = File::open(dir.join(format!("data{number}.dat"))).unwrap();
        let started = Instant::now();
        let mut first = [0u8; Header::LEN];
        file.read_exact_at(&mut first, 0).unwrap();
        let mut probe = first;
        key.decrypt(0, &mut probe);
        let header = Header::parse(&probe).unwrap();
        let mut index = vec![0; usize::try_from(header.index_read_len()).unwrap()];
        file.read_exact_at(&mut index, 0).unwrap();
        let read = started.elapsed();
        let started = Instant::now();
        key.decrypt(0, &mut index);
        builder.mount(&index).unwrap();
        let parsed = started.elapsed();
        println!(
            "data{number}: records {} offsets {} index bytes {} read {read:?} decrypt+mount {parsed:?}",
            header.records,
            header.offsets,
            index.len(),
        );
        read_time += read;
        parse_time += parsed;
        files.push(file);
    }
    let started = Instant::now();
    let index = builder.finish();
    let merged = started.elapsed();
    println!(
        "merged: files {} heap bytes {} merge {merged:?}; totals: index read {read_time:?} decrypt+mount+merge {:?}",
        index.len(),
        index.heap_bytes(),
        parse_time + merged,
    );
    Archives { files, index }
}

/// Compares `bytes` with malie-extract's output for `path`, and dumps them when asked.
fn check(path: &str, bytes: &[u8]) {
    let reference = std::fs::read(env_dir("MARIE_REFERENCE_DIR").join(path)).unwrap();
    assert!(
        reference == bytes,
        "{path} differs from malie-extract's output"
    );
    if let Some(dump) = std::env::var_os("MARIE_DUMP_DIR") {
        let target = PathBuf::from(dump).join(path);
        std::fs::create_dir_all(target.parent().unwrap()).unwrap();
        std::fs::write(target, bytes).unwrap();
    }
}

fn tile_entry(index: &MergedIndex, stem: &str) -> Option<(String, Entry)> {
    ["webp", "png"].iter().find_map(|ext| {
        let path = format!("{stem}.{ext}");
        index.lookup(&path).map(|entry| (path, entry))
    })
}

#[test]
#[ignore = "needs the game archives; see the file comment"]
fn pictures_and_music_decrypt_to_the_reference_bytes() {
    let archives = open();
    let mut checked = 0;
    for dzi_path in PICTURES {
        let dzi_bytes = archives.read_path(dzi_path);
        check(dzi_path, &dzi_bytes);
        let dzi = Dzi::parse(&dzi_bytes).unwrap();
        let tf_path = dzi_path.replace(".dzi", ".tf");
        let framing = archives.index.lookup(&tf_path).map(|entry| {
            let bytes = archives.read(entry);
            check(&tf_path, &bytes);
            Framing::parse(&bytes).unwrap()
        });
        let mut picture_tiles = 0;
        for (level, grid) in dzi.levels.iter().enumerate() {
            let names: BTreeSet<_> = grid.tiles.iter().flatten().collect();
            for name in names {
                let (path, entry) =
                    tile_entry(&archives.index, &dzi::tile_stem(dzi_path, name)).unwrap();
                check(&path, &archives.read(entry));
                picture_tiles += 1;
            }
            println!("  level {level}: grid {}x{}", grid.cols, grid.rows);
        }
        checked += picture_tiles + 1 + usize::from(framing.is_some());
        println!(
            "{dzi_path}: {}x{}, {} levels, {picture_tiles} tile files, framing {}",
            dzi.width,
            dzi.height,
            dzi.levels.len(),
            framing.map_or_else(|| "none".to_owned(), |f| format!("{f:?}")),
        );
    }
    let bgm = archives.index.lookup(BGM).unwrap();
    assert_eq!(bgm.archive, 0);
    check(BGM, &archives.read(bgm));
    checked += 1;
    println!(
        "{BGM}: archive data{} size {} in {} chunks",
        bgm.archive + 1,
        bgm.size,
        bgm.read_len().div_ceil(CHUNK)
    );
    println!("files byte-identical to malie-extract: {checked}");
}

/// Every DZI and `.tf` that `data3` and `data4` win parses, and every tile a DZI names resolves.
#[test]
#[ignore = "needs the game archives; see the file comment"]
fn every_screen_and_patch_descriptor_parses() {
    let archives = open();
    let mut per_archive = [0usize; 4];
    let mut long_names = [0usize; 4];
    for (path, entry) in archives.index.iter() {
        per_archive[usize::from(entry.archive)] += 1;
        if path.rsplit('/').next().is_some_and(|name| name.len() == 21) {
            long_names[usize::from(entry.archive)] += 1;
        }
    }
    println!("files won per archive: {per_archive:?}; 21-byte names: {long_names:?}");

    let started = Instant::now();
    let (mut dzis, mut tiles, mut missing, mut tfs) = (0, 0, 0, 0);
    let mut framings: BTreeMap<String, usize> = BTreeMap::new();
    let ours = archives
        .index
        .iter()
        .filter(|(_, entry)| entry.archive >= 2);
    for (path, entry) in ours {
        // Merged paths are folded to lower case.
        let extension = path.rsplit_once('.').map_or("", |(_, extension)| extension);
        if extension == "tf" {
            let framing =
                Framing::parse(&archives.read(entry)).unwrap_or_else(|e| panic!("{path}: {e}"));
            let shape = format!(
                "wide {}; standard {}",
                frame_shape(framing.wide),
                frame_shape(framing.standard)
            );
            *framings.entry(shape).or_default() += 1;
            tfs += 1;
        }
        if extension != "dzi" {
            continue;
        }
        let bytes = archives.read(entry);
        let dzi = Dzi::parse(&bytes).unwrap_or_else(|e| panic!("{path}: {e}"));
        dzis += 1;
        for name in dzi
            .levels
            .iter()
            .flat_map(|level| level.tiles.iter().flatten())
        {
            tiles += 1;
            if tile_entry(&archives.index, &dzi::tile_stem(path, name)).is_none() {
                missing += 1;
            }
        }
    }
    println!(
        "data3+data4: {dzis} DZI parsed, {tiles} tile names, {missing} unresolved; {tfs} .tf parsed"
    );
    for (shape, count) in framings {
        println!("  {count:>5} {shape}");
    }
    println!("survey time {:?}", started.elapsed());
    assert_eq!(missing, 0);
}

/// Groups frames by kind and scale, leaving out per-picture offsets.
fn frame_shape(frame: Frame) -> String {
    match frame {
        Frame::Affine(transform) => format!("affine scale {:?}", transform.scale),
        Frame::Position(_) => "position".to_owned(),
    }
}

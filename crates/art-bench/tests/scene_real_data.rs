//! The `scene` step against the game archives, which stay out of git. Run with
//! `MARIE_DATA4=<r18 data4.dat> cargo test -p art-bench --release --test scene_real_data -- --ignored --nocapture`.

use std::fs::File;
use std::os::unix::fs::FileExt;
use std::sync::LazyLock;
use std::time::Instant;

use art_bench::scene::{self, Platform, Scene, TILE_BYTES, Texels};
use res::{DEFAULT_CHUNK, Source, Storage, Vfs};

struct Files(Vec<File>);

impl Storage for Files {
    fn read_at(&self, archive: u8, offset: u64, buf: &mut [u8]) -> Result<(), String> {
        self.0[usize::from(archive)]
            .read_exact_at(buf, offset)
            .map_err(|error| format!("archive {archive} at {offset}: {error}"))
    }
}

const PICTURE: &str = "data/picture/bg/bg_01a.dzi";
const BGM: &str = "data/bgm/54.ogg";

static START: LazyLock<Instant> = LazyLock::new(Instant::now);

fn now() -> u64 {
    u64::try_from(START.elapsed().as_micros()).unwrap()
}

#[test]
#[ignore = "needs the r18 data4.dat in MARIE_DATA4"]
fn scene_change_reads_every_tile_with_and_without_music() {
    let path = std::env::var_os("MARIE_DATA4").expect("set MARIE_DATA4; see the file comment");
    let set = scene::archive_set("r18-patch").unwrap();
    let vfs = Vfs::mount(Files(vec![File::open(path).unwrap()]), vec![set[0].1]).unwrap();
    assert_eq!(vfs.lookup(BGM).unwrap().size, 16_826_898);
    for level in [0, 1] {
        for bgm in [None, Some(BGM)] {
            let scene = Scene {
                picture: PICTURE,
                level,
                bgm,
                chunk: DEFAULT_CHUNK,
                decoders: 2,
            };
            let platform = Platform {
                place: &|_| Ok((0, 0)),
                decoder: &|| {
                    Ok(|file: &[u8], texels: &mut [u8]| {
                        codec::decode_webp_into(file, texels)
                            .map(|image| (image.width, image.height, Texels::Rgba8))
                            .map_err(|error| error.to_string())
                    })
                },
                now: &now,
            };
            let mut memory = vec![0; 40 * TILE_BYTES];
            let report = scene::run(&vfs, &scene, &platform, &mut memory).unwrap();
            println!(
                "level {level} bgm {}: {{{}}}",
                bgm.is_some(),
                report.json_fields()
            );
            assert_eq!(report.read_us.len(), report.files);
            assert!(
                report
                    .decoded
                    .iter()
                    .all(|file| file.width > 0 && file.height > 0)
            );
            assert_eq!(report.placed.len(), 3);
            assert!(report.tiles >= report.files && report.files > 0);
            if bgm.is_some() {
                assert!(report.bgm_chunks >= 1);
            }
        }
    }
}

#[test]
#[ignore = "needs the r18 data4.dat in MARIE_DATA4"]
fn dzi_source_tiles_are_whole_256_texel_cells() {
    let path = std::env::var_os("MARIE_DATA4").expect("set MARIE_DATA4; see the file comment");
    let set = scene::archive_set("r18-patch").unwrap();
    let vfs = Vfs::mount(Files(vec![File::open(path).unwrap()]), vec![set[0].1]).unwrap();
    for picture in ["data/picture/bg/bg_13a.dzi", "data/picture/event/01_a.dzi"] {
        let entry = vfs.lookup(picture).unwrap();
        let text = vfs
            .read(entry, 0, usize::try_from(entry.read_len()).unwrap())
            .unwrap();
        let dzi = format::dzi::Dzi::parse(&text).unwrap();
        let level = &dzi.levels[0];
        let mut sizes = std::collections::BTreeMap::new();
        for name in level.tiles.iter().flatten() {
            let stem = format::dzi::tile_stem(picture, name);
            let tile = vfs.lookup(&format!("{stem}.webp")).unwrap();
            let file = vfs
                .read(tile, 0, usize::try_from(tile.read_len()).unwrap())
                .unwrap();
            let mut rgba = Vec::new();
            let image = codec::decode_webp(&file, &mut rgba).unwrap();
            *sizes.entry((image.width, image.height)).or_insert(0) += 1;
        }
        println!(
            "{picture}: {}x{}, level 0 grid {}x{} ({} cells, {} files); decoded (w, h): count {sizes:?}",
            dzi.width,
            dzi.height,
            level.cols,
            level.rows,
            level.tiles.len(),
            level.tiles.iter().flatten().count()
        );
        assert_eq!(sizes.keys().collect::<Vec<_>>(), [&(256, 256)]);
    }
}

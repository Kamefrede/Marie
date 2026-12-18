//! The `scene` step against the game archives, which stay out of git. Run with
//! `MARIE_DATA4=<r18 data4.dat> cargo test -p art-bench --release --test scene_real_data -- --ignored --nocapture`.

use std::fs::File;
use std::os::unix::fs::FileExt;
use std::sync::LazyLock;
use std::time::Instant;

use art_bench::scene::{self, Scene};
use res::{DEFAULT_CHUNK, Storage, Vfs};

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
            };
            let report = scene::run(&vfs, &scene, &now).unwrap();
            println!(
                "level {level} bgm {}: {{{}}}",
                bgm.is_some(),
                report.json_fields()
            );
            assert_eq!(report.tile_us.len(), report.files);
            assert!(report.tiles >= report.files && report.files > 0);
            if bgm.is_some() {
                assert!(report.bgm_chunks >= 1);
            }
        }
    }
}

//! `tools voice-pauses <steam-data-dir> <data4.dat>`: where auto mode leaves each screen cut inside its page's one
//! voice.

use std::path::Path;

pub fn run(steam_dir: &Path, data4: &Path) -> Result<(), String> {
    let vfs = install::mount(steam_dir, data4)?;
    let threads = std::thread::available_parallelism().map_or(1, usize::from);
    for cut in install::voice_pauses::find(&vfs, &install::script(&vfs)?, threads)? {
        let pause = cut
            .pause_ms
            .map_or_else(|| "-".to_owned(), |ms| ms.to_string());
        println!("{} {} {} {pause}", cut.message, cut.record, cut.share_ms);
    }
    Ok(())
}

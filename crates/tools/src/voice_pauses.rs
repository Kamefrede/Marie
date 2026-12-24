//! `tools voice-pauses <steam-data-dir> <data4.dat>`: where auto mode leaves each screen cut inside its page's one voice,
//! and the table of them the install puts in `game.dat`. Message ids and times only, never game text.

use std::path::Path;

/// Prints a line a cut: its message, the record it falls at, and the ms of its share and of its pause, `-` for none.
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

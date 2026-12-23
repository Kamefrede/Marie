//! Where a window's saves go: `--saves`' folder, or `marie` in the system's place for a user's data. Never the game's
//! own folder, where the PC keeps its saves.

use std::ffi::OsString;
use std::path::{Path, PathBuf};

/// `asked`, or the user's own folder, refused inside `game`.
pub fn pick(asked: Option<PathBuf>, game: &Path) -> Result<PathBuf, String> {
    let saves = asked
        .or_else(|| user_data(|name| std::env::var_os(name)))
        .ok_or("no home folder to save in: name one with --saves <dir>")?;
    let saves =
        std::path::absolute(&saves).map_err(|error| format!("{}: {error}", saves.display()))?;
    let game = game
        .canonicalize()
        .map_err(|error| format!("{}: {error}", game.display()))?;
    // The folder may not stand yet: its nearest standing parent says where it will.
    let inside = saves
        .ancestors()
        .find_map(|parent| parent.canonicalize().ok())
        .is_some_and(|parent| parent.starts_with(&game));
    if inside {
        return Err(format!(
            "{} is in the game's folder, which holds the PC game's saves: name another with --saves <dir>",
            saves.display()
        ));
    }
    Ok(saves)
}

fn user_data(variable: impl Fn(&str) -> Option<OsString>) -> Option<PathBuf> {
    let folder = |name: &str| {
        variable(name)
            .map(PathBuf::from)
            .filter(|path| path.is_absolute())
    };
    let data = folder("XDG_DATA_HOME").or_else(|| {
        if cfg!(windows) {
            folder("LOCALAPPDATA")
        } else if cfg!(target_os = "macos") {
            folder("HOME").map(|home| home.join("Library/Application Support"))
        } else {
            folder("HOME").map(|home| home.join(".local/share"))
        }
    })?;
    Some(data.join("marie"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn saves_go_to_the_users_data_and_never_to_the_games_folder() {
        let xdg = user_data(|name| (name == "XDG_DATA_HOME").then(|| "/data".into()));
        assert_eq!(xdg, Some(PathBuf::from("/data/marie")));
        assert_eq!(user_data(|_| Some("relative".into())), None);

        let game = Path::new(env!("CARGO_MANIFEST_DIR"));
        assert!(pick(Some(game.join("not/there/yet")), game).is_err());
        assert!(pick(Some(game.with_file_name("elsewhere")), game).is_ok());
    }
}

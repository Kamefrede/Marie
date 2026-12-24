//! Finds the game's folder in the player's Steam libraries.

use std::path::{Path, PathBuf};

/// The folder Steam gives the game in a library.
const GAME: &str = "steamapps/common/Dies irae ~Amantes amentes~";

/// The game's folder, from the Steam this PC has.
#[must_use]
pub fn find() -> Option<PathBuf> {
    find_in(&installs())
}

/// The game's folder in the first library that holds it, of those the Steam folders `installs` list.
#[must_use]
pub fn find_in(installs: &[PathBuf]) -> Option<PathBuf> {
    installs
        .iter()
        .flat_map(|steam| libraries(steam))
        .map(|library| library.join(GAME))
        .find(|game| game.join("data1.dat").is_file())
}

/// The Steam folder itself and every library its `libraryfolders.vdf` names, on any drive.
fn libraries(steam: &Path) -> Vec<PathBuf> {
    let list = std::fs::read_to_string(steam.join("steamapps/libraryfolders.vdf"));
    let mut libraries = vec![steam.to_owned()];
    libraries.extend(list.unwrap_or_default().lines().filter_map(library));
    libraries
}

/// The folder in a `"path"  "D:\\SteamLibrary"` line; the file doubles each backslash.
fn library(line: &str) -> Option<PathBuf> {
    let value = line.trim().strip_prefix("\"path\"")?.trim();
    let path = value.strip_prefix('"')?.strip_suffix('"')?;
    Some(PathBuf::from(path.replace("\\\\", "\\")))
}

/// The folder Steam wrote into the registry, then its default one.
#[cfg(windows)]
fn installs() -> Vec<PathBuf> {
    let query = std::process::Command::new("reg")
        .args(["query", r"HKCU\Software\Valve\Steam", "/v", "SteamPath"])
        .output();
    let registered = query.ok().and_then(|output| {
        let text = String::from_utf8_lossy(&output.stdout).into_owned();
        let (_, path) = text.split_once("REG_SZ")?;
        Some(PathBuf::from(path.trim()))
    });
    let default = std::env::var_os("ProgramFiles(x86)").map(|dir| Path::new(&dir).join("Steam"));
    registered.into_iter().chain(default).collect()
}

/// The folders of Steam's own package, Flatpak's and Snap's.
#[cfg(not(windows))]
fn installs() -> Vec<PathBuf> {
    let Some(home) = std::env::var_os("HOME") else {
        return Vec::new();
    };
    [
        ".local/share/Steam",
        ".steam/steam",
        ".var/app/com.valvesoftware.Steam/.local/share/Steam",
        "snap/steam/common/.local/share/Steam",
    ]
    .iter()
    .map(|dir| Path::new(&home).join(dir))
    .collect()
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};

    /// A PC with Steam on one drive and a library on a second one; returns both.
    fn pc(name: &str) -> [PathBuf; 2] {
        let pc = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../target/test-scratch/converter-steam")
            .join(name);
        let _ = std::fs::remove_dir_all(&pc);
        let [steam, second] = ["c/Steam", "d/Games"].map(|dir| pc.join(dir));
        std::fs::create_dir_all(steam.join("steamapps")).unwrap();
        std::fs::create_dir_all(&second).unwrap();
        let list = format!(
            "\"libraryfolders\"\n{{\n\t\"0\"\n\t{{\n\t\t\"path\"\t\t\"{}\"\n\t\t\"label\"\t\t\"\"\n\t}}\n\t\"1\"\n\t{{\n\t\t\"path\"\t\t\"{}\"\n\t}}\n}}\n",
            steam.display(),
            second.display()
        );
        std::fs::write(steam.join("steamapps/libraryfolders.vdf"), list).unwrap();
        [steam, second]
    }

    fn install_game(library: &Path) -> PathBuf {
        let game = library.join(super::GAME);
        std::fs::create_dir_all(&game).unwrap();
        std::fs::write(game.join("data1.dat"), []).unwrap();
        game
    }

    #[test]
    fn the_game_is_found_in_a_library_on_a_second_drive() {
        let [steam, second] = pc("second");
        let game = install_game(&second);
        assert_eq!(super::find_in(&[steam]), Some(game));
    }

    #[test]
    fn the_game_is_found_in_steams_own_folder_without_a_library_list() {
        let [steam, _] = pc("own");
        std::fs::remove_file(steam.join("steamapps/libraryfolders.vdf")).unwrap();
        let game = install_game(&steam);
        assert_eq!(super::find_in(&[steam]), Some(game));
    }

    #[test]
    fn a_pc_without_the_game_or_without_steam_finds_none() {
        let [steam, second] = pc("none");
        assert_eq!(super::find_in(&[steam, second.join("no-steam")]), None);
    }

    #[test]
    fn a_windows_library_path_loses_its_doubled_backslashes() {
        assert_eq!(
            super::library("\t\t\"path\"\t\t\"D:\\\\Steam Library\""),
            Some(PathBuf::from("D:\\Steam Library"))
        );
        assert_eq!(super::library("\t\t\"label\"\t\t\"\""), None);
    }
}

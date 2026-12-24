//! The converter as a player's PC runs it, on made-up folders, with a stand-in for `FFmpeg`.
#![cfg(unix)]

use std::os::unix::fs::PermissionsExt as _;
use std::path::{Path, PathBuf};
use std::process::Command;

use format::cfi::RotateKey;

/// A home with Steam, the game in a library on a second drive, and stand-ins for `FFmpeg`'s programs.
struct Pc {
    home: PathBuf,
    game: PathBuf,
    programs: PathBuf,
}

impl Pc {
    fn new(name: &str) -> Self {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../target/test-scratch/converter-flow")
            .join(name);
        let _ = std::fs::remove_dir_all(&root);
        let pc = Self {
            home: root.join("home"),
            game: root.join("drive/steamapps/common/Dies irae ~Amantes amentes~"),
            programs: root.join("bin"),
        };
        let steam = pc.home.join(".local/share/Steam/steamapps");
        for dir in [&steam, &pc.game, &pc.programs] {
            std::fs::create_dir_all(dir).unwrap();
        }
        let list = format!("\"path\"\t\t\"{}\"\n", root.join("drive").display());
        std::fs::write(steam.join("libraryfolders.vdf"), list).unwrap();
        for (name, records) in [("data1", 82_346), ("data2", 20_467), ("data3", 6_798)] {
            pc.archive(name, RotateKey::AMANTES_AMENTES, records);
        }
        for program in ["ffmpeg", "ffprobe"] {
            pc.program(program, "echo libx264");
        }
        pc
    }

    /// An archive that is a header alone: enough to be told apart, too little to convert.
    fn archive(&self, name: &str, key: RotateKey, records: u32) {
        let mut header = [0u8; 16];
        header[..4].copy_from_slice(b"LIBP");
        header[4..8].copy_from_slice(&records.to_le_bytes());
        key.encrypt(0, &mut header);
        std::fs::write(self.game.join(name).with_extension("dat"), header).unwrap();
    }

    /// Runs the converter with no display and returns whether it succeeded and all it said.
    fn run(&self, args: &[&str]) -> (bool, String) {
        self.run_with(args, &[])
    }

    /// As a double-click on a desktop whose windows `zenity`, a shell script, answers.
    fn double_click(&self, zenity: &str) -> (bool, String) {
        self.program("zenity", zenity);
        let no_portal = ("DBUS_SESSION_BUS_ADDRESS", "unix:path=/nonexistent");
        self.run_with(&[], &[("DISPLAY", ":none"), no_portal])
    }

    fn program(&self, name: &str, script: &str) {
        let path = self.programs.join(name);
        std::fs::write(&path, format!("#!/bin/sh\n{script}\n")).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    }

    fn run_with(&self, args: &[&str], environment: &[(&str, &str)]) -> (bool, String) {
        let output = Command::new(env!("CARGO_BIN_EXE_marie-converter"))
            .args(args)
            .env("HOME", &self.home)
            .env("PATH", &self.programs)
            .env_remove("DISPLAY")
            .env_remove("WAYLAND_DISPLAY")
            .envs(environment.iter().copied())
            .stdin(std::process::Stdio::null())
            .output()
            .unwrap();
        let mut said = String::from_utf8(output.stdout).unwrap();
        said += &String::from_utf8(output.stderr).unwrap();
        (output.status.success(), said)
    }

    fn out(&self) -> String {
        self.home.join("out").display().to_string()
    }
}

#[test]
fn a_missing_patch_is_asked_for_by_name_before_anything_is_written() {
    let pc = Pc::new("no-patch");
    let (succeeded, said) = pc.run(&["--out", &pc.out()]);
    assert!(!succeeded);
    assert!(said.contains("free English 18+ patch"), "{said}");
    assert!(!Path::new(&pc.out()).exists());
}

#[test]
fn the_chinese_archive_given_as_the_patch_is_refused() {
    let pc = Pc::new("chinese");
    pc.archive("data4", RotateKey::AMANTES_AMENTES, 2_377);
    let (succeeded, said) = pc.run(&["--out", &pc.out()]);
    assert!(!succeeded);
    assert!(said.contains("is Steam's data4.cn.dat"), "{said}");
    assert!(!Path::new(&pc.out()).exists());
}

#[test]
fn a_pc_without_the_game_says_where_to_get_it() {
    let pc = Pc::new("no-game");
    std::fs::remove_dir_all(&pc.game).unwrap();
    let (succeeded, said) = pc.run(&["--out", &pc.out()]);
    assert!(!succeeded);
    assert!(said.contains("Install it from Steam"), "{said}");
}

#[test]
fn a_pc_without_ffmpeg_says_what_to_get() {
    let pc = Pc::new("no-ffmpeg");
    std::fs::remove_file(pc.programs.join("ffmpeg")).unwrap();
    let (succeeded, said) = pc.run(&["--out", &pc.out()]);
    assert!(!succeeded);
    assert!(said.contains("Get FFmpeg from ffmpeg.org"), "{said}");
}

#[test]
fn a_double_click_with_no_way_to_open_windows_names_the_options() {
    let (succeeded, said) = Pc::new("no-windows").run(&[]);
    assert!(!succeeded);
    assert!(said.contains("--help lists them"), "{said}");
}

#[test]
fn help_lists_the_options() {
    let (succeeded, said) = Pc::new("help").run(&["--help"]);
    assert!(succeeded);
    for option in ["--steam", "--patch", "--out"] {
        assert!(said.contains(option), "{said}");
    }
}

#[test]
fn a_double_click_asks_for_the_game_steam_does_not_know() {
    let pc = Pc::new("asks-game");
    pc.archive("data4", RotateKey::AMANTES_AMENTES, 2_377);
    std::fs::remove_dir_all(pc.home.join(".local")).unwrap();
    let (succeeded, said) = pc.double_click(&format!("echo '{}'", pc.game.display()));
    assert!(!succeeded);
    assert!(said.contains("Choose its folder"), "{said}");
    assert!(said.contains("is Steam's data4.cn.dat"), "{said}");
}

#[test]
fn closing_the_window_that_asks_for_the_patch_writes_nothing() {
    let (succeeded, said) = Pc::new("asks-patch").double_click("exit 1");
    assert!(succeeded, "{said}");
    assert!(said.contains("Choose data4.dat"), "{said}");
    assert!(said.contains("nothing was written"), "{said}");
}

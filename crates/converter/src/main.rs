//! `marie-converter`: the program a player runs on a PC to make the folder their Vita plays from.
//!
//! Started with no option, as by a double-click, it finds the game in Steam, asks for what it cannot find in windows,
//! and waits for Enter before its own window closes. With options it opens no window. The work is `install`'s.

mod art;
mod card;
mod embedded;
mod steam;
mod unpacked;
mod vpk;

use std::io::{IsTerminal as _, Write as _};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use install::movie::Encoder;
use install::{Progress, Step};
use res::{Storage, Vfs};
use rfd::{FileDialog, MessageButtons, MessageDialog, MessageDialogResult};
use unpacked::Unpacked;

const TITLE: &str = "Marie converter";

const HELP: &str = "\
Converts your own copy of Dies irae ~Amantes amentes~ for Marie on the PS Vita.

Start it with no options to be asked for what it cannot find by itself.

Options, for running it without windows:
  --steam <folder>  The game's folder, the one with data1.dat. Without it, Steam's libraries are searched.
  --patch <file>    data4.dat of the free English 18+ patch. Without it, the one in the game's folder is used.
  --out <folder>    Where to write. The memory card's own drive works too. Needed with the other options.
  --licences        Shows the licences of this program and of what it carries.
  --help            Shows this text.";

/// The game's own folder on the memory card, under `ux0:` as under the folder the player picks.
const ON_CARD: &str = "data/marie/dies-irae";

/// What the player installs, written beside [`ON_CARD`]'s `data`.
const VPK: &str = "Dies irae.vpk";

fn game_folder(out: &Path) -> PathBuf {
    out.join(ON_CARD)
}

fn vpk_file(out: &Path) -> PathBuf {
    out.join(VPK)
}

/// The `LiveArea`'s layout: the background, and the gate with its picture.
const LIVE_AREA: (&str, &[u8]) = (
    "sce_sys/livearea/contents/template.xml",
    include_bytes!("template.xml"),
);

/// Said once, with the closing steps: the window stays open on them, and no player waits on it. Nothing checks the DLC.
const BUY_THE_ROUTES: &str = "The common part of the game is free on Steam. The heroines' routes are sold there as DLC: \
     buy them to support the people who made the game.\nhttps://store.steampowered.com/app/644540/";

const NO_VPK: &str = "This is a developer's build of the converter: it holds no VPK, so it wrote none. \
     tools/vita-package.sh --release makes one.";

const NO_WINDOWS: &str = "The converter cannot open a window to ask for folders here. On Linux that needs a desktop \
     and the program zenity. Or start it with options: --help lists them.";

const NO_FFMPEG: &str = "The converter needs the program FFmpeg to convert the movies, and did not find one that works. \
     Get FFmpeg from ffmpeg.org, put its ffmpeg and ffprobe files in the same folder as this converter, and start \
     the converter again.";

const NO_GAME: &str = "Dies irae ~Amantes amentes~ was not found in Steam on this PC. Install it from Steam, or give \
     its folder with --steam.";

const NO_PATCH: &str = "The game's folder has no data4.dat. That file comes from the free English 18+ patch for Dies \
     irae, not from Steam. Apply the patch, or give the file with --patch.";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let asks = args.is_empty();
    let result = if args.iter().any(|arg| arg == "--help" || arg == "-h") {
        Ok(HELP.to_owned())
    } else if args.iter().any(|arg| arg == "--licences") {
        Ok(licences())
    } else {
        run(&args)
    };
    let (message, code) = match result {
        Ok(message) => (message, ExitCode::SUCCESS),
        Err(message) => (message, ExitCode::FAILURE),
    };
    if code == ExitCode::SUCCESS {
        println!("{message}");
    } else {
        eprintln!("\n{message}");
    }
    if asks {
        wait_to_close(&message);
    }
    code
}

fn licences() -> String {
    embedded::NOTICES.map_or_else(
        || "Marie is under the GNU General Public License, version 3. This is a developer's build: only a release's \
            carries the licences of its parts."
            .to_owned(),
        |notices| String::from_utf8_lossy(notices).into_owned(),
    )
}

/// Keeps the last message in sight: a double-clicked program's window closes as it ends, and on Linux it may have had
/// none.
fn wait_to_close(message: &str) {
    if std::io::stdin().is_terminal() {
        println!("\nPress Enter to close this window.");
        let _ = std::io::stdin().read_line(&mut String::new());
    } else if windows_open() {
        MessageDialog::new()
            .set_title(TITLE)
            .set_description(message)
            .show();
    }
}

struct Choices {
    steam: PathBuf,
    patch: PathBuf,
    out: PathBuf,
    /// Whether `out` is the memory card itself.
    is_card: bool,
}

/// Runs the converter and returns what to tell the player at the end.
fn run(args: &[String]) -> Result<String, String> {
    let options = Options::parse(args)?;
    let unpacked = own_encoder()?;
    let found = found_encoder();
    let encoder = unpacked
        .as_ref()
        .map_or(&found, |unpacked| &unpacked.encoder);
    if !encoder.works() {
        return Err(NO_FFMPEG.to_owned());
    }
    let choices = if args.is_empty() {
        ask()?
    } else {
        Some(options.choices()?)
    };
    let Some(choices) = choices else {
        return Ok("Nothing was chosen, so nothing was written.".to_owned());
    };
    convert(&choices, &options.pictures, encoder)
}

#[derive(Default)]
struct Options {
    steam: Option<PathBuf>,
    patch: Option<PathBuf>,
    out: Option<PathBuf>,
    /// The only pictures and movies to convert, from a file with one archive path per line: for tests, so not in
    /// [`HELP`].
    pictures: Vec<String>,
}

impl Options {
    fn parse(args: &[String]) -> Result<Self, String> {
        let mut options = Self::default();
        let mut args = args.iter();
        while let Some(option) = args.next() {
            let slot = match option.as_str() {
                "--steam" => &mut options.steam,
                "--patch" => &mut options.patch,
                "--out" => &mut options.out,
                "--pictures" => {
                    let list = args.next().ok_or("--pictures needs a file after it.")?;
                    let text = std::fs::read_to_string(list)
                        .map_err(|error| format!("{list}: {error}"))?;
                    options.pictures = text.lines().map(str::to_owned).collect();
                    if options.pictures.is_empty() {
                        return Err(format!("{list} lists no pictures."));
                    }
                    continue;
                }
                _ => {
                    return Err(format!(
                        "The converter does not know {option}. --help lists its options."
                    ));
                }
            };
            let path = args
                .next()
                .ok_or_else(|| format!("{option} needs a path after it."))?;
            *slot = Some(PathBuf::from(path));
        }
        Ok(options)
    }

    fn choices(&self) -> Result<Choices, String> {
        let out = self
            .out
            .clone()
            .ok_or("Say where to write with --out <folder>.")?;
        let steam = self.steam.clone().or_else(steam::find).ok_or(NO_GAME)?;
        let patch = self
            .patch
            .clone()
            .or_else(|| patch_in(&steam))
            .ok_or(NO_PATCH)?;
        install::check_inputs(&steam, &patch)?;
        let is_card = !card::among([out.clone()]).is_empty();
        Ok(Choices {
            steam,
            patch,
            out,
            is_card,
        })
    }
}

fn patch_in(steam: &Path) -> Option<PathBuf> {
    Some(steam.join("data4.dat")).filter(|path| path.is_file())
}

/// Finds the inputs and asks for the rest in windows; `None` when the player closes one.
fn ask() -> Result<Option<Choices>, String> {
    if !windows_open() {
        return Err(NO_WINDOWS.to_owned());
    }
    let Some(steam) = steam::find().or_else(pick_game) else {
        return Ok(None);
    };
    println!("The game: {}", steam.display());
    let Some(patch) = patch_in(&steam).or_else(pick_patch) else {
        return Ok(None);
    };
    println!("The 18+ patch: {}", patch.display());
    install::check_inputs(&steam, &patch)?;

    // With two cards the player picks the drive in the folder window.
    let card = match card::mounted().as_slice() {
        [card] if confirm_card(card) => Some(card.clone()),
        _ => None,
    };
    let picked = card.or_else(pick_out);
    Ok(picked.map(|out| Choices {
        is_card: !card::among([out.clone()]).is_empty(),
        steam,
        patch,
        out,
    }))
}

fn pick_game() -> Option<PathBuf> {
    println!("The game was not found in Steam. Choose its folder, the one with data1.dat.");
    FileDialog::new()
        .set_title("Choose the folder of Dies irae ~Amantes amentes~")
        .pick_folder()
}

fn pick_patch() -> Option<PathBuf> {
    println!(
        "Choose data4.dat, the file of the free English 18+ patch. Steam does not include it."
    );
    FileDialog::new()
        .set_title("Choose data4.dat of the English 18+ patch")
        .add_filter("data4.dat", &["dat"])
        .pick_file()
}

fn card_question(card: &Path) -> String {
    format!(
        "A PS Vita's memory card is connected at {}. Write the game straight to it?\n\nThe game goes into {}. The file \
         to install on the Vita is written to {}. Nothing else on the card changes. Choose No to pick another folder.",
        card.display(),
        game_folder(card).display(),
        vpk_file(card).display()
    )
}

fn confirm_card(card: &Path) -> bool {
    let question = card_question(card);
    println!("{question}");
    MessageDialog::new()
        .set_title(TITLE)
        .set_description(question)
        .set_buttons(MessageButtons::YesNo)
        .show()
        == MessageDialogResult::Yes
}

fn pick_out() -> Option<PathBuf> {
    println!("Choose a folder to write the converted game into. It needs about 4.8 GB free.");
    FileDialog::new()
        .set_title("Choose a folder for the converted game")
        .pick_folder()
}

/// Whether windows can open. On Linux rfd falls back to zenity and takes a failure for a closed window, so this looks
/// first.
#[cfg(not(windows))]
fn windows_open() -> bool {
    let display = ["DISPLAY", "WAYLAND_DISPLAY"]
        .into_iter()
        .any(|name| std::env::var_os(name).is_some_and(|value| !value.is_empty()));
    display && on_path("zenity").is_some()
}

#[cfg(windows)]
const fn windows_open() -> bool {
    true
}

fn on_path(program: &str) -> Option<PathBuf> {
    let paths = std::env::var_os("PATH")?;
    std::env::split_paths(&paths)
        .map(|dir| dir.join(program))
        .find(|path| path.is_file())
}

/// The `FFmpeg` programs this one carries, unpacked; `None` when it carries none or they do not start here, as where
/// the temporary folder may hold no programs.
fn own_encoder() -> Result<Option<Unpacked>, String> {
    let (Some(ffmpeg), Some(ffprobe)) = (embedded::FFMPEG, embedded::FFPROBE) else {
        return Ok(None);
    };
    let unpacked = Unpacked::new(&std::env::temp_dir(), ffmpeg, ffprobe)?;
    Ok(Some(unpacked).filter(|unpacked| unpacked.encoder.works()))
}

/// `FFmpeg`'s programs beside this one, else those on `PATH`.
fn found_encoder() -> Encoder {
    let beside = std::env::current_exe()
        .ok()
        .and_then(|own| own.parent().map(Path::to_owned));
    let find = |name: &str| {
        let file = format!("{name}{}", std::env::consts::EXE_SUFFIX);
        beside
            .as_ref()
            .map(|dir| dir.join(&file))
            .filter(|path| path.is_file())
            .or_else(|| on_path(&file))
            .unwrap_or_else(|| PathBuf::from(file))
    };
    Encoder {
        ffmpeg: find("ffmpeg"),
        ffprobe: find("ffprobe"),
    }
}

fn convert(choices: &Choices, pictures: &[String], encoder: &Encoder) -> Result<String, String> {
    let folder = game_folder(&choices.out);
    let threads = std::thread::available_parallelism().map_or(1, usize::from);
    println!("Reading the game's files. This takes a moment.");
    let install = install::open(&choices.steam, &choices.patch, 1, pictures, threads)?;
    println!(
        "Writing to {}. You can stop at any time: the next start goes on from there.",
        folder.display()
    );
    let line = Mutex::new(Line::default());
    let written = install.write(&folder, encoder, threads, |step, progress| {
        line.lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .show(step, progress);
    })?;
    let vpk = embedded::VPK
        .map(|own| write_vpk(own, &install.vfs, &choices.out))
        .transpose()?;
    Ok(done(
        choices,
        vpk.as_deref(),
        written.card_bytes,
        written.is_new,
    ))
}

/// Writes the game's VPK into `out` and returns its path.
fn write_vpk(own: &[u8], vfs: &Vfs<impl Storage>, out: &Path) -> Result<PathBuf, String> {
    let mut files = art::pictures(vfs)?;
    files.push((LIVE_AREA.0, LIVE_AREA.1.to_vec()));
    let path = vpk_file(out);
    std::fs::write(&path, vpk::with_files(own, &files)?)
        .map_err(|error| format!("{}: {error}", path.display()))?;
    Ok(path)
}

/// What to tell the player at the end.
fn done(choices: &Choices, vpk: Option<&Path>, card_bytes: u64, is_new: bool) -> String {
    let mut steps = Vec::new();
    let head = if choices.is_card {
        steps.push("Close the USB connection in VitaShell.".to_owned());
        "The game is on the memory card.".to_owned()
    } else {
        let size = gigabytes(card_bytes);
        steps.push(format!(
            "Connect the Vita with VitaShell, by USB or FTP. Its memory card needs {size} free."
        ));
        steps.push(format!(
            "Copy the folder {} to the top of the memory card (ux0:). If it asks, let it join the folder already there.",
            choices.out.join("data").display()
        ));
        if let Some(vpk) = vpk {
            steps.push(format!(
                "Copy {} to the top of the memory card too.",
                vpk.display()
            ));
        }
        format!("The converted game takes {size}.")
    };
    if vpk.is_some() {
        steps.push(format!(
            "On the Vita, open ux0: in VitaShell and choose {VPK} to install it. You can delete that file afterwards."
        ));
        steps.push("Start Dies irae from the home screen.".to_owned());
    } else {
        steps.push(NO_VPK.to_owned());
    }
    let steps: Vec<String> = (1..)
        .zip(steps)
        .map(|(number, step)| format!("{number}. {step}"))
        .collect();
    let opening = if is_new {
        "Done."
    } else {
        "Every file was already there and whole, so none was converted again."
    };
    format!(
        "\n{opening} {head}\n\nWhat to do next:\n{}\n\n{BUY_THE_ROUTES}",
        steps.join("\n")
    )
}

/// Rounded up to a tenth, so what the player frees is enough.
fn gigabytes(bytes: u64) -> String {
    let tenths = bytes.div_ceil(100_000_000);
    format!("{}.{} GB", tenths / 10, tenths % 10)
}

/// The line of progress on the screen, rewritten in place.
#[derive(Default)]
struct Line {
    step: Option<Step>,
    shown: Option<Instant>,
}

impl Line {
    fn show(&mut self, step: Step, progress: Progress) {
        let ends = progress.done == progress.total;
        let fresh = self
            .shown
            .is_some_and(|shown| shown.elapsed() < Duration::from_millis(200));
        if self.step == Some(step) && fresh && !ends {
            return;
        }
        self.step = Some(step);
        self.shown = Some(Instant::now());
        // The spaces cover what a longer line left.
        print!("\r{:<78}", text(step, progress));
        if ends {
            println!();
        }
        let _ = std::io::stdout().flush();
    }
}

fn text(step: Step, progress: Progress) -> String {
    let name = match step {
        Step::Game => "Part 1 of 4, story and sound",
        Step::Pictures => "Part 2 of 4, pictures",
        Step::Movies => "Part 3 of 4, movies",
        Step::Manifest => "Part 4 of 4, checking the files",
    };
    let left = match progress.left.filter(|_| progress.done < progress.total) {
        None => String::new(),
        Some(left) if left < Duration::from_secs(60) => ", under a minute left".to_owned(),
        Some(left) => format!(", about {} min left", left.as_secs().div_ceil(60)),
    };
    format!("{name}: {} of {}{left}", progress.done, progress.total)
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use install::{Progress, Step};

    /// `convert` and `write_vpk` write to the same two paths.
    #[test]
    fn the_card_question_names_both_places_the_converter_writes() {
        let card = std::path::Path::new("card");
        let question = super::card_question(card);
        for path in [super::game_folder(card), super::vpk_file(card)] {
            assert!(
                question.contains(&format!("{}. ", path.display())),
                "{question}"
            );
        }
    }

    #[test]
    fn progress_reads_as_plain_text() {
        let at = |done, left: Option<u64>| {
            super::text(
                Step::Pictures,
                Progress {
                    done,
                    total: 10,
                    left: left.map(Duration::from_secs),
                },
            )
        };
        assert_eq!(at(0, None), "Part 2 of 4, pictures: 0 of 10");
        assert_eq!(
            at(3, Some(90)),
            "Part 2 of 4, pictures: 3 of 10, about 2 min left"
        );
        assert_eq!(
            at(9, Some(5)),
            "Part 2 of 4, pictures: 9 of 10, under a minute left"
        );
        assert_eq!(at(10, Some(0)), "Part 2 of 4, pictures: 10 of 10");
    }

    #[test]
    fn the_last_message_names_the_vpk_only_when_there_is_one() {
        let choices = |is_card| super::Choices {
            steam: "steam".into(),
            patch: "patch".into(),
            out: "out".into(),
            is_card,
        };
        let vpk = std::path::Path::new("out").join(super::VPK);
        let folder = super::done(&choices(false), Some(&vpk), 1, true);
        assert!(
            folder.contains(&format!("3. Copy {}", vpk.display())),
            "{folder}"
        );
        assert!(folder.contains("5. Start Dies irae"), "{folder}");
        let card = super::done(&choices(true), Some(&vpk), 1, true);
        assert!(card.contains("2. On the Vita, open ux0:"), "{card}");
        let again = super::done(&choices(false), Some(&vpk), 1, false);
        assert!(again.contains("already there"), "{again}");
        let none = super::done(&choices(false), None, 1, true);
        assert!(none.contains(super::NO_VPK), "{none}");
        assert!(!none.contains(super::VPK), "{none}");
        for text in [folder, card, again, none] {
            assert_eq!(text.matches(super::BUY_THE_ROUTES).count(), 1, "{text}");
        }
    }

    #[test]
    fn the_space_to_free_is_rounded_up() {
        assert_eq!(super::gigabytes(4_285_730_790), "4.3 GB");
        assert_eq!(super::gigabytes(1), "0.1 GB");
    }
}

//! `marie-converter`: the program a player runs on a PC to make the folder their Vita plays from.
//!
//! Started with no option, as by a double-click, it finds the game in Steam, asks for what it cannot find in windows,
//! and waits for Enter before its own window closes. With options it opens no window. The work is `install`'s.

mod card;
mod steam;

use std::io::{IsTerminal as _, Write as _};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use install::movie::Encoder;
use install::{Progress, Step};
use rfd::{FileDialog, MessageButtons, MessageDialog, MessageDialogResult};

const TITLE: &str = "Marie converter";

const HELP: &str = "\
Converts your own copy of Dies irae ~Amantes amentes~ for Marie on the PS Vita.

Start it with no options to be asked for what it cannot find by itself.

Options, for running it without windows:
  --steam <folder>  The game's folder, the one with data1.dat. Without it, Steam's libraries are searched.
  --patch <file>    data4.dat of the free English 18+ patch. Without it, the one in the game's folder is used.
  --out <folder>    Where to write. The memory card's own drive works too. Needed with the other options.
  --help            Shows this text.";

/// The game's own folder on the memory card, under `ux0:` as under the folder the player picks.
const ON_CARD: &str = "data/marie/dies-irae";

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
    let encoder = encoder();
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
    convert(&choices, &options.pictures, &encoder)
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

fn confirm_card(card: &Path) -> bool {
    let question = format!(
        "A PS Vita's memory card is connected at {}. Write the game straight to it?\n\nIt goes into {}. Nothing else \
         on the card changes. Choose No to pick another folder.",
        card.display(),
        card.join(ON_CARD).display()
    );
    println!("{question}");
    MessageDialog::new()
        .set_title(TITLE)
        .set_description(question)
        .set_buttons(MessageButtons::YesNo)
        .show()
        == MessageDialogResult::Yes
}

fn pick_out() -> Option<PathBuf> {
    println!("Choose a folder to write the converted game into. It needs about 4.3 GB free.");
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

/// `FFmpeg`'s programs beside this one, else those on `PATH`.
fn encoder() -> Encoder {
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
    let folder = choices.out.join(ON_CARD);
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
    Ok(if choices.is_card {
        "\nDone. The game is on the memory card.\n\nWhat to do next:\n1. Close the USB connection in VitaShell.\n\
             2. Install MARIE0001.vpk with VitaShell, if you have not yet.\n3. Start Marie from the home screen."
            .to_owned()
    } else {
        format!(
            "\nDone. The converted game takes {}.\n\nWhat to do next:\n1. Connect the Vita with VitaShell, by USB or \
             FTP. Its memory card needs {} free.\n2. Copy the folder {} to the top of the memory card (ux0:). If it \
             asks, let it join the folder already there.\n3. Install MARIE0001.vpk with VitaShell, if you have not \
             yet.\n4. Start Marie from the home screen.",
            gigabytes(written.card_bytes),
            gigabytes(written.card_bytes),
            choices.out.join("data").display()
        )
    })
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
    fn the_space_to_free_is_rounded_up() {
        assert_eq!(super::gigabytes(4_285_730_790), "4.3 GB");
        assert_eq!(super::gigabytes(1), "0.1 GB");
    }
}

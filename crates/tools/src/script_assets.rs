//! The files the script's commands name, resolved as marie's desktop loader resolves them, for `tools script-sweep`.
//! A name marie finds no file for is drawn or played as nothing, with only a log line. Each such name is split by
//! whether a file of that stem sits elsewhere in the archives (another folder, extension or dress: a candidate for a PC
//! lookup rule marie lacks) or nowhere (missing on the PC too). Names leave the report only as hashes.

use std::collections::{BTreeMap, BTreeSet, HashSet};

use format::svg::{self, Picture};
use format::tf::Transform;
use natives::{Command, LayerSource};
use res::picture::{self, Kind};

/// What a command asks for: `(kind, name)`. Characters are `name/dress/expression`.
pub fn requests(command: &Command) -> Vec<(&'static str, String)> {
    match command {
        Command::Cg { src, mask, .. } => {
            let mut asked = Vec::new();
            if src != "black" {
                asked.push(("cg", src.clone()));
            }
            asked.extend(mask.iter().map(|mask| ("mask", mask.clone())));
            asked
        }
        Command::Movie { src } => vec![("movie", src.clone())],
        Command::Layer {
            src: Some(LayerSource::Picture(src)),
            ..
        } => vec![("layer", src.clone())],
        Command::Char {
            name,
            dress: Some(dress),
            expression,
            ..
        }
        | Command::Layer {
            src:
                Some(LayerSource::Chara {
                    name,
                    expression,
                    dress: Some(dress),
                }),
            ..
        } => vec![("char", format!("{name}/{dress}/{expression}"))],
        Command::Char {
            name, dress: None, ..
        }
        | Command::Layer {
            src: Some(LayerSource::Chara {
                name, dress: None, ..
            }),
            ..
        } => vec![("char without a dress", name.clone())],
        Command::Voice { name } => vec![("voice", name.clone())],
        Command::Se { src, .. } => vec![("se", src.clone())],
        Command::Sound { src: Some(src), .. } => vec![("music", src.clone())],
        Command::Effect { src } => vec![("ef", src.clone())],
        Command::MessageFrame { src: Some(src), .. } => vec![("msgframe", src.clone())],
        _ => Vec::new(),
    }
}

/// Why marie shows or plays nothing for a name.
#[derive(Debug, PartialEq, Eq)]
pub enum Gap {
    /// No file at the path marie builds.
    NoFile,
    /// The file is there but marie's reader takes another (an SVG shape it does not read, an image href absent).
    Unread(&'static str),
    /// Marie has nothing for it (a `<char>` with no dress, an `<ef>` with no builder).
    Unbuilt,
}

/// The archive's paths as the merged index folds them, for lookups by path and by file stem.
pub struct Files<'a> {
    paths: HashSet<&'a str>,
    /// Lowercased stem -> lowercased paths.
    stems: BTreeMap<String, Vec<String>>,
}

impl<'a> Files<'a> {
    pub fn new(paths: impl Iterator<Item = &'a str>) -> Self {
        let paths: HashSet<&str> = paths.collect();
        let mut stems: BTreeMap<String, Vec<String>> = BTreeMap::new();
        for path in &paths {
            let lower = path.to_lowercase();
            stems
                .entry(stem(&lower).to_owned())
                .or_default()
                .push(lower);
        }
        Self { paths, stems }
    }

    /// The archive index's own match: ASCII case and `\\` against `/` folded (`format::libp`).
    fn exists(&self, path: &str) -> bool {
        self.paths
            .contains(path.to_ascii_lowercase().replace('\\', "/").as_str())
    }

    /// Whether a file named like `name`'s last part sits anywhere (for a character: in its own folder, any dress).
    pub fn elsewhere(&self, kind: &str, name: &str) -> bool {
        let lower = name.to_lowercase();
        let (file, _) = format::screen::split_query(&lower);
        let last = file.rsplit('/').next().unwrap_or(file);
        let Some(candidates) = self.stems.get(last) else {
            return false;
        };
        match kind {
            "char without a dress" => false,
            "char" => {
                let character = file.split('/').next().unwrap_or(file);
                let folder = format!("data/picture/chara/{character}/");
                candidates.iter().any(|path| path.starts_with(&folder))
            }
            _ => !candidates.is_empty(),
        }
    }

    /// Whether marie resolves `(kind, name)` to something it shows or plays; `read` gives a file's bytes.
    pub fn resolve(
        &self,
        kind: &str,
        name: &str,
        read: &mut impl FnMut(&str) -> Option<Vec<u8>>,
    ) -> Result<(), Gap> {
        match kind {
            "cg" | "layer" => self.layer(name, read),
            "movie" => self.flat(name, read),
            "char" => self.svg(&format!("data/picture/chara/{name}.svg"), read),
            "char without a dress" => Err(Gap::Unbuilt),
            "mask" => self.file(&format!("data/picture/mask/{name}.png")),
            "voice" => name.get(2..4).map_or(Err(Gap::NoFile), |folder| {
                self.file(&format!("data/voice/{folder}/{name}.ogg"))
            }),
            "se" => self.file(&format!("data/se/{name}.ogg")),
            "music" => self.file(&format!("data/bgm/{name}.ogg")),
            "ef" => engine::effect_built(name).then_some(()).ok_or(Gap::Unbuilt),
            "msgframe" => self.file(&format!("data/{}", engine::message_window::svg_path(name))),
            _ => Ok(()),
        }
    }

    fn file(&self, path: &str) -> Result<(), Gap> {
        self.exists(path).then_some(()).ok_or(Gap::NoFile)
    }

    /// `Pictures::picture`: the PC's search order on the name as given, query and all.
    fn flat(&self, name: &str, read: &mut impl FnMut(&str) -> Option<Vec<u8>>) -> Result<(), Gap> {
        match picture::find(name, |path| self.exists(path)) {
            None => Err(Gap::NoFile),
            Some((path, Kind::Svg)) => self.svg(&path, read),
            Some(_) => Ok(()),
        }
    }

    /// `story_source`, for `<cg>` and `<layer>`: a story SVG by the name without its query, else the flat picture.
    fn layer(&self, src: &str, read: &mut impl FnMut(&str) -> Option<Vec<u8>>) -> Result<(), Gap> {
        if self.story_svg(src, read).is_some() {
            return Ok(());
        }
        self.flat(src, read)
    }

    /// The text of the story SVG a `<cg>` or `<layer>` of `src` shows, by the name without its query.
    pub fn story_svg(
        &self,
        src: &str,
        read: &mut impl FnMut(&str) -> Option<Vec<u8>>,
    ) -> Option<String> {
        let (name, _) = format::screen::split_query(src);
        let Some((path, Kind::Svg)) = picture::find(name, |path| self.exists(path)) else {
            return None;
        };
        let text = read(&path).and_then(|bytes| String::from_utf8(bytes).ok())?;
        svg::story(&text).then_some(text)
    }

    /// `decode_svg`: a picture SVG's one image, which must sit at its href.
    fn svg(&self, path: &str, read: &mut impl FnMut(&str) -> Option<Vec<u8>>) -> Result<(), Gap> {
        if !self.exists(path) {
            return Err(Gap::NoFile);
        }
        let bytes = read(path).ok_or(Gap::Unread("unreadable"))?;
        match svg::picture(&bytes, Transform::IDENTITY) {
            None => Err(Gap::Unread("SVG shape not read")),
            Some(Picture::Fill { .. }) => Ok(()),
            Some(Picture::Image { href, .. }) => {
                let dir = path.rsplit_once('/').map_or("", |(dir, _)| dir);
                let image = format!("{dir}/{}", href.trim_start_matches("./"));
                self.exists(&image)
                    .then_some(())
                    .ok_or(Gap::Unread("image href absent"))
            }
        }
    }
}

fn stem(path: &str) -> &str {
    let file = path.rsplit('/').next().unwrap_or(path);
    file.rsplit_once('.').map_or(file, |(stem, _)| stem)
}

/// A stable short id for a name, so reports carry no game names (FNV-1a, 32 bits).
pub fn id(name: &str) -> String {
    let hash = name.bytes().fold(0x811c_9dc5_u32, |hash, byte| {
        (hash ^ u32::from(byte)).wrapping_mul(0x0100_0193)
    });
    format!("{hash:08x}")
}

/// `(kind, name)` -> label -> calls.
pub type Asked = BTreeMap<(&'static str, String), BTreeMap<String, u64>>;

/// The report's lines: per kind and gap, how many names, calls and labels (in play), then one line per name by id.
pub fn render(
    files: &Files<'_>,
    all: &Asked,
    play: &Asked,
    reached: &BTreeSet<&str>,
    read: &mut impl FnMut(&str) -> Option<Vec<u8>>,
) -> String {
    use std::fmt::Write as _;
    let mut totals: BTreeMap<(&str, String, &str), [u64; 5]> = BTreeMap::new();
    let mut lines = String::new();
    let mut asked: BTreeSet<&(&'static str, String)> = all.keys().collect();
    asked.extend(play.keys());
    for key in asked {
        let (kind, name) = key;
        let Err(gap) = files.resolve(kind, name, read) else {
            continue;
        };
        let pc = if matches!(gap, Gap::Unread(_)) {
            "the file is there (marie reads it another way than the PC)"
        } else if gap == Gap::Unbuilt {
            "marie builds nothing for the name (what the PC shows is not read)"
        } else if files.elsewhere(kind, name) {
            "a file of that name elsewhere (the PC may find it)"
        } else {
            "no file of that name anywhere (missing on the PC too)"
        };
        let gap = format!("{gap:?}");
        let by_label = all.get(key);
        let calls: u64 = by_label.map_or(0, |labels| labels.values().sum());
        let labels = by_label.map_or(0, BTreeMap::len) as u64;
        let in_play = by_label.map_or(0, |labels| {
            labels
                .keys()
                .filter(|label| reached.contains(label.as_str()))
                .count()
        }) as u64;
        let play_calls: u64 = play.get(key).map_or(0, |labels| labels.values().sum());
        let first: Vec<&str> = by_label.map_or_else(Vec::new, |labels| {
            labels.keys().take(4).map(String::as_str).collect()
        });
        let _ = writeln!(
            lines,
            "{kind}\t{}\t{gap}\t{pc}\t{calls}\t{labels}\t{in_play}\t{play_calls}\t{}",
            id(name),
            first.join(",")
        );
        let total = totals.entry((kind, gap, pc)).or_default();
        for (sum, add) in total
            .iter_mut()
            .zip([1, calls, labels, in_play, play_calls])
        {
            *sum += add;
        }
    }
    let mut text = String::from(
        "asset gaps: kind\tgap\twhere\tnames\tcalls(all starts)\tlabels\tlabels reached in play\tcalls(play walk)\n",
    );
    for ((kind, gap, pc), [names, calls, labels, in_play, play_calls]) in &totals {
        let _ = writeln!(
            text,
            "{kind}\t{gap}\t{pc}\t{names}\t{calls}\t{labels}\t{in_play}\t{play_calls}"
        );
    }
    text.push_str("asset gap names: kind\tid\tgap\twhere\tcalls(all starts)\tlabels\tlabels reached in play\tcalls(play walk)\tfirst labels\n");
    text + &lines
}

#[cfg(test)]
mod tests {
    use super::{Files, Gap, requests};
    use natives::Command;

    fn files() -> Files<'static> {
        Files::new(
            [
                "data/picture/bg/sky.dzi",
                "data/picture/event/room.dzi",
                "data/picture/event/anim.svg",
                "data/picture/chara/a/d1/01.svg",
                "data/picture/chara/a/d1/01.dzi",
                "data/picture/chara/a/d2/02.svg",
                "data/se/hit.ogg",
                "data/voice/ab/v_ab0001.ogg",
            ]
            .into_iter(),
        )
    }

    fn resolve(files: &Files<'_>, command: &Command) -> Vec<Result<(), Gap>> {
        let mut read = |path: &str| {
            match path {
            "data/picture/chara/a/d1/01.svg" => Some(
                br#"<svg width="800" height="600"><image xlink:href="01.dzi" width="800" height="600"/></svg>"#.to_vec(),
            ),
            "data/picture/event/anim.svg" => Some(
                br#"<svg width="800" height="600"><image xlink:href="./{$id}.png"/><image xlink:href="b.png"/></svg>"#.to_vec(),
            ),
            _ => None,
        }
        };
        requests(command)
            .iter()
            .map(|(kind, name)| files.resolve(kind, name, &mut read))
            .collect()
    }

    #[test]
    fn a_name_marie_finds_no_file_for_is_a_gap_in_any_case() {
        let files = files();
        let cg = |src: &str| Command::Cg {
            src: src.to_owned(),
            mask: Some("none".to_owned()),
            ms: 0,
            hide: false,
            shade: false,
        };
        assert_eq!(resolve(&files, &cg("sky")), [Ok(()), Err(Gap::NoFile)]);
        assert_eq!(
            resolve(&files, &cg("ROOM"))[0],
            Ok(()),
            "the index folds case"
        );
        assert_eq!(resolve(&files, &cg("room2"))[0], Err(Gap::NoFile));
        assert_eq!(
            resolve(&files, &cg("anim?id=7"))[0],
            Ok(()),
            "a story SVG draws as a <layer> of it does"
        );
        assert!(files.elsewhere("cg", "sky"));
        assert!(!files.elsewhere("mask", "none"));
    }

    #[test]
    fn a_character_resolves_through_its_svg_and_one_without_a_dress_is_unbuilt() {
        let files = files();
        let chara = |dress: Option<&str>, expression: &str| Command::Char {
            name: "a".to_owned(),
            dress: dress.map(str::to_owned),
            expression: expression.to_owned(),
            place: None,
            ms: 0,
        };
        assert_eq!(resolve(&files, &chara(Some("d1"), "01")), [Ok(())]);
        assert_eq!(
            resolve(&files, &chara(Some("d1"), "02")),
            [Err(Gap::NoFile)]
        );
        assert!(files.elsewhere("char", "a/d1/02"), "02 is in dress d2");
        assert_eq!(resolve(&files, &chara(None, "01")), [Err(Gap::Unbuilt)]);
    }

    #[test]
    fn sounds_resolve_by_their_folders() {
        let files = files();
        let voice = |name: &str| Command::Voice {
            name: name.to_owned(),
        };
        assert_eq!(resolve(&files, &voice("v_ab0001")), [Ok(())]);
        assert_eq!(resolve(&files, &voice("v_ab0002")), [Err(Gap::NoFile)]);
        let effect = |src: &str| Command::Effect {
            src: src.to_owned(),
        };
        assert_eq!(resolve(&files, &effect("effect1")), [Ok(())]);
        assert_eq!(resolve(&files, &effect("effect9")), [Err(Gap::Unbuilt)]);
    }
}

//! Where a script's picture name lives: the PC's lookup order, read from the reference traces
//! (`picture/bg/` then `picture/event/`, each trying `.svg`, `.png`, `.dzi`, `.webm`, `.mpg`).

const DIRS: [&str; 2] = ["data/picture/bg", "data/picture/event"];

/// What kind of file a picture name resolved to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Svg,
    Png,
    Dzi,
    Movie,
}

const EXTENSIONS: [(&str, Kind); 5] = [
    ("svg", Kind::Svg),
    ("png", Kind::Png),
    ("dzi", Kind::Dzi),
    ("webm", Kind::Movie),
    ("mpg", Kind::Movie),
];

/// The first path, in the PC's order, for which `exists` holds.
pub fn find(name: &str, exists: impl Fn(&str) -> bool) -> Option<(String, Kind)> {
    DIRS.iter()
        .flat_map(|dir| {
            EXTENSIONS
                .iter()
                .map(move |&(extension, kind)| (format!("{dir}/{name}.{extension}"), kind))
        })
        .find(|(path, _)| exists(path))
}

#[cfg(test)]
mod tests {
    use super::{Kind, find};

    #[test]
    fn bg_before_event_and_svg_before_dzi() {
        let files = [
            "data/picture/event/a.dzi",
            "data/picture/bg/a.dzi",
            "data/picture/event/white.svg",
            "data/picture/event/white.dzi",
            "data/picture/event/mv.webm",
        ];
        let exists = |path: &str| files.contains(&path);
        assert_eq!(
            find("a", exists),
            Some(("data/picture/bg/a.dzi".to_owned(), Kind::Dzi))
        );
        assert_eq!(
            find("white", exists),
            Some(("data/picture/event/white.svg".to_owned(), Kind::Svg))
        );
        assert_eq!(
            find("mv", exists),
            Some(("data/picture/event/mv.webm".to_owned(), Kind::Movie))
        );
        assert_eq!(find("none", exists), None);
    }
}

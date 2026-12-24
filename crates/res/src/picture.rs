//! Where a script's picture name lives: the PC's lookup order, read from the reference traces
//! (`picture/bg/` then `picture/event/`, each trying `.svg`, `.png`, `.dzi`, `.webm`, `.mpg`).

use format::tf::{self, Aspect, Framing, Transform};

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

/// The transform the PC writes onto picture SVG `path`'s image in the `aspect` mode: that line of the picture's `.tf`
/// sidecar, read through `read` when `exists` holds for it, else `None`.
///
/// # Errors
/// When the sidecar cannot be read or parsed.
pub fn framing(
    path: &str,
    aspect: Aspect,
    exists: impl Fn(&str) -> bool,
    read: impl FnOnce(&str) -> Result<Vec<u8>, String>,
) -> Result<Option<Transform>, String> {
    let sidecar = tf::sidecar(path);
    if !exists(&sidecar) {
        return Ok(None);
    }
    let framing =
        Framing::parse(&read(&sidecar)?).map_err(|error| format!("{sidecar}: {error}"))?;
    Ok(Some(framing.line(aspect)))
}

#[cfg(test)]
mod tests {
    use format::svg::{self, Picture};
    use format::tf::{Aspect, Transform};

    use super::{Kind, find, framing};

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

    /// Catalogue row 11: a picture SVG is placed through its `.tf` sidecar's 16:9 line, in DZI pixels inside the
    /// wrapper's `scale(0.5)`, as the PC's `applyTransform` writes it onto the image.
    #[test]
    fn a_picture_is_framed_by_its_sidecar_16_9_line() {
        let files = [
            (
                "data/picture/bg/a.tf",
                "16:9,translate(0 48)\r\n4:3,scale(1.000000) translate(0 0)\r\n",
            ),
            (
                "data/picture/event/p.tf",
                "16:9,position(-4 -3 3)\n4:3,translate(0 0)\n",
            ),
        ];
        let exists = |path: &str| files.iter().any(|(name, _)| *name == path);
        let read = |path: &str| {
            files
                .iter()
                .find(|(name, _)| *name == path)
                .map(|(_, text)| text.as_bytes().to_vec())
                .ok_or_else(|| format!("{path} absent"))
        };
        let framed = framing("data/picture/bg/a.svg", Aspect::Wide, exists, read).unwrap();
        let wrapper = "<svg width='800' height='600'><g transform='scale(0.5) translate(0 0)'><image id='image' \
                       x='0' y='0' width='1600' height='1200' xlink:href='./a.dzi'/></g></svg>";
        assert_eq!(
            svg::picture(wrapper.as_bytes(), framed.unwrap()),
            Some(Picture::Image {
                href: "./a.dzi",
                scale: [0.5; 2],
                offset: [0.0, 24.0],
                size: Some([1600.0, 1200.0]),
            })
        );
        assert_eq!(
            framing("data/picture/event/p.svg", Aspect::Wide, exists, read),
            Ok(Some(Transform::IDENTITY))
        );
        assert_eq!(
            framing("data/picture/bg/none.svg", Aspect::Wide, exists, read),
            Ok(None)
        );
    }
}

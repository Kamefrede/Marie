//! The blurred pictures the script shows: a pack job per (DZI, blur amount) pair, each packed blurred as the PC blurs
//! its DIB at load (`MALIE_CGFILTER`'s `blur <n>`).

use std::collections::BTreeSet;

use format::exec::Exec;
use format::svg;
use format::tf::Transform;
use res::picture::{self, Kind};
use res::{Source as _, Storage, Vfs};

use crate::Job;

/// A pack job per (DZI, blur amount) pair [`blur_pairs`] finds.
///
/// Only the listed DZIs' or pictures' when `pictures` is not empty. A pair whose picture has no DZI (`black`, a PNG)
/// is left out: the engine draws it sharp.
///
/// # Errors
/// When the script cannot be read, or a blurred picture cannot be read or is not one picture.
pub fn blurred_jobs(vfs: &Vfs<impl Storage>, pictures: &[String]) -> Result<Vec<Job>, String> {
    let mut jobs = Vec::new();
    for (name, amount) in blur_pairs(&crate::script(vfs)?) {
        let Some((path, dzi)) = blurred_dzi(vfs, &name)? else {
            continue;
        };
        if !pictures.is_empty()
            && !pictures.iter().any(|listed| {
                listed.eq_ignore_ascii_case(&dzi) || listed.eq_ignore_ascii_case(&path)
            })
        {
            continue;
        }
        let blur = amount
            .parse()
            .map_err(|_| format!("blur amount {amount} of {name} is not a number"))?;
        jobs.push(Job {
            dzi,
            level: 0,
            blur: Some(blur),
        });
    }
    Ok(jobs)
}

/// The DZI picture `name` blurs: itself, or a picture SVG's one image, which the PC blurs (`<image>.dzi@filter`)
/// before the SVG places it, after the picture's own archive path. `None` for a fill or a PNG, which the engine draws
/// sharp.
fn blurred_dzi(vfs: &Vfs<impl Storage>, name: &str) -> Result<Option<(String, String)>, String> {
    let Some((path, kind)) = picture::find(name, |path| vfs.lookup(path).is_some()) else {
        return Ok(None);
    };
    match kind {
        Kind::Dzi => Ok(Some((path.clone(), path))),
        Kind::Svg => {
            let entry = vfs.lookup(&path).ok_or_else(|| format!("{path}: gone"))?;
            let len =
                usize::try_from(entry.read_len()).map_err(|_| format!("{path}: too large"))?;
            let bytes = vfs.read(entry, 0, len)?;
            if bytes.windows(8).any(|window| window == b"<animate") {
                return Err(format!("{path}: blurred, but animated"));
            }
            let shape = svg::picture(&bytes, Transform::IDENTITY)
                .ok_or_else(|| format!("{path}: blurred, but not one picture"))?;
            let svg::Picture::Image { href, .. } = shape else {
                return Ok(None);
            };
            let dir = path.rsplit_once('/').map_or("", |(dir, _)| dir);
            let dzi = format!("{dir}/{}", href.trim_start_matches("./"));
            Ok(Some((path, dzi)))
        }
        Kind::Png | Kind::Movie => Ok(None),
    }
}

/// Each (picture, blur amount) pair the script can show, read in code order: a `MALIE_CGFILTER` call whose literal is
/// `blur <n>` blurs the last `<cg>` named before it and every `<cg>` named after it until the next call. **Assumed**:
/// code order is play order (picture-filters-7 counted 28 pairs this way; unverified where a label starts under a
/// blur).
fn blur_pairs(exec: &Exec) -> BTreeSet<(String, String)> {
    let Some(filter) = exec.function("MALIE_CGFILTER") else {
        return BTreeSet::new();
    };
    let text = |offset: u32| {
        exec.data_utf16(offset)
            .map_or_else(String::new, |units| String::from_utf16_lossy(&units))
    };
    let code = &exec.code;
    let id = filter.id.to_le_bytes();
    let mut pairs = BTreeSet::new();
    let mut shown = None;
    let mut blur: Option<String> = None;
    for at in 0..code.len().saturating_sub(5) {
        let string = match code[at] {
            0x0C => Some(u32::from_le_bytes([
                code[at + 1],
                code[at + 2],
                code[at + 3],
                code[at + 4],
            ])),
            0x0A => Some(u32::from(u16::from_le_bytes([code[at + 1], code[at + 2]]))),
            _ => None,
        };
        for name in string.map(text).as_deref().map_or_else(Vec::new, cg_names) {
            if let Some(amount) = &blur {
                pairs.insert((name.clone(), amount.clone()));
            }
            shown = Some(name);
        }
        if code[at] != 0x2D || code[at + 1..at + 5] != id {
            continue;
        }
        let literal = [
            (at >= 5 && code[at - 5] == 0x0C).then(|| {
                u32::from_le_bytes([code[at - 4], code[at - 3], code[at - 2], code[at - 1]])
            }),
            (at >= 3 && code[at - 3] == 0x0A)
                .then(|| u32::from(u16::from_le_bytes([code[at - 2], code[at - 1]]))),
            (at >= 2 && code[at - 2] == 0x09).then(|| u32::from(code[at - 1])),
        ]
        .into_iter()
        .flatten()
        .map(text)
        .find(|literal| {
            literal.is_empty()
                || ["col ", "blur ", "inv "]
                    .iter()
                    .any(|kind| literal.starts_with(kind))
        })
        .unwrap_or_default();
        blur = literal
            .strip_prefix("blur ")
            .map(|amount| amount.trim().to_owned());
        if let (Some(amount), Some(name)) = (&blur, &shown) {
            pairs.insert((name.clone(), amount.clone()));
        }
    }
    pairs.retain(|(name, _)| name != "black");
    pairs
}

/// The `src` of every `<cg` tag in `text`.
fn cg_names(text: &str) -> Vec<String> {
    let mut names = Vec::new();
    let mut rest = text;
    while let Some(start) = rest.find("<cg") {
        let tag = &rest[start
            ..rest[start..]
                .find('>')
                .map_or(rest.len(), |end| start + end)];
        if let Some(src) = tag.find("src=") {
            let value = tag[src + 4..].trim_start_matches(['\'', '"']);
            let end = value.find(['\'', '"', ' ', '>']).unwrap_or(value.len());
            names.push(value[..end].to_owned());
        }
        rest = &rest[start + 3..];
    }
    names
}

#[cfg(test)]
mod tests {
    use format::exec::{Exec, Function};

    use super::blur_pairs;

    const CG_FILTER: u32 = 61;

    /// Code that pushes each string in turn, and calls `MALIE_CGFILTER` after each one marked `true`.
    fn exec(steps: &[(&str, bool)]) -> Exec {
        let mut data = Vec::new();
        let mut code = Vec::new();
        for &(text, call) in steps {
            let at = u16::try_from(data.len()).unwrap();
            data.extend(text.encode_utf16().chain([0]).flat_map(u16::to_le_bytes));
            code.push(0x0A);
            code.extend(at.to_le_bytes());
            if call {
                code.push(0x2D);
                code.extend(CG_FILTER.to_le_bytes());
            }
        }
        code.extend([0x05; 8]);
        Exec {
            variables: Vec::new(),
            memory_size: 16,
            functions: vec![Function {
                name: "MALIE_CGFILTER".into(),
                id: CG_FILTER,
                offset: 0,
            }],
            labels: Vec::new(),
            data,
            code,
            message_index: Vec::new(),
            messages: Vec::new(),
        }
    }

    #[test]
    fn pairs_a_blur_with_the_shown_cg_and_the_cgs_under_it() {
        let exec = exec(&[
            ("<cg src='p' time='500'>", false),
            ("blur 1", true),
            ("blur 2", true),
            ("<cg src='q'>", false),
            ("<cg src='black'>", false),
            ("", true),
            ("<cg src='r'>", false),
            ("inv 100", true),
            ("<cg src='s'>", false),
        ]);
        let pairs = blur_pairs(&exec);
        let pairs: Vec<(&str, &str)> = pairs
            .iter()
            .map(|(name, amount)| (name.as_str(), amount.as_str()))
            .collect();
        assert_eq!(pairs, [("p", "1"), ("p", "2"), ("q", "2")]);
    }
}

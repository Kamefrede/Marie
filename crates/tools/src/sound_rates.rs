//! `tools sound-rates <game-dir>`: counts the sample rates and channel counts of every Ogg Vorbis file under
//! `data/bgm`, `data/se` and `data/voice`, read from each file's Vorbis identification header, and lists the files
//! not at 44.1 kHz. With names after the folder, prints instead each named file's length, from its last page's granule.

use std::collections::BTreeMap;
use std::path::Path;

use crate::archives::Archives;

/// The Ogg page header and segment table, then the identification packet up to its sample rate.
const HEAD: usize = 27 + 255 + 16;

pub fn run(args: &[String]) -> Result<(), String> {
    let [dir, names @ ..] = args else {
        return Err("usage: tools sound-rates <game-dir> [<name>...]".to_owned());
    };
    let archives = Archives::open(Path::new(dir))?;
    if !names.is_empty() {
        return lengths(&archives, names);
    }
    let mut counts: BTreeMap<(&str, u32, u8), usize> = BTreeMap::new();
    let mut unreadable = 0;
    let paths: Vec<String> = archives.paths().map(str::to_owned).collect();
    for path in &paths {
        let Some(kind) = ["data/bgm/", "data/se/", "data/voice/"]
            .into_iter()
            .find(|kind| {
                path.starts_with(kind)
                    && Path::new(path)
                        .extension()
                        .is_some_and(|extension| extension.eq_ignore_ascii_case("ogg"))
            })
        else {
            continue;
        };
        let Some((rate, channels)) = identification(&archives.read_head(path, HEAD)?) else {
            println!("unreadable header: {path}");
            unreadable += 1;
            continue;
        };
        if rate != 44_100 {
            println!("not 44.1 kHz: {path} {rate}");
        }
        *counts.entry((kind, rate, channels)).or_default() += 1;
    }
    println!("folder,rate,channels,files");
    for ((kind, rate, channels), files) in counts {
        println!("{kind},{rate},{channels},{files}");
    }
    println!("unreadable,{unreadable}");
    Ok(())
}

/// The channel count and sample rate in the Vorbis identification header that opens the first Ogg page.
fn identification(head: &[u8]) -> Option<(u32, u8)> {
    if head.get(..4)? != b"OggS" {
        return None;
    }
    let segments = usize::from(*head.get(26)?);
    let packet = head.get(27 + segments..)?;
    if packet.get(..7)? != b"\x01vorbis" {
        return None;
    }
    let channels = *packet.get(11)?;
    let rate = u32::from_le_bytes(packet.get(12..16)?.try_into().ok()?);
    Some((rate, channels))
}

/// Each named sound's length in ms: the last Ogg page's granule position over the sample rate.
fn lengths(archives: &Archives, names: &[String]) -> Result<(), String> {
    for name in names {
        let wanted = format!("/{name}.ogg");
        let Some(path) = archives
            .paths()
            .find(|path| path.to_ascii_lowercase().ends_with(&wanted))
            .map(str::to_owned)
        else {
            println!("{name}: no file");
            continue;
        };
        let bytes = archives.read(&path)?;
        let rate = identification(&bytes).map(|(rate, _)| rate);
        let last = bytes.windows(4).rposition(|window| window == b"OggS");
        let granule = last
            .and_then(|at| bytes.get(at + 6..at + 14))
            .and_then(|field| field.try_into().ok())
            .map(u64::from_le_bytes);
        match (rate, granule) {
            (Some(rate), Some(granule)) => {
                println!("{name}: {} ms", granule * 1000 / u64::from(rate));
            }
            _ => println!("{name}: unreadable"),
        }
    }
    Ok(())
}

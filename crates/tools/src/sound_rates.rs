//! `tools sound-rates <game-dir>`: counts the sample rates and channel counts of every Ogg Vorbis file under
//! `data/bgm`, `data/se` and `data/voice`, read from each file's Vorbis identification header, and lists the files
//! not at 44.1 kHz.

use std::collections::BTreeMap;
use std::path::Path;

use crate::archives::Archives;

/// The Ogg page header and segment table, then the identification packet up to its sample rate.
const HEAD: usize = 27 + 255 + 16;

pub fn run(dir: &Path) -> Result<(), String> {
    let archives = Archives::open(dir)?;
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

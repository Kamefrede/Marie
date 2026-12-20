//! Format flows on synthetic inputs. `real_data.rs` checks the same flows against the game archives.

use format::dzi::{self, Dzi};
use format::libp::{Entry, Error, Header, IndexBuilder};
use format::tf::{self, Framing, Transform};

enum Node {
    Dir(&'static str, u32, u32),
    File(&'static str, u32, u32),
}

/// A plaintext LIBP index: header, records, offset table.
fn index(nodes: &[Node], offsets: &[u32]) -> Vec<u8> {
    let mut bytes = b"LIBP".to_vec();
    for value in [
        u32::try_from(nodes.len()).unwrap(),
        u32::try_from(offsets.len()).unwrap(),
        0,
    ] {
        bytes.extend(value.to_le_bytes());
    }
    for node in nodes {
        let (name, flags, first, second) = match *node {
            Node::Dir(name, first, count) => (name, 0u16, first, count),
            Node::File(name, offset_index, size) => (name, 1u16, offset_index, size),
        };
        let mut field = [0u8; 0x16];
        field[..name.len()].copy_from_slice(name.as_bytes());
        bytes.extend(field);
        bytes.extend(flags.to_le_bytes());
        bytes.extend(first.to_le_bytes());
        bytes.extend(second.to_le_bytes());
    }
    for offset in offsets {
        bytes.extend(offset.to_le_bytes());
    }
    let header = Header::parse(bytes.first_chunk().unwrap()).unwrap();
    bytes.resize(usize::try_from(header.index_read_len()).unwrap(), 0);
    bytes
}

#[test]
fn later_archives_override_and_lookups_ignore_case() {
    let first = index(
        &[
            Node::Dir("", 1, 1),
            Node::Dir("Data", 2, 2),
            Node::File("a.png", 0, 5),
            Node::Dir("Sub", 4, 2),
            Node::File("X.webp", 1, 20),
            Node::File("y_with_twenty_one_chr", 2, 7),
        ],
        &[0, 1, 3],
    );
    let second = index(
        &[
            Node::Dir("", 1, 1),
            Node::Dir("data", 2, 1),
            Node::File("A.PNG", 0, 9),
        ],
        &[2],
    );

    let mut builder = IndexBuilder::new();
    builder.mount(&first).unwrap();
    builder.mount(&second).unwrap();
    let merged = builder.finish();

    // 16 + 6 * 32 + 3 * 4 = 220 bytes of index put the first archive's data at 0x400.
    assert_eq!(
        merged.lookup("DATA/SUB/x.WEBP"),
        Some(Entry {
            archive: 0,
            offset: 0x800,
            size: 20
        })
    );
    assert_eq!(
        merged.lookup("data\\sub\\x.webp"),
        Some(Entry {
            archive: 0,
            offset: 0x800,
            size: 20
        })
    );
    assert_eq!(
        merged.lookup("data/a.png"),
        Some(Entry {
            archive: 1,
            offset: 0xc00,
            size: 9
        })
    );
    assert_eq!(
        merged
            .lookup("data/sub/y_with_twenty_one_chr")
            .map(|e| e.offset),
        Some(0x1000)
    );
    assert_eq!(merged.lookup("data/sub"), None);
    assert_eq!(merged.lookup("data/b.png"), None);
    let paths: Vec<_> = merged.iter().map(|(path, _)| path).collect();
    assert_eq!(
        paths,
        [
            "data/a.png",
            "data/sub/x.webp",
            "data/sub/y_with_twenty_one_chr"
        ]
    );
    assert_eq!(
        Entry {
            archive: 0,
            offset: 0,
            size: 17
        }
        .read_len(),
        32
    );
}

#[test]
fn malformed_indices_are_refused_whole() {
    let looping = index(&[Node::Dir("", 1, 1), Node::Dir("data", 1, 1)], &[]);
    let past_end = index(&[Node::Dir("", 1, 1), Node::File("a", 4, 1)], &[0]);
    let truncated = &index(&[Node::Dir("", 1, 1), Node::File("a", 0, 1)], &[0])[..40];
    let good = index(&[Node::Dir("", 1, 1), Node::File("a", 0, 1)], &[0]);

    let mut builder = IndexBuilder::new();
    assert_eq!(builder.mount(&looping), Err(Error::BadRecord { record: 1 }));
    assert_eq!(
        builder.mount(&past_end),
        Err(Error::BadRecord { record: 1 })
    );
    assert_eq!(builder.mount(truncated), Err(Error::Truncated));
    assert_eq!(builder.mount(b"LIBQ0000000000000000"), Err(Error::BadMagic));
    builder.mount(&good).unwrap();
    let merged = builder.finish();
    assert_eq!(merged.len(), 1);
    assert_eq!(merged.lookup("a").map(|e| e.archive), Some(0));
}

#[test]
fn dzi_grids_keep_repeats_and_gaps() {
    let text = b"DZI\r\n600,300\r\n2\r\n3,2\r\np\\0\\00,p\\0\\01,p\\0\\01\r\n,p\\0\\03,\r\n2,1\r\np\\1\\00,p\\1\\01\r\n";
    let dzi = Dzi::parse(text).unwrap();
    assert_eq!((dzi.width, dzi.height, dzi.levels.len()), (600, 300, 2));
    let full = &dzi.levels[0];
    assert_eq!((full.cols, full.rows), (3, 2));
    assert_eq!(
        full.tiles,
        [
            Some("p\\0\\00"),
            Some("p\\0\\01"),
            Some("p\\0\\01"),
            None,
            Some("p\\0\\03"),
            None
        ]
    );
    assert_eq!(
        dzi::tile_stem("data/picture/p.dzi", "p\\1\\01"),
        "data/picture/tex/p/1/01"
    );

    let short_row = b"DZI\n600,300\n1\n3,1\na,b\n";
    assert_eq!(Dzi::parse(short_row).unwrap_err().line, 5);
    let missing_level = b"DZI\n600,300\n2\n1,1\na\n";
    assert!(Dzi::parse(missing_level).is_err());
}

#[test]
fn framing_composes_transforms_in_svg_order() {
    let affine = |scale, offset| Transform { scale, offset };
    let framing =
        Framing::parse(b"16:9,translate(0 48)\r\n4:3,scale(0.5) translate(10 -4)\r\n").unwrap();
    assert_eq!(framing.wide, affine([1.0, 1.0], [0.0, 48.0]));
    assert_eq!(framing.standard, affine([0.5, 0.5], [5.0, -2.0]));
    let zoomed =
        Framing::parse(b"16:9,translate(8 6) scale(1 2) translate(-8 -6)\n4:3,\n").unwrap();
    assert_eq!(zoomed.wide, affine([1.0, 2.0], [0.0, -6.0]));
    assert_eq!(zoomed.standard, affine([1.0, 1.0], [0.0, 0.0]));

    assert!(Framing::parse(b"16:9,translate(0 48)\n").is_err());
    assert!(Framing::parse(b"16:9,rotate(4)\n4:3,\n").is_err());
}

/// The PC's parser (0x664fc0) drops the whole list on any operation name outside its six, so it applies identity.
#[test]
fn framing_rejects_a_list_naming_an_operation_the_pc_lacks() {
    let placed = Framing::parse(b"16:9,position(1 2 3)\n4:3,translate(0 -1)\n").unwrap();
    assert_eq!(placed.wide, Transform::IDENTITY);
    assert_eq!(placed.standard.offset, [0.0, -1.0]);
    assert_eq!(
        tf::parse(0, "translate(0 42) position(1 2 3)"),
        Ok(Transform::IDENTITY)
    );
    assert_eq!(
        tf::parse(0, "rotate(4) position(1 2 3)"),
        Ok(Transform::IDENTITY)
    );
}

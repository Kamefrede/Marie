//! Prints `code_point advance_26_6` for each decimal code point on stdin, at the ppem in argv[2], font in argv[1].
use std::io::BufRead;

fn main() {
    let mut args = std::env::args().skip(1);
    let font = std::fs::read(args.next().expect("font")).expect("read font");
    let ppem = args.next().expect("ppem").parse().expect("ppem");
    let mut face = glyph::Face::new(std::sync::Arc::<[u8]>::from(font)).expect("face");
    face.set_pixel_size(ppem).expect("size");
    for line in std::io::stdin().lock().lines() {
        let code: u32 = line.expect("line").trim().parse().expect("code");
        let glyph = face.load(code).expect("load");
        println!("{code} {}", glyph.advance);
    }
}

//! No text is written over texels the last submitted frame reads: on the Vita such a write waits for the GPU.

use std::sync::Arc;

use format::exec::Exec;
use gfx::{DrawList, InFlight, Pass, Target, TextureId};
use scene::page::{BAKES_AHEAD, Logged, Shown, Story};
use scene::story::{OptionText, SHORT, Style};
use scene::text::{Align, Label, Labels, Reveal};
use scene::{Mark, Text};

/// Holds each texture's size and counts the writes that meet the last frame.
#[derive(Default)]
struct Gpu {
    sides: Vec<[u32; 2]>,
    in_flight: InFlight,
}

impl gfx::Renderer for Gpu {
    type Error = ();

    fn upload(&mut self, width: u32, height: u32, _: &[u8]) -> Result<TextureId, ()> {
        self.sides.push([width, height]);
        Ok(TextureId(u32::try_from(self.sides.len() - 1).unwrap()))
    }

    fn update(&mut self, texture: TextureId, _: &[u8]) -> Result<(), ()> {
        self.in_flight.updated(texture);
        Ok(())
    }

    fn write(
        &mut self,
        texture: TextureId,
        at: [u32; 2],
        size: [u32; 2],
        _: &[u8],
    ) -> Result<(), ()> {
        let whole = self.sides[texture.0 as usize];
        self.in_flight.written(texture, at, size, whole);
        Ok(())
    }

    fn bake_ahead(&mut self, _: TextureId, _: gfx::Filter) -> Result<(), ()> {
        Ok(())
    }

    fn submit(&mut self, list: &DrawList) -> Result<(), ()> {
        self.in_flight.submitted(list);
        Ok(())
    }

    fn read_frame(&mut self) -> Result<Vec<u8>, ()> {
        Ok(Vec::new())
    }
}

/// What a run draws its texts with.
struct Run {
    exec: Exec,
    story: Story,
    labels: Labels,
    gpu: Gpu,
}

impl Run {
    fn new(messages: &[String]) -> Self {
        let font: Arc<[u8]> = glyph::story::UPRIGHT.into();
        let mut gpu = Gpu::default();
        Self {
            exec: exec(messages),
            story: Story::new(Arc::clone(&font), Arc::new([]), &mut gpu).unwrap(),
            labels: Labels::new(font, &mut gpu).unwrap(),
            gpu,
        }
    }

    /// Draws and submits a frame showing `text`.
    fn frame(&mut self, text: Text) {
        let mut list = DrawList {
            passes: vec![Pass {
                target: Target::Display,
                clear: [0; 4],
                quads: Vec::new(),
            }],
        };
        let marks = [Mark {
            pass: 0,
            index: 0,
            text,
        }];
        let whole = Reveal {
            from: 0,
            to: usize::MAX,
            progress: 1.0,
        };
        let (labels, gpu) = (&mut self.labels, &mut self.gpu);
        self.story
            .draw(&mut list, &marks, (whole, 1.0), labels, gpu)
            .unwrap();
        assert_ne!(list.passes[0].quads.len(), 0, "the frame shows text");
        gfx::Renderer::submit(gpu, &list).unwrap();
    }
}

fn exec(messages: &[String]) -> Exec {
    let mut bytes = Vec::new();
    let mut index = Vec::new();
    for message in messages {
        let start = u32::try_from(bytes.len()).unwrap();
        bytes.extend(message.encode_utf16().flat_map(u16::to_le_bytes));
        index.push(start..u32::try_from(bytes.len()).unwrap());
    }
    Exec {
        variables: Vec::new(),
        memory_size: 0,
        functions: Vec::new(),
        labels: Vec::new(),
        data: Vec::new(),
        code: Vec::new(),
        message_index: index,
        messages: bytes,
    }
}

const fn label(text: String) -> Label {
    Label {
        text,
        size: 24,
        rect: [100.0, 100.0, 800.0, 140.0],
        shift: [0.0; 2],
        slant: 0.0,
        colour: [1.0; 4],
        opacity: 1.0,
        centred: false,
        caret: None,
    }
}

/// A list's page turned, a menu closed, a comment typed: the labels change on a frame right after one that drew them, here
/// on every frame, the worst case.
#[test]
fn labels_that_change_each_frame_are_written_where_no_frame_reads() {
    let mut run = Run::new(&[]);
    for frame in 0..8 {
        run.frame(Text::Labels(vec![label(format!("slot {frame}"))]));
    }
    assert_eq!(run.gpu.in_flight.writes, []);
}

/// Pages of a new size each, so each bakes glyphs of its own and the sheet starts over many times, on frames that follow
/// each other.
#[test]
fn a_story_sheet_that_starts_over_is_written_where_no_frame_reads() {
    let letters: String = ('!'..='~').filter(|letter| *letter != '\\').collect();
    let mut run = Run::new(&[letters]);
    for size in 50..60 {
        let shown = Shown {
            messages: vec![0],
            column: SHORT,
            style: Style::new(Some(size)),
            align: Align::TOP,
            name: Some("Anna".to_owned()),
        };
        run.story.show(&run.exec, &shown, 0..usize::MAX).unwrap();
        let log = std::iter::empty();
        let gpu = &mut run.gpu;
        run.story
            .prepare(&run.exec, &[shown], log, BAKES_AHEAD, gpu)
            .unwrap();
        run.frame(Text::Page);
    }
    assert!(run.story.bakes.turns >= 3, "{}", run.story.bakes.turns);
    assert_eq!(run.gpu.in_flight.writes, []);
}

/// Options and backlog entries with letters of their own on each frame bake them beside those the last frame reads.
#[test]
fn options_and_the_backlog_bake_where_no_frame_reads() {
    let letters: Vec<String> = ('¡'..='ÿ').map(String::from).collect();
    let mut run = Run::new(&letters);
    let baked = run.story.bakes.late;
    for letter in &letters {
        run.frame(Text::Options(vec![OptionText {
            text: format!("a{letter}"),
            button: [100.0, 200.0, 800.0, 254.0],
            colour: [1.0; 3],
            opacity: 1.0,
        }]));
    }
    let options = run.story.bakes.late;
    assert!(options > baked);

    let messages: Vec<u32> = (0..).take(letters.len()).collect();
    let entries = messages.chunks(1).map(|messages| Logged {
        messages,
        name: Some("Anna"),
        flags: 0,
    });
    run.story.open_log(&run.exec, entries, true).unwrap();
    for entry in 0..letters.len() {
        run.frame(Text::Backlog {
            entries: entry..entry + 1,
            shift: 100.0,
            alpha: 1.0,
        });
    }
    assert!(run.story.bakes.late > options);
    assert_eq!(run.gpu.in_flight.writes, []);
}

/// A skip's page of letters no page before had: a frame bakes one of them, and once all are baked the page draws as it
/// does at reading speed, which bakes them all on its first frame.
#[test]
fn a_skips_new_letters_bake_over_frames_and_end_as_a_readers() {
    let letters: String = ('À'..='Ï').collect();
    // The same letters at other places across their pixel, which stand in once the first page is baked.
    let moved = format!("i{letters}");
    let whole = Reveal {
        from: 0,
        to: usize::MAX,
        progress: 1.0,
    };
    let page = |message| Shown {
        messages: vec![message],
        column: SHORT,
        style: Style::new(None),
        align: Align::TOP,
        name: None,
    };
    let mut drawn = Vec::new();
    for hurries in [false, true] {
        let mut run = Run::new(&[letters.clone(), moved.clone()]);
        run.story.hurries = hurries;
        for message in 0..2 {
            let shown = page(message);
            run.story.show(&run.exec, &shown, 0..usize::MAX).unwrap();
            let mut late = run.story.bakes.late;
            let mut frames = 0;
            loop {
                run.frame(Text::Page);
                let mut quads = Vec::new();
                run.story.extend(&mut quads, whole, 1.0);
                let baked = run.story.bakes.late - late;
                late += baked;
                if message == 1 {
                    assert_eq!(quads.len(), 2 * 17, "every letter shows on every frame");
                }
                if baked == 0 {
                    // The sheet holds the glyphs in the order they were baked, so where each stands counts, not its texels.
                    let corners: Vec<_> = quads.iter().map(|quad| quad.corners).collect();
                    drawn.push(corners);
                    break;
                }
                frames += 1;
                assert!(!hurries || baked == 1, "{baked} baked on one frame");
            }
            assert!(if hurries { frames > 1 } else { frames == 1 }, "{frames}");
        }
        assert_eq!(run.gpu.in_flight.writes, []);
    }
    assert_eq!(drawn[..2], drawn[2..]);
}

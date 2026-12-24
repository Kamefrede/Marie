//! Where a frame's text goes among its screens: a screen's layers, then its labels, then the next screen over both.

use gfx::{CaptureSlot, DrawList, Quad, Source, TextureId};
use scene::text::{Label, splice};
use scene::{Content, Layer, Mark, Mask, Scene, Text, Tween};

const FRAME: u64 = 1_000_000 / 30;
const SLOT: CaptureSlot = CaptureSlot(0);

const fn layer(content: Content) -> Layer {
    Layer {
        content,
        scale: [1.0; 2],
        turn: 0.0,
        offset: [0.0, 0.0],
        opacity: Tween::constant(1.0),
        blend: gfx::Blend::Alpha,
        filter: None,
        standard: None,
    }
}

/// A full-screen fill whose colour's red names it.
fn fill(name: u8) -> Layer {
    layer(Content::fill([name, 0, 0, 255]))
}

fn labels(count: usize) -> Layer {
    let label = Label {
        text: String::new(),
        size: 24,
        rect: [0.0; 4],
        shift: [0.0; 2],
        slant: 0.0,
        colour: [1.0; 4],
        opacity: 1.0,
        centred: true,
        caret: None,
    };
    layer(Content::Labels(vec![label; count]))
}

/// A text quad whose texture names it.
fn text(name: u32) -> Vec<Quad> {
    let quad = Quad {
        source: Source::Texture(TextureId(name)),
        uv: [0.0, 0.0, 1.0, 1.0],
        corners: [[0.0, 0.0], [0.0, 1.0], [1.0, 0.0], [1.0, 1.0]],
        colour: [1.0; 4],
        program: gfx::Program::Texture,
        blend: gfx::Blend::Alpha,
        pc_texels: None,
    };
    vec![quad]
}

/// Each quad of `list`'s pass `pass`: a fill's red, or 1000 plus a text's texture.
#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "a fill's red is a byte over 255"
)]
fn names(list: &DrawList, pass: usize) -> Vec<u32> {
    list.passes[pass]
        .quads
        .iter()
        .map(|quad| match quad.source {
            Source::Texture(TextureId(0)) => (quad.colour[0] * 255.0).round() as u32,
            Source::Texture(TextureId(name)) => 1000 + name,
            Source::Capture(_) => 999,
        })
        .collect()
}

/// The story (1), the window (2), the menu (3), the Save screen (4) and its labels, a box (5) and its prompt, the
/// closing black (6).
fn screens() -> Scene {
    Scene {
        white: TextureId(0),
        layers: vec![
            fill(1),
            layer(Content::Window),
            fill(3),
            fill(4),
            labels(1),
            fill(5),
            labels(1),
            fill(6),
        ],
        window: vec![fill(2)],
        overlap: None,
        effect: None,
        aspect: format::tf::Aspect::Wide,
        staged: 0,
    }
}

/// The frame with the page drawn as texture 1, the Save screen's labels as 2 and the prompt as 3.
fn placed(scene: &Scene, time: u64) -> (DrawList, Vec<Mark>) {
    let (mut list, marks) = scene.marked_frame(time);
    let groups = marks
        .iter()
        .filter(|mark| matches!(mark.text, Text::Labels(_)))
        .count();
    let labels: Vec<Vec<Quad>> = [2, 3].into_iter().cycle().take(groups).map(text).collect();
    splice(&mut list, &marks, || text(1), &labels);
    (list, marks)
}

#[test]
fn draws_each_screens_text_over_it_and_under_the_next_screen() {
    let (list, _) = placed(&screens(), 0);
    assert_eq!(list.passes.len(), 1);
    assert_eq!(names(&list, 0), [1, 2, 1001, 3, 4, 1002, 5, 1003, 6]);
}

#[test]
fn draws_the_page_over_every_layer_without_a_window_mark() {
    let mut scene = screens();
    scene.layers = vec![fill(1)];
    let (list, _) = placed(&scene, 0);
    assert_eq!(names(&list, 0), [1, 2, 1001]);
}

#[test]
fn sweeps_a_screens_labels_away_with_it() {
    let mut scene = screens();
    let mask = Mask {
        texture: TextureId(9),
        size: [640, 480],
        aspect: format::tf::Aspect::Wide,
    };
    scene.begin_sweep(FRAME, FRAME, 15 * FRAME, SLOT, Some(mask));
    scene.layers = vec![fill(1), layer(Content::Window)];
    let (list, _) = placed(&scene, FRAME);
    assert_eq!(list.passes.len(), 2);
    // The capture holds the closing screens with their texts, the page they cover left out, then the mask into its
    // alpha.
    assert_eq!(names(&list, 0), [1, 2, 3, 4, 1002, 5, 1003, 6, 1009]);
    // The story under the sweep: its window and page draw under it, as the story they belong to.
    assert_eq!(names(&list, 1), [1, 2, 1001, 999, 999]);
}

#[test]
fn sweeps_the_page_and_its_window_away_as_the_last_frame_showed_them() {
    let mask = Mask {
        texture: TextureId(9),
        size: [640, 480],
        aspect: format::tf::Aspect::Wide,
    };
    let mut scene = Scene {
        layers: vec![fill(1), layer(Content::Window)],
        ..screens()
    };
    scene.begin_sweep(FRAME, FRAME, 15 * FRAME, SLOT, Some(mask));
    scene.layers = vec![layer(Content::Window), fill(4), labels(1)];
    scene.window.clear();
    let (list, marks) = placed(&scene, FRAME);
    // The capture: the story, its window as last shown and its page, then the mask.
    assert_eq!(names(&list, 0), [1, 2, 1001, 1009]);
    assert!(
        marks
            .iter()
            .any(|mark| mark.pass == 0 && mark.text == Text::Page)
    );
    // The screen under the sweep, no page under it.
    assert_eq!(names(&list, 1), [4, 1002, 999, 999]);
}

/// A shade blurs the page as read; an ordinary change keeps it over the sweep.
#[test]
fn a_shade_takes_the_page_into_its_capture() {
    let story = || Scene {
        layers: vec![fill(1), layer(Content::Window)],
        ..screens()
    };
    let mut change = story();
    change.begin_overlap(FRAME, FRAME, 15 * FRAME, SLOT, None);
    let (list, _) = placed(&change, FRAME);
    assert_eq!(names(&list, 0), [1, 2]);
    assert_eq!(
        names(&list, 1).last(),
        Some(&1001),
        "the page over the sweep"
    );

    let mut shade = story();
    shade.begin_shade(FRAME, FRAME, 15 * FRAME, SLOT, CaptureSlot(2));
    let (list, _) = placed(&shade, FRAME);
    assert_eq!(names(&list, 0), [1, 2, 1001]);
    assert_eq!(
        names(&list, 2).last(),
        Some(&999),
        "the capture over the page"
    );
}

#[test]
fn opens_a_screen_with_its_labels_under_the_sweep() {
    let mut scene = Scene {
        layers: vec![fill(1), layer(Content::Window), fill(3)],
        ..screens()
    };
    scene.begin_sweep(FRAME, FRAME, 15 * FRAME, SLOT, None);
    scene.layers = vec![layer(Content::Window), fill(4), labels(1)];
    let (list, _) = placed(&scene, 2 * FRAME);
    assert_eq!(names(&list, 0), [2, 4, 1002, 999]);
}

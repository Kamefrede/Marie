//! The frame the message window lays its page out in: `normal`, as the PC's engine start leaves it, until a
//! `<msgframe src>` names another. A label jump sends none; the prologue sends `novel`.

use engine::{Engine, MaskError, Pictures};
use format::exec::Exec;
use gfx::TextureId;
use scene::Layer;
use scene::text::Frame;
use test_script::Script;
use trace::{Event, Sink};

/// The two frames' `message` boxes, as in `data4`'s `screen/messageframe` SVGs.
const NORMAL: [i32; 4] = [203, 485, 868, 160];
const NOVEL: [i32; 4] = [203, 58, 868, 609];

struct Frames;

impl Pictures for Frames {
    fn picture(&mut self, name: &str) -> Result<Option<Layer>, String> {
        Err(format!("no picture {name}"))
    }

    fn mask(&mut self, name: &str) -> Result<Option<scene::Mask>, MaskError> {
        Err(MaskError::Failed(format!("no mask {name}")))
    }

    fn screen(&mut self, path: &str) -> Result<Option<String>, String> {
        let [x, y, width, height] = match path {
            "screen/messageframe/normal.svg" => NORMAL,
            "screen/messageframe/novel.svg" => NOVEL,
            _ => return Err(format!("no screen {path}")),
        };
        Ok(Some(format!(
            "<svg width='1280px' height='720px'>
            <ui:custom id='message' x='{x}' y='{y}' width='{width}' height='{height}'/>
            </svg>"
        )))
    }

    fn screen_picture(&mut self, path: &str) -> Result<Option<Layer>, String> {
        Err(format!("no screen picture {path}"))
    }
}

struct Quiet;

impl Sink for Quiet {
    fn event(&mut self, _: &Event<'_>) {}
}

/// `main`: each of `tags` in turn, message 0 joins the page, `_ms_out` shows the window, a click pause, the end.
fn exec(tags: &[&str]) -> Exec {
    exec_around(tags, &[])
}

/// Each of `before` in turn, message 0 joins the page, `_ms_out` shows the window, each of `after`, the page's end.
fn exec_around(before: &[&str], after: &[&str]) -> Exec {
    let mut script = Script::new();
    script.text("Hi").tags(before).message(0).out();
    script.tags(after).turn().build()
}

/// The message box the page lays out in once the window has shown.
fn message_box(tags: &[&str]) -> Frame {
    let exec = exec(tags);
    let mut engine = Engine::new(&exec, Vec::new(), TextureId(0)).unwrap();
    for _ in 0..10 {
        engine.step(&mut Quiet, &mut Frames).unwrap();
    }
    assert_eq!(engine.page, [0]);
    engine.text_boxes().message
}

#[test]
fn a_story_with_no_msgframe_src_lays_its_page_out_in_the_normal_frame() {
    assert_eq!(message_box(&[]), Frame::from_box(NORMAL));
}

#[test]
fn a_msgframe_src_novel_moves_the_page_to_the_novel_frame() {
    assert_eq!(
        message_box(&["<msgframe src='novel'>"]),
        Frame::from_box(NOVEL)
    );
}

#[test]
fn the_first_page_lays_out_in_the_normal_frame_on_its_first_frame() {
    let exec = exec(&[]);
    let mut engine = Engine::new(&exec, Vec::new(), TextureId(0)).unwrap();
    for _ in 0..10 {
        engine.step(&mut Quiet, &mut Frames).unwrap();
        if !engine.page.is_empty() {
            break;
        }
    }
    assert_eq!(engine.page, [0]);
    assert_eq!(engine.text_boxes().message, Frame::from_box(NORMAL));
}

#[test]
fn a_load_sets_the_normal_frame_before_the_saves_screen() {
    let exec = exec(&[]);
    let mut engine = Engine::new(&exec, Vec::new(), TextureId(0)).unwrap();
    let save = (0..30)
        .find_map(|_| {
            engine.step(&mut Quiet, &mut Frames).unwrap();
            engine.save().ok()
        })
        .unwrap();

    // The session the player loads from shows another frame.
    engine.window.frame = Some("novel".into());
    engine.load(save, &mut Frames).unwrap();
    engine.step(&mut Quiet, &mut Frames).unwrap();
    assert_eq!(engine.text_boxes().message, Frame::from_box(NORMAL));
}

/// A window the script hides after `_ms_out` stays hidden through a save and load, as the PC's save holds the
/// window's shown flag (engine-sweep: `ka_10_10_z`'s load showed the window its unbroken run hides).
#[test]
fn a_load_keeps_a_window_hidden_at_the_save_hidden() {
    let exec = exec_around(&[], &["<msgframe src='normal' visibility='hidden'>"]);
    let mut engine = Engine::new(&exec, Vec::new(), TextureId(0)).unwrap();
    let save = (0..120)
        .find_map(|_| {
            engine.step(&mut Quiet, &mut Frames).unwrap();
            engine.save().ok()
        })
        .unwrap();
    assert!(engine.window.hidden);

    engine.load(save, &mut Frames).unwrap();
    for _ in 0..60 {
        engine.step(&mut Quiet, &mut Frames).unwrap();
    }
    assert!(engine.window.hidden);
    assert!(engine.text_alpha() <= 0.0);
}

use engine::{Engine, MaskError, Pictures};
use format::exec::Exec;
use gfx::{CaptureSlot, Source, Target, TextureId};
use scene::{Content, Layer, Tile, Tween};
use test_script::Script;
use trace::{Event, Sink};

const NORMAL_FRAME: &str = "<svg width='1280px' height='720px'></svg>";

const WHITE: TextureId = TextureId(0);
const STORY: TextureId = TextureId(1);
const SMILE: TextureId = TextureId(2);

fn picture(texture: TextureId) -> Layer {
    Layer {
        content: Content::Picture(vec![Tile {
            texture,
            x: 0,
            y: 0,
            width: 100,
            height: 100,
            shown: [100, 100],
            border: 0,
        }]),
        scale: [1.0; 2],
        turn: 0.0,
        offset: [10.0, 20.0],
        opacity: Tween::constant(1.0),
        blend: gfx::Blend::Alpha,
        filter: None,
        standard: None,
    }
}

const LATER: TextureId = TextureId(4);

/// `r` is resident only from its fourth ask.
#[derive(Default)]
struct Fixed {
    asks: u32,
}

impl Pictures for Fixed {
    fn screen(&mut self, path: &str) -> Result<Option<String>, String> {
        assert_eq!(path, "screen/messageframe/normal.svg");
        Ok(Some(NORMAL_FRAME.to_owned()))
    }

    fn picture(&mut self, name: &str) -> Result<Option<Layer>, String> {
        let texture = match name {
            "p" => STORY,
            "q" => SMILE,
            "r" => {
                self.asks += 1;
                if self.asks < 4 {
                    return Ok(None);
                }
                LATER
            }
            _ => return Err(format!("no picture {name}")),
        };
        Ok(Some(picture(texture)))
    }

    fn mask(&mut self, name: &str) -> Result<Option<scene::Mask>, MaskError> {
        match name {
            "m" => Ok(Some(scene::Mask {
                texture: MASK,
                size: [640, 480],
                aspect: format::tf::Aspect::Wide,
            })),
            _ => Err(MaskError::Failed(format!("no mask {name}"))),
        }
    }

    fn chara(&mut self, name: &str, _: &str, _: &str) -> Result<Option<Layer>, String> {
        Err(format!("no character {name}"))
    }
}

const MASK: TextureId = TextureId(5);

struct Quiet;

impl Sink for Quiet {
    fn event(&mut self, _: &Event<'_>) {}
}

fn exec(tags: &[&str]) -> Exec {
    Script::new().tags(tags).build()
}

fn textures(list: &gfx::DrawList) -> Vec<(TextureId, f32, f32)> {
    pass_textures(list.passes.last().unwrap())
}

fn pass_textures(pass: &gfx::Pass) -> Vec<(TextureId, f32, f32)> {
    pass.quads
        .iter()
        .filter_map(|quad| match quad.source {
            Source::Texture(texture) => Some((texture, quad.corners[0][0].round(), quad.colour[3])),
            Source::Capture(_) => None,
        })
        .collect()
}

type Shown = Vec<(TextureId, f32, f32)>;

fn frames(tags: &[&str], to: u64) -> Vec<(Shown, Shown)> {
    let exec = exec(tags);
    let mut engine = Engine::new(&exec, Vec::new(), WHITE).unwrap();
    let mut pictures = Fixed::default();
    let mut shown = Vec::new();
    while engine.frame < to {
        let list = engine.step(&mut Quiet, &mut pictures).unwrap();
        assert_eq!(engine.run.missing, []);
        let slot = list
            .passes
            .iter()
            .find(|pass| pass.target == Target::Capture(CaptureSlot(3)))
            .map_or_else(Vec::new, |pass| {
                pass_textures(pass)
                    .into_iter()
                    .map(|(texture, left, alpha)| (texture, left, (alpha * 255.0).round()))
                    .collect()
            });
        shown.push((slot, textures(&list)));
    }
    shown
}

/// The new picture's weight is trunc(255 p), and the two weights sum to 255.
#[test]
fn a_timed_src_crossfades_the_old_picture_into_the_new() {
    let shown = frames(
        &[
            "<layer id='1' src='p'>",
            "<layer id='1' src='q' time='300ms'>",
            "<layerwait>",
            "<layer id='2' src='p'>",
        ],
        10,
    );
    assert_eq!(shown[0], (vec![(STORY, 10.0, 255.0)], vec![]));
    assert_eq!(
        shown[3].0,
        [(STORY, 10.0, 170.0), (SMILE, 10.0, 85.0)],
        "a third of the way"
    );
    assert_eq!(shown[8].0, [(STORY, 10.0, 29.0), (SMILE, 10.0, 226.0)]);
    assert_eq!(
        shown[9],
        (vec![], vec![(SMILE, 10.0, 1.0), (STORY, 10.0, 1.0)]),
        "the new picture alone, and the script on past the layerwait"
    );
}

#[test]
fn an_untimed_src_swaps_at_once() {
    let shown = frames(&["<layer id='1' src='p'>", "<layer id='1' src='q'>"], 1);
    assert_eq!(shown[0], (vec![], vec![(SMILE, 10.0, 1.0)]));
}

#[test]
fn a_change_starts_when_its_new_picture_loads() {
    let shown = frames(
        &[
            "<layer id='1' src='p'>",
            "<layer id='1' src='r' time='300ms'>",
        ],
        13,
    );
    for (frame, waiting) in shown[..3].iter().enumerate() {
        assert_eq!(
            *waiting,
            (vec![], vec![(STORY, 10.0, 1.0)]),
            "frame {frame}"
        );
    }
    assert_eq!(shown[3].0, [(STORY, 10.0, 255.0)]);
    assert_eq!(shown[6].0, [(STORY, 10.0, 170.0), (LATER, 10.0, 85.0)]);
    assert_eq!(shown[12], (vec![], vec![(LATER, 10.0, 1.0)]));
}

/// The first change ends at once: its new picture is the old one at full alpha.
#[test]
fn a_second_change_starts_from_the_first_ones_new_picture() {
    let shown = frames(
        &[
            "<layer id='1' src='p'>",
            "<layer id='1' src='q' time='300ms'>",
            "<wait time='100ms'>",
            "<layer id='1' src='p' time='300ms'>",
        ],
        13,
    );
    assert_eq!(shown[2].0, [(STORY, 10.0, 199.0), (SMILE, 10.0, 56.0)]);
    assert_eq!(shown[3].0, [(SMILE, 10.0, 255.0)]);
    assert_eq!(shown[6].0, [(SMILE, 10.0, 170.0), (STORY, 10.0, 85.0)]);
    assert_eq!(shown[12], (vec![], vec![(STORY, 10.0, 1.0)]));
}

#[test]
fn the_layers_tween_places_both_pictures() {
    let shown = frames(
        &[
            "<layer id='1' src='p'>",
            "<layer id='1' src='q' time='300ms' position='100,0'>",
        ],
        10,
    );
    assert_eq!(shown[3].0, [(STORY, 50.0, 170.0), (SMILE, 50.0, 85.0)]);
    assert_eq!(shown[9], (vec![], vec![(SMILE, 130.0, 1.0)]));
}

#[test]
fn an_empty_layers_change_fades_the_new_picture_in() {
    let shown = frames(&["<layer id='1' src='q' time='300ms'>"], 10);
    assert_eq!(shown[0], (vec![], vec![]));
    assert_eq!(shown[3].0, [(SMILE, 10.0, 85.0)]);
    assert_eq!(shown[9], (vec![], vec![(SMILE, 10.0, 1.0)]));
}

#[test]
fn a_timed_layerclear_ends_the_change_first() {
    let shown = frames(
        &[
            "<layer id='1' src='p'>",
            "<layer id='1' src='q' time='300ms'>",
            "<wait time='100ms'>",
            "<layerclear id='1' time='300ms'>",
        ],
        13,
    );
    assert_eq!(shown[3].0, [(SMILE, 10.0, 255.0)]);
    assert_eq!(shown[6].0, [(SMILE, 10.0, 170.0)]);
    assert_eq!(shown[12], (vec![], vec![]));
}

#[test]
fn both_pictures_stay_resident_through_the_change() {
    let exec = exec(&[
        "<layer id='1' src='p'>",
        "<layer id='1' src='q' time='300ms'>",
    ]);
    let mut engine = Engine::new(&exec, Vec::new(), WHITE).unwrap();
    let mut pictures = Fixed::default();
    let mut resident = |engine: &mut Engine<'_>| {
        engine.step(&mut Quiet, &mut pictures).unwrap();
        let mut textures: Vec<TextureId> = engine.textures().collect();
        textures.sort_by_key(|texture| texture.0);
        textures
    };
    assert_eq!(resident(&mut engine), [STORY, SMILE]);
    for _ in 1..9 {
        resident(&mut engine);
    }
    assert_eq!(resident(&mut engine), [SMILE]);
}

fn slot_draws(list: &gfx::DrawList) -> Vec<gfx::Program> {
    let display = list.passes.last().unwrap();
    display
        .quads
        .iter()
        .filter(|quad| quad.source == Source::Capture(CaptureSlot(3)))
        .map(|quad| quad.program)
        .collect()
}

#[test]
fn a_masked_src_wipes_the_new_picture_in_through_its_rule() {
    let exec = exec(&[
        "<layer id='1' src='p'>",
        "<layer id='1' src='q' mask-src='m' time='300ms'>",
        "<layerwait>",
        "<layer id='2' src='p'>",
    ]);
    let mut engine = Engine::new(&exec, Vec::new(), WHITE).unwrap();
    let mut pictures = Fixed::default();
    let mut lists = Vec::new();
    while engine.frame < 10 {
        lists.push(engine.step(&mut Quiet, &mut pictures).unwrap());
        assert_eq!(engine.run.missing, []);
        assert_eq!(engine.run.missing_masks, []);
        if engine.frame == 5 {
            assert!(
                engine.textures().any(|texture| texture == MASK),
                "the mask stays resident through the change"
            );
        }
    }
    let inverse = lists[1]
        .passes
        .iter()
        .find(|pass| pass.target == Target::Capture(CaptureSlot(4)))
        .expect("the mask's inverse is built in slot 3");
    assert_eq!(inverse.clear, [255, 255, 255, 0]);
    assert_eq!(inverse.quads[0].source, Source::Texture(MASK));
    assert_eq!(inverse.quads[0].program, gfx::Program::RedAsAlpha);
    assert_eq!(inverse.quads[0].blend, gfx::Blend::Alpha);
    let new = lists[1]
        .passes
        .iter()
        .find(|pass| pass.target == Target::Capture(CaptureSlot(3)))
        .expect("the new picture fills slot 2");
    assert_eq!(pass_textures(new), [(SMILE, 10.0, 1.0)]);
    assert_eq!(new.quads[1].source, Source::Capture(CaptureSlot(4)));
    assert_eq!(new.quads[1].blend, gfx::Blend::ReplaceAlpha);
    assert_eq!(
        textures(&lists[1]),
        [(STORY, 10.0, 1.0)],
        "the old as it stands"
    );
    // The new picture's weight is `clamp(m - sweep)`: a sweep of 255 weighs every mask byte to 0, 0 weighs each by
    // itself, and -255 every byte to 1. Frame k is p k/9.
    let sweeps: Vec<i16> = lists[..9]
        .iter()
        .map(|list| match slot_draws(list)[..] {
            [
                gfx::Program::MaskWeight { sweep },
                gfx::Program::Mask { sweep: second },
            ] if second == sweep => sweep,
            ref draws => panic!("{draws:?}"),
        })
        .collect();
    assert_eq!(sweeps, [-255, -198, -141, -84, -28, 28, 85, 141, 198]);
    assert_eq!(slot_draws(&lists[9]), []);
    assert_eq!(
        textures(&lists[9]),
        [(SMILE, 10.0, 1.0), (STORY, 10.0, 1.0)],
        "the new picture alone, and the script on past the layerwait"
    );
}

/// The PC starts the fade a step after its capture, on the frame of its first blur step.
#[test]
fn a_shade_fades_from_the_pc_step_after_its_capture() {
    let exec = exec(&[
        "<cg src='p' time='0'>",
        "<cg src='q' wipe='shade' time='1000ms'>",
    ]);
    let mut engine = Engine::new(&exec, Vec::new(), WHITE).unwrap();
    let mut pictures = Fixed::default();
    let shading = |engine: &Engine<'_>| {
        engine
            .scene
            .overlap
            .as_ref()
            .is_some_and(|overlap| overlap.blur.is_some())
    };
    while !shading(&engine) && engine.frame < 10 {
        engine.step(&mut Quiet, &mut pictures).unwrap();
        assert_eq!(engine.run.missing, []);
    }
    let overlap = engine
        .scene
        .overlap
        .as_ref()
        .filter(|_| shading(&engine))
        .expect("the shade began");
    assert_eq!(
        (
            overlap.progress.start - overlap.captured,
            overlap.progress.duration
        ),
        (1_000_000 / 60, 1_000_000)
    );
}

fn window_alphas(change: &str, frames: u64) -> Vec<f32> {
    let exec = exec(&["<layer id='1' src='p'>", "<wait time='0.1'>", change]);
    let mut engine = Engine::new(&exec, Vec::new(), WHITE).unwrap();
    let mut pictures = Fixed::default();
    // The engine start's `clear` hides the window with its `<msgframe visibility='hidden'>`.
    engine.step(&mut Quiet, &mut pictures).unwrap();
    engine
        .message_window
        .show(true, engine::frame_time(engine.frame), true);
    let mut alphas = Vec::new();
    while engine.frame < frames {
        engine.step(&mut Quiet, &mut pictures).unwrap();
        let time = engine::frame_time(engine.frame);
        alphas.push(engine.message_window.text_alpha(time, time));
    }
    alphas
}

#[test]
fn a_layer_change_keeps_the_window_where_a_cg_hides_it() {
    let layer = window_alphas("<layer id='1' src='q' time='300ms'>", 40);
    assert!(
        layer
            .iter()
            .all(|&alpha| (alpha - 1.0).abs() < f32::EPSILON),
        "the window stays shown: {layer:?}"
    );
    let cg = window_alphas("<cg src='q' time='300ms'>", 40);
    assert!(
        cg.contains(&0.0) || cg.windows(2).any(|pair| pair[1] < pair[0]),
        "the <cg> hides the window: {cg:?}"
    );
}

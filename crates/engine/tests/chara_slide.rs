use engine::{Engine, MaskError, Pictures};
use format::exec::Exec;
use gfx::{Source, TextureId};
use scene::{Content, Layer, Tile, Tween};
use test_script::Script;
use trace::{Event, Sink};

const NORMAL_FRAME: &str = "<svg width='1280px' height='720px'></svg>";
const WHITE: TextureId = TextureId(0);
const A: TextureId = TextureId(1);
const B: TextureId = TextureId(2);

struct Fixed;

impl Pictures for Fixed {
    fn screen(&mut self, path: &str) -> Result<Option<String>, String> {
        assert_eq!(path, "screen/messageframe/normal.svg");
        Ok(Some(NORMAL_FRAME.to_owned()))
    }

    fn picture(&mut self, name: &str) -> Result<Option<Layer>, String> {
        Err(format!("no picture {name}"))
    }

    fn mask(&mut self, name: &str) -> Result<Option<scene::Mask>, MaskError> {
        Err(MaskError::Failed(format!("no mask {name}")))
    }

    fn chara(
        &mut self,
        name: &str,
        _dress: &str,
        expression: &str,
    ) -> Result<Option<Layer>, String> {
        if expression == "missing" {
            return Err(format!("no picture for {name} {expression}"));
        }
        let texture = if name == "a" { A } else { B };
        Ok(Some(Layer {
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
            offset: [300.0, 20.0],
            opacity: Tween::constant(1.0),
            blend: gfx::Blend::Alpha,
            filter: None,
            standard: None,
        }))
    }
}

#[derive(Default)]
struct Tags(Vec<String>);

impl Sink for Tags {
    fn event(&mut self, event: &Event<'_>) {
        if let Event::Tag { name, attrs } = event {
            let attrs: Vec<String> = attrs
                .iter()
                .map(|(key, value)| format!("{key}={value}"))
                .collect();
            self.0
                .push(format!("{name} {}", attrs.join(" ")).trim().to_owned());
        }
    }
}

enum Step<'a> {
    Tag(&'a str),
    Send(u32, Arg<'a>),
    Page,
}

enum Arg<'a> {
    Int(u32),
    Text(&'a str),
}

fn exec(steps: &[Step<'_>]) -> Exec {
    let mut script = Script::new();
    for step in steps {
        match step {
            Step::Tag(tag) => script.tag(tag),
            Step::Send(message, Arg::Int(word)) => script.send(*message, *word, 0),
            Step::Send(message, Arg::Text(text)) => {
                let text = script.string(text);
                script.send(*message, text, 0)
            }
            Step::Page => script.page(0),
        };
    }
    script.build()
}

fn drawn(list: &gfx::DrawList) -> Vec<(TextureId, f32)> {
    list.passes
        .iter()
        .flat_map(|pass| &pass.quads)
        .filter_map(|quad| match quad.source {
            Source::Texture(texture) => Some((texture, quad.corners[0][0].round())),
            Source::Capture(_) => None,
        })
        .collect()
}

/// The picture's own 300, plus 1.2 display pixels a page unit from the centre 400.
fn edge(x: f32) -> f32 {
    1.2f32.mul_add(x - 400.0, 300.0).round()
}

#[test]
fn message_162_slides_the_character_to_its_slot_and_moves_the_one_there_out() {
    let steps = [
        Step::Tag("<char na='a' dr='d' ex='e' pl='l' tm='0'>"),
        Step::Tag("<char na='b' dr='d' ex='e' pl='c' tm='0'>"),
        Step::Send(158, Arg::Text("a")),
        Step::Send(159, Arg::Int(2)),
        Step::Send(160, Arg::Int(2)),
        Step::Send(161, Arg::Int(1000)),
        Step::Send(162, Arg::Int(0)),
        Step::Tag("<wait time='0'>"),
    ];
    let exec = exec(&steps);
    let mut engine = Engine::new(&exec, Vec::new(), WHITE).unwrap();
    let mut tags = Tags::default();

    let first = engine.step(&mut tags, &mut Fixed).unwrap();
    assert_eq!(
        tags.0[2..],
        [
            "layer parent=chara id=a position=400 600 0 scale=1.000000 accel=-1 time=1.000000",
            "layerwait parent=chara",
        ]
    );
    assert!(
        engine.natives.unknown.is_empty(),
        "{:?}",
        engine.natives.unknown
    );
    assert_eq!(engine.run.missing, []);
    // Frame 0: a still at 200; b at 400, leaving through its slot.
    assert_eq!(drawn(&first), [(B, edge(400.0)), (A, edge(200.0))]);

    // Frame 15 is 500 ms in: a has eased sin(pi/4) of the way; b's 350 ms leave ended at frame 11.
    let mut halfway = None;
    for frame in 1..=15 {
        halfway = Some(engine.step(&mut tags, &mut Fixed).unwrap());
        assert_eq!(tags.0.len(), 4, "frame {frame}");
    }
    let x = 200.0f32.mul_add(core::f32::consts::FRAC_PI_4.sin(), 200.0);
    let [(texture, left)] = drawn(&halfway.unwrap())[..] else {
        panic!("a alone");
    };
    assert_eq!(texture, A);
    assert_eq!(
        left,
        edge(x),
        "a linear slide would stand at {}",
        edge(300.0)
    );

    // 1,000 ms is frame 30.
    for frame in 16..30 {
        engine.step(&mut tags, &mut Fixed).unwrap();
        assert_eq!(tags.0.len(), 4, "frame {frame}");
    }
    let arrived = engine.step(&mut tags, &mut Fixed).unwrap();
    assert_eq!(tags.0.len(), 5);
    assert_eq!(drawn(&arrived), [(A, edge(400.0))]);
}

#[test]
fn message_162_without_a_character_does_nothing() {
    let exec = exec(&[
        Step::Tag("<char na='b' dr='d' ex='e' pl='c' tm='0'>"),
        Step::Send(159, Arg::Int(2)),
        Step::Send(162, Arg::Int(0)),
    ]);
    let mut engine = Engine::new(&exec, Vec::new(), WHITE).unwrap();
    let mut tags = Tags::default();
    let first = engine.step(&mut tags, &mut Fixed).unwrap();
    assert_eq!(tags.0.len(), 1);
    assert!(engine.natives.unknown.is_empty());
    assert_eq!(drawn(&first), [(B, edge(400.0))]);
}

#[test]
fn a_character_placed_where_another_stands_clears_it_and_waits_for_the_clear() {
    let exec = exec(&[
        Step::Tag("<char na='a' dr='d' ex='e' pl='c' tm='0'>"),
        Step::Tag("<char na='b' dr='d' ex='e' pl='c' tm='350'>"),
        Step::Tag("<wait time='0'>"),
    ]);
    let mut engine = Engine::new(&exec, Vec::new(), WHITE).unwrap();
    let mut tags = Tags::default();
    engine.step(&mut tags, &mut Fixed).unwrap();
    assert_eq!(tags.0.len(), 2, "the script waits after b's <char>");
    assert!(engine.natives.unknown.is_empty());

    let mut crossing = None;
    for frame in 1..=10 {
        let list = engine.step(&mut tags, &mut Fixed).unwrap();
        assert_eq!(tags.0.len(), 2, "frame {frame}");
        if frame == 5 {
            crossing = Some(list);
        }
    }
    let mut both = drawn(&crossing.unwrap());
    both.sort_by_key(|&(texture, _)| texture.0);
    assert_eq!(both, [(A, edge(400.0)), (B, edge(400.0))]);

    let cleared = engine.step(&mut tags, &mut Fixed).unwrap();
    assert_eq!(tags.0.len(), 3, "350 ms is frame 11");
    assert_eq!(drawn(&cleared), [(B, edge(400.0))]);
}

#[test]
fn a_character_changing_its_own_slot_does_not_wait() {
    let exec = exec(&[
        Step::Tag("<char na='a' dr='d' ex='e' pl='c' tm='0'>"),
        Step::Tag("<char na='a' dr='d' ex='e' pl='r' tm='350'>"),
        Step::Tag("<wait time='0'>"),
    ]);
    let mut engine = Engine::new(&exec, Vec::new(), WHITE).unwrap();
    let mut tags = Tags::default();
    engine.step(&mut tags, &mut Fixed).unwrap();
    assert_eq!(tags.0.len(), 3);
}

/// Slot r is at z 4 and slot l at z 2. The PC draws the deepest first.
#[test]
fn characters_draw_by_their_slots_depth_not_the_order_they_entered() {
    let exec = exec(&[
        Step::Tag("<char na='a' dr='d' ex='e' pl='l' tm='0'>"),
        Step::Tag("<char na='b' dr='d' ex='e' pl='r' tm='0'>"),
        Step::Tag("<wait time='0.1'>"),
        Step::Tag("<char na='b' ex='f' tm='0'>"),
        Step::Tag("<char na='a' ex='f' tm='0'>"),
        Step::Tag("<wait time='0.1'>"),
    ]);
    let mut engine = Engine::new(&exec, Vec::new(), WHITE).unwrap();
    let mut tags = Tags::default();
    let entered = engine.step(&mut tags, &mut Fixed).unwrap();
    assert_eq!(tags.0.len(), 3);
    assert_eq!(drawn(&entered), [(B, edge(600.0)), (A, edge(200.0))]);

    let mut changed = None;
    for _ in 0..4 {
        changed = Some(engine.step(&mut tags, &mut Fixed).unwrap());
    }
    assert_eq!(tags.0.len(), 6);
    assert_eq!(
        drawn(&changed.unwrap()),
        [(B, edge(600.0)), (A, edge(200.0))]
    );
}

#[test]
fn a_character_leaving_a_slot_draws_under_the_one_placed_there() {
    let exec = exec(&[
        Step::Tag("<char na='a' dr='d' ex='e' pl='l' tm='0'>"),
        Step::Tag("<char na='b' dr='d' ex='e' pl='l' tm='350'>"),
        Step::Tag("<wait time='0'>"),
    ]);
    let mut engine = Engine::new(&exec, Vec::new(), WHITE).unwrap();
    let mut tags = Tags::default();
    let mut crossing = engine.step(&mut tags, &mut Fixed).unwrap();
    for _ in 1..=5 {
        crossing = engine.step(&mut tags, &mut Fixed).unwrap();
    }
    let screen = crossing.passes.last().unwrap();
    let sources: Vec<String> = screen
        .quads
        .iter()
        .filter_map(|quad| match quad.source {
            Source::Texture(texture) if texture == WHITE => None,
            Source::Texture(texture) => Some(format!("texture {}", texture.0)),
            Source::Capture(_) => Some("capture".to_owned()),
        })
        .collect();
    assert_eq!(sources, ["capture", "texture 2"]);
}

#[test]
fn a_character_without_a_place_returns_to_its_own_slot_and_clears_the_one_there() {
    let exec = exec(&[
        Step::Tag("<char na='a' dr='d' ex='e' pl='r' tm='0'>"),
        Step::Tag("<charclear na='a' tm='0'>"),
        Step::Tag("<char na='b' dr='d' ex='e' pl='r' tm='0'>"),
        Step::Tag("<char na='a' dr='d' ex='f'>"),
        Step::Tag("<wait time='0'>"),
    ]);
    let mut engine = Engine::new(&exec, Vec::new(), WHITE).unwrap();
    let mut tags = Tags::default();
    engine.step(&mut tags, &mut Fixed).unwrap();
    assert_eq!(tags.0.len(), 4, "the script waits after a's <char>");
    for frame in 1..15 {
        engine.step(&mut tags, &mut Fixed).unwrap();
        assert_eq!(tags.0.len(), 4, "frame {frame}");
    }
    let cleared = engine.step(&mut tags, &mut Fixed).unwrap();
    assert_eq!(tags.0.len(), 5, "500 ms is frame 15");
    assert_eq!(drawn(&cleared), [(A, edge(600.0))]);
}

#[test]
fn a_save_keeps_each_characters_own_slot() {
    let exec = exec(&[
        Step::Tag("<char na='a' dr='d' ex='e' pl='r' tm='0'>"),
        Step::Tag("<charclear na='a' tm='0'>"),
        Step::Page,
        Step::Tag("<char na='a' dr='d' ex='f' tm='0'>"),
        Step::Tag("<wait time='1'>"),
    ]);
    let mut engine = Engine::new(&exec, Vec::new(), WHITE).unwrap();
    let mut save = None;
    while engine.frame < 30 && save.is_none() {
        engine.step(&mut Tags::default(), &mut Fixed).unwrap();
        save = engine.save().ok();
    }
    let save = save.expect("a save at the key wait").to_bytes().unwrap();
    let mut loaded = Engine::new(&exec, Vec::new(), WHITE).unwrap();
    loaded
        .load(saves::Save::from_bytes(&save).unwrap(), &mut Fixed)
        .unwrap();
    let mut last = None;
    // Past the load's black and its 500 ms fade in.
    for _ in 0..30 {
        last = Some(loaded.step(&mut Tags::default(), &mut Fixed).unwrap());
    }
    assert_eq!(drawn(&last.unwrap()), [(A, edge(600.0))]);
}

#[test]
fn a_character_without_a_dress_wears_its_last_after_a_clear() {
    let exec = exec(&[
        Step::Tag("<char na='a' dr='d' ex='e' pl='r' tm='0'>"),
        Step::Tag("<charclear na='a' tm='0'>"),
        Step::Tag("<char na='a' ex='f' tm='0'>"),
        Step::Tag("<wait time='1'>"),
    ]);
    let mut engine = Engine::new(&exec, Vec::new(), WHITE).unwrap();
    let shown = engine.step(&mut Tags::default(), &mut Fixed).unwrap();
    assert_eq!(drawn(&shown), [(A, edge(600.0))]);
}

#[test]
fn a_character_whose_picture_has_no_file_draws_nobody_until_its_next_char() {
    let exec = exec(&[
        Step::Tag("<char na='a' dr='d' ex='e' pl='r' tm='0'>"),
        Step::Tag("<char na='a' ex='missing' tm='350'>"),
        Step::Tag("<wait time='1'>"),
        Step::Tag("<char na='a' ex='f' tm='0'>"),
        Step::Tag("<wait time='1'>"),
    ]);
    let mut engine = Engine::new(&exec, Vec::new(), WHITE).unwrap();
    let missing = engine.step(&mut Tags::default(), &mut Fixed).unwrap();
    assert_eq!(drawn(&missing), []);
    let mut shown = Vec::new();
    while engine.frame < 90 && shown.is_empty() {
        shown = drawn(&engine.step(&mut Tags::default(), &mut Fixed).unwrap());
    }
    assert_eq!(shown, [(A, edge(600.0))]);
}

#[test]
fn a_character_whose_record_holds_no_dress_draws_nobody() {
    let exec = exec(&[
        Step::Tag("<char na='a' ex='e' pl='r' tm='350'>"),
        Step::Tag("<wait time='1'>"),
        Step::Tag("<char na='a' dr='d' ex='e' pl='r' tm='0'>"),
        Step::Tag("<wait time='1'>"),
    ]);
    let mut engine = Engine::new(&exec, Vec::new(), WHITE).unwrap();
    let undressed = engine.step(&mut Tags::default(), &mut Fixed).unwrap();
    assert_eq!(drawn(&undressed), []);
    let mut shown = Vec::new();
    while engine.frame < 90 && shown.is_empty() {
        shown = drawn(&engine.step(&mut Tags::default(), &mut Fixed).unwrap());
    }
    assert_eq!(shown, [(A, edge(600.0 - 112.0))]);
}

#[test]
fn a_save_keeps_each_characters_dress() {
    let exec = exec(&[
        Step::Tag("<char na='a' dr='d' ex='e' pl='r' tm='0'>"),
        Step::Tag("<charclear na='a' tm='0'>"),
        Step::Page,
        Step::Tag("<char na='a' ex='f' tm='0'>"),
        Step::Tag("<wait time='1'>"),
    ]);
    let mut engine = Engine::new(&exec, Vec::new(), WHITE).unwrap();
    let mut save = None;
    while engine.frame < 30 && save.is_none() {
        engine.step(&mut Tags::default(), &mut Fixed).unwrap();
        save = engine.save().ok();
    }
    let save = save.expect("a save at the key wait").to_bytes().unwrap();
    let mut loaded = Engine::new(&exec, Vec::new(), WHITE).unwrap();
    loaded
        .load(saves::Save::from_bytes(&save).unwrap(), &mut Fixed)
        .unwrap();
    let mut last = None;
    // Past the load's black and its 500 ms fade in.
    for _ in 0..30 {
        last = Some(loaded.step(&mut Tags::default(), &mut Fixed).unwrap());
    }
    assert_eq!(drawn(&last.unwrap()), [(A, edge(600.0))]);
}

/// The PC centres such a layer on half the screen, 512, against the SVG's 400, so it stands 112 page units left.
#[test]
fn a_layer_made_without_a_picture_keeps_the_screens_centre() {
    let exec = exec(&[
        Step::Tag("<char na='a' ex='e' pl='c' tm='0'>"),
        Step::Tag("<char na='a' dr='d' ex='e' tm='0'>"),
        Step::Tag("<char na='b' dr='d' ex='e' pl='r' tm='0'>"),
        Step::Tag("<wait time='0.1'>"),
        Step::Tag("<charclear>"),
        Step::Tag("<char na='a' dr='d' ex='e' pl='c' tm='0'>"),
        Step::Tag("<wait time='0.1'>"),
    ]);
    let mut engine = Engine::new(&exec, Vec::new(), WHITE).unwrap();
    let mut tags = Tags::default();
    let first = engine.step(&mut tags, &mut Fixed).unwrap();
    assert_eq!(tags.0.len(), 4);
    assert_eq!(drawn(&first), [(B, edge(600.0)), (A, edge(400.0 - 112.0))]);

    let mut again = Vec::new();
    while engine.frame < 90 {
        again = drawn(&engine.step(&mut tags, &mut Fixed).unwrap());
    }
    assert_eq!(tags.0.len(), 7);
    assert_eq!(again, [(A, edge(400.0))]);
}

/// It stands at 512 while its layer centres on 400, so it draws 112 page units right.
#[test]
fn a_first_character_without_a_place_stands_at_the_screens_centre() {
    let exec = exec(&[
        Step::Tag("<char na='a' dr='d' ex='e' tm='0'>"),
        Step::Tag("<wait time='0.1'>"),
        Step::Tag("<char na='a' ex='f' tm='0'>"),
        Step::Tag("<wait time='0.1'>"),
        Step::Tag("<char na='a' dr='d' ex='e' pl='c' tm='0'>"),
        Step::Tag("<wait time='0.1'>"),
    ]);
    let mut engine = Engine::new(&exec, Vec::new(), WHITE).unwrap();
    let mut tags = Tags::default();
    let first = engine.step(&mut tags, &mut Fixed).unwrap();
    assert_eq!(drawn(&first), [(A, edge(512.0))]);

    let mut seen = Vec::new();
    while engine.frame < 120 {
        let now = drawn(&engine.step(&mut tags, &mut Fixed).unwrap());
        if seen.last() != Some(&now) {
            seen.push(now);
        }
    }
    assert_eq!(seen, [vec![(A, edge(512.0))], vec![(A, edge(400.0))]]);
}

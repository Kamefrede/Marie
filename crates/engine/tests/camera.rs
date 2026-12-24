//! `<layercamera>` end to end: the stage seen through a zoom and a pan, each tween starting from the last target,
//! the pan correction while a zoom runs, the `<cg>` reset, a turn, and a save and load keeping the camera.

use engine::{Engine, MaskError, Pictures, frame_time};
use format::exec::{Exec, Function, Label};
use gfx::TextureId;
use scene::{Content, Layer, Micros, Tile, Tween};
use trace::{Event, Sink};

/// A picture at display point (10, 20) of two 100x100 tiles: one at its corner, one over the display's centre.
fn picture() -> Layer {
    let tile = |x, y| Tile {
        texture: TextureId(1),
        x,
        y,
        width: 100,
        height: 100,
        shown: [100, 100],
        border: 0,
    };
    Layer {
        content: Content::Picture(vec![tile(0, 0), tile(400, 200)]),
        scale: [1.0; 2],
        turn: 0.0,
        offset: [10.0, 20.0],
        opacity: Tween::constant(1.0),
        blend: gfx::Blend::Alpha,
        filter: None,
        standard: None,
    }
}

struct Fixed;

impl Pictures for Fixed {
    fn picture(&mut self, _: &str) -> Result<Option<Layer>, String> {
        Ok(Some(picture()))
    }

    fn mask(&mut self, name: &str) -> Result<Option<scene::Mask>, MaskError> {
        Err(MaskError::Failed(format!("no mask {name}")))
    }
}

struct Quiet;

impl Sink for Quiet {
    fn event(&mut self, _: &Event<'_>) {}
}

/// `main`: each of `tags` in turn, message 0 joins the page, a key wait, then the end.
fn exec(tags: &[&str]) -> Exec {
    let mut data = Vec::new();
    let mut code = Vec::new();
    for tag in tags {
        let offset = u8::try_from(data.len()).unwrap();
        data.extend(tag.encode_utf16().chain([0]).flat_map(u16::to_le_bytes));
        code.extend([0x09, offset, 0x04, 0, 1, 0x0E]);
    }
    code.extend([0x0F, 0x0F, 0x11, 224, 0x0F, 0x04, 1, 4, 0x0E]);
    code.extend([0x11, 220, 0x0F, 0x04, 1, 2, 0x0E, 0x05]);
    let message: Vec<u8> = "Hi".encode_utf16().flat_map(u16::to_le_bytes).collect();
    let message_len = u32::try_from(message.len()).unwrap();
    Exec {
        variables: Vec::new(),
        memory_size: 16,
        functions: vec![
            Function {
                name: "tag".into(),
                id: 0,
                offset: 0,
            },
            Function {
                name: "FrameLayer_SendMessage".into(),
                id: 1,
                offset: 0,
            },
        ],
        labels: vec![Label {
            name: "main".into(),
            offset: 0,
        }],
        data,
        code,
        message_index: std::iter::once(0..message_len).collect(),
        messages: message,
    }
}

/// The engine once the script rests at its key wait, every tag applied.
fn rested(exec: &Exec) -> Engine<'_> {
    let mut engine = Engine::new(exec, Vec::new(), TextureId(0)).unwrap();
    while engine.save().is_err() {
        assert!(engine.frame < 300, "the script reaches its key wait");
        engine.step(&mut Quiet, &mut Fixed).unwrap();
    }
    engine
}

/// Where the first layer's display point `point` (as [`picture`] places it, unmoved by the camera) shows at `time`.
fn shown(engine: &Engine<'_>, time: Micros, point: [f32; 2]) -> [f32; 2] {
    let scene = engine.scene_at(time, time, time);
    let first = &scene.layers[0];
    let [x, y] = [0, 1].map(|axis| first.scale[axis] * (point[axis] - [10.0, 20.0][axis]));
    let (sin, cos) = first.turn.sin_cos();
    [
        cos.mul_add(x, (-sin).mul_add(y, first.offset[0])),
        sin.mul_add(x, cos.mul_add(y, first.offset[1])),
    ]
}

/// The display point page point `page` shows at without a camera: the page fit to the display's width, centred in
/// the picture area.
fn display(page: [f32; 2]) -> [f32; 2] {
    let at_centre = shown_centre();
    [0, 1].map(|axis| (page[axis] - [400.0, 300.0][axis]).mul_add(1.2, at_centre[axis]))
}

/// The display point the page's centre shows at.
const fn shown_centre() -> [f32; 2] {
    [480.0, scene::AREA_HEIGHT.mul_add(0.5, scene::AREA_TOP)]
}

fn close(got: [f32; 2], expected: [f32; 2], what: &str) {
    for axis in 0..2 {
        assert!(
            (got[axis] - expected[axis]).abs() < 0.01,
            "{what}: {got:?} against {expected:?}"
        );
    }
}

#[test]
fn a_zoom_alone_scales_the_stage_about_the_display_centre() {
    let exec = exec(&["<cg src='p' time='0'>", "<layercamera zoom='2' time='1'>"]);
    let engine = rested(&exec);
    let start = engine.camera.zoom.start;
    let corner = display([200.0, 150.0]);

    close(shown(&engine, start, corner), corner, "at the start");
    let half = shown(&engine, start + 500_000, corner);
    let expected = [0, 1]
        .map(|axis| 1.5f32.mul_add(corner[axis] - shown_centre()[axis], shown_centre()[axis]));
    close(half, expected, "halfway: zoom 1.5");
    let end = [0, 1]
        .map(|axis| 2.0f32.mul_add(corner[axis] - shown_centre()[axis], shown_centre()[axis]));
    close(shown(&engine, start + 1_000_000, corner), end, "at the end");
    assert!(
        engine.natives.unknown.is_empty(),
        "{:?}",
        engine.natives.unknown
    );
}

/// A pan under a zoom runs straight on the display: the page point it ends on moves to the centre at a steady rate.
#[test]
fn a_pan_during_a_zoom_runs_straight_on_the_display() {
    let exec = exec(&[
        "<cg src='p' time='0'>",
        "<layercamera position='600,300' zoom='2' time='1'>",
    ]);
    let engine = rested(&exec);
    let start = engine.camera.zoom.start;
    let target = display([600.0, 300.0]);

    for quarter in 0..=4u8 {
        let fraction = f32::from(quarter) / 4.0;
        let time = start + Micros::from(quarter) * 250_000;
        let expected = [0, 1]
            .map(|axis| (shown_centre()[axis] - target[axis]).mul_add(fraction, target[axis]));
        close(
            shown(&engine, time, target),
            expected,
            &format!("{fraction}"),
        );
    }
}

/// The PC's view applies `RotationZ(-r)` (`0x656f2b`): `rotate='90'` turns the page counter-clockwise on the
/// display, so the point right of the centre ends above it, and halfway along the tween it has turned 45 degrees.
#[test]
fn a_turned_camera_turns_the_stage_counter_clockwise_about_the_display_centre() {
    let exec = exec(&[
        "<cg src='p' time='0'>",
        "<layercamera rotate='90' time='1'>",
    ]);
    let engine = rested(&exec);
    let start = engine.camera.rotate.start;
    let right = display([500.0, 300.0]);
    let [x, y] = shown_centre();

    close(shown(&engine, start, right), right, "at the start");
    let half = 120.0 * std::f32::consts::FRAC_1_SQRT_2;
    close(
        shown(&engine, start + 500_000, right),
        [x + half, y - half],
        "halfway: 45 degrees",
    );
    close(
        shown(&engine, start + 1_000_000, right),
        [x, y - 120.0],
        "at the end: above the centre",
    );
    assert!(
        engine.natives.unknown.is_empty(),
        "{:?}",
        engine.natives.unknown
    );
}

/// A layer's world is `Translation(-center) * Scaling * RotationZ(rotate) * Translation(position)` (`0x6565c0`):
/// `rotate='90'` turns it clockwise about its centre, after its scale, and the camera then turns the result.
#[test]
fn a_turned_layer_turns_clockwise_about_its_centre_under_the_camera() {
    let exec = exec(&[
        "<layer id='a' src='p' center='400,300' position='400,300' scale='2' rotate='90'>",
        "<layercamera rotate='30' time='0'>",
    ]);
    let engine = rested(&exec);
    let time = frame_time(engine.frame);
    let [x, y] = shown_centre();
    let (sin, cos) = 60.0f32.to_radians().sin_cos();

    // Turned 90 clockwise and doubled: 240 display px below the centre; then 30 counter-clockwise: 60 clockwise.
    close(
        shown(&engine, time, display([500.0, 300.0])),
        [240.0f32.mul_add(cos, x), 240.0f32.mul_add(sin, y)],
        "the point right of the centre",
    );
    assert!(
        engine.natives.unknown.is_empty(),
        "{:?}",
        engine.natives.unknown
    );
}

#[test]
fn a_second_tween_starts_from_the_old_target() {
    let exec = exec(&[
        "<layercamera zoom='3' time='10'>",
        "<layercamera zoom='5' time='1'>",
    ]);
    let engine = rested(&exec);

    assert_eq!(
        engine.camera.zoom.from, 3.0,
        "not where the first tween had got to"
    );
    assert_eq!(engine.camera.zoom.to, 5.0);
    assert_eq!(engine.camera.zoom.duration, 1_000_000);
}

/// main-22 `a2` (`ka_9_ka_09_d`, clock 1, no skip): the PC's pan animator for `accel='1'` (curve 31) wrote x 385.8298
/// and 383.37823 at 24 and 26 clock ms into its 200 ms run from 400 to -400, and 0 off `1 - cos(p pi/2)` over 20
/// reads.
#[test]
fn accel_1_pans_on_the_pcs_in_sine() {
    let exec = exec(&[
        "<layercamera position='400,300' zoom='1' time='0'>",
        "<layercamera position='-400,300' time='200ms' accel='1'>",
    ]);
    let engine = rested(&exec);
    let pan = engine.camera.position[0];

    for (ms, pc) in [(24, 385.8298), (26, 383.37823)] {
        let ours = pan.at(pan.start + ms * 1000);
        assert!((ours - pc).abs() < 0.01, "{ms} ms: {ours} against {pc}");
    }
}

#[test]
fn a_cg_resets_the_camera() {
    let exec = exec(&[
        "<layercamera position='450,150' zoom='3' time='0'>",
        "<cg src='p' time='0'>",
    ]);
    let engine = rested(&exec);

    assert_eq!(engine.camera, engine::Camera::default());
    let time = frame_time(engine.frame);
    close(
        shown(&engine, time, [10.0, 20.0]),
        [10.0, 20.0],
        "the picture unmoved",
    );
}

#[test]
fn the_cg_macros_reset_string_is_taken() {
    let exec = exec(&["<layercamera zoom='1' rotate='0' position='400 300 -300'>"]);
    let engine = rested(&exec);

    assert!(
        engine.natives.unknown.is_empty(),
        "{:?}",
        engine.natives.unknown
    );
    assert_eq!(engine.camera, engine::Camera::default());
}

/// The 0.5 s tweens still run at the save: the load runs them on from their own starts (saves-5), so the loaded view
/// matches the unbroken one frame by frame and both reach the targets.
#[test]
fn a_save_keeps_the_camera_running_to_its_targets() {
    let exec = exec(&[
        "<cg src='p' time='0'>",
        "<layercamera position='450,150' zoom='3' time='0.5' accel='-1'>",
        "<layercamera rotate='20' time='0.5'>",
    ]);
    let mut engine = rested(&exec);
    let save = engine.save().unwrap().to_bytes().unwrap();

    let mut loaded = Engine::new(&exec, Vec::new(), TextureId(0)).unwrap();
    loaded
        .load(saves::Save::from_bytes(&save).unwrap(), &mut Fixed)
        .unwrap();
    for _ in 0..3 {
        engine.step(&mut Quiet, &mut Fixed).unwrap();
        loaded.step(&mut Quiet, &mut Fixed).unwrap();
    }

    let time = frame_time(loaded.frame);
    let point = display([450.0, 150.0]);
    close(
        shown(&loaded, time, point),
        shown(&engine, time, point),
        "the same view",
    );
    let later = time + 1_000_000;
    assert_eq!(loaded.camera.zoom.at(later), 3.0);
    assert_eq!(loaded.camera.rotate.at(later), 20.0);
    assert_eq!(
        loaded.camera.position.map(|pan| pan.at(later)),
        [450.0, 150.0]
    );
}

fn tiles_drawn(list: &gfx::DrawList) -> usize {
    let quads = list.passes.iter().flat_map(|pass| &pass.quads);
    quads
        .filter(|quad| quad.source == gfx::Source::Texture(TextureId(1)))
        .count()
}

#[test]
fn a_zoom_of_eight_draws_only_the_tiles_on_the_display() {
    let plain_exec = exec(&["<cg src='p' time='0'>"]);
    let mut plain = rested(&plain_exec);
    let zoomed_exec = exec(&["<cg src='p' time='0'>", "<layercamera zoom='8' time='0'>"]);
    let mut zoomed = rested(&zoomed_exec);

    assert_eq!(tiles_drawn(&plain.step(&mut Quiet, &mut Fixed).unwrap()), 2);
    assert_eq!(
        tiles_drawn(&zoomed.step(&mut Quiet, &mut Fixed).unwrap()),
        1
    );
}

/// A `<shake>` moves the camera by `amp` page units, as the PC's view moves (layer-camera-3, PC frame 2399): 1.2
/// display px per unit at zoom 1, twice that under a zoom of 2.
#[test]
fn a_shake_moves_the_camera_in_page_units() {
    for zoom in [1u8, 2] {
        let camera = format!("<layercamera zoom='{zoom}' time='0'>");
        let exec = exec(&["<cg src='p' time='0'>", camera.as_str()]);
        let mut engine = rested(&exec);
        let start = frame_time(engine.frame);
        let point = display([200.0, 150.0]);
        let still = shown(&engine, start, point);
        engine.shake = Some(engine::Shake {
            start,
            duration: 200_000,
            amplitude: 20.0,
            vertical: true,
            looping: false,
        });

        let peak = shown(&engine, start + 50_000, point);

        let expected = [
            still[0],
            (-20.0f32 * 1.2).mul_add(f32::from(zoom), still[1]),
        ];
        close(peak, expected, &format!("zoom {zoom}"));
    }
}

/// Under skip a `<shake>` never moves the stage: the PC's page records of `ka_13_13_l` 31231.0 to 31249.0, 2 to 3 of
/// its passes apart with a 0.2 s shake on most, hold file `429b7b` at its rest throughout, where ours drew the
/// shake's -27.7 display px 33 ms in (pages-9).
#[test]
fn skip_shows_no_shake() {
    let exec = exec(&[
        "<cg src='p' time='0'>",
        "<shake src='shake?amp=20&time=0.2'>",
    ]);
    let point = display([200.0, 150.0]);
    let furthest = |skip: bool| {
        let mut engine = Engine::new(&exec, Vec::new(), TextureId(0)).unwrap();
        engine.skip.on = skip;
        let mut furthest = 0.0f32;
        for _ in 0..12 {
            engine.step(&mut Quiet, &mut Fixed).unwrap();
            let time = frame_time(engine.frame);
            if !engine.scene_at(time, time, time).layers.is_empty() {
                furthest = furthest.max((shown(&engine, time, point)[1] - point[1]).abs());
            }
        }
        furthest
    };

    assert!(furthest(false) > 20.0, "played, the shake moves the stage");
    assert!(furthest(true) < 0.01, "skipped, it does not");
}

/// Under skip a looping shake holds the stage at rest too, and runs on once the skip ends: the PC's tween update
/// `0x642150` sets each tween's now to its end while the skip check `0x5096f0` holds, so each pass `shakeloop`
/// adds ends on its first step (moving-5 hook `tweener`: under skip its time stayed 0 to 8 ms a run).
#[test]
fn a_skipped_looping_shake_holds_the_stage_at_rest() {
    let exec = exec(&[
        "<cg src='p' time='0'>",
        "<shake src='shakeloop?amp=20&time=0.5'>",
    ]);
    let point = display([200.0, 150.0]);
    let mut engine = Engine::new(&exec, Vec::new(), TextureId(0)).unwrap();
    let furthest = |engine: &mut Engine<'_>, skip: bool| {
        engine.skip.on = skip;
        let mut furthest = 0.0f32;
        for _ in 0..12 {
            engine.step(&mut Quiet, &mut Fixed).unwrap();
            let time = frame_time(engine.frame);
            if !engine.scene_at(time, time, time).layers.is_empty() {
                furthest = furthest.max((shown(engine, time, point)[1] - point[1]).abs());
            }
        }
        furthest
    };

    assert!(
        furthest(&mut engine, true) < 0.01,
        "skipped, the loop holds the stage still"
    );
    assert!(
        furthest(&mut engine, false) > 1.0,
        "after the skip, the loop moves the stage"
    );
}

/// The frames from the one a `<layercamera zoom='1' time='{ms}ms'>` after a jump to zoom 5 first shows to the first
/// at zoom 1, with the zoom that first frame shows, played or skipped at `SkipSpeedHigh` `high`.
fn zoom_frames(ms: u32, skip: bool, high: &str) -> (u64, f32) {
    let zoom = format!("<layercamera zoom='1' time='{ms}ms'>");
    let exec = exec(&[
        "<cg src='p' time='0'>",
        "<layercamera zoom='5' time='0'>",
        &zoom,
    ]);
    let mut engine = Engine::new(&exec, Vec::new(), TextureId(0)).unwrap();
    engine.set_config("SkipSpeedHigh", high.to_owned());
    let mut first = None;
    for _ in 0..600 {
        engine.skip.on = skip;
        let drawn = frame_time(engine.frame) + engine.camera.ahead;
        engine.step(&mut Quiet, &mut Fixed).unwrap();
        let shown = engine.camera.zoom.at(drawn);
        if engine.camera.zoom.duration == 0 {
            continue;
        }
        let (start, at_start) = *first.get_or_insert((engine.frame, shown));
        if (shown - 1.0).abs() < f32::EPSILON {
            return (engine.frame - start, at_start);
        }
    }
    panic!("the zoom of {ms} ms ends");
}

/// Under skip a `<layercamera>` tween runs on the PC's skip clock, twice the wall time a frame (`0x50ef10`), four
/// times under `SkipSpeedHigh`, from its start on its first frame (moving-2). Row 118: `r_3_3_u`'s 5000 ms zoom still
/// ran on the PC's page records 2,985 ms after its tag, where ours had ended it at once; `ka_13_13_l`'s 300 ms zoom
/// ends within 150 ms.
#[test]
fn skip_runs_a_camera_tween_on_the_skip_clock() {
    assert_eq!(zoom_frames(300, false, "FALSE"), (9, 5.0), "played");
    assert_eq!(zoom_frames(300, true, "FALSE"), (5, 5.0), "skipped: 150 ms");
    assert_eq!(zoom_frames(300, true, "TRUE"), (3, 5.0), "high: 75 ms");
    assert_eq!(
        zoom_frames(5000, true, "FALSE"),
        (75, 5.0),
        "skipped: 2500 ms"
    );
}

/// A skipped `<wait>` moves the animators' clock to the wait's end (`0x50ef80` -> `0x50eee0`): on the PC,
/// `ka_13_13_l`'s 300 ms zoom ends when a skipped wait after it moves that clock 508 ms within one frame, where
/// `r_3_3_u`'s 5 s zoom, with no long wait in its way, runs 2,241 ms of wall time on the x2 clock (moving-4).
#[test]
fn a_skipped_wait_ends_a_camera_tween() {
    let exec = exec(&[
        "<cg src='p' time='0'>",
        "<layercamera zoom='5' time='0'>",
        "<layercamera zoom='1' time='300ms'>",
        "<wait time='0.5'>",
    ]);
    let mut engine = Engine::new(&exec, Vec::new(), TextureId(0)).unwrap();
    let mut shown = Vec::new();
    for _ in 0..10 {
        engine.skip.on = true;
        engine.step(&mut Quiet, &mut Fixed).unwrap();
        let drawn = frame_time(engine.frame) + engine.camera.ahead;
        if engine.camera.zoom.duration > 0 {
            shown.push(engine.camera.zoom.at(drawn));
        }
    }
    assert_eq!(shown.first(), Some(&1.0), "the next frame shows its end");
}

/// A `<layerwait>` waits for the camera's tween with the layers' (`0x65a160` takes the latest of their ends and the
/// camera's, `0x657340`) through the `<wait>` call (`0x50ed50`), so skipped it moves the animators' clock to the
/// camera's end: `r_2_2_i` 2883's PC page shows the camera at its end after two `<layerwait>`s (moving-6).
#[test]
fn a_skipped_layerwait_ends_a_camera_tween() {
    let exec = exec(&[
        "<cg src='p' time='0'>",
        "<layercamera zoom='5' time='0'>",
        "<layercamera zoom='1' time='500ms'>",
        "<layerwait>",
    ]);
    let mut engine = Engine::new(&exec, Vec::new(), TextureId(0)).unwrap();
    let mut shown = Vec::new();
    for _ in 0..10 {
        engine.skip.on = true;
        engine.step(&mut Quiet, &mut Fixed).unwrap();
        let drawn = frame_time(engine.frame) + engine.camera.ahead;
        if engine.camera.zoom.duration > 0 {
            shown.push(engine.camera.zoom.at(drawn));
        }
    }
    assert_eq!(shown.first(), Some(&1.0), "the next frame shows its end");
}

/// A `<cg>` of black is the whole 800x600 page, as the PC's (moving-2: 1280x960 display px at zoom 1, 3200x2400 at
/// zoom 2.5), so a zoom panned near the page's top shows no edge of it: `ma_13_13_r2` showed ours' top edge 53 px
/// down the PC's black.
#[test]
fn a_zoom_near_the_page_top_shows_black_over_the_whole_display() {
    let exec = exec(&[
        "<cg src='black' time='0'>",
        "<layercamera position='550,150' zoom='2.5' time='0'>",
    ]);
    let engine = rested(&exec);
    let time = frame_time(engine.frame);
    let scene = engine.scene_at(time, time, time);
    let black = &scene.layers[0];
    let Content::Fill { colour, rect } = black.content else {
        panic!("the first layer is the black fill: {:?}", black.content);
    };
    assert_eq!(colour, [0, 0, 0, 255]);
    let [left, top] = [0, 1].map(|axis| black.scale[axis].mul_add(rect[axis], black.offset[axis]));
    let [right, bottom] =
        [0, 1].map(|axis| black.scale[axis].mul_add(rect[axis + 2], black.offset[axis]));
    assert!(
        left <= 0.0 && top <= 0.0 && right >= 960.0 && bottom >= 544.0,
        "the black spans {left},{top} to {right},{bottom}"
    );
}

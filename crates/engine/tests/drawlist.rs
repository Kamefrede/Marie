//! A scripted fade's draw-list records at an exact engine time, as `marie --drawlist --at-ms` writes them: the engine
//! steps to the frame whose state shows at that time, the scene draws at the time itself, and the records place the
//! quads in the PC's 1280x720 pixels.

use engine::{Engine, MaskError, Pictures};
use format::exec::{Exec, Function, Label};
use gfx::TextureId;
use scene::{Content, Layer, Tile, Tween};

const WHITE: TextureId = TextureId(0);
const TILE: TextureId = TextureId(1);

struct Fixed;

struct Quiet;

impl trace::Sink for Quiet {
    fn event(&mut self, _: &trace::Event<'_>) {}
}

impl Pictures for Fixed {
    fn picture(&mut self, name: &str) -> Result<Option<Layer>, String> {
        assert_eq!(name, "pic");
        Ok(Some(Layer {
            content: Content::Picture(vec![Tile {
                texture: TILE,
                x: 0,
                y: 0,
                width: 240,
                height: 240,
                shown: [240, 240],
                border: 0,
            }]),
            scale: [2.0; 2],
            turn: 0.0,
            offset: [30.0, 62.0],
            opacity: Tween::constant(1.0),
            blend: gfx::Blend::Alpha,
            filter: None,
            standard: None,
        }))
    }

    fn mask(&mut self, _: &str) -> Result<Option<scene::Mask>, MaskError> {
        Err(MaskError::Absent)
    }
}

const FADE: &str = "<cg src='pic' time='300ms'>";

/// `main`: `tag(tag)`, then the end.
fn exec(tag: &str) -> Exec {
    let mut data = Vec::new();
    data.extend(tag.encode_utf16().chain([0]).flat_map(u16::to_le_bytes));
    Exec {
        variables: Vec::new(),
        memory_size: 16,
        functions: vec![Function {
            name: "tag".into(),
            id: 0,
            offset: 0,
        }],
        labels: vec![Label {
            name: "main".into(),
            offset: 0,
        }],
        data,
        code: vec![0x09, 0, 0x04, 0, 1, 0x0E, 0x05],
        message_index: Vec::new(),
        messages: Vec::new(),
    }
}

fn records_at(time: u64) -> Vec<String> {
    tag_records_at(FADE, time)
}

/// The records at `time` of a script that runs `tag`, with `tag` applied on frame 0.
fn tag_records_at(tag: &str, time: u64) -> Vec<String> {
    let passes = [
        time,
        time.saturating_sub(engine::frame_time(1)),
        time.saturating_sub(engine::frame_time(2)),
    ];
    tag_records_at_passes(tag, passes)
}

/// The records at `time` of a script that runs `tag` from frame 0, with the two tween passes before at `prev` and
/// `prevprev`.
fn tag_records_at_passes(tag: &str, [time, prev, prevprev]: [u64; 3]) -> Vec<String> {
    let exec = exec(tag);
    let mut engine = Engine::new(&exec, Vec::new(), WHITE).unwrap();
    while engine.frame <= engine::frame_at(time) {
        engine.step(&mut Quiet, &mut Fixed).unwrap();
    }
    let list = engine.scene_at(time, prev, prevprev).frame(time);
    let mut out = String::new();
    trace::drawlist::write(
        &mut out,
        engine::frame_at(time),
        time,
        &list,
        |quad| match quad.source {
            gfx::Source::Texture(TILE) => Some(trace::drawlist::Named {
                texture: "dzi:pic.dzi#0/0_0".to_owned(),
                cell: None,
            }),
            _ => None,
        },
    );
    out.lines().map(str::to_owned).collect()
}

#[test]
fn mid_fade_the_old_screen_is_half_transparent_over_the_placed_picture() {
    let records = records_at(150_000);

    assert_eq!(
        records,
        [
            "{\"ev\":\"dl_clear\",\"frame\":4,\"target\":\"display\",\"color\":\"0xff000000\",\"rect\":null}",
            "{\"ev\":\"dl_quad\",\"frame\":4,\"order\":0,\"target\":\"display\",\"dest\":[40,80,680,720],\
             \"corners\":[[40,80],[40,720],[680,80],[680,720]],\
             \"src\":[0,0,1,1],\"texture\":\"dzi:pic.dzi#0/0_0\",\"fill\":\"0xffffffff\",\"blend\":[1,5,6,1],\
             \"program\":\"texture\"}",
            "{\"ev\":\"dl_quad\",\"frame\":4,\"order\":1,\"target\":\"display\",\"dest\":[0,0,1280,720],\
             \"corners\":[[0,0],[0,720],[1280,0],[1280,720]],\
             \"src\":[0,0,1,1],\"texture\":\"capture:0\",\"fill\":\"0x7fffffff\",\"blend\":[1,5,6,1],\
             \"program\":\"texture\"}",
            "{\"ev\":\"dl_frame\",\"frame\":4,\"ms\":150,\"quads\":2,\"passes\":1}",
        ]
    );
}

#[test]
fn the_time_not_the_frame_sets_the_fade() {
    let fill = |records: &[String]| records[2].split("\"fill\":").nth(1).unwrap()[..12].to_owned();

    let (on_frame, between) = (records_at(100_000), records_at(110_000));

    // The PC truncates 255 x (1 - elapsed / time) in floats: a third through draws 169, as 600 ms into 1000 ms draws
    // 101 (layer-camera-14, overlap-rule-others.txt: 3 of 3 such frames).
    assert_eq!(fill(&on_frame), "\"0xa9ffffff\"", "a third through");
    assert_eq!(
        fill(&between),
        "\"0xa1ffffff\"",
        "ten ms on, between frames 3 and 4"
    );
}

#[test]
fn a_frames_own_time_shows_that_frame() {
    // Frame 226 starts at 7,533,333 us: a record there is frame 226's, one us earlier frame 225's.
    for frame in 1..1000 {
        let time = engine::frame_time(frame);
        assert_eq!(engine::frame_at(time), frame, "frame {frame}");
        assert_eq!(
            engine::frame_at(time - 1),
            frame - 1,
            "before frame {frame}"
        );
    }
    let records = records_at(engine::frame_time(5));
    assert_eq!(
        records.last().unwrap(),
        "{\"ev\":\"dl_frame\",\"frame\":5,\"ms\":166.666,\"quads\":2,\"passes\":1}"
    );
}

#[test]
fn an_effect_pass_between_frames_is_placed_at_the_time_itself() {
    // effect1's pass B grows the capture from 1 to 1.05 over 1 s (easeOutExpo) about the picture area's centre, from
    // the tag's frame 0; pass A is transparent. 110 ms lies between frames 3 and 4.
    let left = |time: u64| {
        let records = tag_records_at("<ef src='effect1'>", time);
        let quad = records
            .iter()
            .find(|record| record.contains("capture:"))
            .unwrap();
        let dest = quad.split("\"dest\":[").nth(1).unwrap();
        dest.split(',').next().unwrap().parse::<f32>().unwrap()
    };
    let grow = Tween {
        start: 0,
        duration: 1_000_000,
        from: 1.0,
        to: 1.05,
        ease: scene::Ease::OutExpo,
    };
    let expected = |time| 1280.0 * (1.0 - grow.at(time)) / 2.0;

    let (on_frame, between) = (left(100_000), left(110_000));

    assert!((on_frame - expected(100_000)).abs() < 0.01, "{on_frame}");
    assert!((between - expected(110_000)).abs() < 0.01, "{between}");
    assert!(between < on_frame - 0.5, "{between} {on_frame}");
}

#[test]
fn an_effect_ends_on_the_pcs_passes() {
    // ef-12 run 1 frames 1492-1495, ms from effect2's start: passes at 995, 1005 and 1014, then a frame with none.
    let captures = |passes: [u64; 3]| {
        tag_records_at_passes("<ef src='effect2'>", passes.map(|ms| ms * 1000))
            .iter()
            .filter(|record| record.contains("capture:"))
            .count()
    };

    assert_eq!(captures([995, 986, 977]), 2, "both passes before 1 s");
    assert_eq!(
        captures([1005, 995, 986]),
        1,
        "pass A alone on the first pass past 1 s"
    );
    assert_eq!(
        captures([1014, 1005, 995]),
        1,
        "and on the next, two passes after the last before 1 s"
    );
    assert_eq!(captures([1023, 1014, 1005]), 0, "then neither");
}

#[test]
fn an_effect_pass_eased_under_zero_draws_at_byte_zero() {
    // ef-12 run 1 frame 3349: effect2's pass B at 998 ms, where easeOutExpo's 1.001 scale takes alpha 1 -> 0 under 0.
    let records = tag_records_at_passes("<ef src='effect2'>", [998_000, 991_000, 986_000]);
    let added: Vec<&String> = records
        .iter()
        .filter(|record| record.contains("capture:") && record.contains("[1,5,2,1]"))
        .collect();

    assert_eq!(added.len(), 1, "{records:?}");
    assert!(added[0].contains("\"fill\":\"0x00ffffff\""), "{}", added[0]);
}

/// A timed `<cg>` with no mask under a plain skip shows the new picture whole on its first frame: the PC draws its
/// overlap over it at tfactor `0x00ffffff`, so none of the old picture shows, then the new picture alone (leftovers-23
/// r1, Ctrl held, `time='1000ms'`, frames 2910 and 2911).
#[test]
fn a_skipped_timed_cg_with_no_mask_shows_the_new_picture_whole_on_its_first_frame() {
    let exec = exec("<cg src='pic' time='1000ms'>");
    let mut engine = Engine::new(&exec, Vec::new(), WHITE).unwrap();
    engine.skip.on = true;
    engine.step(&mut Quiet, &mut Fixed).unwrap();
    let time = engine::frame_time(0);
    let list = engine.scene_at(time, time, time).frame(time);
    let mut out = String::new();
    trace::drawlist::write(&mut out, 0, time, &list, |_| None);
    let quads: Vec<_> = out
        .lines()
        .filter(|record| record.contains("dl_quad"))
        .collect();
    assert_eq!(quads.len(), 1, "{out}");
    assert!(quads[0].contains("\"texture\":\"tex:1\""), "{out}");
    assert!(quads[0].contains("\"fill\":\"0xffffffff\""), "{out}");
}

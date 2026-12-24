//! A choice end to end: the script holds at an open choice until the player's pick reaches [`Engine::answer`], then
//! takes the picked branch. A disabled option or a pick with no choice open is refused.

use engine::{Audio, Engine, Input, MaskError, Pictures, SystemSe};
use format::exec::{Exec, Function, Label};
use gfx::TextureId;
use scene::Layer;
use trace::{Event, Sink};

const SEND_MESSAGE: u8 = 1;
const GET_RESULT: u8 = 2;
const OPTION_ENABLED: u32 = 0x1_0000;

struct None_;

impl Pictures for None_ {
    fn picture(&mut self, name: &str) -> Result<Option<Layer>, String> {
        Err(format!("no picture {name}"))
    }

    fn mask(&mut self, name: &str) -> Result<Option<scene::Mask>, MaskError> {
        Err(MaskError::Failed(format!("no mask {name}")))
    }

    fn chara(&mut self, name: &str, _: &str, _: &str) -> Result<Option<Layer>, String> {
        Err(format!("no character {name}"))
    }

    fn screen(&mut self, path: &str) -> Result<Option<String>, String> {
        match path {
            "screen/select/select.svg" => Ok(Some(SELECT.to_owned())),
            engine::menu::SVG => Ok(Some(MENU.to_owned())),
            engine::yes_no::SVG => Ok(Some(YES_NO.to_owned())),
            _ => Err(format!("no screen {path}")),
        }
    }

    fn screen_picture(&mut self, path: &str) -> Result<Option<Layer>, String> {
        if path != "screen/menu/frame.dzi" {
            return Err(format!("no screen picture {path}"));
        }
        Ok(Some(Layer {
            content: scene::Content::Picture(vec![scene::Tile {
                texture: MENU_BAR,
                x: 0,
                y: 0,
                width: 64,
                height: 64,
                shown: [64, 64],
                border: 0,
            }]),
            scale: [1.0; 2],
            turn: 0.0,
            offset: [0.0; 2],
            opacity: scene::Tween::constant(1.0),
            blend: gfx::Blend::Alpha,
            filter: None,
        }))
    }
}

/// A made-up menu of its bar alone, `frame.png` as `menu.svg` places it.
const MENU: &str = "<svg width='640px' height='360px'><g transform='scale(0.8)'>\
    <image id='frame' x='0' y='0' width='1282' height='79' xlink:href='./frame.png' opacity='1'/>\
    <ui:button tabstop='true' id='title_btn' x='1100' y='10' width='100' height='60'/></g></svg>";
const YES_NO: &str = "<svg width='640px' height='360px'><g transform='scale(0.8)'>\
    <ui:button tabstop='true' id='yes_btn' x='325' y='295' width='310' height='69'/>\
    <ui:button tabstop='true' id='no_btn' x='647' y='295' width='310' height='69'/></g></svg>";
const MENU_BAR: TextureId = TextureId(50);

/// A made-up option template with `select.svg`'s geometry: the root's size, the art's `scale(0.8)`, one tab-stop
/// button and a white and a red text box.
const SELECT: &str = "<svg width='749px' height='58px'><g transform='scale(0.8)'><defs>\
    <ui:richtext id='plain' x='2' y='10' width='931' height='69' fontsize='24' color='white'>a</ui:richtext>\
    <ui:richtext id='lit' x='2' y='10' width='931' height='69' fontsize='24 ' color='red'>b</ui:richtext></defs>\
    <g id='off'><use xlink:href='#plain'/></g><g id='focused'><use xlink:href='#lit'/></g>\
    <ui:button tabstop='true' id='button' x='2' y='10' width='931' height='69' off='#off' off_focus='#focused'/>\
    </g></svg>";

#[derive(Default)]
struct Log(Vec<String>);

impl Sink for Log {
    fn event(&mut self, event: &Event<'_>) {
        match event {
            Event::Tag { name, .. } => self.0.push(format!("tag {name}")),
            Event::Choice { count, picked } => self.0.push(format!("choice {picked} of {count}")),
            _ => {}
        }
    }
}

/// `FrameLayer_SendMessage(0, code, word)`: arguments are pushed last first.
fn send(code: &mut Vec<u8>, message: u8, word: u32) {
    code.push(0x0D);
    code.extend(word.to_le_bytes());
    code.extend([0x11, message, 0x0F, 0x04, SEND_MESSAGE, 3, 0x0E]);
}

/// `FrameLayer_SendMessage(0, 116, word, text)`: an option with its text as a data string.
fn option(code: &mut Vec<u8>, data: &mut Vec<u8>, word: u32, text: &str) {
    let offset = u32::try_from(data.len()).unwrap() + vm::DATA_BASE;
    data.extend(text.encode_utf16().chain([0]).flat_map(u16::to_le_bytes));
    code.push(0x0D);
    code.extend(offset.to_le_bytes());
    code.push(0x0D);
    code.extend(word.to_le_bytes());
    code.extend([0x11, 116, 0x0F, 0x04, SEND_MESSAGE, 4, 0x0E]);
}

fn tag(code: &mut Vec<u8>, data: &mut Vec<u8>, text: &str) {
    let offset = u16::try_from(data.len()).unwrap();
    data.extend(text.encode_utf16().chain([0]).flat_map(u16::to_le_bytes));
    code.push(0x0A);
    code.extend(offset.to_le_bytes());
    code.extend([0x04, 0, 1, 0x0E]);
}

/// `main`: a three-option choice whose first option is disabled, then `<one>` when option 1 is picked and `<two>`
/// otherwise.
fn exec() -> Exec {
    exec_with(|_| {})
}

/// [`exec`] with `before` the choice.
fn exec_with(before: impl FnOnce(&mut Vec<u8>)) -> Exec {
    let mut code = Vec::new();
    let mut data = Vec::new();
    // main@title's title point, which a return to the title resumes after.
    send(&mut code, 157, 0);
    before(&mut code);
    send(&mut code, 115, 0);
    for (word, text) in [
        (0, "a"),
        (OPTION_ENABLED | 1, "b"),
        (OPTION_ENABLED | 2, "c"),
    ] {
        option(&mut code, &mut data, word, text);
    }
    send(&mut code, 117, 0);
    code.extend([0x04, GET_RESULT, 0, 0x11, 1, 0x15, 0x02]);
    let jump = code.len();
    code.extend([0; 4]);
    tag(&mut code, &mut data, "<two>");
    code.push(0x05);
    let one = u32::try_from(code.len()).unwrap();
    code[jump..jump + 4].copy_from_slice(&one.to_le_bytes());
    tag(&mut code, &mut data, "<one>");
    code.push(0x05);
    let function = |name: &str, id| Function {
        name: name.into(),
        id,
        offset: 0,
    };
    Exec {
        variables: Vec::new(),
        memory_size: 16,
        functions: vec![
            function("tag", 0),
            function("FrameLayer_SendMessage", SEND_MESSAGE.into()),
            function("System_GetResult", GET_RESULT.into()),
        ],
        labels: vec![Label {
            name: "main".into(),
            offset: 0,
        }],
        data,
        code,
        message_index: Vec::new(),
        messages: Vec::new(),
    }
}

fn run_to_end(engine: &mut Engine<'_>, log: &mut Log) {
    while engine.end.is_none() {
        engine.step(log, &mut None_).unwrap();
        assert!(engine.frame < 30, "the script ends");
    }
}

#[test]
fn the_script_waits_at_a_choice_and_takes_the_picked_branch() {
    let exec = exec();
    for (picked, tag) in [(1, "tag one"), (2, "tag two")] {
        let mut engine = Engine::new(&exec, Vec::new(), TextureId(0)).unwrap();
        let mut log = Log::default();
        for _ in 0..3 {
            engine.step(&mut log, &mut None_).unwrap();
        }
        assert_eq!(
            engine.choice(),
            Some(&[1, 2][..]),
            "only enabled options are offered"
        );
        assert_eq!(engine.natives.unanswered_texts(), ["b", "c"]);
        assert_eq!(engine.end, None);
        assert!(log.0.is_empty(), "the script holds at the choice");
        engine.answer(picked, &mut log).unwrap();
        assert_eq!(engine.choice(), None);
        let answered = engine.frame;
        // The PC holds the script until the options' 0.5 s fade out has run.
        while log.0.len() < 2 {
            assert!(
                engine.frame <= answered + 15,
                "the branch runs no earlier than the fade's end"
            );
            engine.step(&mut log, &mut None_).unwrap();
        }
        assert_eq!(
            engine.frame - 1,
            answered + 15,
            "the branch runs as the fade ends"
        );
        run_to_end(&mut engine, &mut log);
        assert_eq!(log.0, [format!("choice {picked} of 3"), tag.to_owned()]);
    }
}

#[test]
fn a_disabled_option_or_no_open_choice_is_refused() {
    let exec = exec();
    let mut engine = Engine::new(&exec, Vec::new(), TextureId(0)).unwrap();
    let mut log = Log::default();
    assert!(engine.answer(1, &mut log).is_err(), "no choice is open yet");
    engine.step(&mut log, &mut None_).unwrap();
    assert!(engine.answer(0, &mut log).is_err(), "option 0 is disabled");
    assert_eq!(
        engine.choice(),
        Some(&[1, 2][..]),
        "a refused pick leaves the choice open"
    );
    engine.answer(2, &mut log).unwrap();
    run_to_end(&mut engine, &mut log);
    assert_eq!(log.0, ["choice 2 of 3", "tag two"]);
}

/// The choice's screen sounds as on the PC (choice-4 run 1, title-music run 1): focus on each key move, mouseover
/// when the pointer enters an option, ok on a pick by click or Return. A move within an option or off them, Return
/// with no option focused, and a restored pick play nothing.
#[test]
fn a_choice_plays_focus_on_a_move_mouseover_on_a_new_option_and_ok_on_a_pick() {
    let exec = exec();
    let point = |engine: &Engine, option: usize| {
        (0..544)
            .map(|y: u16| (480.0, f32::from(y)))
            .find(|&(x, y)| engine.choice_screen.at(x, y, 2) == Some(option))
            .map(|(x, y)| (x, y + 4.0))
            .unwrap()
    };
    let open = || {
        let mut engine = Engine::new(&exec, Vec::new(), TextureId(0)).unwrap();
        // The options take input once their 0.5 s fade in has ended (leftovers-10 runs e2, e3).
        for _ in 0..3 + 15 {
            engine.step(&mut Log::default(), &mut None_).unwrap();
        }
        assert!(engine.choice().is_some());
        engine
    };
    let sounds = |engine: &mut Engine| std::mem::take(&mut engine.audio);
    let system = |sound| vec![Audio::System(sound)];

    let mut engine = open();
    let (x, y) = point(&engine, 1);
    for (input, heard) in [
        (Input::Forward, system(SystemSe::Focus)),
        (Input::Forward, system(SystemSe::Focus)),
        (Input::Back, system(SystemSe::Focus)),
        (Input::Hover { x, y }, system(SystemSe::Mouseover)),
        (Input::Hover { x: x + 4.0, y }, Vec::new()),
        (Input::Hover { x: 0.0, y: 0.0 }, Vec::new()),
        (Input::Hover { x, y }, system(SystemSe::Mouseover)),
        (Input::Tap { x, y }, system(SystemSe::Ok)),
    ] {
        engine.input(input, &mut Log::default()).unwrap();
        assert_eq!(sounds(&mut engine), heard, "{input:?}");
    }
    assert_eq!(engine.choice(), None, "the click picked");

    let mut engine = open();
    engine.input(Input::Confirm, &mut Log::default()).unwrap();
    assert!(engine.choice().is_some(), "Return with no option focused");
    assert_eq!(sounds(&mut engine), [], "Return with no option focused");
    engine.input(Input::Forward, &mut Log::default()).unwrap();
    sounds(&mut engine);
    engine.input(Input::Confirm, &mut Log::default()).unwrap();
    assert_eq!(engine.choice(), None, "Return picked");
    assert_eq!(sounds(&mut engine), system(SystemSe::Ok), "Return's pick");

    let mut engine = open();
    engine.answer(1, &mut Log::default()).unwrap();
    assert_eq!(sounds(&mut engine), [], "a restored pick");
}

/// gaps-3's PC run at `r_1_1_b` with `g_ex` only (4 options, 1 and 3 enabled): the PC built two `select` buttons, the
/// locked options neither drawn nor focusable. Down, Down, Down, Up each played `focus` (Down wraps from the last
/// shown option to the first) and Return played `ok` and took the second shown option.
#[test]
fn a_locked_option_is_skipped_by_the_keys_and_down_wraps_over_the_shown_ones() {
    let exec = exec();
    let mut engine = Engine::new(&exec, Vec::new(), TextureId(0)).unwrap();
    for _ in 0..3 + 15 {
        engine.step(&mut Log::default(), &mut None_).unwrap();
    }
    assert_eq!(
        engine.choice(),
        Some(&[1, 2][..]),
        "the locked option 0 is not offered"
    );
    for input in [Input::Forward, Input::Forward, Input::Forward, Input::Back] {
        engine.input(input, &mut Log::default()).unwrap();
        assert_eq!(
            std::mem::take(&mut engine.audio),
            [Audio::System(SystemSe::Focus)],
            "{input:?}"
        );
    }
    let mut log = Log::default();
    engine.input(Input::Confirm, &mut log).unwrap();
    assert_eq!(
        std::mem::take(&mut engine.audio),
        [Audio::System(SystemSe::Ok)]
    );
    assert_eq!(log.0, ["choice 2 of 3"]);
}

/// reader-5 `hide7`: H at a choice hid the window with `check` (`PSP_HIDE`), H brought it back with `check`, and a
/// click while hidden brought it back with `check` and picked nothing (no script call followed).
#[test]
fn a_hide_at_a_choice_hides_the_options_and_a_click_brings_them_back_without_picking() {
    let exec = exec();
    let mut engine = Engine::new(&exec, Vec::new(), TextureId(0)).unwrap();
    for _ in 0..3 {
        engine.step(&mut Log::default(), &mut None_).unwrap();
    }
    assert!(engine.choice().is_some());
    let check = [Audio::System(SystemSe::Check)];
    let mut layers = Vec::new();
    for (input, shown) in [
        (Input::Hide, false),
        (Input::Hide, true),
        (Input::Hide, false),
        (Input::Confirm, true),
    ] {
        engine.audio.clear();
        engine.input(input, &mut Log::default()).unwrap();
        assert_eq!(engine.audio, check, "{input:?}");
        assert_eq!(engine.message_window.shown(), shown, "{input:?}");
        assert!(engine.choice().is_some(), "{input:?} picks nothing");
        engine.step(&mut Log::default(), &mut None_).unwrap();
        layers.push(engine.scene.layers.len());
    }
    // reader-6, `hide7`: the options stop drawing on the hide's frame and draw again when it ends.
    assert!(layers[0] < layers[1], "{layers:?}");
    assert_eq!([layers[0], layers[1]], [layers[2], layers[3]]);
}

/// `FrameLayer_SendMessage(0, ...)` with any arguments, the last pushed first.
fn call(code: &mut Vec<u8>, args: &[u32]) {
    for arg in args.iter().rev() {
        code.push(0x0D);
        code.extend(arg.to_le_bytes());
    }
    code.extend([0x04, SEND_MESSAGE, u8::try_from(args.len()).unwrap(), 0x0E]);
}

/// `main`: message 0 (4 glyphs) on a page with its `_ms_out` and key wait, the page cleared, a one-option choice,
/// then message 1 (8 glyphs) as the next page's first segment.
fn page_choice_page_exec() -> Exec {
    let mut text: Vec<u16> = "xxxx\0".encode_utf16().collect();
    let first = 0..u32::try_from(text.len() * 2).unwrap();
    text.extend("yyyyyyyy\0".encode_utf16());
    let second = first.end..u32::try_from(text.len() * 2).unwrap();
    let messages: Vec<u8> = text.iter().flat_map(|unit| unit.to_le_bytes()).collect();
    let mut code = Vec::new();
    let mut data = Vec::new();
    for message in [0, 1] {
        if message == 1 {
            call(&mut code, &[0, 115, 0]);
            option(&mut code, &mut data, OPTION_ENABLED | 1, "a");
            call(&mut code, &[0, 117, 0]);
            code.extend([0x04, GET_RESULT, 0, 0x0E]);
        }
        call(&mut code, &[0, 224, 0, message]);
        call(&mut code, &[0, 223]);
        call(&mut code, &[0, 221]);
        call(&mut code, &[0, 222]);
    }
    code.push(0x05);
    Exec {
        data,
        code,
        message_index: vec![first, second],
        messages,
        ..exec()
    }
}

/// The reveal of the first segment after the pick, on the frame it starts, when the reader clicked `clicks` times at
/// message 0's key wait before the choice opened.
fn first_segment_after_the_pick(clicks: usize) -> scene::text::Reveal {
    let exec = page_choice_page_exec();
    let mut engine = Engine::new(&exec, Vec::new(), TextureId(0)).unwrap();
    engine.run.mode = engine::Mode::Play;
    let mut log = Log::default();
    for _ in 0..20 {
        engine.step(&mut log, &mut None_).unwrap();
    }
    assert_eq!(engine.reveal().to, 4, "message 0 waits whole");
    for _ in 0..clicks {
        engine.input(Input::Confirm, &mut log).unwrap();
    }
    while engine.choice().is_none() {
        assert!(engine.frame < 80, "the choice never opens");
        engine.step(&mut log, &mut None_).unwrap();
    }
    let picked = engine.choice().unwrap()[0];
    engine.answer(picked, &mut log).unwrap();
    while engine.reveal().to != 8 {
        assert!(engine.frame < 160, "message 1 never starts");
        engine.step(&mut log, &mut None_).unwrap();
    }
    engine.reveal()
}

/// reader-10 `pick` run 2: two clicks 82 ms apart on the page before a choice, the pick, and the first segment after
/// it (8 letters) went from its reveal's start to whole in 0 ms. The second click is held across the pick. With one
/// click the segment types.
#[test]
fn a_click_held_before_a_choice_shows_the_first_segment_after_the_pick_whole() {
    assert!(
        first_segment_after_the_pick(1).progress < 1.0,
        "with only the page's click it types"
    );
    let reveal = first_segment_after_the_pick(2);
    assert_eq!((reveal.from, reveal.to, reveal.progress), (0, 8, 1.0));
}

/// `select.svg` still loading, so no option is drawn.
struct Loading;

impl Pictures for Loading {
    fn picture(&mut self, name: &str) -> Result<Option<Layer>, String> {
        None_.picture(name)
    }

    fn mask(&mut self, name: &str) -> Result<Option<scene::Mask>, MaskError> {
        None_.mask(name)
    }

    fn chara(&mut self, name: &str, mood: &str, pose: &str) -> Result<Option<Layer>, String> {
        None_.chara(name, mood, pose)
    }

    fn screen(&mut self, _: &str) -> Result<Option<String>, String> {
        Ok(None)
    }
}

/// leftovers-8 run k: keys every 15 ms from message 117 did nothing until the first frame that drew the options
/// (252 ms), and a Down after it focused option 0; run c2's clicks the same (that frame at 349 ms). Input before it is
/// dropped, not kept for that frame.
#[test]
fn a_choice_drops_keys_until_its_options_are_drawn() {
    let exec = exec();
    let mut engine = Engine::new(&exec, Vec::new(), TextureId(0)).unwrap();
    for _ in 0..3 {
        engine.step(&mut Log::default(), &mut Loading).unwrap();
    }
    assert!(engine.choice().is_some());
    for input in [Input::Forward, Input::Confirm, Input::Back, Input::Confirm] {
        engine.input(input, &mut Log::default()).unwrap();
    }
    assert!(engine.choice().is_some(), "no pick before the options show");
    assert_eq!(
        std::mem::take(&mut engine.audio),
        [],
        "no focus before the options show"
    );

    // Run k held Ctrl, so its options showed whole; with no skip they take input once faded in.
    for _ in 0..15 {
        engine.step(&mut Log::default(), &mut None_).unwrap();
    }
    engine.input(Input::Confirm, &mut Log::default()).unwrap();
    assert!(engine.choice().is_some(), "the early Forward was not kept");
    engine.input(Input::Forward, &mut Log::default()).unwrap();
    engine.input(Input::Confirm, &mut Log::default()).unwrap();
    assert_eq!(engine.choice(), None, "keys pick once the options show");
}

/// The PC draws the options faded 17-33 ms after the press, on the pass that plays the select sound (main-1 choice2).
/// A press reaches ours half a frame old on average, so the pick's frame draws the fade one PC pass in: alpha
/// `1 - out_expo((1/60) / 0.5)`, about 0.794, and the next frame 33 ms further on.
#[test]
fn the_picks_frame_draws_the_answer_fade_one_pc_pass_in() {
    let exec = exec();
    let mut engine = Engine::new(&exec, Vec::new(), TextureId(0)).unwrap();
    for _ in 0..20 {
        engine.step(&mut Log::default(), &mut None_).unwrap();
    }
    let shown = engine.choice_screen.texts[0].opacity;
    assert!(
        (shown - 1.0).abs() < 1e-3,
        "the options have faded in: {shown}"
    );
    engine.answer(1, &mut Log::default()).unwrap();
    let mut drawn = Vec::new();
    for _ in 0..2 {
        engine.step(&mut Log::default(), &mut None_).unwrap();
        drawn.push(engine.choice_screen.texts[0].opacity);
    }
    let out_expo = |seconds: f32| 1.0 - (-10.0 * seconds / 0.5).exp2();
    for (at, (got, seconds)) in drawn
        .iter()
        .zip([1.0 / 60.0, 1.0 / 60.0 + 1.0 / 30.0])
        .enumerate()
    {
        let want = 1.0 - out_expo(seconds);
        assert!(
            (got - want).abs() < 1e-3,
            "frame {at} after the pick: {got} vs {want}"
        );
    }
}

/// The PC ends the over 2,054 ms after the pointer's last move and cuts it in one frame (main-8 run `touch`): its cursor
/// hides after 2,000 ms still (`0x53d414`), and the next move brings the over back. Ours the same, from one place for
/// every screen.
#[test]
fn a_still_pointer_ends_the_over_after_two_seconds_and_a_move_brings_it_back() {
    let exec = exec();
    let mut engine = Engine::new(&exec, Vec::new(), TextureId(0)).unwrap();
    for _ in 0..3 + 15 {
        engine.step(&mut Log::default(), &mut None_).unwrap();
    }
    assert!(engine.choice().is_some());
    let (x, y) = (0..544)
        .map(|y: u16| (480.0, f32::from(y) + 4.0))
        .find(|&(x, y)| engine.choice_screen.at(x, y, 2) == Some(0))
        .unwrap();
    engine
        .input(Input::Hover { x, y }, &mut Log::default())
        .unwrap();
    let mut frames = 0;
    while engine.choice_screen.over.is_some() {
        assert!(frames < 120, "the over never ends");
        engine.step(&mut Log::default(), &mut None_).unwrap();
        frames += 1;
    }
    assert!((60..=62).contains(&frames), "ended after {frames} frames");
    engine
        .input(Input::Hover { x: x + 1.0, y }, &mut Log::default())
        .unwrap();
    assert_eq!(
        engine.choice_screen.over,
        Some(0),
        "a 1 px move brings it back"
    );
}

/// PC main-14 runs at `r_3_3_f` (5 options, none focused): Up and Left as the first key each focused layer 204, and
/// Return then gave result 4, the last option; Down as the first key gave result 0, the first. Ours the same, among the
/// enabled options.
#[test]
fn a_first_key_up_or_left_focuses_the_last_option_and_down_or_right_the_first() {
    let exec = exec();
    for (first, picked) in [
        (Input::Back, 2),
        (Input::Left, 2),
        (Input::Forward, 1),
        (Input::Right, 1),
    ] {
        let mut engine = Engine::new(&exec, Vec::new(), TextureId(0)).unwrap();
        for _ in 0..3 + 15 {
            engine.step(&mut Log::default(), &mut None_).unwrap();
        }
        let mut log = Log::default();
        engine.input(first, &mut log).unwrap();
        engine.input(Input::Confirm, &mut log).unwrap();
        assert_eq!(log.0, [format!("choice {picked} of 3")], "{first:?}");
    }
}

/// PC main-14 `cescape` (`r_3_3_f`): Escape as an open choice's first key played `check` and opened the menu.
#[test]
fn escape_at_an_open_choice_opens_the_menu() {
    let exec = exec();
    let mut engine = Engine::new(&exec, Vec::new(), TextureId(0)).unwrap();
    for _ in 0..3 + 15 {
        engine.step(&mut Log::default(), &mut None_).unwrap();
    }
    assert!(engine.choice().is_some());
    engine.input(Input::Cancel, &mut Log::default()).unwrap();
    assert!(engine.menu.is_some(), "the menu opened");
    assert_eq!(engine.audio, [Audio::System(SystemSe::Check)]);
}

/// The menu over an open choice gives the choice back when it closes: the choice still takes a pick, before a save and
/// after its load.
#[test]
fn a_choice_under_the_menu_takes_a_pick_after_the_close_and_after_a_load() {
    let exec = exec();
    let mut engine = Engine::new(&exec, Vec::new(), TextureId(0)).unwrap();
    engine.run.mode = engine::Mode::Play;
    let steps = |engine: &mut Engine<'_>, log: &mut Log, frames: u32| {
        for _ in 0..frames {
            engine.step(log, &mut None_).unwrap();
        }
    };
    steps(&mut engine, &mut Log::default(), 3 + 15);
    engine.input(Input::Cancel, &mut Log::default()).unwrap();
    steps(&mut engine, &mut Log::default(), 40);
    let saved = engine.save().unwrap().to_bytes().unwrap();
    engine.input(Input::Cancel, &mut Log::default()).unwrap();
    steps(&mut engine, &mut Log::default(), 40);
    assert!(engine.menu.is_none(), "the menu closed");

    let mut loaded = Engine::new(&exec, Vec::new(), TextureId(0)).unwrap();
    loaded
        .load(saves::Save::from_bytes(&saved).unwrap(), &mut None_)
        .unwrap();
    steps(&mut loaded, &mut Log::default(), 60);
    for engine in [&mut engine, &mut loaded] {
        assert!(engine.choice().is_some());
        let mut log = Log::default();
        engine.input(Input::Forward, &mut log).unwrap();
        engine.input(Input::Confirm, &mut log).unwrap();
        assert_eq!(log.0, ["choice 1 of 3"]);
    }
}

/// PC main-15 `fade` (`r_3_3_f`): Escape 104 ms after message 117, before the options' first frame, opened the menu
/// (`setFocus 10000`); the options drew under the menu's bar and focus, fading in on their own clock as without it
/// (0xf9 on their first frame, 0xff three frames on). Escape closed the menu, and a lone Return then picked nothing.
#[test]
fn escape_while_the_options_fade_in_opens_the_menu_over_them_and_a_lone_return_after_its_close_picks_nothing()
 {
    let exec = exec();
    let mut engine = Engine::new(&exec, Vec::new(), TextureId(0)).unwrap();
    for _ in 0..3 {
        engine.step(&mut Log::default(), &mut Loading).unwrap();
    }
    engine.step(&mut Log::default(), &mut None_).unwrap();
    assert!(engine.choice_screen.fading_in(engine.frame - 1));
    engine.input(Input::Cancel, &mut Log::default()).unwrap();
    assert!(engine.menu.is_some(), "the menu opened over the fade");
    for _ in 0..15 {
        engine.step(&mut Log::default(), &mut None_).unwrap();
    }
    let options = engine
        .scene
        .layers
        .iter()
        .position(|layer| matches!(layer.content, scene::Content::Options(_)));
    let bar = engine.scene.layers.iter().position(|layer| {
        matches!(&layer.content, scene::Content::Picture(tiles) if tiles[0].texture == MENU_BAR)
    });
    assert!(options.is_some() && bar.is_some());
    assert!(options < bar, "the options draw under the menu's bar");
    assert!(
        engine.choice_screen.faded_in(engine.frame - 1),
        "the fade ran under the menu"
    );

    engine.input(Input::Cancel, &mut Log::default()).unwrap();
    for _ in 0..40 {
        engine.step(&mut Log::default(), &mut None_).unwrap();
    }
    assert!(engine.menu.is_none(), "the menu closed");
    let mut log = Log::default();
    engine.input(Input::Confirm, &mut log).unwrap();
    assert!(
        engine.choice().is_some(),
        "Return with no focus picks nothing"
    );
    engine.input(Input::Forward, &mut log).unwrap();
    engine.input(Input::Confirm, &mut log).unwrap();
    assert_eq!(log.0, ["choice 1 of 3"]);
}

/// PC main-15 `buttons` (`r_3_3_f`): the menu's skip at an open choice closed the menu (`App_EndModal 1022`), and Escape
/// then played `check` and opened no menu: it stopped the skip, as at a page. The menu's auto the same (1051).
#[test]
fn escape_at_a_choice_stops_a_running_skip_or_auto_with_check_and_opens_no_menu() {
    let exec = exec();
    for skip in [true, false] {
        let mut engine = Engine::new(&exec, Vec::new(), TextureId(0)).unwrap();
        for _ in 0..3 + 15 {
            engine.step(&mut Log::default(), &mut None_).unwrap();
        }
        engine.skip.on = skip;
        engine.auto.on = !skip;
        engine.input(Input::Cancel, &mut Log::default()).unwrap();
        assert!(engine.menu.is_none(), "no menu, skip {skip}");
        assert!(!engine.skip.on && !engine.auto.on);
        assert_eq!(engine.audio, [Audio::System(SystemSe::Check)]);
        assert!(engine.choice().is_some());
    }
}

/// The menu's Title and Yes at an open choice: the return clears the choice, as the PC's game reset does (`0x651ef0`
/// from `0x61ea00`), so no key after it picks an option.
#[test]
fn the_menus_title_at_an_open_choice_clears_it() {
    let exec = exec();
    let mut engine = Engine::new(&exec, Vec::new(), TextureId(0)).unwrap();
    engine.run.mode = engine::Mode::Play;
    let steps = |engine: &mut Engine<'_>, log: &mut Log, frames: u32| {
        for _ in 0..frames {
            engine.step(log, &mut None_).unwrap();
        }
    };
    steps(&mut engine, &mut Log::default(), 3 + 15);
    assert!(engine.choice().is_some());
    engine.input(Input::Cancel, &mut Log::default()).unwrap();
    steps(&mut engine, &mut Log::default(), 40);
    assert!(engine.menu.is_some(), "the menu opened");
    let [left, top, right, bottom] = engine
        .menu
        .as_ref()
        .unwrap()
        .tap_targets()
        .into_iter()
        .find_map(|(id, rect)| (id == "title_btn").then_some(rect))
        .unwrap();
    let title = Input::Tap {
        x: f32::midpoint(left, right),
        y: f32::midpoint(top, bottom),
    };
    engine.input(title, &mut Log::default()).unwrap();
    steps(&mut engine, &mut Log::default(), 20);
    assert!(engine.yes_no.is_some(), "Title asks");
    steps(&mut engine, &mut Log::default(), 2);
    let yes = Input::Tap {
        x: (325.0_f32 + 155.0) * 0.75,
        y: (295.0_f32 + 34.5).mul_add(0.75, 2.0),
    };
    engine.input(yes, &mut Log::default()).unwrap();
    let mut log = Log::default();
    steps(&mut engine, &mut log, 20);
    assert!(engine.yes_no.is_none(), "Yes was taken");
    assert_eq!(engine.choice(), None, "the return clears the choice");
    engine.input(Input::Forward, &mut log).unwrap();
    engine.input(Input::Confirm, &mut log).unwrap();
    assert!(log.0.is_empty(), "no pick during the return: {:?}", log.0);
}

/// Steps to the open choice's first drawn frame.
fn open_choice(engine: &mut Engine<'_>) {
    while engine.choice_screen.texts.is_empty() {
        engine.step(&mut Log::default(), &mut None_).unwrap();
        assert!(engine.frame < 30, "the choice shows");
    }
}

fn option_colours(engine: &Engine<'_>) -> Vec<[f32; 3]> {
    let texts = engine.choice_screen.texts.iter();
    texts.map(|text| text.colour).collect()
}

/// Under Config's `EnableReadColor` an option picked in an earlier playthrough shows in the read colour at rest, and
/// in the art's own red focused. Loading a save made before the pick leaves the mark.
#[test]
fn an_option_picked_before_is_marked_in_a_new_game_and_after_a_load() {
    const WHITE: [f32; 3] = [1.0; 3];
    const RED: [f32; 3] = [1.0, 0.0, 0.0];
    let exec = exec();
    let mut store = saves::slot::Memory::default();
    let mut first = Engine::new(&exec, Vec::new(), TextureId(0)).unwrap();
    first.set_config("EnableReadColor", "TRUE".to_owned());
    open_choice(&mut first);
    assert_eq!(option_colours(&first), [WHITE, WHITE], "none picked yet");
    let before = first.save().unwrap().to_bytes().unwrap();
    first.answer(2, &mut Log::default()).unwrap();
    first.store_system(&mut store).unwrap();

    let mut next = Engine::new(&exec, Vec::new(), TextureId(0)).unwrap();
    next.load_system(&mut store).unwrap();
    open_choice(&mut next);
    assert_eq!(option_colours(&next), [WHITE, engine::config::READ_COLOUR]);
    next.choice_focus = Some(1);
    next.step(&mut Log::default(), &mut None_).unwrap();
    assert_eq!(option_colours(&next), [WHITE, RED], "focused");

    next.load(saves::Save::from_bytes(&before).unwrap(), &mut None_)
        .unwrap();
    next.choice_screen.texts.clear();
    open_choice(&mut next);
    assert_eq!(option_colours(&next), [WHITE, engine::config::READ_COLOUR]);

    next.set_config("EnableReadColor", "FALSE".to_owned());
    next.step(&mut Log::default(), &mut None_).unwrap();
    assert_eq!(option_colours(&next), [WHITE, WHITE], "off");
}

/// The lookahead hands the platform the options' texts where the choice will draw them, so none is baked late.
#[test]
fn the_lookahead_places_the_options_where_the_choice_draws_them() {
    let exec = exec_with(|code| send(code, 220, 0));
    let mut engine = Engine::new(&exec, Vec::new(), TextureId(0)).unwrap();
    while engine.ahead.options.is_empty() {
        engine.step(&mut Log::default(), &mut None_).unwrap();
        assert!(engine.frame < 30, "the lookahead places the options");
    }
    assert_eq!(engine.choice(), None, "the page before still waits");
    engine.input(Input::Confirm, &mut Log::default()).unwrap();
    let ahead = engine.ahead.options.clone();
    open_choice(&mut engine);
    let places = |texts: &[scene::story::OptionText]| -> Vec<_> {
        let places = texts.iter().map(|one| (one.text.clone(), one.button));
        places.collect()
    };
    assert_eq!(ahead.len(), 2);
    assert_eq!(places(&ahead), places(&engine.choice_screen.texts));
}

/// Skip and auto stop at a choice, so neither picks nor marks an option.
#[test]
fn a_skip_or_auto_at_a_choice_marks_nothing() {
    let exec = exec();
    for auto in [false, true] {
        let mut engine = Engine::new(&exec, Vec::new(), TextureId(0)).unwrap();
        engine.set_config("EnableReadColor", "TRUE".to_owned());
        if auto {
            engine.input(Input::Auto, &mut Log::default()).unwrap();
        } else {
            engine.skip.held = true;
        }
        open_choice(&mut engine);
        for _ in 0..300 {
            engine.step(&mut Log::default(), &mut None_).unwrap();
        }
        assert!(engine.choice().is_some(), "auto {auto}: the choice waits");
        let mut store = saves::slot::Memory::default();
        engine.store_system(&mut store).unwrap();

        let mut next = Engine::new(&exec, Vec::new(), TextureId(0)).unwrap();
        next.load_system(&mut store).unwrap();
        open_choice(&mut next);
        assert_eq!(option_colours(&next), [[1.0; 3]; 2], "auto {auto}");
    }
}

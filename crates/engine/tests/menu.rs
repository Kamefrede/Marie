//! The menu over a page wait in play mode: it opens only there, the script waits under it, and its buttons, Escape and
//! a click under the bar close it without turning the page.

use engine::file_screen::Mode as FileMode;
use engine::{Audio, Engine, Input, MaskError, Mode, Pictures, SystemSe, Upload};
use format::exec::Exec;
use gfx::{Blend, TextureId};
use scene::{Content, Layer, Tile, Tween};
use test_script::Script;
use trace::{Event, Sink};

const G_PRO: u32 = 0;
const FRAME_TEXTURE: u32 = 50;
const SAVE_FOCUS_TEXTURE: u32 = 51;

/// A made-up bar of two focusable buttons and Auto with the PC's shape: a focused button draws its `_o` picture, which pulses.
const MENU_SVG: &str = "<svg width='640px' height='360px'><g transform='scale(0.8)'>
    <image id='frame' x='0' y='0' width='1282' height='79' xlink:href='./frame.png' opacity='1'/>
    <defs>
    <image id='save_o' x='176' y='36' width='56' height='20' xlink:href='./save_o.png' opacity='1'/>
    <image id='title_o' x='1036' y='36' width='68' height='20' xlink:href='./title_o.png' opacity='1'/>
    </defs>
    <g id='save'><defs><g id='save_f'><use xlink:href='#save_o'>
      <animate attributeName='opacity' begin='0' dur='1' keyTimes='0;0.5;1' values='1;0;1' repeatDur='indefinite'/>
    </use></g></defs>
    <g id='save_normal'/><g id='save_focus'><use xlink:href='#save_f'/></g>
    <ui:button tabstop='true' id='save_btn' x='171' y='0' width='65' height='77' off='#save_normal' off_focus='#save_focus'/></g>
    <g id='title'><g id='title_normal'/><g id='title_focus'><use xlink:href='#title_o'/></g>
    <ui:button tabstop='true' id='title_btn' x='1031' y='0' width='76' height='77' off='#title_normal' off_focus='#title_focus'/></g>
    <ui:button tabstop='' id='auto_btn' x='458' y='0' width='65' height='77'/>
    <ui:button tabstop='' id='load_btn' x='239' y='0' width='77' height='77'/>
    <ui:button tabstop='' id='qsave_btn' x='329' y='0' width='92' height='77'/>
    <ui:button tabstop='' id='qload_btn' x='600' y='0' width='80' height='77'/>
    <ui:button tabstop='' id='voice_btn' x='690' y='0' width='80' height='77'/>
    <ui:button tabstop='' id='backlog_btn' x='780' y='0' width='76' height='77'/>
    <ui:button tabstop='' id='skip_btn' x='860' y='0' width='36' height='77'/>
    <ui:button tabstop='' id='config_btn' x='900' y='0' width='76' height='77'/>
    <ui:button tabstop='' id='close_btn' x='0' y='77' width='1280' height='643'/>
    </g></svg>";

const YES_NO_SVG: &str = "<svg width='640px' height='360px'><g transform='scale(0.8)'>
    <ui:button tabstop='true' id='yes_btn' x='325' y='295' width='310' height='69'/>
    <ui:button tabstop='true' id='no_btn' x='647' y='295' width='310' height='69'/>
    </g></svg>";

/// `mb_input.svg`'s buttons and field.
const COMMENT_SVG: &str = "<svg width='640px' height='360px'><g transform='scale(0.8)'>
    <ui:button tabstop='true' id='yes_btn' x='325' y='295' width='310' height='69'/>
    <ui:button tabstop='true' id='no_btn' x='647' y='295' width='310' height='69'/>
    <ui:textedit tabstop='true' id='edit' x='330' y='231' width='622' height='42' fontsize='39' color='white'/>
    </g></svg>";

const NOTICE_SVG: &str = "<svg width='640px' height='360px'><g transform='scale(0.8)'>
    <ui:button tabstop='true' id='ok_btn' x='486' y='295' width='310' height='69'/>
    </g></svg>";

const CONFIG_SVG: &str = "<svg width='640px' height='360px'><g transform='scale(0.8)'>
    <ui:button id='tab_game_opt' x='51' y='0' width='286' height='68'/>
    <ui:button id='tab_text_opt' x='348' y='0' width='286' height='68'/>
    <ui:button id='tab_sound_opt' x='645' y='0' width='286' height='68'/>
    <ui:button id='close_btn' x='944' y='673' width='284' height='47'/>
    </g></svg>";

const GAME_SVG: &str = "<svg width='640px' height='360px'><g transform='scale(0.8)'>
    <ui:button id='voicecut_no_opt' tabstop='true' x='947' y='341' width='238' height='55'/>
    </g></svg>";

const SOUND_SVG: &str = "<svg width='640px' height='360px'><g transform='scale(0.8)'>
    <ui:button id='playvoice_chk' x='500' y='500' width='60' height='60'/>
    <ui:button id='playsystemse_chk' x='1100' y='380' width='60' height='60'/>
    <ui:button id='playse_chk' x='1123' y='278' width='65' height='41'/>
    <ui:button id='playmovie_chk' x='1123' y='498' width='65' height='41'/>
    <ui:custom id='moviepreview' x='851' y='331' width='192' height='109'/>
    <ui:scrollbar id='movie_vol' x='100' y='600' width='493' height='36' min='0' max='100' page='10' bar='29'/>
    </g></svg>";
/// The preview's texture in [`Menu`].
const PREVIEW_TEXTURE: TextureId = TextureId(70);
/// The preview's length in [`Menu`], as the PC's `preview.webm`.
const PREVIEW_US: u64 = 8_020_000;

/// The story film's texture in [`Menu`].
const FILM_TEXTURE: TextureId = TextureId(71);
/// Its length: 60 frames.
const FILM_US: u64 = 2_000_000;

struct Menu;

const fn film_layer(texture: TextureId, length: u64) -> Layer {
    Layer {
        content: Content::Movie {
            tile: Tile {
                texture,
                x: 0,
                y: 0,
                width: 144,
                height: 82,
                shown: [144, 82],
                border: 0,
            },
            start: 0,
            length,
            once: true,
        },
        scale: [1.0; 2],
        turn: 0.0,
        offset: [0.0; 2],
        opacity: Tween::constant(1.0),
        blend: Blend::Alpha,
        filter: None,
        standard: None,
    }
}

impl Pictures for Menu {
    fn picture(&mut self, name: &str) -> Result<Option<Layer>, String> {
        if name == "film" {
            return Ok(Some(film_layer(FILM_TEXTURE, FILM_US)));
        }
        Err(format!("no picture {name}"))
    }

    fn mask(&mut self, name: &str) -> Result<Option<scene::Mask>, MaskError> {
        Err(MaskError::Failed(format!("no mask {name}")))
    }

    fn screen(&mut self, path: &str) -> Result<Option<String>, String> {
        match path {
            engine::menu::SVG => Ok(Some(MENU_SVG.to_owned())),
            engine::yes_no::SVG => Ok(Some(YES_NO_SVG.to_owned())),
            engine::yes_no::NOTICE_SVG => Ok(Some(NOTICE_SVG.to_owned())),
            engine::yes_no::COMMENT_SVG => Ok(Some(COMMENT_SVG.to_owned())),
            engine::config_screen::SVG => Ok(Some(CONFIG_SVG.to_owned())),
            "screen/config/game.svg" => Ok(Some(GAME_SVG.to_owned())),
            "screen/config/sound.svg" => Ok(Some(SOUND_SVG.to_owned())),
            _ => Err(format!("no screen {path}")),
        }
    }

    fn screen_movie(&mut self, path: &str) -> Result<Option<Layer>, String> {
        if path != engine::config_screen::PREVIEW {
            return Err(format!("no screen movie {path}"));
        }
        Ok(Some(film_layer(PREVIEW_TEXTURE, PREVIEW_US)))
    }

    fn screen_picture(&mut self, path: &str) -> Result<Option<Layer>, String> {
        let texture = match path {
            "screen/menu/frame.dzi" => FRAME_TEXTURE,
            "screen/menu/save_o.dzi" => SAVE_FOCUS_TEXTURE,
            "screen/menu/title_o.dzi" => 52,
            "screen/menu/qload_o.dzi" => 53,
            _ => return Err(format!("no screen picture {path}")),
        };
        Ok(Some(Layer {
            content: Content::Picture(vec![Tile {
                texture: TextureId(texture),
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
            opacity: Tween::constant(1.0),
            blend: Blend::Alpha,
            filter: None,
            standard: None,
        }))
    }
}

struct Ignore;

impl Sink for Ignore {
    fn event(&mut self, _: &Event<'_>) {}
}

/// Message 7's page, then message 8's.
fn exec() -> Exec {
    exec_of(&[7, 8])
}

/// A page of each of `messages`.
fn exec_of(messages: &[u32]) -> Exec {
    let mut script = Script::new();
    for &message in messages {
        script.page(message);
    }
    script.build()
}

fn steps(engine: &mut Engine<'_>, frames: u32) -> Vec<Audio> {
    let mut played = Vec::new();
    for _ in 0..frames {
        engine.step(&mut Ignore, &mut Menu).unwrap();
        played.append(&mut engine.audio);
    }
    played
}

fn input(engine: &mut Engine<'_>, input: Input) -> Vec<Audio> {
    engine.input(input, &mut Ignore).unwrap();
    std::mem::take(&mut engine.audio)
}

/// The slot files in `store`, beside the system file a save writes too.
fn slots(store: &impl saves::slot::Store) -> usize {
    let list = store.list().unwrap();
    list.iter()
        .filter(|name| saves::slot::Slot::from_file_name(name).is_some())
        .count()
}

fn system(sound: SystemSe) -> Vec<Audio> {
    vec![Audio::System(sound)]
}

fn shows(engine: &Engine<'_>, texture: u32) -> bool {
    engine.scene.layers.iter().any(|layer| {
        matches!(&layer.content, Content::Picture(tiles) if tiles[0].texture == TextureId(texture))
    })
}

const NONE: Vec<Audio> = Vec::new();

/// The file screen's cursor in [`WithFile`].
const CURSOR_TEXTURE: TextureId = TextureId(60);

/// The 300 ms close and the frame that acts on it.
const CLOSE_FRAMES: u32 = 10;

fn at_page_wait(exec: &Exec) -> Engine<'_> {
    let mut engine = Engine::new(exec, Vec::new(), TextureId(0)).unwrap();
    engine.run.mode = Mode::Play;
    steps(&mut engine, 10);
    assert_eq!(engine.page, [7]);
    engine
}

#[test]
fn the_menu_opens_at_a_page_wait_on_the_menu_button_and_on_escape() {
    let exec = exec();
    for press in [Input::Menu, Input::Cancel] {
        let mut engine = at_page_wait(&exec);
        assert_eq!(input(&mut engine, press), system(SystemSe::Check));
        assert!(engine.menu.is_some());
        assert_eq!(
            steps(&mut engine, 1),
            system(SystemSe::Focus),
            "the focus sound plays as it first shows"
        );
        assert!(shows(&engine, FRAME_TEXTURE), "the bar shows");
        assert!(
            shows(&engine, SAVE_FOCUS_TEXTURE),
            "Save is focused at open"
        );
    }
}

#[test]
fn the_menu_refuses_before_the_page_wait_and_while_the_script_disables_it() {
    let exec = exec();
    let mut engine = Engine::new(&exec, Vec::new(), TextureId(0)).unwrap();
    engine.run.mode = Mode::Play;
    assert_eq!(input(&mut engine, Input::Menu), NONE);
    assert!(engine.menu.is_none(), "no page wait yet");
    steps(&mut engine, 10);
    engine.natives.menu_disabled = true;
    assert_eq!(input(&mut engine, Input::Menu), NONE);
    assert!(engine.menu.is_none(), "the script's lock refuses it");
    engine.natives.menu_disabled = false;
    steps(&mut engine, 5);
    assert!(
        engine.menu.is_none(),
        "a refused press is dropped, not kept"
    );
}

#[test]
fn the_script_waits_under_the_menu_and_escape_closes_it_without_turning_the_page() {
    let exec = exec();
    let mut engine = at_page_wait(&exec);
    input(&mut engine, Input::Menu);
    steps(&mut engine, 2);
    assert_eq!(input(&mut engine, Input::Cancel), system(SystemSe::Check));
    assert!(
        input(&mut engine, Input::Confirm).is_empty(),
        "the close takes no input"
    );
    steps(&mut engine, CLOSE_FRAMES);
    assert!(engine.menu.is_none());
    assert!(!shows(&engine, FRAME_TEXTURE), "gone after the close");
    assert_eq!(engine.page, [7], "the page stands");
    input(&mut engine, Input::Confirm);
    steps(&mut engine, 3);
    assert_eq!(engine.page, [8], "the next advance turns it");
}

#[test]
fn a_click_under_the_bar_closes_and_a_click_on_the_bar_between_buttons_does_nothing() {
    let exec = exec();
    let mut engine = at_page_wait(&exec);
    input(&mut engine, Input::Menu);
    steps(&mut engine, 1);
    assert_eq!(input(&mut engine, Input::Tap { x: 10.0, y: 20.0 }), NONE);
    assert_eq!(
        input(&mut engine, Input::Tap { x: 400.0, y: 300.0 }),
        system(SystemSe::Check)
    );
    steps(&mut engine, CLOSE_FRAMES);
    assert!(engine.menu.is_none());
    assert_eq!(engine.page, [7]);
}

#[test]
fn the_arrows_move_the_focus_and_save_opens_the_save_screen() {
    let exec = exec();
    let mut engine = at_page_wait(&exec);
    input(&mut engine, Input::Menu);
    steps(&mut engine, 1);
    assert_eq!(input(&mut engine, Input::Forward), system(SystemSe::Focus));
    assert_eq!(input(&mut engine, Input::Back), system(SystemSe::Focus));
    assert!(
        input(&mut engine, Input::Hover { x: 180.0, y: 20.0 }).is_empty(),
        "no hover sound"
    );
    assert_eq!(input(&mut engine, Input::Confirm), system(SystemSe::Ok));
    steps(&mut engine, CLOSE_FRAMES);
    assert!(engine.menu.is_none());
    assert_eq!(
        engine.file.as_ref().map(|(file, _)| file.mode),
        Some(engine::file_screen::Mode::Save)
    );
    assert_eq!(engine.page, [7]);
}

/// `file.svg`'s hit rect and the thumbnail's rect, under its root scale.
const FILE_SVG: &str = "<svg width='640px' height='360px'><g transform='scale(0.8)'>
    <image id='hit' x='124' y='172' width='508' height='148' xlink:href='./cursor.png'/>
    <defs><rect id='item_thumbnl' x='143' y='190' width='197' height='111' fill=''/></defs>
    <ui:button id='save_chk' x='349' y='0' width='290' height='80'/>
    <ui:button id='load_chk' x='647' y='0' width='290' height='80'/>
    <ui:button id='page_quick_opt' x='4' y='673' width='214' height='47'/>
    <ui:button id='page_auto_opt' x='224' y='673' width='214' height='47'/>
    </g></svg>";

/// [`Menu`] with `file.svg` and its thumbnail uploads counted.
#[derive(Default)]
struct WithFile {
    uploads: u32,
    freed: u32,
    /// The file screen's SVG and cursor asked for.
    asked: u32,
}

impl Pictures for WithFile {
    fn picture(&mut self, name: &str) -> Result<Option<Layer>, String> {
        Menu.picture(name)
    }

    fn mask(&mut self, name: &str) -> Result<Option<scene::Mask>, MaskError> {
        Menu.mask(name)
    }

    fn screen(&mut self, path: &str) -> Result<Option<String>, String> {
        if path == engine::file_screen::SVG {
            self.asked += 1;
            return Ok(Some(FILE_SVG.to_owned()));
        }
        Menu.screen(path)
    }

    fn screen_picture(&mut self, path: &str) -> Result<Option<Layer>, String> {
        if path == "screen/file/cursor.dzi" {
            self.asked += 1;
            let mut cursor = Menu.screen_picture("screen/menu/title_o.dzi")?;
            if let Some(Content::Picture(tiles)) = cursor.as_mut().map(|layer| &mut layer.content) {
                tiles[0].texture = CURSOR_TEXTURE;
            }
            return Ok(cursor);
        }
        Menu.screen_picture(path)
    }

    fn upload(&mut self, _width: u32, _height: u32, _rgba: &[u8]) -> Upload {
        self.uploads += 1;
        Upload(self.uploads)
    }

    fn uploaded(&mut self, upload: Upload) -> Result<Option<TextureId>, String> {
        Ok(Some(TextureId(90 + upload.0)))
    }

    fn free(&mut self, _upload: Upload) {
        self.freed += 1;
    }
}

/// The desktop's folder of slot files: the menu's Save writes slot 1 with the frame the menu opened over, a pick of the
/// filled slot asks first, a page turn frees the thumbnail it uploaded, Back gives the page back, and the slot loads
/// as the page stood.
#[test]
fn save_from_the_menu_asks_before_an_overwrite_and_loads_as_the_page_stood() {
    use saves::slot::{Slot, THUMB_HEIGHT, THUMB_WIDTH, Thumbnail};

    let exec = exec();
    let mut engine = at_page_wait(&exec);
    let mut pictures = WithFile::default();
    let path = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join(format!("../../target/menu-saves-{}", std::process::id()));
    let mut store = saves::dir::Dir::new(path, || 0);
    engine.set_config("InputComment", "FALSE".to_owned());

    input(&mut engine, Input::Menu);
    assert!(
        std::mem::take(&mut engine.wants_thumbnail),
        "the menu asks for the story's frame"
    );
    let frame = Thumbnail(vec![
        7;
        usize::from(THUMB_WIDTH) * usize::from(THUMB_HEIGHT) * 4
    ]);
    store.frame = Some(frame.clone());
    step(&mut engine, &mut store, &mut pictures, 1);
    input(&mut engine, Input::Confirm);
    step(
        &mut engine,
        &mut store,
        &mut pictures,
        u64::from(CLOSE_FRAMES) + MASK_FRAMES,
    );
    assert!(engine.file.is_some());
    assert!(
        engine.scene.window.is_empty() && engine.text_alpha() == 0.0,
        "the screen covers the story's window and page, as the PC draws none of them"
    );
    let drawn: Vec<TextureId> = engine
        .file
        .iter()
        .flat_map(|(file, _)| file.drawn())
        .flat_map(Layer::tiles)
        .map(|tile| tile.texture)
        .collect();
    let resident: Vec<TextureId> = engine.textures().collect();
    assert!(
        !drawn.is_empty() && drawn.iter().all(|texture| resident.contains(texture)),
        "the open screen's pictures stay resident"
    );

    input(&mut engine, Input::Confirm);
    step(&mut engine, &mut store, &mut pictures, 2);
    assert_eq!(slots(&store), 1, "slot 1 written");
    let (head, _) = saves::slot::load(&store, Slot::save(1)).unwrap();
    assert_eq!(head.thumbnail, frame);
    assert_eq!(pictures.uploads, 1, "the saved slot's thumbnail shows");

    input(&mut engine, Input::Confirm);
    step(&mut engine, &mut store, &mut pictures, 1);
    assert!(
        engine.yes_no.is_some(),
        "a filled slot asks before the save"
    );
    step(&mut engine, &mut store, &mut pictures, 16);
    input(&mut engine, Input::Cancel);
    step(&mut engine, &mut store, &mut pictures, 16);
    assert!(engine.yes_no.is_none() && engine.file.is_some());
    assert_eq!(slots(&store), 1);

    input(&mut engine, Input::PageNext);
    step(&mut engine, &mut store, &mut pictures, 1);
    assert_eq!(
        pictures.freed, pictures.uploads,
        "the page turn frees its thumbnail"
    );
    input(&mut engine, Input::Cancel);
    step(&mut engine, &mut store, &mut pictures, 1);
    assert!(
        engine.file.is_none() && engine.dialog_sweep.is_some(),
        "Back closes the screen whole under the mask"
    );
    step(&mut engine, &mut store, &mut pictures, MASK_FRAMES);
    assert_eq!(engine.page, [7]);
    input(&mut engine, Input::Confirm);
    steps(&mut engine, 3);
    assert_eq!(engine.page, [8]);

    engine.load_slot(&store, Slot::save(1), &mut Menu).unwrap();
    steps(&mut engine, 15);
    assert_eq!(engine.page, [7]);
    std::fs::remove_dir_all(&store.path).unwrap();
}

/// With Config's comment item on, as at a fresh install: a pick of an empty slot opens the comment box, Confirm on its
/// field asks the platform for a text, OK saves with it; over a filled slot the box opens after the overwrite's Yes,
/// starts from the slot's comment, and Escape saves with that comment (`0x53d8c0` copies the field out only on OK).
#[test]
fn the_comment_box_saves_its_text_and_escape_keeps_the_slots_own() {
    use saves::slot::{Slot, THUMB_HEIGHT, THUMB_WIDTH, Thumbnail};

    let exec = exec();
    let mut engine = at_page_wait(&exec);
    let mut pictures = WithFile::default();
    let path = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join(format!("../../target/menu-comments-{}", std::process::id()));
    let mut store = saves::dir::Dir::new(path, || 0);
    assert_eq!(engine.config("InputComment"), "TRUE");
    let thumbnail = |byte| {
        Thumbnail(vec![
            byte;
            usize::from(THUMB_WIDTH) * usize::from(THUMB_HEIGHT) * 4
        ])
    };

    input(&mut engine, Input::Menu);
    engine.wants_thumbnail = false;
    store.frame = Some(thumbnail(7));
    step(&mut engine, &mut store, &mut pictures, 1);
    input(&mut engine, Input::Confirm);
    step(
        &mut engine,
        &mut store,
        &mut pictures,
        u64::from(CLOSE_FRAMES) + MASK_FRAMES,
    );

    input(&mut engine, Input::Confirm);
    step(&mut engine, &mut store, &mut pictures, 16);
    assert!(
        engine.yes_no.is_some(),
        "the empty slot's pick opens the comment box"
    );
    assert_eq!(slots(&store), 0, "nothing is saved before the box answers");
    input(&mut engine, Input::Confirm);
    assert_eq!(
        engine.text_wanted(),
        Some(("", 20)),
        "the field opens empty, 20 characters"
    );
    assert_eq!(
        input(&mut engine, Input::Cancel),
        NONE,
        "input waits for the platform's text"
    );
    engine.give_text(Some("ab12".to_owned()));
    assert_eq!(engine.text_wanted(), None);
    assert_eq!(
        input(&mut engine, Input::Confirm),
        system(SystemSe::Ok),
        "the focus is on OK"
    );
    step(&mut engine, &mut store, &mut pictures, 16);
    assert!(engine.yes_no.is_none());
    let (head, _) = saves::slot::load(&store, Slot::save(1)).unwrap();
    assert_eq!(head.comment, "ab12");

    input(&mut engine, Input::Confirm);
    step(&mut engine, &mut store, &mut pictures, 16);
    input(&mut engine, Input::Confirm);
    // Under the overwrite box the cursor eases to 1. The PC builds the slots' pulse and the comment box's ease on one
    // frame clock after Yes, so the cursor never falls between the boxes (leftovers-20 i2, both tweens at 510).
    let mut last = 0.0;
    for _ in 0..17 {
        step(&mut engine, &mut store, &mut pictures, 1);
        let time = engine::frame_time(engine.frame);
        let (file, _) = engine.file.as_ref().expect("the save screen");
        let pulse = file.pulse(time);
        assert!(pulse >= last, "{pulse} after {last} at {time}");
        last = pulse;
    }
    assert!(
        engine.yes_no.is_some(),
        "the overwrite's Yes opens the comment box"
    );
    input(&mut engine, Input::Confirm);
    assert_eq!(
        engine.text_wanted(),
        Some(("ab12", 20)),
        "the box starts from the slot's comment"
    );
    engine.give_text(None);
    assert_eq!(
        engine.text_wanted(),
        None,
        "a closed keyboard leaves the box as it was"
    );
    store.frame = Some(thumbnail(9));
    assert_eq!(input(&mut engine, Input::Cancel), system(SystemSe::Cancel));
    step(&mut engine, &mut store, &mut pictures, 16);
    let (head, _) = saves::slot::load(&store, Slot::save(1)).unwrap();
    assert_eq!(head.thumbnail, thumbnail(9), "Escape saves all the same");
    assert_eq!(head.comment, "ab12", "with the slot's own comment");
    std::fs::remove_dir_all(&store.path).unwrap();
}

/// The texts the system's keyboard hands back go to the slot as typed: accents, a full field, and an emptied field,
/// which clears the comment the slot had.
#[test]
fn a_typed_comment_is_kept_whole_with_its_accents_and_an_empty_one_clears_the_slots() {
    use saves::slot::Slot;

    let exec = exec();
    let mut engine = at_page_wait(&exec);
    let mut pictures = WithFile::default();
    let path = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join(format!("../../target/menu-typed-{}", std::process::id()));
    let mut store = saves::dir::Dir::new(path, || 0);
    input(&mut engine, Input::Menu);
    engine.wants_thumbnail = false;
    store.frame = Some(saves::slot::Thumbnail(vec![
        7;
        usize::from(
            saves::slot::THUMB_WIDTH
        ) * usize::from(
            saves::slot::THUMB_HEIGHT
        ) * 4
    ]));
    step(&mut engine, &mut store, &mut pictures, 1);
    input(&mut engine, Input::Confirm);
    step(
        &mut engine,
        &mut store,
        &mut pictures,
        u64::from(CLOSE_FRAMES) + MASK_FRAMES,
    );

    let full = "\u{e9}\u{e7}\u{e3}\u{f1}\u{fc}".repeat(4);
    let mut before = String::new();
    for typed in ["caf\u{e9} \u{e7}\u{e3}o", &full, ""] {
        input(&mut engine, Input::Confirm);
        step(&mut engine, &mut store, &mut pictures, 16);
        if !before.is_empty() {
            // The slot is held: its overwrite is asked first.
            input(&mut engine, Input::Confirm);
            step(&mut engine, &mut store, &mut pictures, 17);
        }
        input(&mut engine, Input::Confirm);
        assert_eq!(engine.text_wanted(), Some((before.as_str(), 20)));
        engine.give_text(Some(typed.to_owned()));
        input(&mut engine, Input::Confirm);
        step(&mut engine, &mut store, &mut pictures, 16);
        let (head, _) = saves::slot::load(&store, Slot::save(1)).unwrap();
        assert_eq!(head.comment, typed);
        typed.clone_into(&mut before);
    }
    std::fs::remove_dir_all(&store.path).unwrap();
}

/// reader-13 `hover` run: the comment box plays `mouseover` as it opens under a pointer already standing on one of its
/// buttons, once.
#[test]
fn the_comment_box_plays_mouseover_as_it_opens_under_the_pointer() {
    let exec = exec();
    let mut engine = at_page_wait(&exec);
    let mut pictures = WithFile::default();
    let path = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(format!(
        "../../target/menu-comment-hover-{}",
        std::process::id()
    ));
    let mut store = saves::dir::Dir::new(path, || 0);
    input(&mut engine, Input::Menu);
    engine.wants_thumbnail = false;
    step(&mut engine, &mut store, &mut pictures, 1);
    input(&mut engine, Input::Confirm);
    step(
        &mut engine,
        &mut store,
        &mut pictures,
        u64::from(CLOSE_FRAMES) + MASK_FRAMES,
    );
    let [x, y] = engine::dialog::to_display([480.0 * 0.8, 330.0 * 0.8]);
    input(&mut engine, Input::Hover { x, y });

    input(&mut engine, Input::Confirm);
    step(&mut engine, &mut store, &mut pictures, 16);
    assert!(engine.yes_no.is_some());
    let mouseovers = engine
        .audio
        .iter()
        .filter(|audio| **audio == Audio::System(SystemSe::Mouseover))
        .count();
    assert_eq!(mouseovers, 1);
    std::fs::remove_dir_all(&store.path).ok();
}

/// Steps `frames` frames, the store read before and after each as a platform does.
fn step(
    engine: &mut Engine<'_>,
    store: &mut impl saves::slot::Store,
    pictures: &mut WithFile,
    frames: u64,
) {
    for _ in 0..frames {
        engine.file_io(store, pictures);
        engine.step(&mut Ignore, pictures).unwrap();
        engine.file_io(store, pictures);
    }
}

/// In a scene's replay the menu's Save, Load, quick save and quick load each close the menu and do nothing: no
/// screen, no box, no slot written (`0x64ec00`, `0x620280` and `0x64f370` refuse while the replay's flag is up).
#[test]
fn a_replay_refuses_save_load_and_the_quick_ones() {
    let exec = exec();
    // Save, Load, quick save and quick load's middles on the display.
    for x in [153.0, 208.0, 281.0, 480.0] {
        let mut engine = at_page_wait(&exec);
        engine.replaying = Some(0);
        let mut pictures = WithFile::default();
        let mut store = saves::slot::Memory::default();
        input(&mut engine, Input::Menu);
        step(&mut engine, &mut store, &mut pictures, 1);
        input(&mut engine, Input::Tap { x, y: 30.0 });
        step(
            &mut engine,
            &mut store,
            &mut pictures,
            u64::from(CLOSE_FRAMES) + MASK_FRAMES,
        );
        assert!(engine.menu.is_none(), "{x}: the menu closes");
        assert!(engine.file.is_none() && engine.yes_no.is_none(), "{x}");
        assert_eq!(slots(&store), 0, "{x}");
        assert_eq!(engine.page, [7]);
    }
}

/// The menu's Title asks with translation row 12, and inside a scene's replay with row 13, the second message of
/// the PC's `0x7bd2d8`. The test's table is empty, so each key shows as the row it misses.
#[test]
fn title_in_a_replay_asks_with_the_replays_prompt() {
    let exec = exec();
    for (replaying, key) in [
        (None, "0x6ae428f99475eedc"),
        (Some(0), "0x43ed93b13623cdd7"),
    ] {
        let mut engine = at_page_wait(&exec);
        engine.replaying = replaying;
        input(&mut engine, Input::Menu);
        steps(&mut engine, 1);
        input(&mut engine, Input::Tap { x: 800.0, y: 30.0 });
        let played = steps(&mut engine, CLOSE_FRAMES);
        assert!(engine.yes_no.is_some(), "{replaying:?}: Title asks");
        let ok_at_the_box = if replaying.is_some() {
            system(SystemSe::Ok)
        } else {
            Vec::new()
        };
        assert_eq!(played, ok_at_the_box, "{replaying:?}: the box's sound");
        assert!(
            engine
                .run
                .missing
                .iter()
                .any(|(_, error)| error.ends_with(key)),
            "{replaying:?}: {:?}",
            engine.run.missing
        );
    }
}

/// The screen's 0.5 s mask sweep, in 30 fps frames, to the PC step after the one that draws its end: input waits for it.
const MASK_FRAMES: u64 = 17;

#[test]
fn title_asks_yes_or_no_and_no_gives_the_page_back() {
    let exec = exec();
    let mut engine = at_page_wait(&exec);
    input(&mut engine, Input::Menu);
    steps(&mut engine, 1);
    input(&mut engine, Input::Forward);
    assert_eq!(input(&mut engine, Input::Confirm), system(SystemSe::Ok));
    steps(&mut engine, CLOSE_FRAMES);
    assert!(engine.yes_no.is_some(), "the box opens after the close");
    steps(&mut engine, 16);
    assert_eq!(input(&mut engine, Input::Cancel), system(SystemSe::Cancel));
    steps(&mut engine, 16);
    assert!(engine.yes_no.is_none());
    assert_eq!(engine.page, [7]);
    input(&mut engine, Input::Confirm);
    steps(&mut engine, 3);
    assert_eq!(engine.page, [8]);
}

#[test]
fn a_save_under_the_menu_loads_as_the_page_without_it() {
    let exec = exec();
    let mut engine = at_page_wait(&exec);
    input(&mut engine, Input::Menu);
    steps(&mut engine, 2);
    let save = engine.save().unwrap();
    engine.load(save, &mut Menu).unwrap();
    assert!(engine.menu.is_none(), "a load opens no menu");
    // The scene fades in from black over the load's first 24 frames before the page takes an advance.
    steps(&mut engine, 30);
    assert_eq!(engine.page, [7], "the page stands");
    input(&mut engine, Input::Confirm);
    steps(&mut engine, 3);
    assert_eq!(engine.page, [8]);
}

/// Every box asks from the platform's prompt table, set once at boot: a load must not empty it.
#[test]
fn a_box_still_asks_after_a_load() {
    let exec = exec();
    let mut engine = at_page_wait(&exec);
    engine.run.translation = b"key,text".to_vec();
    let save = engine.save().unwrap();
    engine.load(save, &mut Menu).unwrap();
    assert_eq!(engine.run.translation, b"key,text");
}

/// Auto's wait for a segment of no letters at speed 50: `10 * (3 * 50 + 100)` ms, in 30 fps frames.
const AUTO_FRAMES: u32 = 75;

fn auto_on(exec: &Exec) -> Engine<'_> {
    let mut engine = at_page_wait(exec);
    input(&mut engine, Input::Menu);
    steps(&mut engine, 1);
    assert_eq!(
        input(&mut engine, Input::Tap { x: 390.0, y: 30.0 }),
        NONE,
        "Auto closes the menu silently"
    );
    steps(&mut engine, CLOSE_FRAMES);
    assert!(engine.menu.is_none() && engine.auto.on);
    engine
}

#[test]
fn auto_turns_the_page_once_its_wait_from_the_page_wait_has_run() {
    let exec = exec();
    let mut engine = auto_on(&exec);
    steps(&mut engine, 3);
    assert_eq!(
        engine.page,
        [8],
        "turning auto on at a page wait turns it at once"
    );
    steps(&mut engine, AUTO_FRAMES - 6);
    assert!(
        engine.end.is_none(),
        "the second page waits out auto's wait"
    );
    steps(&mut engine, 8);
    assert!(
        engine.end.is_some(),
        "auto turns the second page: the script ends"
    );
    assert!(engine.auto.on, "auto stays on to the script's end");
}

#[test]
fn escape_turns_auto_off_with_check_and_opens_no_menu() {
    let exec = exec();
    let mut engine = auto_on(&exec);
    steps(&mut engine, 3);
    assert_eq!(input(&mut engine, Input::Cancel), system(SystemSe::Check));
    assert!(!engine.auto.on && engine.menu.is_none());
    steps(&mut engine, 3 * AUTO_FRAMES);
    assert!(engine.end.is_none(), "the second page waits for a click");
}

#[test]
fn a_click_under_auto_turns_the_page_and_leaves_auto_on() {
    let exec = exec();
    let mut engine = auto_on(&exec);
    steps(&mut engine, 3);
    input(&mut engine, Input::Confirm);
    steps(&mut engine, 3);
    assert!(engine.end.is_some(), "the click turned the second page");
    assert!(engine.auto.on);
}

#[test]
fn auto_waits_for_a_voice_sounding_as_the_page_wait_starts_until_it_is_silent() {
    let exec = exec();
    let mut engine = auto_on(&exec);
    engine.sounding.voice = true;
    steps(&mut engine, 3 * AUTO_FRAMES);
    assert!(engine.end.is_none(), "the voice outlasts the letters' time");
    engine.sounding.voice = false;
    steps(&mut engine, 1);
    assert!(
        engine.end.is_some(),
        "the page turns on the voice's end, with no letters' time after"
    );
}

#[test]
fn a_page_after_a_voice_cut_by_a_click_waits_the_letters_time() {
    let exec = exec_of(&[7, 8, 9]);
    let mut engine = auto_on(&exec);
    engine.sounding.voice = true;
    steps(&mut engine, 3);
    assert_eq!(engine.page, [8]);
    input(&mut engine, Input::Confirm);
    engine.sounding.voice = false;
    steps(&mut engine, AUTO_FRAMES - 6);
    assert_eq!(engine.page, [9], "the click turned the voiced page");
    assert!(
        engine.end.is_none(),
        "the silent page waits out the letters' time"
    );
    steps(&mut engine, 8);
    assert!(engine.end.is_some());
}

/// Opens the menu, taps its quick button at `tap` and runs the menu's close out.
fn quick(
    engine: &mut Engine<'_>,
    store: &mut saves::slot::Memory,
    pictures: &mut WithFile,
    tap: Input,
) {
    input(engine, Input::Menu);
    steps(engine, 1);
    input(engine, tap);
    for _ in 0..CLOSE_FRAMES {
        engine.step(&mut Ignore, pictures).unwrap();
        engine.file_io(store, pictures);
    }
    assert!(engine.menu.is_none());
}

/// Without a quick save the button takes no tap, so the menu stays open; the first quick save brings it back.
#[test]
fn quick_load_is_dead_until_there_is_a_quick_save() {
    let exec = exec();
    let mut engine = at_page_wait(&exec);
    let mut pictures = WithFile::default();
    let mut store = saves::slot::Memory {
        frame: Some(blank_thumbnail()),
        ..saves::slot::Memory::default()
    };
    let qload = Input::Tap { x: 480.0, y: 30.0 };
    let qsave = Input::Tap { x: 280.0, y: 30.0 };
    engine.step(&mut Ignore, &mut pictures).unwrap();
    engine.file_io(&mut store, &mut pictures);

    input(&mut engine, Input::Menu);
    steps(&mut engine, 1);
    input(&mut engine, qload);
    steps(&mut engine, CLOSE_FRAMES);
    assert!(engine.menu.is_some(), "a grey button closes nothing");
    let faint = |layer: &Layer| (0.29..0.31).contains(&layer.opacity.to);
    let words = engine.scene.layers.iter().filter(|layer| faint(layer));
    assert_eq!(words.count(), 1, "its word stays, faint");
    input(&mut engine, Input::Cancel);
    steps(&mut engine, CLOSE_FRAMES);

    quick(&mut engine, &mut store, &mut pictures, qsave);
    steps(&mut engine, 16);
    input(&mut engine, Input::Confirm);
    steps(&mut engine, 16);
    quick(&mut engine, &mut store, &mut pictures, qload);
    assert!(engine.yes_no.is_some(), "it asks now");
}

/// The newest quick save's file goes bad while the question stands, or before it is asked: either way the page stays
/// and a box says so.
#[test]
fn a_quick_load_of_a_damaged_save_says_so_and_keeps_the_page() {
    let exec = exec();
    let mut engine = at_page_wait(&exec);
    let mut pictures = WithFile::default();
    let mut store = saves::slot::Memory {
        frame: Some(saves::slot::Thumbnail(vec![
            7;
            usize::from(
                saves::slot::THUMB_WIDTH
            ) * usize::from(
                saves::slot::THUMB_HEIGHT
            ) * 4
        ])),
        ..saves::slot::Memory::default()
    };
    let quick_slot = saves::slot::Slot {
        kind: saves::slot::Kind::Quick,
        number: 1,
    };
    engine
        .save_slot(&mut store, quick_slot, String::new())
        .unwrap();
    let qload = Input::Tap { x: 480.0, y: 30.0 };
    let whole = store.files.clone();
    for bad_after_the_question in [true, false] {
        store.files.clone_from(&whole);
        let damage = |store: &mut saves::slot::Memory| {
            for (name, bytes) in &mut store.files {
                if *name == quick_slot.file_name() {
                    *bytes.last_mut().unwrap() ^= 1;
                }
            }
        };
        if !bad_after_the_question {
            damage(&mut store);
        }
        quick(&mut engine, &mut store, &mut pictures, qload);
        if bad_after_the_question {
            damage(&mut store);
            steps(&mut engine, 16);
            input(&mut engine, Input::Confirm);
            for _ in 0..32 {
                steps(&mut engine, 1);
                engine.file_io(&mut store, &mut pictures);
            }
        }
        assert_eq!(
            engine.yes_no.as_ref().map(engine::yes_no::YesNo::prompt),
            Some(engine::UNREAD_QUICK)
        );
        assert_eq!(engine.page, [7], "the page stays");
        steps(&mut engine, 16);
        input(&mut engine, Input::Confirm);
        steps(&mut engine, 16);
        assert!(engine.yes_no.is_none());
    }
}

/// The newest quick save was made before the player converted again: quick load says so, the page stays, and the file is
/// left alone.
#[test]
fn a_quick_load_of_another_scripts_save_says_so_and_keeps_the_page() {
    let earlier = exec_of(&[7, 8, 9]);
    let mut store = saves::slot::Memory {
        frame: Some(blank_thumbnail()),
        ..saves::slot::Memory::default()
    };
    let slot = saves::slot::Slot {
        kind: saves::slot::Kind::Quick,
        number: 1,
    };
    at_page_wait(&earlier)
        .save_slot(&mut store, slot, String::new())
        .unwrap();
    let files = store.files.clone();
    let exec = exec();
    let mut engine = at_page_wait(&exec);
    let mut pictures = WithFile::default();
    let qload = Input::Tap { x: 480.0, y: 30.0 };
    quick(&mut engine, &mut store, &mut pictures, qload);
    assert_eq!(
        engine.yes_no.as_ref().map(engine::yes_no::YesNo::prompt),
        Some(engine::UNREAD_QUICK)
    );
    steps(&mut engine, 16);
    input(&mut engine, Input::Confirm);
    steps(&mut engine, 16);
    assert!(engine.yes_no.is_none());
    assert_eq!(engine.page, [7]);
    assert!(store.files == files, "the save is left alone");
    input(&mut engine, Input::Confirm);
    steps(&mut engine, 3);
    assert_eq!(engine.page, [8], "the game goes on");
}

fn blank_thumbnail() -> saves::slot::Thumbnail {
    let [width, height] = [saves::slot::THUMB_WIDTH, saves::slot::THUMB_HEIGHT].map(usize::from);
    saves::slot::Thumbnail(vec![7; width * height * 4])
}

/// Quick load with no quick slot does nothing; quick save writes `Quick Save 1` and shows a notice a click closes, or
/// that closes itself 2.5 s after it opened;
/// quick load then asks, No keeps the page, and Yes fades to black over 500 ms and gives the page back as it stood at
/// the save.
#[test]
fn quick_save_writes_the_quick_slot_with_a_notice_and_quick_load_asks_then_reads_it() {
    let exec = exec();
    let mut engine = at_page_wait(&exec);
    let mut pictures = WithFile::default();
    let mut store = saves::slot::Memory {
        frame: Some(saves::slot::Thumbnail(vec![
            7;
            usize::from(
                saves::slot::THUMB_WIDTH
            ) * usize::from(
                saves::slot::THUMB_HEIGHT
            ) * 4
        ])),
        ..saves::slot::Memory::default()
    };
    let qsave = Input::Tap { x: 280.0, y: 30.0 };
    let qload = Input::Tap { x: 480.0, y: 30.0 };
    quick(&mut engine, &mut store, &mut pictures, qload);
    assert!(engine.yes_no.is_none(), "no quick slot: nothing opens");
    assert_eq!(slots(&store), 0);

    quick(&mut engine, &mut store, &mut pictures, qsave);
    let quick_slot = saves::slot::Slot {
        kind: saves::slot::Kind::Quick,
        number: 1,
    };
    assert!(
        saves::slot::load(&store, quick_slot).is_ok(),
        "{:?}",
        engine.run.missing
    );
    assert_eq!(slots(&store), 1);
    assert!(engine.yes_no.is_some(), "the notice opens after the save");
    steps(&mut engine, 16);
    assert_eq!(
        input(&mut engine, Input::Tap { x: 5.0, y: 5.0 }),
        system(SystemSe::Ok)
    );
    steps(&mut engine, 16);
    assert!(engine.yes_no.is_none());

    quick(&mut engine, &mut store, &mut pictures, qsave);
    let early = steps(&mut engine, 74);
    assert!(
        engine
            .yes_no
            .as_ref()
            .is_some_and(|notice| notice.answer().is_none()),
        "the notice stands 2.5 s untouched"
    );
    let late = steps(&mut engine, 2 + 16);
    assert!(engine.yes_no.is_none(), "then closes itself");
    assert_eq!((early, late), (NONE, NONE), "silently");

    input(&mut engine, Input::Confirm);
    steps(&mut engine, 3);
    assert_eq!(engine.page, [8]);
    quick(&mut engine, &mut store, &mut pictures, qload);
    assert!(engine.yes_no.is_some(), "quick load asks first");
    steps(&mut engine, 16);
    assert_eq!(input(&mut engine, Input::Cancel), system(SystemSe::Cancel));
    steps(&mut engine, 16);
    engine.file_io(&mut store, &mut pictures);
    assert!(engine.yes_no.is_none());
    assert_eq!(engine.page, [8], "No keeps the page");

    quick(&mut engine, &mut store, &mut pictures, qload);
    steps(&mut engine, 16);
    input(&mut engine, Input::Confirm);
    steps(&mut engine, 16);
    engine.file_io(&mut store, &mut pictures);
    assert!(engine.yes_no.is_none(), "the box has closed");
    steps(&mut engine, 8);
    engine.file_io(&mut store, &mut pictures);
    assert_eq!(engine.page, [8], "the 500 ms black runs first");
    let time = engine::frame_time(engine.frame);
    assert!(
        engine.scene.layers.iter().any(|black| {
            black.content == Content::fill([0, 0, 0, 255])
                && (0.2..0.8).contains(&black.opacity.at(time))
        }),
        "a black part way in"
    );
    steps(&mut engine, 8);
    engine.file_io(&mut store, &mut pictures);
    steps(&mut engine, 15);
    assert_eq!(engine.page, [7], "Yes loads the quick slot's page");
}

/// A quick save over a card that stands still: frames run on, and "saved" is said once the file is on the card, so a
/// power cut takes no save the player was told of. A write that fails there gets [`engine::UNWRITTEN`] in its place.
#[test]
fn a_quick_save_is_told_once_the_card_has_it() {
    use saves::slot::Store as _;

    let path = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join(format!("../../target/told-{}", std::process::id()));
    let slot = saves::slot::Slot {
        kind: saves::slot::Kind::Quick,
        number: 1,
    };
    let blocked = path.join(format!("{}.new", slot.file_name()));
    let exec = exec();
    for fails in [false, true] {
        let mut engine = at_page_wait(&exec);
        let mut pictures = WithFile::default();
        let (go, gate) = std::sync::mpsc::channel::<()>();
        let dir = saves::dir::Dir::new(path.clone(), || 0);
        let mut store = saves::behind::Behind::start(dir, move || {
            let _ = gate.recv();
        });
        store.dir.frame = Some(blank_thumbnail());
        go.send(()).unwrap();
        while store.thumbnail_due() {
            std::thread::yield_now();
        }
        if fails {
            std::fs::create_dir(&blocked).unwrap();
        }
        input(&mut engine, Input::Menu);
        steps(&mut engine, 1);
        input(&mut engine, Input::Tap { x: 280.0, y: 30.0 });
        for _ in 0..CLOSE_FRAMES + 30 {
            engine.step(&mut Ignore, &mut pictures).unwrap();
            engine.file_io(&mut store, &mut pictures);
        }
        assert!(store.writing(), "the save is on its way");
        assert!(engine.yes_no.is_none(), "and nothing is told yet");
        drop(go);
        store.wait();
        engine.file_io(&mut store, &mut pictures);
        let told = engine
            .yes_no
            .as_ref()
            .map(|notice| notice.prompt() == engine::UNWRITTEN);
        assert_eq!(told, Some(fails));
        assert!(
            saves::slot::load(&store, slot).is_ok(),
            "a whole save stands"
        );
    }
    std::fs::remove_dir_all(path).unwrap();
}

/// A quick save on a full card opens our own notice instead of the PC's "saved" one (gaps-1: the PC shows its saved
/// notice over a failed write); the notice waits for the player, and the quick slot keeps the earlier save.
#[test]
fn a_quick_save_on_a_full_card_says_so_and_keeps_the_earlier_save() {
    let exec = exec();
    let mut engine = at_page_wait(&exec);
    let mut pictures = WithFile::default();
    let mut store = saves::slot::Memory {
        frame: Some(saves::slot::Thumbnail(vec![
            7;
            usize::from(
                saves::slot::THUMB_WIDTH
            ) * usize::from(
                saves::slot::THUMB_HEIGHT
            ) * 4
        ])),
        ..saves::slot::Memory::default()
    };
    let qsave = Input::Tap { x: 280.0, y: 30.0 };
    let mut quick = |engine: &mut Engine<'_>, store: &mut saves::slot::Memory| {
        input(engine, Input::Menu);
        steps(engine, 1);
        input(engine, qsave);
        for _ in 0..CLOSE_FRAMES {
            engine.step(&mut Ignore, &mut pictures).unwrap();
            engine.file_io(store, &mut pictures);
        }
    };
    quick(&mut engine, &mut store);
    steps(&mut engine, 16);
    input(&mut engine, Input::Confirm);
    steps(&mut engine, 16);
    assert!(engine.yes_no.is_none());
    let before = store.files.clone();

    store.full = true;
    quick(&mut engine, &mut store);
    assert_eq!(
        engine.yes_no.as_ref().map(engine::yes_no::YesNo::prompt),
        Some(engine::UNWRITTEN)
    );
    steps(&mut engine, 3 * 30);
    assert!(
        engine
            .yes_no
            .as_ref()
            .is_some_and(|notice| notice.answer().is_none()),
        "it waits past the saved notice's 2.5 s"
    );
    assert_eq!(store.files, before, "the earlier save stands whole");
}

/// A quick save asked while the platform still makes the menu's thumbnail (the Vita reads it frames later) waits for
/// it: nothing is written meanwhile, and the save then holds the new thumbnail rather than the one before it.
#[test]
fn a_quick_save_waits_for_the_thumbnail_still_being_made() {
    let exec = exec();
    let mut engine = at_page_wait(&exec);
    let mut pictures = WithFile::default();
    let thumbnail = |value| {
        saves::slot::Thumbnail(vec![
            value;
            usize::from(saves::slot::THUMB_WIDTH)
                * usize::from(saves::slot::THUMB_HEIGHT)
                * 4
        ])
    };
    let mut store = saves::slot::Memory {
        frame: Some(thumbnail(1)),
        ..saves::slot::Memory::default()
    };
    input(&mut engine, Input::Menu);
    store.frame_due = std::mem::take(&mut engine.wants_thumbnail);
    assert!(store.frame_due, "the menu asks for a thumbnail");
    steps(&mut engine, 1);
    input(&mut engine, Input::Tap { x: 280.0, y: 30.0 });
    for _ in 0..CLOSE_FRAMES {
        engine.step(&mut Ignore, &mut pictures).unwrap();
        engine.file_io(&mut store, &mut pictures);
    }
    assert_eq!(slots(&store), 0, "no save while the thumbnail is due");
    assert!(engine.yes_no.is_none(), "nor its notice");

    store.frame = Some(thumbnail(2));
    store.frame_due = false;
    engine.step(&mut Ignore, &mut pictures).unwrap();
    engine.file_io(&mut store, &mut pictures);
    let quick_slot = saves::slot::Slot {
        kind: saves::slot::Kind::Quick,
        number: 1,
    };
    let (head, _) = saves::slot::load(&store, quick_slot).unwrap();
    assert_eq!(head.thumbnail, thumbnail(2), "the new thumbnail");
    assert!(engine.yes_no.is_some(), "the notice opens after the save");
}

/// A quick save, then the menu's Load: it opens on page 1, prev turns to the auto page and then the quick page,
/// whose slot 1 holds the save, and its pick gives the page back as it stood at the save (files-11 run 1: prev from
/// the auto page shows the quick slots; files-10 run 2: Load opens on page 1).
#[test]
fn load_turns_to_the_quick_page_and_loads_the_quick_save() {
    let exec = exec();
    let mut engine = at_page_wait(&exec);
    let mut pictures = WithFile::default();
    let mut store = saves::slot::Memory {
        frame: Some(saves::slot::Thumbnail(vec![
            7;
            usize::from(
                saves::slot::THUMB_WIDTH
            ) * usize::from(
                saves::slot::THUMB_HEIGHT
            ) * 4
        ])),
        ..saves::slot::Memory::default()
    };
    input(&mut engine, Input::Menu);
    step(&mut engine, &mut store, &mut pictures, 1);
    input(&mut engine, Input::Tap { x: 280.0, y: 30.0 });
    step(
        &mut engine,
        &mut store,
        &mut pictures,
        u64::from(CLOSE_FRAMES),
    );
    assert_eq!(slots(&store), 1, "the quick slot written");
    step(&mut engine, &mut store, &mut pictures, 16);
    input(&mut engine, Input::Tap { x: 5.0, y: 5.0 });
    step(&mut engine, &mut store, &mut pictures, 16);
    assert!(engine.yes_no.is_none());
    input(&mut engine, Input::Confirm);
    steps(&mut engine, 3);
    assert_eq!(engine.page, [8]);

    input(&mut engine, Input::Menu);
    step(&mut engine, &mut store, &mut pictures, 1);
    input(&mut engine, Input::Tap { x: 222.0, y: 30.0 });
    step(
        &mut engine,
        &mut store,
        &mut pictures,
        u64::from(CLOSE_FRAMES) + MASK_FRAMES,
    );
    let page = |engine: &Engine<'_>| engine.file.as_ref().map(|(file, _)| file.page);
    assert_eq!(page(&engine), Some(0), "Load opens on page 1");
    input(&mut engine, Input::PagePrev);
    step(&mut engine, &mut store, &mut pictures, 1);
    assert_eq!(page(&engine), Some(0), "prev stops at page 1");
    input(&mut engine, at(331.0, 696.0));
    step(&mut engine, &mut store, &mut pictures, 1);
    assert_eq!(page(&engine), Some(9), "the auto tab");
    input(&mut engine, Input::PagePrev);
    step(&mut engine, &mut store, &mut pictures, 1);
    assert_eq!(page(&engine), Some(8));
    input(&mut engine, Input::Confirm);
    step(&mut engine, &mut store, &mut pictures, 40);
    assert!(engine.file.is_none(), "the pick closes the screen");
    assert_eq!(engine.page, [7], "the quick slot's page");

    input(&mut engine, Input::Menu);
    step(&mut engine, &mut store, &mut pictures, 1);
    input(&mut engine, Input::Tap { x: 222.0, y: 30.0 });
    step(
        &mut engine,
        &mut store,
        &mut pictures,
        u64::from(CLOSE_FRAMES) + 1,
    );
    assert_eq!(page(&engine), Some(8), "a load keeps the page Load showed");
}

/// Load's Save tab, clicked on the quick page, turns the screen to Save's page 1 with no sound and no mask, and the
/// Load tab turns it back to Load's page 1 (files-12 run 2, 35315 ms: the Save tab from the quick page shows slots
/// 0-5 with no new dialog); from a page both modes have, the tab keeps it (files-15 run 1, 51982 ms).
#[test]
fn the_save_and_load_tabs_switch_the_screen_on_its_page_or_page_1() {
    let exec = exec();
    let mut engine = at_page_wait(&exec);
    let mut pictures = WithFile::default();
    let mut store = saves::slot::Memory::default();
    input(&mut engine, Input::Menu);
    step(&mut engine, &mut store, &mut pictures, 1);
    input(&mut engine, Input::Tap { x: 222.0, y: 30.0 });
    step(
        &mut engine,
        &mut store,
        &mut pictures,
        u64::from(CLOSE_FRAMES) + MASK_FRAMES,
    );
    let shown = |engine: &Engine<'_>| engine.file.as_ref().map(|(file, _)| (file.mode, file.page));
    input(&mut engine, at(111.0, 696.0));
    step(&mut engine, &mut store, &mut pictures, 1);
    assert_eq!(shown(&engine), Some((FileMode::Load, 8)), "the quick page");
    assert_eq!(input(&mut engine, at(400.0, 40.0)), NONE, "no sound");
    step(&mut engine, &mut store, &mut pictures, 1);
    assert_eq!(shown(&engine), Some((FileMode::Save, 0)));
    assert!(engine.dialog_sweep.is_none(), "no mask");
    input(&mut engine, at(700.0, 40.0));
    step(&mut engine, &mut store, &mut pictures, 1);
    assert_eq!(shown(&engine), Some((FileMode::Load, 0)));
    input(&mut engine, Input::PageNext);
    step(&mut engine, &mut store, &mut pictures, 1);
    input(&mut engine, at(400.0, 40.0));
    step(&mut engine, &mut store, &mut pictures, 1);
    assert_eq!(
        shown(&engine),
        Some((FileMode::Save, 1)),
        "the page shown, as files-15 run 1"
    );
}

/// Load closed on page 2 opens again on page 2 at once, with no slide; the Save screen shares the page, and from Load's
/// auto page, which Save lacks, Save opens on page 1 (files-18 run 4, 74249 ms: the PC reopens on its last page; the
/// first open of a process shows page 1).
#[test]
fn the_file_screen_opens_again_on_the_page_it_last_showed() {
    let exec = exec();
    let mut engine = at_page_wait(&exec);
    let mut pictures = WithFile::default();
    let mut store = saves::slot::Memory::default();
    let shown = |engine: &Engine<'_>| engine.file.as_ref().map(|(file, _)| (file.mode, file.page));
    let open = |engine: &mut Engine<'_>,
                store: &mut saves::slot::Memory,
                pictures: &mut WithFile,
                x: f32| {
        input(engine, Input::Menu);
        step(engine, store, pictures, 1);
        input(engine, Input::Tap { x, y: 30.0 });
        step(engine, store, pictures, u64::from(CLOSE_FRAMES) + 1);
    };
    let close =
        |engine: &mut Engine<'_>, store: &mut saves::slot::Memory, pictures: &mut WithFile| {
            step(engine, store, pictures, MASK_FRAMES);
            input(engine, Input::Cancel);
            step(engine, store, pictures, 2 * MASK_FRAMES);
            assert!(engine.file.is_none(), "back closes the screen");
        };

    open(&mut engine, &mut store, &mut pictures, 222.0);
    assert_eq!(
        shown(&engine),
        Some((FileMode::Load, 0)),
        "the first open shows page 1"
    );
    step(&mut engine, &mut store, &mut pictures, MASK_FRAMES);
    input(&mut engine, Input::PageNext);
    step(&mut engine, &mut store, &mut pictures, 1);
    close(&mut engine, &mut store, &mut pictures);

    open(&mut engine, &mut store, &mut pictures, 222.0);
    let (file, _) = engine.file.as_ref().expect("Load opens");
    assert_eq!((file.mode, file.page), (FileMode::Load, 1), "page 2 again");
    assert_eq!(
        file.slide(engine::frame_time(engine.frame)),
        0.0,
        "no slide"
    );
    step(&mut engine, &mut store, &mut pictures, MASK_FRAMES);
    input(&mut engine, at(331.0, 696.0));
    step(&mut engine, &mut store, &mut pictures, 1);
    assert_eq!(shown(&engine), Some((FileMode::Load, 9)), "the auto page");
    close(&mut engine, &mut store, &mut pictures);

    open(&mut engine, &mut store, &mut pictures, 222.0);
    assert_eq!(
        shown(&engine),
        Some((FileMode::Load, 9)),
        "Load keeps its auto page"
    );
    close(&mut engine, &mut store, &mut pictures);
    open(&mut engine, &mut store, &mut pictures, 164.0);
    assert_eq!(
        shown(&engine),
        Some((FileMode::Save, 0)),
        "Save lacks it: page 1"
    );
}

/// The display point at page point `x`, `y` of a file under `scale(0.8)`.
fn at(x: f32, y: f32) -> Input {
    let [x, y] = engine::dialog::to_display([x * 0.8, y * 0.8]);
    Input::Tap { x, y }
}

/// Config from the menu opens over the page on the game page, as the PC's does, which waits under it; an option applies on its click with `check` and
/// close gives the page back as it stood.
#[test]
fn config_opens_from_the_menu_an_option_applies_on_its_click_and_close_gives_the_page_back() {
    let exec = exec();
    let mut engine = at_page_wait(&exec);
    input(&mut engine, Input::Menu);
    steps(&mut engine, 2);
    input(&mut engine, at(938.0, 30.0));
    steps(&mut engine, CLOSE_FRAMES);
    assert!(engine.menu.is_none());
    assert!(engine.config.is_some(), "Config opens");
    assert!(
        engine.scene.window.is_empty() && engine.text_alpha() == 0.0,
        "Config covers the story's window and page, as the PC draws none of them"
    );

    assert_eq!(engine.config("VoiceCut"), "TRUE");
    assert_eq!(
        input(&mut engine, at(1000.0, 360.0)),
        system(SystemSe::Check)
    );
    assert_eq!(engine.config("VoiceCut"), "FALSE", "applied on the click");
    input(&mut engine, Input::Confirm);
    steps(&mut engine, 3);
    assert_eq!(engine.page, [7], "the page waits under Config");

    assert_eq!(
        input(&mut engine, at(1000.0, 690.0)),
        system(SystemSe::Cancel)
    );
    assert!(engine.config.is_none());
    input(&mut engine, Input::Confirm);
    steps(&mut engine, 3);
    assert_eq!(engine.page, [8], "the next advance turns it");
}

/// The sound page's voice speaker takes no pointer, as on the PC (reader-12 `box` run: no `mouseover`, no sound at
/// its centre): a hover and a press play nothing and its button stays off. The system SE speaker beside it plays `ok`.
#[test]
fn the_voice_speaker_takes_no_pointer_and_the_system_se_one_plays_ok() {
    let exec = exec();
    let mut engine = at_page_wait(&exec);
    engine.config = Some(engine::config_screen::ConfigScreen::new(
        engine::config_screen::Page::Sound,
    ));
    steps(&mut engine, 2);
    let voice = at(530.0, 530.0);

    let [x, y] = engine::dialog::to_display([530.0 * 0.8, 530.0 * 0.8]);
    assert_eq!(input(&mut engine, Input::Hover { x, y }), vec![]);
    assert_eq!(
        input(&mut engine, voice),
        vec![],
        "no test and no click sound"
    );
    let screen = engine.config.as_ref().unwrap();
    assert!(!screen.checked(&saves::system::System::default(), "playvoice_chk"));

    assert_eq!(input(&mut engine, at(1130.0, 410.0)), system(SystemSe::Ok));
}

/// Config's buttons play `mouseover` on each arrival of the pointer, as the PC's (reader-13 `hover` run): a tab, the lit
/// one too, again after the pointer left it, and a speaker that takes the pointer; the inert voice speaker stays
/// silent. A tab's click that turns the page plays `page`, the lit tab's nothing.
#[test]
fn configs_buttons_play_mouseover_on_each_arrival_and_a_page_turn_plays_page() {
    let exec = exec();
    let mut engine = at_page_wait(&exec);
    engine.config = Some(engine::config_screen::ConfigScreen::new(
        engine::config_screen::Page::Sound,
    ));
    steps(&mut engine, 2);
    let hover = |x: f32, y: f32| {
        let [x, y] = engine::dialog::to_display([x * 0.8, y * 0.8]);
        Input::Hover { x, y }
    };
    let mouseover = system(SystemSe::Mouseover);

    assert_eq!(
        input(&mut engine, hover(225.0, 40.0)),
        mouseover,
        "game tab"
    );
    assert_eq!(
        input(&mut engine, hover(230.0, 40.0)),
        vec![],
        "still on it"
    );
    assert_eq!(
        input(&mut engine, hover(640.0, 150.0)),
        vec![],
        "nothing there"
    );
    assert_eq!(
        input(&mut engine, hover(225.0, 40.0)),
        mouseover,
        "back on it"
    );
    assert_eq!(
        input(&mut engine, hover(805.0, 40.0)),
        mouseover,
        "the lit sound tab"
    );
    assert_eq!(
        input(&mut engine, hover(530.0, 530.0)),
        vec![],
        "voice speaker"
    );
    assert_eq!(
        input(&mut engine, hover(142.0, 386.0)),
        vec![],
        "bgm track's left end"
    );
    assert_eq!(
        input(&mut engine, hover(1150.0, 295.0)),
        mouseover,
        "SE speaker"
    );

    assert_eq!(
        input(&mut engine, at(805.0, 40.0)),
        vec![],
        "the lit tab's click"
    );
    assert_eq!(input(&mut engine, at(520.0, 40.0)), system(SystemSe::Page));
}

/// reader-13 `hover` run: a tab's click plays `page`, then `mouseover` once the new page draws, the pointer still on
/// the tab. A touch's tap leaves nothing under the pointer: `page` alone.
#[test]
fn a_tab_switch_plays_mouseover_once_its_page_draws_with_the_pointer_still_on_the_tab() {
    let exec = exec();
    let mut engine = at_page_wait(&exec);
    engine.config = Some(engine::config_screen::ConfigScreen::new(
        engine::config_screen::Page::Sound,
    ));
    steps(&mut engine, 2);
    let [x, y] = engine::dialog::to_display([520.0 * 0.8, 40.0 * 0.8]);
    let mouseover = system(SystemSe::Mouseover);

    assert_eq!(input(&mut engine, Input::Hover { x, y }), mouseover);
    assert_eq!(
        input(&mut engine, Input::Tap { x, y }),
        system(SystemSe::Page)
    );
    assert_eq!(steps(&mut engine, 4), mouseover, "once, as the page draws");
    assert_eq!(steps(&mut engine, 20), vec![]);

    assert_eq!(input(&mut engine, at(225.0, 40.0)), system(SystemSe::Page));
    assert_eq!(
        steps(&mut engine, 24),
        vec![],
        "a tap: nothing under the pointer"
    );
}

/// The SE speaker (reader-10 and 11 on the PC): each press plays `SeTest`'s effect once, over one still sounding, with no
/// click sound of its own; its button never shows on, and Config's close leaves it to its end.
#[test]
fn the_se_speaker_plays_its_test_at_every_press() {
    let exec = exec();
    let mut engine = at_page_wait(&exec);
    engine.config = Some(engine::config_screen::ConfigScreen::new(
        engine::config_screen::Page::Sound,
    ));
    steps(&mut engine, 2);
    let se = at(1150.0, 295.0);
    for _ in 0..2 {
        assert_eq!(input(&mut engine, se), [Audio::SeTest]);
        steps(&mut engine, 1);
        let screen = engine.config.as_ref().unwrap();
        assert!(!screen.checked(&saves::system::System::default(), "playse_chk"));
    }
    assert_eq!(
        input(&mut engine, at(1000.0, 690.0)),
        [Audio::System(SystemSe::Cancel)]
    );
}

/// Config open on the sound page over a page wait, drawn once so the preview is resident.
fn on_the_sound_page(exec: &Exec) -> Engine<'_> {
    let mut engine = at_page_wait(exec);
    engine.config = Some(engine::config_screen::ConfigScreen::new(
        engine::config_screen::Page::Sound,
    ));
    steps(&mut engine, 2);
    engine
}

const MOVIE_SPEAKER: (f32, f32) = (1150.0, 515.0);
/// The Movie slider's knob at the fresh 80: its travel is 493 less the knob's 29.
const MOVIE_KNOB: (f32, f32) = (485.7, 618.0);

fn preview_start() -> Vec<Audio> {
    vec![Audio::Preview {
        path: engine::config_screen::PREVIEW.to_owned(),
    }]
}

fn previewing(engine: &Engine<'_>) -> bool {
    let screen = engine.config.as_ref().unwrap();
    screen.checked(&saves::system::System::default(), "playmovie_chk")
}

/// The preview's layer in the scene: its place on the display, its scale and its clock's start.
fn preview_shown(engine: &Engine<'_>) -> Option<([f32; 2], [f32; 2], u64)> {
    engine
        .scene
        .layers
        .iter()
        .find_map(|layer| match &layer.content {
            Content::Movie { tile, start, .. } if tile.texture == PREVIEW_TEXTURE => {
                Some((layer.offset, layer.scale, *start))
            }
            _ => None,
        })
}

#[test]
fn the_movie_speaker_plays_the_preview_on_its_rect_and_a_second_press_stops_it() {
    let exec = exec();
    let mut engine = on_the_sound_page(&exec);
    assert!(
        engine.textures().any(|texture| texture == PREVIEW_TEXTURE),
        "resident before the press"
    );
    let pressed = engine::frame_time(engine.frame);
    assert_eq!(
        input(&mut engine, at(MOVIE_SPEAKER.0, MOVIE_SPEAKER.1)),
        preview_start()
    );
    steps(&mut engine, 1);
    assert!(previewing(&engine), "the button shows on");
    let (offset, scale, start) = preview_shown(&engine).expect("the preview draws");
    let [left, top] = engine::dialog::to_display([851.0 * 0.8, 331.0 * 0.8]);
    assert!((offset[0] - left).abs() < 0.01 && (offset[1] - top).abs() < 0.01);
    let side = engine::dialog::SCALE * 0.8;
    assert!((scale[0] * 144.0 / side - 192.0).abs() < 0.01);
    assert!((scale[1] * 82.0 / side - 109.0).abs() < 0.01);
    assert_eq!(start, pressed, "from its first frame at the press");
    steps(&mut engine, 30);
    assert_eq!(
        input(&mut engine, at(MOVIE_SPEAKER.0, MOVIE_SPEAKER.1)),
        [Audio::PreviewStop],
        "a second press stops it and starts nothing"
    );
    steps(&mut engine, 1);
    assert!(!previewing(&engine), "the button goes off");
    assert_eq!(preview_shown(&engine), None, "the picture goes");
}

#[test]
fn the_preview_ends_by_itself_once_and_the_button_goes_off() {
    let exec = exec();
    let mut engine = on_the_sound_page(&exec);
    input(&mut engine, at(MOVIE_SPEAKER.0, MOVIE_SPEAKER.1));
    let end = engine::frame_time(engine.frame) + PREVIEW_US;
    let mut played = Vec::new();
    while engine::frame_time(engine.frame) < end {
        played.extend(steps(&mut engine, 1));
        assert!(
            played.is_empty() || engine::frame_time(engine.frame) >= end,
            "nothing stops it before its end"
        );
    }
    assert!(previewing(&engine) || played == [Audio::PreviewStop]);
    played.extend(steps(&mut engine, 2));
    assert_eq!(played, [Audio::PreviewStop], "stopped once at its end");
    assert!(!previewing(&engine));
    assert_eq!(preview_shown(&engine), None);
    assert_eq!(
        input(&mut engine, at(MOVIE_SPEAKER.0, MOVIE_SPEAKER.1)),
        preview_start(),
        "a press after its end plays it again"
    );
}

#[test]
fn a_tab_change_or_another_speakers_press_stops_the_preview_at_once() {
    let exec = exec();
    let mut engine = on_the_sound_page(&exec);
    input(&mut engine, at(MOVIE_SPEAKER.0, MOVIE_SPEAKER.1));
    steps(&mut engine, 5);
    assert_eq!(
        input(&mut engine, at(1150.0, 295.0)),
        [Audio::PreviewStop, Audio::SeTest],
        "the SE speaker stops it, then plays its own test"
    );
    steps(&mut engine, 1);
    assert!(!previewing(&engine));
    assert_eq!(preview_shown(&engine), None);
    input(&mut engine, at(MOVIE_SPEAKER.0, MOVIE_SPEAKER.1));
    steps(&mut engine, 5);
    assert_eq!(
        input(&mut engine, at(150.0, 30.0)),
        [Audio::PreviewStop, Audio::System(SystemSe::Page)],
        "the game tab stops it"
    );
    steps(&mut engine, 1);
    assert!(!previewing(&engine));
    assert_eq!(preview_shown(&engine), None);
}

#[test]
fn the_movie_slider_reaches_the_playing_preview_without_stopping_it() {
    let exec = exec();
    let mut engine = on_the_sound_page(&exec);
    input(&mut engine, at(MOVIE_SPEAKER.0, MOVIE_SPEAKER.1));
    steps(&mut engine, 5);
    let played = input(&mut engine, at(120.0, 618.0));
    let [Audio::Volumes(volumes)] = played[..] else {
        panic!("the slider sends the volumes alone: {played:?}");
    };
    assert!(
        (volumes.movie_gain() - 0.7).abs() < 1e-6,
        "a page below the fresh 80, heard at once"
    );
    steps(&mut engine, 1);
    assert!(previewing(&engine));
    assert!(preview_shown(&engine).is_some());
}

/// The pointer's hiding after 2 s still (main-9) is not a move of what it holds: a slider held down keeps its value.
#[test]
fn a_slider_held_still_past_the_pointers_hiding_keeps_its_value() {
    let exec = exec();
    let mut engine = on_the_sound_page(&exec);
    let Input::Tap { x, y } = at(MOVIE_KNOB.0, MOVIE_KNOB.1) else {
        panic!("a tap");
    };
    let slid = |played: &[Audio]| {
        played
            .iter()
            .any(|audio| matches!(audio, Audio::Volumes(_)))
    };
    input(&mut engine, Input::Hover { x, y });
    let pressed = input(&mut engine, Input::Press { x, y });
    assert!(!slid(&pressed), "on the knob");
    assert!(!slid(&steps(&mut engine, 90)), "3 s still");
    let further = x - 40.0;
    let dragged = input(&mut engine, Input::Hover { x: further, y });
    assert!(slid(&dragged), "the knob is held");
}

/// A slider dragged over many steps writes nothing on the way: the file follows 2 s after the last one, at Config's
/// close, or as the player leaves the app.
#[test]
fn config_writes_the_system_file_after_its_changes_not_at_each() {
    let exec = exec();
    let mut engine = on_the_sound_page(&exec);
    let mut pictures = WithFile::default();
    let mut store = saves::slot::Memory::default();
    let Input::Tap { x, y } = at(MOVIE_KNOB.0, MOVIE_KNOB.1) else {
        panic!("a tap");
    };
    input(&mut engine, Input::Press { x, y });
    let mut drag = |engine: &mut Engine<'_>, store: &mut saves::slot::Memory| {
        let writes = store.clock;
        for moved in 1..=90u8 {
            let x = x - f32::from(moved % 60);
            input(engine, Input::Hover { x, y });
            step(engine, store, &mut pictures, 1);
        }
        assert_eq!(store.clock, writes, "no write in 3 s of changes");
    };
    let written = |engine: &Engine<'_>, store: &mut saves::slot::Memory| {
        let saves::system::Found::Read(system) = saves::system::load(store).unwrap() else {
            panic!("no system file");
        };
        let movie = system.config.iter().find(|(key, _)| key == "Sound/Movie");
        assert_eq!(movie.unwrap().1, engine.config("Sound/Movie"));
    };

    drag(&mut engine, &mut store);
    step(&mut engine, &mut store, &mut WithFile::default(), 56);
    assert_eq!(store.clock, 0, "still under 2 s");
    step(&mut engine, &mut store, &mut WithFile::default(), 6);
    assert_eq!(store.clock, 1, "written once");
    written(&engine, &mut store);

    drag(&mut engine, &mut store);
    engine.leave_app();
    step(&mut engine, &mut store, &mut WithFile::default(), 90);
    assert_eq!(store.clock, 3, "once, the file before kept");
    written(&engine, &mut store);
    engine.leave_app();
    step(&mut engine, &mut store, &mut WithFile::default(), 1);
    assert_eq!(store.clock, 3, "nothing changed, nothing written");

    drag(&mut engine, &mut store);
    input(&mut engine, at(1000.0, 690.0));
    assert!(engine.config.is_none());
    step(&mut engine, &mut store, &mut WithFile::default(), 1);
    assert_eq!(store.clock, 5, "written at the close");
    written(&engine, &mut store);
}

#[test]
fn configs_close_stops_the_previews_sound_at_its_end_and_config_opened_again_plays_it_again() {
    let exec = exec();
    let mut engine = on_the_sound_page(&exec);
    input(&mut engine, at(MOVIE_SPEAKER.0, MOVIE_SPEAKER.1));
    steps(&mut engine, 5);
    assert_eq!(
        input(&mut engine, at(1000.0, 690.0)),
        [Audio::System(SystemSe::Cancel)],
        "the sound outlives the picture"
    );
    assert!(engine.config.is_none());
    // reader-16 `prev3`: the PC destroys the screen, and stops the sound, at the end of its 300 ms close.
    assert!(
        !steps(&mut engine, 8).contains(&Audio::PreviewStop),
        "sounding through the close"
    );
    assert_eq!(
        steps(&mut engine, 2),
        [Audio::PreviewStop],
        "stopped at the close's end"
    );
    assert!(steps(&mut engine, 2).is_empty(), "nothing stops it again");
    assert!(
        !engine.textures().any(|texture| texture == PREVIEW_TEXTURE),
        "released with Config"
    );
    engine.config = Some(engine::config_screen::ConfigScreen::new(
        engine::config_screen::Page::Sound,
    ));
    steps(&mut engine, 2);
    assert!(!previewing(&engine), "off as Config opens again");
    assert_eq!(
        input(&mut engine, at(MOVIE_SPEAKER.0, MOVIE_SPEAKER.1)),
        preview_start()
    );
    steps(&mut engine, 1);
    assert!(preview_shown(&engine).is_some());
}

#[test]
fn the_menus_backlog_button_opens_the_backlog_after_the_menus_close() {
    let exec = exec();
    let mut engine = at_page_wait(&exec);
    input(&mut engine, Input::Menu);
    steps(&mut engine, 1);
    assert_eq!(
        input(&mut engine, Input::Tap { x: 613.0, y: 20.0 }),
        NONE,
        "the button is silent"
    );
    steps(&mut engine, CLOSE_FRAMES);
    assert!(engine.menu.is_none());
    assert!(
        engine.backlog_wanted().is_some(),
        "open, wanting its heights"
    );
    engine.show_backlog(&[], &[], &[], 0);
    assert!(matches!(
        engine.backlog_screen,
        Some(engine::backlog_screen::Open::Shown(_))
    ));
    assert_eq!(engine.page, [7], "the page stands");
}

/// Message 7's page with voice `v`, then message 8's silent one.
fn voiced_exec() -> Exec {
    Script::new().voice("v").page(7).page(8).build()
}

fn voice_button(engine: &mut Engine<'_>) -> Vec<Audio> {
    input(engine, Input::Menu);
    steps(engine, 1);
    let mut played = input(engine, Input::Tap { x: 545.0, y: 20.0 });
    played.extend(steps(engine, CLOSE_FRAMES));
    assert!(engine.menu.is_none());
    played
}

/// The menu's Voice button replays the page's voice at the page wait, at the voice's own volumes, and none once
/// `_ms_clear` has emptied the slot.
#[test]
fn the_menus_voice_button_replays_the_pages_voice_until_the_page_clears() {
    let exec = voiced_exec();
    let mut engine = at_page_wait(&exec);
    let replayed: Vec<String> = voice_button(&mut engine)
        .into_iter()
        .filter_map(|audio| match audio {
            Audio::Voice { name, volumes } => {
                assert!(volumes.is_some(), "the voice's volumes travel with it");
                Some(name)
            }
            _ => None,
        })
        .collect();
    assert_eq!(replayed, ["v"]);
    assert_eq!(engine.page, [7], "the page stands");

    input(&mut engine, Input::Confirm);
    steps(&mut engine, 10);
    assert_eq!(engine.page, [8]);
    assert!(
        !voice_button(&mut engine)
            .iter()
            .any(|audio| matches!(audio, Audio::Voice { .. })),
        "a page with no voice replays none"
    );
}

/// A time inside a frame shows Load's page slide at that time, as the PC's frames do: files-19 compared ours at 215 and
/// 376 ms after the next arrow with files-15's grabs 1983 and 1984 (64 and 6 px of 1280), which the frame's own time,
/// up to 33 ms before, put 15 px off.
#[test]
fn a_time_inside_a_frame_shows_the_page_slide_at_that_time() {
    let exec = exec();
    let mut engine = at_page_wait(&exec);
    let mut pictures = WithFile::default();
    let mut store = saves::slot::Memory::default();
    input(&mut engine, Input::Menu);
    step(&mut engine, &mut store, &mut pictures, 1);
    input(&mut engine, Input::Tap { x: 222.0, y: 30.0 });
    step(
        &mut engine,
        &mut store,
        &mut pictures,
        u64::from(CLOSE_FRAMES) + MASK_FRAMES,
    );
    input(&mut engine, Input::PageNext);
    step(&mut engine, &mut store, &mut pictures, 6);
    let drawn = engine::frame_time(engine.frame - 1);
    let later = drawn + 16_000;
    assert_eq!(
        engine.scene_at(drawn, drawn, drawn),
        engine.scene,
        "the frame's own time draws the frame"
    );
    let file = &engine.file.as_ref().expect("the Load screen").0;
    assert!(
        file.slide(later) < file.slide(drawn),
        "the slide still runs"
    );
    let scene = engine.scene_at(later, later, later);
    let shown = file.layers_at(later);
    assert_ne!(shown.len(), 0, "the page's layers");
    assert!(
        scene
            .layers
            .windows(shown.len())
            .any(|layers| layers == shown.as_slice()),
        "the screen at the later time"
    );
    // This fixture's page is pictures that do not load: its cursors were all that moved, and they draw nothing
    // through a slide (files-24 run 2).
    assert_eq!(scene.layers, engine.scene.layers);
}

/// Save is readied over the menu's close fade: the frame it opens on asks for no file or picture of its own. After a
/// save only the saved slot's thumbnail uploads, and the Load tab shows the thumbnails Save's tab holds.
#[test]
fn save_is_readied_before_it_opens_and_uploads_only_a_changed_thumbnail() {
    use saves::slot::{THUMB_HEIGHT, THUMB_WIDTH, Thumbnail};

    let exec = exec();
    let mut engine = at_page_wait(&exec);
    let mut pictures = WithFile::default();
    let path = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join(format!("../../target/menu-readied-{}", std::process::id()));
    let mut store = saves::dir::Dir::new(path, || 0);
    engine.set_config("InputComment", "FALSE".to_owned());
    input(&mut engine, Input::Menu);
    store.frame = Some(Thumbnail(vec![
        7;
        usize::from(THUMB_WIDTH)
            * usize::from(THUMB_HEIGHT)
            * 4
    ]));
    step(&mut engine, &mut store, &mut pictures, 1);
    input(&mut engine, Input::Confirm);
    let mut frames = 0;
    let mut before = 0;
    let mut held = false;
    while engine.file.is_none() {
        before = pictures.asked;
        held = engine.textures().any(|texture| texture == CURSOR_TEXTURE);
        step(&mut engine, &mut store, &mut pictures, 1);
        frames += 1;
        assert!(frames <= CLOSE_FRAMES, "Save opens after the menu's fade");
    }
    assert!(before > 0, "the fade readies the screen");
    assert!(held, "a readied picture is in use before anything draws it");
    assert_eq!(
        pictures.asked, before,
        "the open frame asks for nothing new"
    );
    step(&mut engine, &mut store, &mut pictures, MASK_FRAMES);

    input(&mut engine, Input::Confirm);
    step(&mut engine, &mut store, &mut pictures, 2);
    assert_eq!(pictures.uploads, 1, "slot 1's thumbnail");
    input(&mut engine, Input::Forward);
    input(&mut engine, Input::Confirm);
    step(&mut engine, &mut store, &mut pictures, 2);
    assert_eq!(slots(&store), 2);
    assert_eq!(pictures.uploads, 2, "slot 2's thumbnail alone");
    assert_eq!(pictures.freed, 0, "slot 1's stays");

    let load_tab = Input::Tap { x: 630.0, y: 20.0 };
    input(&mut engine, load_tab);
    step(&mut engine, &mut store, &mut pictures, 2);
    assert_eq!(
        engine.file.as_ref().map(|(file, _)| file.mode),
        Some(FileMode::Load)
    );
    assert_eq!(
        pictures.uploads, 2,
        "Load shows the thumbnails Save's tab holds"
    );
    std::fs::remove_dir_all(&store.path).unwrap();
}

/// A save on a voiced page keeps the page's voice: after the load the player's replay plays it.
#[test]
fn a_load_keeps_the_shown_pages_voice() {
    let exec = voiced_exec();
    let engine = at_page_wait(&exec);
    let bytes = engine.save().unwrap().to_bytes().unwrap();
    let mut loaded = at_page_wait(&exec);
    loaded
        .load(saves::Save::from_bytes(&bytes).unwrap(), &mut Menu)
        .unwrap();
    steps(&mut loaded, 40);
    let replay = input(&mut loaded, Input::Voice);
    assert!(
        matches!(&replay[..], [Audio::Voice { name, .. }] if name == "v"),
        "{replay:?}"
    );
}

/// A character's voice box off leaves Select's replay (the `V` key's `0x41a`) and the menu's Voice button unplayed
/// (reader-12 `mute`: neither opened the voice's file or started a buffer; with the box on, `ctl`, each played at -40).
#[test]
fn a_replay_obeys_the_characters_voice_box() {
    let exec = voiced_exec();
    let mut engine = at_page_wait(&exec);
    engine.run.characters = vec!["others".into()];
    engine.set_config("Voice/CHARA01", "FALSE".to_owned());
    let silent = |audio: Vec<Audio>| {
        !audio
            .into_iter()
            .any(|audio| matches!(audio, Audio::Voice { .. }))
    };
    assert!(silent(input(&mut engine, Input::Voice)), "Select's replay");
    assert!(silent(voice_button(&mut engine)), "the menu's Voice button");
}

/// The story film, then message 7's page.
fn film_exec() -> Exec {
    Script::new().film("film").page(7).build()
}

/// Ten frames into [`film_exec`]'s film.
fn in_a_film(exec: &Exec, pad: engine::Pad) -> Engine<'_> {
    let mut engine = Engine::new(exec, Vec::new(), TextureId(0)).unwrap();
    engine.pad = pad;
    engine.run.mode = Mode::Play;
    steps(&mut engine, 10);
    engine.audio.clear();
    engine
}

/// The film's packet clock at the engine's frame.
fn film_clock(engine: &Engine<'_>) -> u64 {
    let clocks = engine.scene.movie_clocks(engine::frame_time(engine.frame));
    let film = clocks.iter().find(|(texture, ..)| *texture == FILM_TEXTURE);
    film.expect("the film shows").1
}

/// Measured under Wine (film-menu `o1`, `o2`): Escape opens the menu over a story film with `check`, the film plays on
/// under it, and Escape closes it. The Vita's Triangle opens the same menu.
#[test]
fn the_menu_opens_over_a_film_which_plays_on_under_it() {
    let exec = film_exec();
    for (pad, press) in [
        (engine::Pad::Pc, Input::Cancel),
        (engine::Pad::Vita, Input::Menu),
    ] {
        let mut engine = in_a_film(&exec, pad);
        assert_eq!(input(&mut engine, press), system(SystemSe::Check));
        assert!(engine.menu.is_some(), "{press:?}");
        assert!(!engine.wants_thumbnail, "nothing saves here");
        steps(&mut engine, 1);
        let opened = film_clock(&engine);
        steps(&mut engine, 10);
        assert!(shows(&engine, FRAME_TEXTURE), "the bar draws");
        assert!(film_clock(&engine) - opened >= 333_333, "the film runs on");
        assert_eq!(input(&mut engine, Input::Cancel), system(SystemSe::Check));
        steps(&mut engine, CLOSE_FRAMES);
        assert!(engine.menu.is_none());
        assert_eq!(
            engine.page,
            [] as [u32; 0],
            "the film still holds the script"
        );
        steps(&mut engine, 60);
        assert_eq!(engine.page, [7], "the script goes on after the film");
    }
}

/// Measured under Wine (film-menu `s1`): a film that ends under the open menu holds its last frame, and the script goes
/// on once the menu has closed.
#[test]
fn a_film_that_ends_under_the_menu_holds_the_script_until_it_closes() {
    let exec = film_exec();
    let mut engine = in_a_film(&exec, engine::Pad::Pc);
    input(&mut engine, Input::Cancel);
    steps(&mut engine, 100);
    assert!(engine.menu.is_some());
    assert_eq!(engine.page, [] as [u32; 0]);
    film_clock(&engine);
    input(&mut engine, Input::Cancel);
    steps(&mut engine, CLOSE_FRAMES + 3);
    assert_eq!(engine.page, [7]);
}

/// The menu's buttons' middles on the display.
const SAVE_X: f32 = 153.0;
const LOAD_X: f32 = 208.0;
const QSAVE_X: f32 = 281.0;
const CONFIG_X: f32 = 704.0;
const TITLE_X: f32 = 800.0;
const AUTO_X: f32 = 390.0;
const BACKLOG_X: f32 = 613.0;
const SKIP_X: f32 = 655.0;

/// Over a film the PC's save gate refuses Save and the quick save, while Load and Config open, and the film's end
/// waits for them too (film-menu `o3`, `o5`).
#[test]
fn over_a_film_the_menu_saves_nothing_and_its_other_screens_open() {
    let exec = film_exec();
    let mut store = saves::slot::Memory::default();
    for x in [SAVE_X, QSAVE_X] {
        let mut engine = in_a_film(&exec, engine::Pad::Vita);
        let mut pictures = WithFile::default();
        input(&mut engine, Input::Menu);
        step(&mut engine, &mut store, &mut pictures, 1);
        input(&mut engine, Input::Tap { x, y: 30.0 });
        step(
            &mut engine,
            &mut store,
            &mut pictures,
            u64::from(CLOSE_FRAMES) + MASK_FRAMES,
        );
        assert!(engine.menu.is_none(), "{x}: the menu closes");
        assert!(engine.file.is_none() && engine.yes_no.is_none(), "{x}");
        assert_eq!(slots(&store), 0, "{x}");
    }
    for (x, name) in [(LOAD_X, "file"), (CONFIG_X, "config")] {
        let mut engine = in_a_film(&exec, engine::Pad::Vita);
        let mut pictures = WithFile::default();
        input(&mut engine, Input::Menu);
        step(&mut engine, &mut store, &mut pictures, 1);
        input(&mut engine, Input::Tap { x, y: 30.0 });
        step(&mut engine, &mut store, &mut pictures, 120);
        assert_eq!(engine.tap_targets().0, name);
        assert_eq!(engine.page, [] as [u32; 0], "{name}: the film's end waits");
        input(&mut engine, Input::Cancel);
        step(&mut engine, &mut store, &mut pictures, 60);
        assert_eq!(engine.page, [7], "{name}: the script goes on");
    }
}

/// Over a film the PC's Auto stays off, its Skip leaves an unread film playing, and its backlog stays shut (film-menu
/// `o3`, `s4`). Its quick save is silent too.
#[test]
fn over_a_film_auto_skip_the_quick_save_and_the_backlog_do_nothing() {
    let exec = film_exec();
    for x in [QSAVE_X, AUTO_X, BACKLOG_X, SKIP_X] {
        let mut engine = in_a_film(&exec, engine::Pad::Vita);
        input(&mut engine, Input::Menu);
        steps(&mut engine, 1);
        assert_eq!(input(&mut engine, Input::Tap { x, y: 30.0 }), NONE, "{x}");
        assert_eq!(steps(&mut engine, CLOSE_FRAMES + 2), NONE, "{x}");
        assert_eq!(engine.tap_targets().0, "reader", "{x}: nothing opens");
        assert!(!engine.auto.on && !engine.skip.on, "{x}");
        assert_eq!(engine.page, [] as [u32; 0], "{x}: the film plays on");
    }
}

/// Past the first boot's prologue the PC's Title asks over a film, and No gives the film back (prologue-gates `f-title`).
/// The film's end waits for the answer.
#[test]
fn over_a_film_title_asks_and_the_script_waits_for_the_answer() {
    let exec = film_exec();
    let mut engine = in_a_film(&exec, engine::Pad::Vita);
    input(&mut engine, Input::Menu);
    steps(&mut engine, 1);
    let title = Input::Tap {
        x: TITLE_X,
        y: 30.0,
    };
    assert_eq!(input(&mut engine, title), system(SystemSe::Ok));
    assert_eq!(steps(&mut engine, CLOSE_FRAMES + 2), NONE);
    assert!(engine.yes_no.is_some());
    steps(&mut engine, 120);
    assert_eq!(engine.page, [] as [u32; 0], "the film's end waits");
    input(&mut engine, Input::Cancel);
    steps(&mut engine, 60);
    assert!(engine.yes_no.is_none());
    assert_eq!(engine.page, [7], "the script goes on");
}

/// [`exec`] as the first boot's prologue: `g_pro` is clear at message 7 and the script sets it before message 8.
fn prologue_exec() -> Exec {
    let mut script = Script::new();
    script.variable("g_pro", 3, G_PRO);
    script.page(7).set(G_PRO, 1).page(8).build()
}

/// Runs Title by the `T` key and by the menu's button: whether each asked, with No given back.
fn title_asks(engine: &mut Engine<'_>) -> [bool; 2] {
    let asked = |engine: &mut Engine<'_>, played: Vec<Audio>| {
        let asks = engine.yes_no.is_some();
        let refused = system(SystemSe::Error);
        assert_eq!(played, if asks { NONE } else { refused });
        if asks {
            steps(engine, 16);
            input(engine, Input::Cancel);
            steps(engine, 16);
        }
        assert!(engine.yes_no.is_none() && engine.menu.is_none());
        asks
    };
    let key = input(engine, Input::Shortcut(engine::menu::Command::Title));
    let by_key = asked(engine, key);
    input(engine, Input::Menu);
    steps(engine, 1);
    let click = Input::Tap {
        x: TITLE_X,
        y: 30.0,
    };
    assert_eq!(
        input(engine, click),
        system(SystemSe::Ok),
        "the button is live"
    );
    let closed = steps(engine, CLOSE_FRAMES);
    [by_key, asked(engine, closed)]
}

/// The PC's Title plays `error` until the script sets `g_pro` at the prologue's end (`0x61f430`; prologue-gates
/// `p-menu`, `f-title`). The flag is global, so a load neither locks Title again nor frees it.
#[test]
fn title_plays_error_until_the_script_sets_g_pro_and_a_load_changes_nothing() {
    let exec = prologue_exec();
    let mut engine = at_page_wait(&exec);
    let in_prologue = engine.save().unwrap();
    assert_eq!(title_asks(&mut engine), [false; 2]);
    input(&mut engine, Input::Confirm);
    steps(&mut engine, 3);
    assert_eq!(engine.page, [8]);
    let after = engine.save().unwrap();
    assert_eq!(title_asks(&mut engine), [true; 2]);

    engine.load(in_prologue, &mut Menu).unwrap();
    steps(&mut engine, 60);
    assert_eq!(engine.page, [7]);
    assert_eq!(title_asks(&mut engine), [true; 2], "the flag stays set");

    let mut first_boot = at_page_wait(&exec);
    first_boot.load(after, &mut Menu).unwrap();
    steps(&mut first_boot, 60);
    assert_eq!(first_boot.page, [8]);
    assert_eq!(title_asks(&mut first_boot), [false; 2], "it stays clear");
}

/// The Load screen's Save tab is dead until the script sets `g_pro`, though the menu's Save opens (`0x4f0010`).
#[test]
fn the_save_tab_is_dead_until_the_script_sets_g_pro() {
    use engine::menu::Command;
    let exec = prologue_exec();
    for (pages, live) in [(0, false), (1, true)] {
        for command in [Command::Save, Command::Load] {
            let mut engine = at_page_wait(&exec);
            for _ in 0..pages {
                input(&mut engine, Input::Confirm);
                steps(&mut engine, 3);
            }
            input(&mut engine, Input::Shortcut(command));
            let (file, _) = engine.file.as_ref().expect("the screen opens");
            assert_eq!(file.can_save, live, "{command:?} after {pages} pages");
        }
    }
}

/// The PC's `A` in a story film leaves auto off, and the page after the film waits for the reader (early-free `a1`).
#[test]
fn the_auto_key_over_a_film_leaves_auto_off() {
    let exec = film_exec();
    for pad in [engine::Pad::Pc, engine::Pad::Vita] {
        let mut engine = in_a_film(&exec, pad);
        assert_eq!(input(&mut engine, Input::Auto), NONE);
        steps(&mut engine, 120);
        assert_eq!(engine.page, [7]);
        assert!(!engine.auto.on);
        input(&mut engine, Input::Auto);
        assert!(engine.auto.on, "at the page it switches on");
    }
}

/// Message 7's page, the story film, then message 8's page and 9's.
fn page_film_page() -> Exec {
    Script::new().page(7).film("film").page(8).page(9).build()
}

/// At [`page_film_page`]'s first page, an earlier play having read up to message `mark`, with Config's skip as `mode`.
fn before_the_film<'a>(exec: &'a Exec, pad: engine::Pad, mark: u32, mode: &str) -> Engine<'a> {
    let mut store = saves::slot::Memory::default();
    let mut earlier = at_page_wait(exec);
    input(&mut earlier, Input::Confirm);
    if mark == 8 {
        steps(&mut earlier, 150);
        input(&mut earlier, Input::Confirm);
    }
    steps(&mut earlier, 3);
    assert_eq!(earlier.read_mark(), Some(mark));
    earlier.store_system(&mut store).unwrap();

    let mut engine = at_page_wait(exec);
    engine.load_system(&mut store).unwrap();
    assert_eq!(engine.read_mark(), Some(mark));
    engine.pad = pad;
    engine.set_config("SkipMode", mode.to_owned());
    engine
}

/// Steps until the story film plays: the message window the page showed fades out first.
fn until_the_film(engine: &mut Engine<'_>) {
    while !engine.runs_by_itself() {
        assert!(engine.frame < 60, "the film never starts");
        steps(engine, 1);
    }
}

/// The page after a story film decides for the PC's skip, not the page before it: read in an earlier play, or with
/// Config's skip set to all, the film ends at once and the skip goes on; unread, the film plays to its end and that page
/// waits (film-keys: `menu-read2`, `f8-read`, `ctrl-read`, `on-read`; `menu-all`, `f8-all`, `ctrl-all`, `on-all`;
/// `f8-41`, `on-41`). The skip then stops at the first page that may not be passed.
#[test]
fn skip_ends_a_film_only_when_the_page_after_it_may_be_passed() {
    let exec = page_film_page();
    for (mark, mode, passes, stops_at) in [
        (8, "readonly", true, Some(9)),
        (7, "all", true, None),
        (7, "readonly", false, Some(8)),
    ] {
        for start in ["running", "menu", "right", "ctrl"] {
            let pad = if start == "ctrl" {
                engine::Pad::Pc
            } else {
                engine::Pad::Vita
            };
            let mut engine = before_the_film(&exec, pad, mark, mode);
            if start == "running" {
                engine.skip.on = true;
                steps(&mut engine, 5);
            } else {
                input(&mut engine, Input::Confirm);
                until_the_film(&mut engine);
            }
            match start {
                "menu" => {
                    input(&mut engine, Input::Menu);
                    steps(&mut engine, 1);
                    input(&mut engine, Input::Tap { x: SKIP_X, y: 30.0 });
                    steps(&mut engine, CLOSE_FRAMES);
                }
                "right" => {
                    input(&mut engine, Input::Right);
                }
                "ctrl" => engine.skip.held = true,
                _ => {}
            }
            let case = format!("{start}, mark {mark}, {mode}");
            steps(&mut engine, 8);
            let films_on = engine.page.is_empty() && engine.end.is_none();
            assert_eq!(films_on, !passes, "{case}: the film plays");
            steps(&mut engine, 120);
            assert_eq!(engine.end.is_none(), stops_at.is_some(), "{case}");
            if let Some(unread) = stops_at {
                assert_eq!(engine.page, [unread], "{case}: the unread page waits");
                assert!(!engine.skip.on, "{case}");
            }
        }
    }
}

/// The PC's keys over a story film (film-last `film-a`, `film-l`): `S` and `F9` do nothing, `L` opens Load, and the
/// film's next page comes once Load closes. `C` opens Config and `T` asks as the menu's buttons do.
#[test]
fn the_shortcut_keys_over_a_film_do_what_the_menus_buttons_do() {
    use engine::menu::Command;
    let exec = film_exec();
    for command in [
        Command::Save,
        Command::QSave,
        Command::Title,
        Command::Load,
        Command::Config,
    ] {
        let mut engine = in_a_film(&exec, engine::Pad::Pc);
        assert_eq!(
            input(&mut engine, Input::Shortcut(command)),
            NONE,
            "{command:?}"
        );
        steps(&mut engine, 2);
        assert_eq!(engine.yes_no.is_some(), command == Command::Title);
        assert_eq!(engine.file.is_some(), command == Command::Load);
        assert_eq!(engine.config.is_some(), command == Command::Config);
        steps(&mut engine, 150);
        let waits = matches!(command, Command::Load | Command::Config | Command::Title);
        assert_eq!(engine.page.is_empty(), waits, "{command:?}");
    }
}

/// The jump to the next choice passes a film with an unread page after it, and stops on that page: the PC's skip check
/// `0x5096f0` holds while the jump runs. Read in the exe, not run.
#[test]
fn the_jump_to_the_next_choice_passes_a_film_before_an_unread_page() {
    let exec = page_film_page();
    let mut store = saves::slot::Memory::default();
    before_the_film(&exec, engine::Pad::Pc, 7, "auto")
        .store_system(&mut store)
        .unwrap();
    let mut engine = Engine::new(&exec, Vec::new(), TextureId(0)).unwrap();
    engine.run.mode = Mode::Play;
    engine.load_system(&mut store).unwrap();
    engine.set_config("SkipMode", "auto".to_owned());
    steps(&mut engine, 30);
    assert!(engine.yes_no.is_some(), "read text asks for the jump");
    input(&mut engine, Input::Confirm);
    steps(&mut engine, 60);
    assert_eq!(engine.page, [8], "the film passed");
    assert!(!engine.skip.on, "the unread page ends the jump");
    assert!(engine.end.is_none());
}

/// Under auto the PC's `A` leaves it with `check`, at a page and over a story film, and the page after the film waits for
/// the reader (film-keys `auto-page`, `auto`).
#[test]
fn the_auto_key_under_auto_leaves_it_with_check_at_a_page_and_over_a_film() {
    let film = film_exec();
    for pad in [engine::Pad::Pc, engine::Pad::Vita] {
        let mut engine = in_a_film(&film, pad);
        engine.auto.on = true;
        assert_eq!(input(&mut engine, Input::Auto), system(SystemSe::Check));
        assert!(!engine.auto.on);
        steps(&mut engine, 120 + 3 * AUTO_FRAMES);
        assert_eq!(engine.page, [7], "the film played on");
        assert!(engine.end.is_none(), "its next page waits");
    }
    let pages = exec();
    let mut engine = auto_on(&pages);
    steps(&mut engine, 3);
    assert_eq!(input(&mut engine, Input::Auto), system(SystemSe::Check));
    assert!(!engine.auto.on);
}

/// A right click opens no menu over a film on the PC, and over a hidden one it ends the hide with `check` as Escape
/// does (film-menu `o1`, `o4`).
#[test]
fn a_right_click_opens_no_menu_over_a_film_and_ends_a_hide() {
    let exec = film_exec();
    let mut engine = in_a_film(&exec, engine::Pad::Pc);
    assert_eq!(input(&mut engine, Input::Menu), NONE);
    assert!(engine.menu.is_none());
    for press in [Input::Menu, Input::Cancel] {
        input(&mut engine, Input::Hide);
        assert_eq!(input(&mut engine, press), system(SystemSe::Check));
        assert!(engine.menu.is_none(), "{press:?} only ends the hide");
    }
    input(&mut engine, Input::Cancel);
    assert!(engine.menu.is_some());
}

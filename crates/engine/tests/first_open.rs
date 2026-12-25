//! A screen's first opening parses nothing on the frame thread when the platform loads off it.

use std::cell::Cell;
use std::collections::BTreeMap;

use engine::config_screen::{ConfigScreen, Page};
use engine::dialog::{Dialog, Edit, Parsed};
use engine::{MaskError, Pictures, extra_screen, file_screen, frame_time};
use scene::Layer;

const SVG: &str = "<svg width='640px' height='360px'>
    <image id='a_n' x='0' y='0' width='8' height='8' xlink:href='./a_n.png'/>
    <g id='a_normal'><use xlink:href='#a_n'/></g>
    <rect id='hit' x='0' y='0' width='8' height='8' fill='none'/>
    <ui:button tabstop='true' id='back_btn' x='0' y='0' width='8' height='8' off='#a_normal'/>
    </svg>";

/// A platform with a loader's worker: a screen asked for comes parsed on the next ask. It counts the texts the frame
/// thread took to parse itself.
#[derive(Default)]
struct Worker {
    parsed: BTreeMap<String, Option<&'static Parsed>>,
    texts: Cell<u32>,
}

impl Pictures for Worker {
    fn picture(&mut self, name: &str) -> Result<Option<Layer>, String> {
        Err(format!("no picture {name}"))
    }

    fn mask(&mut self, name: &str) -> Result<Option<scene::Mask>, MaskError> {
        Err(MaskError::Failed(format!("no mask {name}")))
    }

    fn screen(&mut self, _: &str) -> Result<Option<String>, String> {
        self.texts.set(self.texts.get() + 1);
        Ok(Some(SVG.to_owned()))
    }

    fn dialog(&mut self, path: &str, edit: Edit) -> Result<Option<&'static Parsed>, String> {
        let key = format!("{edit:?}:{path}");
        if let Some(parsed) = self.parsed.get_mut(&key) {
            if parsed.is_none() {
                let path = path.to_owned();
                let read =
                    std::thread::spawn(move || Parsed::read(&path, &edit.apply(SVG.to_owned())));
                *parsed = Some(read.join().map_err(|_| "the worker stopped")??);
            }
            return Ok(*parsed);
        }
        self.parsed.insert(key, None);
        Ok(None)
    }

    fn screen_picture(&mut self, _: &str) -> Result<Option<Layer>, String> {
        Ok(None)
    }
}

/// Every screen the menu and the title open draws from what the worker parsed.
#[test]
fn a_first_opening_parses_nothing_on_the_frame_thread() {
    let mut worker = Worker::default();
    let mut missing = Vec::new();
    let system = saves::system::System::default();
    let gallery = engine::extra::Gallery::default();
    let mut file = file_screen::FileScreen::new(file_screen::Mode::Load, 0);
    let mut menu = engine::menu::Menu::default();
    let mut extras =
        [true, false].map(|adult| extra_screen::ExtraScreen::new(0, &gallery, &system, adult));
    let mut configs = [Page::Game, Page::Text, Page::Sound, Page::Voice].map(ConfigScreen::new);
    for frame in 0..4 {
        let time = frame_time(frame);
        file.draw(frame, time, &mut worker, &mut missing);
        menu.draw(frame, time, &mut worker, &mut missing);
        for extra in &mut extras {
            extra.draw(frame, time, &mut worker, &mut missing);
        }
        for config in &mut configs {
            let _ = config.load(&mut worker);
        }
    }
    for path in [
        engine::backlog_screen::SVG,
        engine::choice_screen::SVG,
        engine::yes_no::SVG,
        engine::yes_no::NOTICE_SVG,
        engine::yes_no::COMMENT_SVG,
        engine::extra_music::SVG,
    ] {
        assert!(
            matches!(Dialog::load(&mut worker, path), Ok(None)),
            "{path}"
        );
        assert!(
            matches!(Dialog::load(&mut worker, path), Ok(Some(_))),
            "{path}"
        );
    }
    assert_eq!(missing, [], "a screen failed to load");
    assert_eq!(worker.texts.get(), 0, "screens parsed on the frame thread");
    assert_eq!(worker.parsed.len(), 16, "screens asked for");
    assert!(worker.parsed.values().all(Option::is_some));
}

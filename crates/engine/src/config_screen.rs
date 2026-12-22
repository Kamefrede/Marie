//! Config, `config/config.svg`: a frame of four tabs and a close button over one page SVG at a time (research/screens.md,
//! "Config's items, keys and defaults" and "Config's handler").
//!
//! An option applies on its click and lands in the system file by the PC's key name. A tab click on another page
//! crossfades the two over 300 ms. Sliders (`ui:scrollbar`) are not read yet.

use saves::system::System;
use scene::Micros;

use crate::dialog::{Buttons, Dialog};
use crate::{Input, Pictures, SystemSe, config};

pub const SVG: &str = "screen/config/config.svg";
/// A tab switch's `<effect class='overlap' time='0.3'>` (`0x57d2d0`).
pub const CROSSFADE: Micros = 300_000;
/// The frame and its pages sit at the page's origin.
const ORIGIN: [f32; 2] = [0.0, 0.0];
const CLOSE: &str = "close_btn";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Page {
    Game,
    Text,
    Sound,
    Voice,
}

impl Page {
    const ALL: [(Self, &'static str); 4] = [
        (Self::Game, "game"),
        (Self::Text, "text"),
        (Self::Sound, "sound"),
        (Self::Voice, "voice"),
    ];

    fn name(self) -> &'static str {
        Self::ALL
            .iter()
            .find(|(page, _)| *page == self)
            .map_or("", |(_, name)| name)
    }

    /// The page tab `id` (`tab_<page>_opt`) shows.
    fn of_tab(id: &str) -> Option<Self> {
        let name = id.strip_prefix("tab_")?.strip_suffix("_opt")?;
        Self::ALL
            .iter()
            .find(|(_, each)| *each == name)
            .map(|(page, _)| *page)
    }

    #[must_use]
    pub fn svg(self) -> String {
        format!("screen/config/{}.svg", self.name())
    }
}

/// Option `id` (`<item>_<value>_opt`) as the Config item it sets and the value it stores. The game and voice pages'
/// items are not mapped yet.
fn option(id: &str) -> Option<(&'static str, &'static str)> {
    let item = id.strip_suffix("_opt")?;
    Some(match item {
        "openface_yes" => ("OpenFace", "TRUE"),
        "openface_no" => ("OpenFace", "FALSE"),
        "autovoice_yes" => ("IsAutoMSG", "TRUE"),
        "autovoice_no" => ("IsAutoMSG", "FALSE"),
        "skip_readonly" => ("SkipMode", "readonly"),
        "skip_all" => ("SkipMode", "all"),
        "skip_auto" => ("SkipMode", "auto"),
        "skspeed_normal" => ("SkipSpeedHigh", "FALSE"),
        "skspeed_high" => ("SkipSpeedHigh", "TRUE"),
        "readcolor_yes" => ("EnableReadColor", "TRUE"),
        "readcolor_no" => ("EnableReadColor", "FALSE"),
        "fadebgm_yes" => ("FadeBGM", "TRUE"),
        "fadebgm_no" => ("FadeBGM", "FALSE"),
        _ => return None,
    })
}

/// What an input asks of the screen's caller.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Command {
    /// Config item `key` takes `value` now.
    Set {
        key: &'static str,
        value: &'static str,
    },
    Close,
}

pub struct ConfigScreen {
    pub page: Page,
    /// The page shown before the last tab switch and when the switch started: the two crossfade from there.
    pub switched: Option<(Page, Micros)>,
    frame: Option<Dialog>,
    /// Each page as it loads, kept while the screen is open.
    pages: Vec<(Page, Dialog)>,
    /// The focus and the pointer, by button id over the frame and the page on show.
    buttons: Buttons<&'static str>,
}

impl ConfigScreen {
    #[must_use]
    pub fn new(page: Page) -> Self {
        Self {
            page,
            switched: None,
            frame: None,
            pages: Vec::new(),
            buttons: Buttons::new([], None, 0),
        }
    }

    /// Reads the frame and the page on show; true once both are read, false while either is still loading.
    ///
    /// # Errors
    /// A file failed to load or to parse.
    pub fn load(&mut self, pictures: &mut impl Pictures) -> Result<bool, String> {
        if self.frame.is_none() {
            let Some(frame) = Dialog::load(pictures, SVG)? else {
                return Ok(false);
            };
            self.frame = Some(frame);
        }
        if self.dialog(self.page).is_some() {
            return Ok(true);
        }
        let Some(page) = Dialog::load(pictures, &self.page.svg())? else {
            return Ok(false);
        };
        self.pages.push((self.page, page));
        Ok(true)
    }

    fn dialog(&self, page: Page) -> Option<&Dialog> {
        self.pages
            .iter()
            .find(|(each, _)| *each == page)
            .map(|(_, dialog)| dialog)
    }

    /// The alphas of the page on show and of the page it replaces at `time`: linear over [`CROSSFADE`].
    #[must_use]
    pub fn crossfade(&self, time: Micros) -> (f32, Option<(Page, f32)>) {
        let Some((old, at)) = self.switched else {
            return (1.0, None);
        };
        let elapsed = time.saturating_sub(at).min(CROSSFADE);
        #[expect(
            clippy::cast_precision_loss,
            reason = "a fraction of 300 ms in us, far below 2^24"
        )]
        let alpha = elapsed as f32 / CROSSFADE as f32;
        if alpha >= 1.0 {
            return (1.0, None);
        }
        (alpha, Some((old, 1.0 - alpha)))
    }

    /// Whether option `id` is on: a tab when its page is on show, an item's option when it is the value the item holds in
    /// `system`. Its `on` states show.
    #[must_use]
    pub fn checked(&self, system: &System, id: &str) -> bool {
        if let Some(page) = Page::of_tab(id) {
            return page == self.page;
        }
        option(id).is_some_and(|(key, value)| config::get(system, key) == value)
    }

    /// The ids under display point `x`, `y`: the frame's buttons, then the page's.
    fn hit(&self, x: f32, y: f32) -> Option<String> {
        let frame = self.frame.as_ref()?;
        let page = self.dialog(self.page);
        frame
            .hits(ORIGIN, x, y)
            .chain(page.into_iter().flat_map(|page| page.hits(ORIGIN, x, y)))
            .next()
            .map(str::to_owned)
    }

    /// Takes one input at `time`: the sound it plays and what it asks of the caller.
    pub fn input(&mut self, time: Micros, input: Input) -> (Option<SystemSe>, Option<Command>) {
        let id = match input {
            Input::Tap { x, y } => self.hit(x, y),
            Input::Confirm => self.buttons.focus().map(str::to_owned),
            Input::Cancel => return (Some(SystemSe::Cancel), Some(Command::Close)),
            _ => None,
        };
        let Some(id) = id else {
            return (None, None);
        };
        self.press(time, &id)
    }

    fn press(&mut self, time: Micros, id: &str) -> (Option<SystemSe>, Option<Command>) {
        if id == CLOSE {
            return (Some(SystemSe::Ok), Some(Command::Close));
        }
        if let Some(page) = Page::of_tab(id) {
            if page == self.page {
                return (None, None);
            }
            self.switched = Some((self.page, time));
            self.page = page;
            // The PC plays sound 5 only when the switch fails (`0x57f34b`-`0x57f3a4`): a switch is silent.
            return (None, None);
        }
        let Some((key, value)) = option(id) else {
            return (None, None);
        };
        // The handler's system sound 6 (`0x6262a0(6)`): `check` is assumed to be it.
        (Some(SystemSe::Check), Some(Command::Set { key, value }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A frame with its close button and two tabs, and a text page with one option pair, under the root's scale.
    struct Svg;

    impl Pictures for Svg {
        fn picture(&mut self, name: &str) -> Result<Option<scene::Layer>, String> {
            Err(format!("no picture {name}"))
        }

        fn mask(&mut self, name: &str) -> Result<Option<scene::Mask>, crate::MaskError> {
            Err(crate::MaskError::Failed(format!("no mask {name}")))
        }

        fn screen(&mut self, path: &str) -> Result<Option<String>, String> {
            let body = match path {
                SVG => {
                    "<ui:button id='tab_game_opt' tabstop='true' x='51' y='0' width='286' height='68' off='#a'/>
                    <ui:button id='tab_text_opt' tabstop='true' x='348' y='0' width='286' height='68' off='#a'/>
                    <ui:button id='close_btn' x='944' y='673' width='284' height='47' off='#a'/>"
                }
                "screen/config/text.svg" | "screen/config/game.svg" => {
                    "<ui:button id='skspeed_normal_opt' tabstop='true' x='696' y='461' width='238' height='55' off='#a'/>
                    <ui:button id='skspeed_high_opt' tabstop='true' x='947' y='461' width='238' height='55' off='#a'/>"
                }
                _ => return Err(format!("no screen {path}")),
            };
            Ok(Some(format!(
                "<svg width='640px' height='360px'><g transform='scale(0.8)'>{body}</g></svg>"
            )))
        }
    }

    /// The display point at the centre of a box at 1280x720 point `x`, `y`, `width` by `height`.
    fn centre(x: f32, y: f32, width: f32, height: f32) -> Input {
        let [x, y] = crate::dialog::to_display([(x + width / 2.0) * 0.8, (y + height / 2.0) * 0.8]);
        Input::Tap { x, y }
    }

    /// An option click sets its item at once with `check`; the item reads back on; close and Escape close.
    #[test]
    fn an_option_applies_on_its_click_and_close_closes() {
        let mut screen = ConfigScreen::new(Page::Text);
        assert!(screen.load(&mut Svg).unwrap());
        let mut system = System::default();
        assert!(screen.checked(&system, "skspeed_normal_opt"));

        let (sound, command) = screen.input(1, centre(947.0, 461.0, 238.0, 55.0));
        assert_eq!(sound, Some(SystemSe::Check));
        let Some(Command::Set { key, value }) = command else {
            panic!("the click sets an item: {command:?}");
        };
        config::set(&mut system, key, value.to_owned());
        assert!(screen.checked(&system, "skspeed_high_opt"));
        assert!(!screen.checked(&system, "skspeed_normal_opt"));

        let close = screen.input(2, centre(944.0, 673.0, 284.0, 47.0));
        assert_eq!(close, (Some(SystemSe::Ok), Some(Command::Close)));
        let escape = screen.input(3, Input::Cancel);
        assert_eq!(escape, (Some(SystemSe::Cancel), Some(Command::Close)));
    }

    /// A tab on another page switches to it and the two pages crossfade linearly over 300 ms; the tab on show does
    /// nothing.
    #[test]
    fn a_tab_switches_the_page_with_a_300_ms_crossfade() {
        let mut screen = ConfigScreen::new(Page::Text);
        assert!(screen.load(&mut Svg).unwrap());
        assert_eq!(
            screen.input(1, centre(348.0, 0.0, 286.0, 68.0)),
            (None, None)
        );
        assert_eq!(screen.switched, None);

        screen.input(1_000, centre(51.0, 0.0, 286.0, 68.0));
        assert_eq!(screen.page, Page::Game);
        assert!(screen.checked(&System::default(), "tab_game_opt"));
        assert_eq!(screen.crossfade(1_000), (0.0, Some((Page::Text, 1.0))));
        assert_eq!(
            screen.crossfade(1_000 + CROSSFADE / 2),
            (0.5, Some((Page::Text, 0.5)))
        );
        assert_eq!(screen.crossfade(1_000 + CROSSFADE), (1.0, None));
        assert!(screen.load(&mut Svg).unwrap(), "the new page loads");
    }
}

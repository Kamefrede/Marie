//! Extra, `extra/extra.svg`: four tabs and a close button over the title (research/screens.md, "Extra on the PC, read
//! from a run's draw list").
//!
//! The title stays drawn under it, then a black quad, then the frame. A tab's change fades the page over 0.3 s,
//! silent; close, Escape and Circle leave with `cancel`.

use gfx::Blend;
use scene::screen::Paint;
use scene::{Content, Layer, Micros, Tween};

use crate::dialog::{Buttons, Dialog};
use crate::title_screen::layer;
use crate::{Input, Pictures, SystemSe};

pub const SVG: &str = "screen/extra/extra.svg";
/// The open and the close: `mask_tick time 0.5` (extra-3, 26.03 s and 69.24 s).
pub const MASK_MS: u32 = 500;
/// A tab's change: the exe's `<effect class='overlap' time='0.3'>` (`0x722f58`, pushed at `0x57b149`), which has no mask.
pub const TAB_FADE_MS: u32 = 300;
/// The title's track fades out over this as Extra opens (`ds_stop` 0.3 s after `sound stop`, extra-3).
pub const MUSIC_OUT_S: f32 = 0.3;
const ORIGIN: [f32; 2] = [0.0, 0.0];
const CLOSE: &str = "close_btn";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tab {
    Cg,
    Movie,
    Scene,
    Music,
}

impl Tab {
    const ALL: [(Self, &'static str); 4] = [
        (Self::Cg, "tab_cg_opt"),
        (Self::Movie, "tab_movie_opt"),
        (Self::Scene, "tab_scene_opt"),
        (Self::Music, "tab_music_opt"),
    ];

    fn of(id: &str) -> Option<Self> {
        Self::ALL
            .iter()
            .find(|(_, each)| *each == id)
            .map(|(tab, _)| *tab)
    }

    /// The tab L (`up` false) or R turns to, wrapping as the tabs sit.
    fn turned(self, up: bool) -> Self {
        let at = Self::ALL
            .iter()
            .position(|(tab, _)| *tab == self)
            .unwrap_or(0);
        let count = Self::ALL.len();
        Self::ALL[if up { at + 1 } else { at + count - 1 } % count].0
    }
}

/// What an input asks of the screen's caller.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Command {
    /// Another tab shows: the caller fades it in over [`TAB_FADE_MS`].
    Switched,
    Close,
}

pub struct ExtraScreen {
    pub tab: Tab,
    frame: Option<Dialog>,
    ids: Vec<String>,
    /// The focus and the pointer, by place in `ids`.
    buttons: Buttons<usize>,
    /// The layers last drawn, so their pictures stay resident while the screen is open.
    drawn: Vec<Layer>,
    reported: Vec<String>,
}

impl Default for ExtraScreen {
    fn default() -> Self {
        Self::new()
    }
}

impl ExtraScreen {
    /// The CG tab shows first (extra-3).
    #[must_use]
    pub fn new() -> Self {
        Self {
            tab: Tab::Cg,
            frame: None,
            ids: Vec::new(),
            buttons: Buttons::new([], None, 0),
            drawn: Vec::new(),
            reported: Vec::new(),
        }
    }

    fn load(&mut self, pictures: &mut impl Pictures) -> Result<bool, String> {
        if self.frame.is_some() {
            return Ok(true);
        }
        let Some(frame) = Dialog::load(pictures, SVG)? else {
            return Ok(false);
        };
        self.ids = frame.button_ids().map(str::to_owned).collect();
        self.buttons.resize(0..self.ids.len(), 0);
        self.frame = Some(frame);
        Ok(true)
    }

    fn key(&self, id: &str) -> Option<usize> {
        self.ids.iter().position(|each| each == id)
    }

    fn hit(&self, x: f32, y: f32) -> Option<String> {
        self.frame
            .as_ref()?
            .hits(ORIGIN, x, y)
            .next()
            .map(str::to_owned)
    }

    /// The pad's stops in file order: the tabs, then close.
    fn stops(&self) -> Vec<usize> {
        Tab::ALL
            .iter()
            .map(|(_, id)| *id)
            .chain([CLOSE])
            .filter_map(|id| self.key(id))
            .collect()
    }

    /// Takes one input at `time`: the sound it plays and what it asks of the caller.
    pub fn input(&mut self, time: Micros, input: Input) -> (Option<SystemSe>, Option<Command>) {
        let id = match input {
            Input::Hover { x, y } => {
                let over = self.hit(x, y).and_then(|id| self.key(&id));
                // `mouseover.ogg` on the hover (extra-3).
                let enters = self.buttons.hover(time, over);
                return (enters.then_some(SystemSe::Mouseover), None);
            }
            Input::Back | Input::Forward | Input::Left | Input::Right => {
                let stops = self.stops();
                let moved = self.buttons.step(time, &stops, input.forward());
                return (moved.then_some(SystemSe::Focus), None);
            }
            Input::PagePrev | Input::PageNext => Tab::ALL
                .iter()
                .find(|(tab, _)| *tab == self.tab.turned(input == Input::PageNext))
                .map(|(_, id)| (*id).to_owned()),
            Input::Tap { x, y } => self.hit(x, y),
            Input::Confirm => self
                .buttons
                .focus()
                .and_then(|key| self.ids.get(key).cloned()),
            Input::Cancel => return (Some(SystemSe::Cancel), Some(Command::Close)),
            Input::Skip | Input::Press { .. } | Input::Menu => None,
        };
        let Some(id) = id else {
            return (None, None);
        };
        self.press(&id)
    }

    fn press(&mut self, id: &str) -> (Option<SystemSe>, Option<Command>) {
        if id == CLOSE {
            return (Some(SystemSe::Cancel), Some(Command::Close));
        }
        let Some(tab) = Tab::of(id).filter(|tab| *tab != self.tab) else {
            return (None, None);
        };
        self.tab = tab;
        // No sound on a tab's click (extra-3).
        (None, Some(Command::Switched))
    }

    /// Button `id`'s state at `time`: a tab is `on` while its page shows.
    fn state(&self, id: &str, time: Micros) -> (&'static str, f32) {
        let current = Tab::of(id).is_some_and(|tab| tab == self.tab);
        let Some(key) = self.key(id) else {
            return (if current { "on" } else { "off" }, 0.0);
        };
        let (name, since) = self.buttons.state(key, time, true);
        let name = match (current, name) {
            (false, name) => name,
            (true, "off_focus") => "on_focus",
            (true, "off_over") => "on_over",
            (true, "off_focusover") => "on_focusover",
            (true, _) => "on",
        };
        #[expect(
            clippy::cast_precision_loss,
            reason = "an animate's seconds, far below 2^24 us"
        )]
        let seconds = since as f32 / 1_000_000.0;
        (name, seconds)
    }

    /// The layers last drawn: [`crate::Engine::textures`] keeps their pictures resident.
    #[must_use]
    pub fn drawn(&self) -> &[Layer] {
        &self.drawn
    }

    /// Loads what `time` shows and returns the black quad and the frame over the title. A frame whose pictures are
    /// still loading is never half shown. Failures join `missing` once.
    pub fn draw(
        &mut self,
        frame: u64,
        time: Micros,
        pictures: &mut impl Pictures,
        missing: &mut Vec<(u64, String)>,
    ) -> Vec<Layer> {
        let mut failed = Vec::new();
        let mut layers = vec![black()];
        let mut loading = false;
        match self.load(pictures) {
            Ok(true) => {}
            Ok(false) => loading = true,
            Err(error) => failed.push(error),
        }
        if let Some(dialog) = &self.frame {
            for placed in dialog.resolve(|id| self.state(id, time)) {
                let Paint::Picture(href) = placed.paint else {
                    continue;
                };
                match pictures.screen_picture(&dialog.picture(href)) {
                    Ok(Some(picture)) => layers.push(layer(
                        &placed,
                        placed.rect,
                        Tween::constant(placed.opacity),
                        picture,
                    )),
                    Ok(None) => loading = true,
                    Err(error) => failed.push(error),
                }
            }
        }
        for error in failed {
            if !self.reported.contains(&error) {
                missing.push((frame, format!("extra screen: {error}")));
                self.reported.push(error);
            }
        }
        if loading {
            return self.drawn.clone();
        }
        self.drawn.clone_from(&layers);
        layers
    }
}

/// The PC's dark quad between the title and the frame (extra-3, draw 10): over the whole display.
const fn black() -> Layer {
    Layer {
        content: Content::Fill {
            colour: [0, 0, 0, 255],
            rect: [0.0, 0.0, 960.0, 544.0],
        },
        scale: [1.0, 1.0],
        turn: 0.0,
        offset: [0.0, 0.0],
        opacity: Tween::constant(1.0),
        blend: Blend::Alpha,
        filter: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The frame with two tabs and close, each tab's `on` look its own picture.
    struct Svg;

    impl Pictures for Svg {
        fn picture(&mut self, name: &str) -> Result<Option<scene::Layer>, String> {
            Err(format!("no picture {name}"))
        }

        fn mask(&mut self, name: &str) -> Result<Option<scene::Mask>, crate::MaskError> {
            Err(crate::MaskError::Failed(format!("no mask {name}")))
        }

        fn screen(&mut self, path: &str) -> Result<Option<String>, String> {
            if path != SVG {
                return Err(format!("no screen {path}"));
            }
            Ok(Some(
                "<svg width='640px' height='360px'><g transform='scale(0.5)'>
                <image x='0' y='0' width='1280' height='720' xlink:href='./frame.png'/>
                <ui:button id='close_btn' tabstop='true' x='941' y='672' width='290' height='48' off='#n'/>
                <ui:button id='tab_cg_opt' tabstop='true' x='49' y='0' width='288' height='73' off='#n' on='#c'/>
                <ui:button id='tab_movie_opt' tabstop='true' x='347' y='0' width='288' height='73' off='#n' on='#c'/>
                <g id='n'><image x='0' y='0' width='10' height='10' xlink:href='./n.png'/></g>
                <g id='c'><image x='0' y='0' width='10' height='10' xlink:href='./c.png'/></g>
                </g></svg>"
                    .to_owned(),
            ))
        }

        fn screen_picture(&mut self, path: &str) -> Result<Option<scene::Layer>, String> {
            let shade = match path {
                "screen/extra/frame.dzi" => 1,
                "screen/extra/c.dzi" => 2,
                _ => 3,
            };
            let mut layer = black();
            layer.content = Content::Fill {
                colour: [shade, 0, 0, 255],
                rect: [0.0; 4],
            };
            Ok(Some(layer))
        }
    }

    fn shades(layers: &[Layer]) -> Vec<u8> {
        layers
            .iter()
            .filter_map(|layer| match layer.content {
                Content::Fill { colour, .. } => Some(colour[0]),
                _ => None,
            })
            .collect()
    }

    /// The black quad, the frame, close, then the tabs with the CG tab current; R turns to the movie tab, silent,
    /// and Escape closes with `cancel`.
    #[test]
    fn the_tabs_turn_silently_and_cancel_closes() {
        let mut screen = ExtraScreen::new();
        let mut missing = Vec::new();
        let layers = screen.draw(0, 0, &mut Svg, &mut missing);
        assert_eq!(shades(&layers), [0, 1, 3, 2, 3]);
        assert!(missing.is_empty(), "{missing:?}");

        assert_eq!(
            screen.input(0, Input::PageNext),
            (None, Some(Command::Switched))
        );
        assert_eq!(screen.tab, Tab::Movie);
        let layers = screen.draw(1, 0, &mut Svg, &mut missing);
        assert_eq!(shades(&layers), [0, 1, 3, 3, 2]);

        assert_eq!(
            screen.input(0, Input::Cancel),
            (Some(SystemSe::Cancel), Some(Command::Close))
        );
    }
}

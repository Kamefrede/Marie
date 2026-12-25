//! The title dialog. A script with the side stories takes Story, Extra and End from `data3`'s title, which has room
//! for seven buttons.

use gfx::Blend;
use scene::screen::{Paint, Placed};
use scene::{Ease, Layer, Micros, Tween};
use title::{BUTTONS, Button, Edition, Unlocked};

use crate::Pictures;
use crate::dialog::{Buttons, Dialog, SCALE, TOP};

const SVG: &str = "screen/title/title.svg";
/// `data4`'s title hides this one on the PC.
const AMANTES_SVG: &str = "screen/title.aa/title.svg";
const fn svg(edition: Edition) -> &'static str {
    match edition {
        Edition::Fabula => SVG,
        Edition::Amantes => AMANTES_SVG,
    }
}

const ORIGIN: [f32; 2] = [0.0, 0.0];

/// The PC presents at each vblank of a 60 Hz display, and nothing else paces a step.
const PC_STEPS_PER_S: u64 = 60;

#[must_use]
pub const fn pc_step(origin: Micros, steps: u64) -> Micros {
    origin + steps * 1_000_000 / PC_STEPS_PER_S
}

/// Rounded up to the first step at or after `ms`.
#[must_use]
pub const fn pc_steps(ms: u32) -> u64 {
    (ms as u64 * PC_STEPS_PER_S).div_ceil(1000)
}

pub struct Logo {
    start: Micros,
    /// One PC step after the opening sweep's last.
    show_step: u64,
    end_step: u64,
    pub end: Micros,
    opened: bool,
    called: bool,
    /// False when the title follows.
    pub scenario: bool,
    edition: Edition,
    dialog: Option<Dialog>,
    reported: Vec<String>,
    pub layers: Vec<Layer>,
}

impl Logo {
    #[must_use]
    pub const fn new(start: Micros, scenario: bool, logo: bool, edition: Edition) -> Self {
        let show_step = pc_steps(title::OPEN_MS) + 1;
        let end_step = if logo {
            show_step + pc_steps(title::LOGO_END_MS)
        } else {
            show_step
        };
        Self {
            start,
            show_step,
            end_step,
            end: pc_step(start, end_step),
            scenario,
            edition,
            opened: false,
            called: false,
            dialog: None,
            reported: Vec::new(),
            layers: Vec::new(),
        }
    }

    /// A return from a scenario shows no logo.
    #[must_use]
    pub const fn shows_logo(&self) -> bool {
        self.end_step > self.show_step
    }

    pub const fn opens(&mut self) -> bool {
        !std::mem::replace(&mut self.opened, true)
    }

    #[must_use]
    pub const fn close(&self) -> Micros {
        pc_step(self.start, self.end_step + 1)
    }

    pub const fn calls_show_logo(&mut self, time: Micros) -> Option<Micros> {
        let step = pc_step(self.start, self.show_step);
        let due = time >= step;
        let starts = due && !self.called && self.shows_logo();
        self.called |= due;
        if starts { Some(step) } else { None }
    }

    pub fn draw(
        &mut self,
        frame: u64,
        time: Micros,
        pictures: &mut impl Pictures,
        missing: &mut Vec<(u64, String)>,
    ) -> &[Layer] {
        let logo = logo_tween(pc_step(self.start, self.show_step), time);
        self.layers.clear();
        let mut report = |reported: &mut Vec<String>, error: String| {
            if !reported.contains(&error) {
                missing.push((frame, format!("title logo: {error}")));
                reported.push(error);
            }
        };
        load(&mut self.dialog, svg(self.edition), pictures, |error| {
            report(&mut self.reported, error);
        });
        let Some(dialog) = &self.dialog else {
            return &self.layers;
        };
        for placed in dialog.resolve(|_| ("off", 0.0)) {
            let Paint::Picture(href) = placed.paint else {
                continue;
            };
            let opacity = if href == title::LOGO && self.shows_logo() {
                logo
            } else {
                Tween::constant(title::HIDDEN)
            };
            let picture = match pictures.screen_picture(&dialog.picture(href)) {
                Ok(Some(picture)) => picture,
                Ok(None) => continue,
                Err(error) => {
                    report(&mut self.reported, error);
                    continue;
                }
            };
            self.layers
                .push(layer(&placed, placed.rect, opacity, picture));
        }
        &self.layers
    }
}

fn load(
    dialog: &mut Option<Dialog>,
    path: &str,
    pictures: &mut impl Pictures,
    report: impl FnOnce(String),
) {
    if dialog.is_some() {
        return;
    }
    match Dialog::load(pictures, path) {
        Ok(loaded) => *dialog = loaded,
        Err(error) => report(error),
    }
}

pub(crate) fn layer(
    placed: &Placed<'_>,
    [left, top, right, _]: [f32; 4],
    opacity: Tween,
    picture: Layer,
) -> Layer {
    Layer {
        scale: picture.scale.map(|scale| (right - left) * SCALE * scale),
        turn: 0.0,
        offset: [left * SCALE, top.mul_add(SCALE, TOP)],
        opacity,
        blend: if placed.add {
            Blend::Screen
        } else {
            Blend::Alpha
        },
        content: picture.content,
        filter: None,
        standard: None,
    }
}

const fn ms(ms: u32) -> Micros {
    ms as Micros * 1000
}

/// A tween, so a draw between frames gets its own alpha.
const fn logo_tween(show_logo: Micros, time: Micros) -> Tween {
    let fade_in = Tween {
        start: show_logo + ms(title::LOGO_IN_MS),
        duration: ms(title::LOGO_FADE_MS),
        from: title::HIDDEN,
        to: 1.0,
        ease: Ease::OutExpo,
    };
    if time < fade_in.start + fade_in.duration {
        return fade_in;
    }
    Tween {
        start: show_logo + ms(title::LOGO_OUT_MS),
        from: 1.0,
        to: 0.0,
        ..fade_in
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sweep {
    /// Starts once its mask has loaded: at `at`, or on the frame that finds it due. With no mask it is a linear
    /// crossfade.
    Due {
        mask: Option<&'static str>,
        ms: u32,
        at: Option<Micros>,
    },
    /// The script and the input wait until `end`, one PC step after the sweep's last draw.
    Running { end: Micros },
}

impl Sweep {
    pub const OPEN: Self = Self::Due {
        mask: Some(title::OPEN_MASK),
        ms: title::OPEN_MS,
        at: None,
    };
    pub const CLOSE: Self = Self::Due {
        mask: Some(title::CLOSE_MASK),
        ms: title::CLOSE_MS,
        at: None,
    };

    #[must_use]
    pub const fn close_at(at: Micros) -> Self {
        Self::Due {
            mask: Some(title::CLOSE_MASK),
            ms: title::CLOSE_MS,
            at: Some(at),
        }
    }
}

pub struct TitleScreen {
    /// Parsed once: a parse costs several times a frame's resolve.
    dialog: Option<Dialog>,
    /// `data3`'s title, whose Story, Extra and End show in place of `data4`'s Extra and End.
    amantes: Option<Dialog>,
    start: Micros,
    buttons: Buttons<Button>,
    resident: Vec<(String, Layer)>,
    reported: Vec<String>,
    pub layers: Vec<Layer>,
    unlocked: Unlocked,
    /// 0 after `showLogo`, [`title::HIDDEN`] on a return from a scenario.
    brand_logo: f32,
    first_focus: bool,
}

impl TitleScreen {
    #[must_use]
    pub fn tap_targets(&self) -> Vec<(String, [f32; 4])> {
        self.dialogs()
            .flat_map(|(dialog, amantes)| {
                dialog
                    .boxes(ORIGIN)
                    .filter(move |(id, _)| self.takes(amantes, Some(id)))
            })
            .map(|(id, rect)| (id.to_owned(), rect))
            .collect()
    }

    #[must_use]
    pub fn new(start: Micros, unlocked: Unlocked, logo: bool) -> Self {
        Self {
            unlocked,
            brand_logo: if logo { 0.0 } else { title::HIDDEN },
            dialog: None,
            amantes: None,
            start,
            buttons: Buttons::new(
                BUTTONS,
                Some(title::FOCUSED),
                start + ms(unlocked.edition.complete_ms()),
            ),
            resident: Vec::new(),
            reported: Vec::new(),
            layers: Vec::new(),
            first_focus: false,
        }
    }

    pub const fn take_first_focus(&mut self, time: Micros) -> bool {
        let first = !self.first_focus && self.ready(time);
        self.first_focus |= first;
        first
    }

    #[must_use]
    pub const fn ready(&self, time: Micros) -> bool {
        time >= self.start + ms(self.unlocked.edition.complete_ms())
    }

    pub fn draw(
        &mut self,
        frame: u64,
        time: Micros,
        pictures: &mut impl Pictures,
        missing: &mut Vec<(u64, String)>,
    ) -> &[Layer] {
        let mut report = |reported: &mut Vec<String>, error: String| {
            if !reported.contains(&error) {
                missing.push((frame, format!("title screen: {error}")));
                reported.push(error);
            }
        };
        load(
            &mut self.dialog,
            svg(self.unlocked.edition),
            pictures,
            |error| {
                report(&mut self.reported, error);
            },
        );
        if self.joins_amantes() {
            load(&mut self.amantes, AMANTES_SVG, pictures, |error| {
                report(&mut self.reported, error);
            });
        }
        if self.dialog.is_none() {
            self.layers.clear();
            return &self.layers;
        }
        let paths: Vec<String> = self
            .placed(|id| (self.state(id, time).0, 0.0))
            .into_iter()
            .filter_map(|(dialog, placed)| match placed.paint {
                Paint::Picture(href) => Some(dialog.picture(href)),
                Paint::Fill(_) | Paint::Text { .. } => None,
            })
            .collect();
        // An unasked picture may be freed, so no layer outlives the frame that asked for it.
        self.resident.clear();
        for path in paths {
            if self.resident.iter().any(|(loaded, _)| *loaded == path) {
                continue;
            }
            match pictures.screen_picture(&path) {
                Ok(Some(picture)) => self.resident.push((path, picture)),
                Ok(None) => {}
                Err(error) => report(&mut self.reported, error),
            }
        }
        self.layers = self.layers_at(time);
        &self.layers
    }

    fn dialogs(&self) -> impl Iterator<Item = (&Dialog, bool)> {
        let data4 = self.dialog.iter().map(|dialog| (dialog, false));
        data4.chain(self.amantes.iter().map(|dialog| (dialog, true)))
    }

    fn takes(&self, amantes: bool, button: Option<&str>) -> bool {
        let below_config = matches!(
            button.and_then(Button::from_id),
            Some(Button::Story | Button::Extra | Button::End)
        );
        amantes == (below_config && self.joins_amantes())
    }

    fn joins_amantes(&self) -> bool {
        self.unlocked.edition == Edition::Fabula && self.unlocked.story.is_some()
    }

    fn placed(&self, state: impl Fn(&str) -> (&'static str, f32)) -> Vec<(&Dialog, Placed<'_>)> {
        self.dialogs()
            .flat_map(|(dialog, amantes)| {
                dialog
                    .resolve(&state)
                    .into_iter()
                    .filter(move |placed| self.takes(amantes, placed.button))
                    .map(move |placed| (dialog, placed))
            })
            .collect()
    }

    #[must_use]
    pub fn layers_at(&self, time: Micros) -> Vec<Layer> {
        let tween = |from_ms: u32, length_ms: u32, from: f32, to: f32, ease: Ease| {
            Tween {
                start: self.start + ms(from_ms),
                duration: ms(length_ms),
                from,
                to,
                ease,
            }
            .at(time)
        };
        let title_alpha = tween(
            title::TITLE_IN_MS,
            title::TITLE_FADE_MS,
            title::HIDDEN,
            1.0,
            Ease::OutExpo,
        );
        let title_scale = tween(
            title::TITLE_IN_MS,
            title::TITLE_FADE_MS,
            title::TITLE_START_SCALE,
            1.0,
            Ease::OutExpo,
        );
        let placed = self.placed(|id| self.state(id, time));
        let Some([left, top, right, bottom]) = placed
            .iter()
            .find(|(_, placed)| placed.paint == Paint::Picture("./title.png"))
            .map(|(_, placed)| placed.rect)
        else {
            return Vec::new();
        };
        let title_centre = [f32::midpoint(left, right), f32::midpoint(top, bottom)];
        let centre = [0, 1].map(|axis| {
            tween(
                title::SLIDE_MS,
                title::SLIDE_LENGTH_MS,
                title::TITLE_START_CENTRE[axis],
                title_centre[axis],
                Ease::Linear,
            )
        });
        let frame_alpha = tween(
            title::SLIDE_MS,
            title::SLIDE_LENGTH_MS,
            title::HIDDEN,
            1.0,
            Ease::Linear,
        );
        let mut layers = Vec::new();
        for (dialog, placed) in placed {
            let Paint::Picture(href) = placed.paint else {
                continue;
            };
            let path = dialog.picture(href);
            let Some((_, picture)) = self.resident.iter().find(|(loaded, _)| *loaded == path)
            else {
                continue;
            };
            let mut rect = placed.rect;
            let element = match placed.button.and_then(Button::from_id) {
                Some(button) => self.button_alpha(button, time),
                None => match href {
                    "./title.png" => {
                        let [width, height] =
                            [rect[2] - rect[0], rect[3] - rect[1]].map(|side| side * title_scale);
                        let [x, y] = centre;
                        rect = [
                            x - width / 2.0,
                            y - height / 2.0,
                            x + width / 2.0,
                            y + height / 2.0,
                        ];
                        title_alpha
                    }
                    "./frame.png" => frame_alpha,
                    // The PC draws nothing at alpha 0.
                    "./light.png" if self.brand_logo == 0.0 => continue,
                    "./light.png" => self.brand_logo,
                    _ => 1.0,
                },
            };
            layers.push(layer(
                &placed,
                rect,
                Tween::constant(placed.opacity * element),
                picture.clone(),
            ));
        }
        layers
    }

    fn button_alpha(&self, button: Button, time: Micros) -> f32 {
        let index = index_of(button);
        let to = if button.enabled(self.unlocked) {
            1.0
        } else {
            title::DISABLED
        };
        let stagger = title::BUTTON_STAGGER_MS * u32::try_from(index).unwrap_or(0);
        Tween {
            start: self.start
                + ms(self.unlocked.edition.complete_ms() + title::BUTTONS_IN_MS + stagger),
            duration: ms(title::BUTTON_FADE_MS),
            from: title::HIDDEN,
            to,
            ease: Ease::OutSine,
        }
        .at(time)
    }

    fn state(&self, id: &str, time: Micros) -> (&'static str, f32) {
        let Some(button) = Button::from_id(id) else {
            return ("off", 0.0);
        };
        let (name, since) = self.buttons.state(button, time, self.ready(time));
        (name, to_f32(since) / 1_000_000.0)
    }

    #[must_use]
    pub fn at(&self, x: f32, y: f32) -> Option<Button> {
        self.dialogs()
            .flat_map(|(dialog, amantes)| {
                dialog
                    .hits(ORIGIN, x, y)
                    .filter(move |id| self.takes(amantes, Some(id)))
            })
            .filter_map(Button::from_id)
            .find(|button| button.enabled(self.unlocked))
    }

    #[must_use]
    pub fn focus(&self) -> Button {
        self.buttons.focus().unwrap_or(title::FOCUSED)
    }

    pub fn hover(&mut self, time: Micros, x: f32, y: f32) -> bool {
        let over = self.at(x, y);
        self.buttons.hover(time, over)
    }

    pub fn focus_on(&mut self, time: Micros, button: Button) {
        self.buttons.set(time, Some(button), self.buttons.over());
    }

    pub fn step_focus(&mut self, time: Micros, forward: bool) -> bool {
        let stops = self.tab_stops();
        self.buttons.step(time, &stops, forward)
    }

    #[must_use]
    pub fn tab_stops(&self) -> Vec<Button> {
        self.dialogs()
            .flat_map(|(dialog, amantes)| {
                dialog
                    .tab_stops()
                    .filter(move |id| self.takes(amantes, Some(id)))
            })
            .filter_map(Button::from_id)
            .filter(|button| button.enabled(self.unlocked))
            .collect()
    }
}

fn index_of(button: Button) -> usize {
    BUTTONS.iter().position(|each| *each == button).unwrap_or(0)
}

#[allow(clippy::cast_precision_loss, reason = "values stay below 2^24")]
const fn to_f32(value: u64) -> f32 {
    value as f32
}

#[cfg(test)]
mod tests {
    use super::*;

    const BUTTONS_SVG: &str = "<svg width='640px' height='360px'><g transform='scale(0.8)'>
        <ui:button tabstop='true' id='newgame_btn' x='527' y='410' width='226' height='41' off='#n'/>
        <ui:button tabstop='true' id='extra_btn' x='527' y='560' width='226' height='41' off='#e'/>
        </g></svg>";

    struct Svg;

    impl Pictures for Svg {
        fn picture(&mut self, name: &str) -> Result<Option<Layer>, String> {
            Err(format!("no picture {name}"))
        }

        fn mask(&mut self, name: &str) -> Result<Option<scene::Mask>, crate::MaskError> {
            Err(crate::MaskError::Failed(format!("no mask {name}")))
        }

        fn screen(&mut self, path: &str) -> Result<Option<String>, String> {
            assert_eq!(path, SVG);
            Ok(Some(BUTTONS_SVG.to_owned()))
        }
    }

    fn title(extra: bool) -> TitleScreen {
        let unlocked = Unlocked {
            extra,
            ..Unlocked::default()
        };
        let mut title = TitleScreen::new(0, unlocked, true);
        title.draw(0, 0, &mut Svg, &mut Vec::new());
        title
    }

    fn display(x: f32, y: f32) -> [f32; 2] {
        crate::dialog::to_display([x * 0.8, y * 0.8])
    }

    #[test]
    fn new_game_at_its_logged_centre_starts_the_story() {
        // New Game's centre.
        let [x, y] = display(640.0, 430.5);
        assert_eq!(title(false).at(x, y), Some(Button::NewGame));
        assert_eq!(
            title::press(title::FOCUSED),
            title::Action::PlayLabel {
                label: title::SCENARIO,
                f: 1
            }
        );
    }

    #[test]
    fn extra_needs_a_cleared_route() {
        let [x, y] = display(527.0 + 113.0, 560.0 + 20.5);
        assert_eq!(title(false).at(x, y), None);
        assert_eq!(title(true).at(x, y), Some(Button::Extra));
        assert_eq!(title::press(Button::Extra), title::Action::Extra);
    }

    #[test]
    fn the_logo_follows_the_pcs_logged_alphas_between_whole_ms() {
        let show_logo = 7_000_000;
        let alpha = |us: Micros| logo_tween(show_logo, show_logo + us).at(show_logo + us);
        let fade_in = [
            (1, 0.0168),
            (8, 0.0635),
            (100, 0.5055),
            (266, 0.8442),
            (839, 0.9982),
        ];
        for (t, logged) in fade_in {
            assert!((alpha(ms(1000 + t)) - logged).abs() < 5e-4, "in +{t}");
        }
        let fade_out = [(3, 0.9794), (75, 0.5942), (555, 0.0204), (843, 0.0019)];
        for (t, logged) in fade_out {
            assert!((alpha(ms(4000 + t)) - logged).abs() < 5e-4, "out +{t}");
        }
        assert!((alpha(0) - title::HIDDEN).abs() < 1e-6);
        assert!((alpha(ms(3000)) - 1.0).abs() < 1e-6);
        assert!(alpha(ms(5000)).abs() < 1e-6);
        assert!(alpha(ms(1100) + 333) > alpha(ms(1100)));
    }
}

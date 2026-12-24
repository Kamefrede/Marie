//! The title dialog drawn from `data4`'s `screen/title/title.svg`: its pictures with each button in its state, placed
//! in the display by architecture §2.5's logical space.
//!
//! A script with the side stories takes Story, Extra and End from
//! `data3`'s title, which places them for seven buttons. Once the last route is cleared `data3`'s title shows whole.

use gfx::Blend;
use scene::screen::{Paint, Placed};
use scene::{Ease, Layer, Micros, Tween};
use title::{BUTTONS, Button, Edition, Unlocked};

use crate::Pictures;
use crate::dialog::{Buttons, Dialog, SCALE, TOP};

const SVG: &str = "screen/title/title.svg";
/// `data3`'s title, which `data4`'s hides on the PC (`res::AMANTES_TITLE_FOLDER`).
const AMANTES_SVG: &str = "screen/title.aa/title.svg";
const fn svg(edition: Edition) -> &'static str {
    match edition {
        Edition::Fabula => SVG,
        Edition::Amantes => AMANTES_SVG,
    }
}

/// The page point the title dialog sits at.
const ORIGIN: [f32; 2] = [0.0, 0.0];

/// The PC's steps per second on a 60 Hz display: `malie_fabula.exe` presents with interval one (`0x517160`), so each
/// step's `Present` waits for a vblank, and the next step's clock is the time after it (`0x517be0`). Nothing else
/// paces a step (logo-fix-13).
const PC_STEPS_PER_S: u64 = 60;

/// The time of the PC step `steps` after one at `origin`.
#[must_use]
pub const fn pc_step(origin: Micros, steps: u64) -> Micros {
    origin + steps * 1_000_000 / PC_STEPS_PER_S
}

/// The steps from a phase's start to its end: the first PC step at or after its `ms`.
#[must_use]
pub const fn pc_steps(ms: u32) -> u64 {
    (ms as u64 * PC_STEPS_PER_S).div_ceil(1000)
}

/// The title dialog from its opening through `showLogo`: `title.nut` shows the logo each time the dialog opens, on a
/// black screen.
pub struct Logo {
    /// When the dialog opened, on the PC step that runs `setFocus`.
    start: Micros,
    /// `showLogo` runs one PC step after the opening sweep's last.
    show_step: u64,
    /// The PC step where `showLogo` ends: the title shows, or the dialog closes into the scenario on the next step.
    end_step: u64,
    /// When `showLogo` ends.
    pub end: Micros,
    /// Whether the opening has been reported, as the PC logs `setFocus` on the dialog's first frame.
    opened: bool,
    /// Whether `showLogo` has started.
    called: bool,
    /// Whether the scenario follows (`g_pro` clear) rather than the title.
    pub scenario: bool,
    edition: Edition,
    /// `title.svg`, once loaded.
    dialog: Option<Dialog>,
    /// What failed to load, reported once each.
    reported: Vec<String>,
    /// The layers last drawn, so their textures stay resident.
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

    /// Whether `showLogo` runs: a return from a scenario opens the dialog straight into `showTitle`.
    #[must_use]
    pub const fn shows_logo(&self) -> bool {
        self.end_step > self.show_step
    }

    /// Whether the dialog opens now: true once, on its first frame.
    pub const fn opens(&mut self) -> bool {
        !std::mem::replace(&mut self.opened, true)
    }

    /// When the close into the scenario starts: the PC step after the logo's end.
    #[must_use]
    pub const fn close(&self) -> Micros {
        pc_step(self.start, self.end_step + 1)
    }

    /// When `showLogo` starts, its PC step, once: on the first frame at or after that step.
    pub const fn calls_show_logo(&mut self, time: Micros) -> Option<Micros> {
        let step = pc_step(self.start, self.show_step);
        let due = time >= step;
        let starts = due && !self.called && self.shows_logo();
        self.called |= due;
        if starts { Some(step) } else { None }
    }

    /// `title.svg` with every button off at `time`, bottom first, each picture once resident: `brand_logo` in its
    /// fade, everything else at [`title::HIDDEN`]. A failed load joins `missing` once.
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

/// Loads title SVG `path` into `dialog` once; a failure goes to `report`.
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

/// Placed picture `placed` drawn at page rect `rect` with `opacity`.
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

/// `brand_logo`'s alpha as a tween of the time, so a draw between frames still gets its own alpha: the fade-in until
/// it has ended, then the fade-out, which holds the fade-in's end until it starts.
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

/// The title dialog's opening or closing mask sweep.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sweep {
    /// Starts once its mask has loaded, at `at` or, without one, on the frame that finds it due. With no mask it is a
    /// plain linear crossfade.
    Due {
        mask: Option<&'static str>,
        ms: u32,
        at: Option<Micros>,
    },
    /// The script and input wait until `end`: the PC step after the one that draws the sweep's end.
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

    /// The close after the logo, which starts on the PC step after the logo's end.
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
    /// `title.svg`, parsed once: in `Vita3K` a parse took 544 us against 89 us for a frame's resolve.
    dialog: Option<Dialog>,
    /// `data3`'s title, whose Story, Extra and End show in place of `data4`'s Extra and End while `dialog` is `data4`'s.
    amantes: Option<Dialog>,
    /// When `showTitle` ran: the entrance's times count from this PC step.
    start: Micros,
    /// The focus, the pad's and Return's button from `onComplete`, and the pointer's button.
    buttons: Buttons<Button>,
    /// The pictures the last frame asked for and got, by path, each as its picture's layer.
    resident: Vec<(String, Layer)>,
    /// What failed to load, reported once each.
    reported: Vec<String>,
    /// The layers last drawn, so their textures stay resident.
    pub layers: Vec<Layer>,
    /// The script's flags as the title opened.
    unlocked: Unlocked,
    /// `brand_logo`'s alpha: 0 after `showLogo`, `initItem`'s [`title::HIDDEN`] on a return from a scenario.
    brand_logo: f32,
    /// Whether `onComplete`'s first focus has played its sound.
    first_focus: bool,
}

impl TitleScreen {
    /// Every place a tap takes: an id and its hit box in display pixels.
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

    /// The title as `showTitle` starts it at `start`, after `showLogo` when `logo`: New Game takes the focus at
    /// `onComplete`.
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

    /// True once, at the first `time` the title is [`ready`](Self::ready): New Game takes the focus then.
    pub const fn take_first_focus(&mut self, time: Micros) -> bool {
        let first = !self.first_focus && self.ready(time);
        self.first_focus |= first;
        first
    }

    /// Whether `onComplete` has run by `time`: hit boxes and the focus are live, and input is taken.
    #[must_use]
    pub const fn ready(&self, time: Micros) -> bool {
        time >= self.start + ms(self.unlocked.edition.complete_ms())
    }

    /// Loads what `time` shows and keeps its layers. Pictures still loading are left out; failures join `missing`
    /// once.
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
        // Asked for every frame: an unasked picture may be freed, so no layer outlives the frame that asked for it.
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

    /// The title's files, bottom first, each with whether it is `data3`'s, joined to `data4`'s.
    fn dialogs(&self) -> impl Iterator<Item = (&Dialog, bool)> {
        let data4 = self.dialog.iter().map(|dialog| (dialog, false));
        data4.chain(self.amantes.iter().map(|dialog| (dialog, true)))
    }

    /// Whether what `button` draws and takes comes from `data3`'s joined file (`amantes`) or from the title's own: with the side
    /// stories Story, Extra and End are `data3`'s, and everything else is `data4`'s.
    fn takes(&self, amantes: bool, button: Option<&str>) -> bool {
        let below_config = matches!(
            button.and_then(Button::from_id),
            Some(Button::Story | Button::Extra | Button::End)
        );
        amantes == (below_config && self.joins_amantes())
    }

    /// Whether `data4`'s title shows with `data3`'s buttons for the side stories.
    fn joins_amantes(&self) -> bool {
        self.unlocked.edition == Edition::Fabula && self.unlocked.story.is_some()
    }

    /// What the title shows with each button in `state(button id)`, each picture with the file it is from.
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

    /// The layers the title shows at `time`, top last, from the pictures already loaded: `showTitle`'s tweens, the
    /// buttons' fade-ins and each button state's animates, all at `time` itself.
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

    /// Button `index`'s alpha at `time`: `initButtonEx`'s [`title::HIDDEN`] until `showButtons` fades it in.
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

    /// Button `id`'s state at `time`, with the seconds since it entered it. Before `onComplete` no button has the
    /// focus.
    fn state(&self, id: &str, time: Micros) -> (&'static str, f32) {
        let Some(button) = Button::from_id(id) else {
            return ("off", 0.0);
        };
        let (name, since) = self.buttons.state(button, time, self.ready(time));
        (name, to_f32(since) / 1_000_000.0)
    }

    /// The enabled button at display point `x`, `y`; none before `title.svg` has loaded.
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

    /// The button the pad and Return act on.
    #[must_use]
    pub fn focus(&self) -> Button {
        self.buttons.focus().unwrap_or(title::FOCUSED)
    }

    /// Puts the pointer at display point `x`, `y` at `time`; true when it entered a new button.
    pub fn hover(&mut self, time: Micros, x: f32, y: f32) -> bool {
        let over = self.at(x, y);
        self.buttons.hover(time, over)
    }

    /// Focuses `button` at `time`, as a screen the title opened gives the focus back on its close.
    pub fn focus_on(&mut self, time: Micros, button: Button) {
        self.buttons.set(time, Some(button), self.buttons.over());
    }

    /// Moves the focus one enabled tab stop at `time`; true when it moved.
    pub fn step_focus(&mut self, time: Micros, forward: bool) -> bool {
        let stops = self.tab_stops();
        self.buttons.step(time, &stops, forward)
    }

    /// The enabled tab stops in `title.svg`'s order: the PC's arrows wrap at both ends (logo-fix-24 run 1: Up from
    /// Prologue focuses End, Down from End focuses Prologue).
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

/// `button`'s place in [`BUTTONS`], whose order `showButtons` staggers by.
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

    /// `title.svg`'s New Game and Extra hit boxes under its root scale.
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

    /// A point in the 1280x720 space `title.nut` lays out in, on the display.
    fn display(x: f32, y: f32) -> [f32; 2] {
        crate::dialog::to_display([x * 0.8, y * 0.8])
    }

    #[test]
    fn new_game_at_its_logged_centre_starts_the_story() {
        // The reference logs each button's centre from `showButtons`: New Game at 640, 430.5.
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
        // PC drawlist-3 run-2 logo window alphas, at ms since each tween's start (2,633.9 and 5,633.3 ms after `run`).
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
        // A frame drawn a third of a ms on gets its own alpha, not its whole ms's.
        assert!(alpha(ms(1100) + 333) > alpha(ms(1100)));
    }
}

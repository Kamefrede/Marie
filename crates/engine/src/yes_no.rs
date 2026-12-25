//! The yes/no box, its one-button notice and the save comment box.

use scene::screen::Paint;
use scene::text::{Caret, DISPLAY_SCALE, Label};
use scene::{Ease, Layer, Micros, Tween};

use crate::dialog::{Buttons, Dialog, SCALE, to_display};
use crate::file_screen;
use crate::title_screen::layer;
use crate::{Input, Pictures, SystemSe};

pub const SVG: &str = "screen/messagebox/mb_yesno.svg";
pub const NOTICE_SVG: &str = "screen/messagebox/mb_yes.svg";
pub const COMMENT_SVG: &str = "screen/messagebox/mb_input.svg";
const FIELD: &str = "edit";
const FADE: Micros = 500_000;
/// In page units: the box rises this far as it fades in and sinks again as it fades out.
const SLIDE: f32 = 10.0;
const ORIGIN: [f32; 2] = [0.0, 0.0];
/// The PC's 2x41 px in page units.
const CARET: [f32; 2] = [2.0 * 0.8, 41.0 * 0.8];
/// Windows' default blink rate, which the PC asks for.
const BLINK: Micros = 530_000;
const TIMEOUT: Micros = 2_500_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Answer {
    Yes,
    No,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Stop {
    Answer(Answer),
    Field,
}

struct Field {
    /// The slot's own comment, which the save keeps on No or Escape.
    start: String,
    text: String,
    limit: usize,
    wanted: bool,
}

impl Answer {
    fn of(id: &str) -> Option<Self> {
        match id {
            "yes_btn" => Some(Self::Yes),
            "no_btn" => Some(Self::No),
            _ => None,
        }
    }
}

pub struct YesNo {
    notice: bool,
    field: Option<Field>,
    /// When the timer started, for a notice that answers itself [`TIMEOUT`] later.
    timed: Option<Micros>,
    prompt: String,
    dialog: Option<Dialog>,
    buttons: Buttons<Stop>,
    /// The first frame every picture of the box was loaded.
    opened: Option<Micros>,
    answer: Option<(Answer, Micros)>,
    resident: Vec<(String, Layer)>,
    pub labels: Vec<Label>,
    reported: Vec<String>,
}

impl YesNo {
    #[must_use]
    pub fn tap_targets(&self) -> Vec<(String, [f32; 4])> {
        self.dialog
            .iter()
            .flat_map(|dialog| dialog.boxes(ORIGIN))
            .map(|(id, rect)| (id.to_owned(), rect))
            .collect()
    }

    #[must_use]
    pub fn new(prompt: String) -> Self {
        Self::of(prompt, false)
    }

    /// Every way of closing it answers [`Answer::Yes`].
    #[must_use]
    pub fn notice(prompt: String) -> Self {
        Self::of(prompt, true)
    }

    /// It closes [`TIMEOUT`] after `from`, however long its pictures took.
    #[must_use]
    pub fn timed_notice(prompt: String, from: Micros) -> Self {
        Self {
            timed: Some(from),
            ..Self::of(prompt, true)
        }
    }

    #[must_use]
    pub fn comment(prompt: String, start: String, limit: usize) -> Self {
        Self {
            field: Some(Field {
                text: start.clone(),
                start,
                limit,
                wanted: false,
            }),
            ..Self::of(prompt, false)
        }
    }

    fn of(prompt: String, notice: bool) -> Self {
        Self {
            notice,
            field: None,
            timed: None,
            prompt,
            labels: Vec::new(),
            dialog: None,
            buttons: Buttons::new([], None, 0),
            opened: None,
            answer: None,
            resident: Vec::new(),
            reported: Vec::new(),
        }
    }

    #[must_use]
    pub fn prompt(&self) -> &str {
        &self.prompt
    }

    #[must_use]
    pub fn answer(&self) -> Option<Answer> {
        self.answer.map(|(answer, _)| answer)
    }

    #[must_use]
    pub fn saved_comment(&self) -> Option<&str> {
        let field = self.field.as_ref()?;
        match self.answer()? {
            Answer::Yes => Some(&field.text),
            Answer::No => Some(&field.start),
        }
    }

    #[must_use]
    pub fn text_wanted(&self) -> Option<(&str, usize)> {
        let field = self.field.as_ref().filter(|field| field.wanted)?;
        Some((&field.text, field.limit))
    }

    /// The focus moves to Yes, so the next Confirm saves. No text leaves the box as it was.
    pub fn give_text(&mut self, time: Micros, text: Option<String>) {
        let Some(field) = self.field.as_mut().filter(|field| field.wanted) else {
            return;
        };
        field.wanted = false;
        let Some(text) = text else {
            return;
        };
        field.text = text.chars().take(field.limit).collect();
        let over = self.buttons.over();
        self.buttons
            .set(time, Some(Stop::Answer(Answer::Yes)), over);
    }

    pub fn layers(&self) -> impl Iterator<Item = &Layer> {
        self.resident.iter().map(|(_, layer)| layer)
    }

    pub const fn tick(&mut self, time: Micros) {
        let Some(from) = self.timed else {
            return;
        };
        if self.opened.is_some() && self.answer.is_none() && time >= from + TIMEOUT {
            self.answer = Some((Answer::Yes, time));
        }
    }

    #[must_use]
    pub fn closed(&self, time: Micros) -> bool {
        self.answer.is_some_and(|(_, at)| time >= at + FADE)
    }

    #[must_use]
    pub fn alpha(&self, time: Micros) -> f32 {
        let Some(opened) = self.opened else {
            return 0.0;
        };
        if let Some((_, at)) = self.answer {
            let from = open_alpha(opened, at);
            return Tween {
                start: at,
                duration: FADE,
                from,
                to: 0.0,
                ease: Ease::OutExpo,
            }
            .at(time);
        }
        open_alpha(opened, time)
    }

    fn stop_of(&self, id: &str) -> Option<Stop> {
        if id == FIELD && self.field.is_some() {
            return Some(Stop::Field);
        }
        self.answer_of(id).map(Stop::Answer)
    }

    /// Every tab stop of a notice is its one button.
    fn answer_of(&self, id: &str) -> Option<Answer> {
        if self.notice {
            return self
                .dialog
                .as_ref()?
                .tab_stops()
                .any(|stop| stop == id)
                .then_some(Answer::Yes);
        }
        Answer::of(id)
    }

    pub fn open_arrival(&mut self, time: Micros, x: f32, y: f32) -> Option<SystemSe> {
        if self.field.is_none() || self.opened != Some(time) {
            return None;
        }
        let over = self
            .dialog
            .as_ref()?
            .hits(ORIGIN, x, y)
            .find_map(|id| self.stop_of(id))?;
        self.buttons
            .hover(time, Some(over))
            .then_some(SystemSe::Mouseover)
    }

    pub fn input(&mut self, time: Micros, input: Input) -> Option<SystemSe> {
        if self.answer.is_some() || self.text_wanted().is_some() {
            return None;
        }
        let dialog = self.dialog.as_ref()?;
        let focus = self.buttons.focus()?;
        let tapped = match input {
            Input::Tap { x, y } => dialog.hits(ORIGIN, x, y).find_map(|id| self.stop_of(id)),
            _ => None,
        };
        if matches!(input, Input::Confirm) && focus == Stop::Field || tapped == Some(Stop::Field) {
            if let Some(field) = &mut self.field {
                field.wanted = true;
            }
            return None;
        }
        let answered = match input {
            Input::Hover { x, y } => {
                let over = dialog.hits(ORIGIN, x, y).find_map(|id| self.stop_of(id));
                return self
                    .buttons
                    .hover(time, over)
                    .then_some(SystemSe::Mouseover);
            }
            Input::Back | Input::Forward | Input::Left | Input::Right => {
                let stops: Vec<Stop> = dialog
                    .tab_stops()
                    .filter_map(|id| self.stop_of(id))
                    .collect();
                let moves = self.buttons.step(time, &stops, input.forward());
                return moves.then_some(SystemSe::Focus);
            }
            Input::Tap { .. } | Input::Confirm if self.notice => Answer::Yes,
            Input::Tap { .. } => match tapped? {
                Stop::Answer(answer) => answer,
                Stop::Field => return None,
            },
            Input::Confirm => match focus {
                Stop::Answer(answer) => answer,
                Stop::Field => return None,
            },
            Input::Cancel => Answer::No,
            Input::Skip
            | Input::Hide
            | Input::Auto
            | Input::Voice
            | Input::Shortcut(_)
            | Input::ScrollUp
            | Input::ScrollDown
            | Input::Press { .. }
            | Input::Menu
            | Input::PagePrev
            | Input::PageNext => {
                return None;
            }
        };
        self.answer = Some((answered, time));
        Some(match answered {
            Answer::Yes => SystemSe::Ok,
            Answer::No => SystemSe::Cancel,
        })
    }

    fn state(&self, id: &str, time: Micros) -> (&'static str, f32) {
        let Some(stop) = self.stop_of(id) else {
            return ("off", 0.0);
        };
        let (name, since) = self.buttons.state(stop, time, true);
        #[expect(
            clippy::cast_precision_loss,
            reason = "an animate's seconds, far below 2^24 us"
        )]
        let seconds = since as f32 / 1_000_000.0;
        (name, seconds)
    }

    pub fn draw(
        &mut self,
        frame: u64,
        time: Micros,
        pictures: &mut impl Pictures,
        missing: &mut Vec<(u64, String)>,
    ) -> Vec<Layer> {
        let mut report = |reported: &mut Vec<String>, error: String| {
            if !reported.contains(&error) {
                missing.push((frame, format!("yes/no box: {error}")));
                reported.push(error);
            }
        };
        if self.dialog.is_none() {
            let svg = match (self.notice, self.field.is_some()) {
                (true, _) => NOTICE_SVG,
                (false, true) => COMMENT_SVG,
                (false, false) => SVG,
            };
            match Dialog::load(pictures, svg) {
                Ok(Some(dialog)) => {
                    self.dialog = Some(dialog);
                    let dialog = self.dialog.as_ref().into_iter();
                    let stops: Vec<Stop> = dialog
                        .flat_map(Dialog::tab_stops)
                        .filter_map(|id| self.stop_of(id))
                        .collect();
                    // The comment box's focus opens on its field.
                    let focus = stops
                        .iter()
                        .find(|stop| **stop == Stop::Field)
                        .or_else(|| stops.first())
                        .copied();
                    self.buttons = Buttons::new(stops.iter().copied(), focus, time);
                }
                Ok(None) => return Vec::new(),
                Err(error) => {
                    report(&mut self.reported, error);
                    return Vec::new();
                }
            }
        }
        let Some(dialog) = &self.dialog else {
            return Vec::new();
        };
        let placed = dialog.resolve(|id| self.state(id, time));
        let mut waiting = false;
        let mut resident = Vec::new();
        for placed in &placed {
            let Paint::Picture(href) = placed.paint else {
                continue;
            };
            let path = dialog.picture(href);
            if resident.iter().any(|(loaded, _)| *loaded == path) {
                continue;
            }
            match pictures.screen_picture(&path) {
                Ok(Some(picture)) => resident.push((path, picture)),
                Ok(None) => waiting = true,
                Err(error) => report(&mut self.reported, error),
            }
        }
        if !waiting && self.opened.is_none() {
            self.opened = Some(time);
        }
        self.resident = resident;
        let alpha = self.alpha(time);
        let slide = SLIDE * (1.0 - alpha);
        let caret = time.saturating_sub(self.opened.unwrap_or(time)) / BLINK % 2 == 0;
        self.labels = self.labels_of(&placed, alpha, slide, caret);
        placed
            .iter()
            .filter_map(|placed| {
                let [left, top, right, bottom] = placed.rect;
                let href = match placed.paint {
                    Paint::Picture(href) => href,
                    Paint::Fill(colour) => {
                        let [left, top] = to_display([left, top + slide]);
                        let [right, bottom] = to_display([right, bottom + slide]);
                        return Some(file_screen::fill(
                            [left, top, right, bottom],
                            colour,
                            placed.opacity * alpha,
                        ));
                    }
                    Paint::Text { .. } => return None,
                };
                let path = dialog.picture(href);
                let (_, picture) = self.resident.iter().find(|(loaded, _)| *loaded == path)?;
                Some(layer(
                    placed,
                    [left, top + slide, right, bottom + slide],
                    Tween::constant(placed.opacity * alpha),
                    picture.clone(),
                ))
            })
            .collect()
    }

    fn labels_of(
        &self,
        placed: &[scene::screen::Placed<'_>],
        alpha: f32,
        slide: f32,
        caret: bool,
    ) -> Vec<Label> {
        placed
            .iter()
            .filter_map(|placed| {
                let Paint::Text { colour, size, edit } = placed.paint else {
                    return None;
                };
                let text = if edit {
                    self.field.as_ref()?.text.clone()
                } else {
                    self.prompt.clone()
                };
                // The PC draws the prompt white where the file's `color` is empty.
                let colour = colour.map_or([1.0; 4], |colour| {
                    colour.map(|value| f32::from(value) / 255.0)
                });
                let [left, top, right, bottom] = placed.rect;
                // A `ui:textedit`'s first line stands at the field's top, without the ruby room a label's layout
                // leaves.
                let [left, top] = to_display([ORIGIN[0] + left, ORIGIN[1] + top]);
                let caret = (edit && caret).then(|| Caret {
                    top,
                    size: CARET.map(|side| side * SCALE),
                });
                let ruby = if edit { size / 2 } else { 0 };
                let top = f32::from(u16::try_from(ruby).unwrap_or(0)).mul_add(-DISPLAY_SCALE, top);
                let [right, bottom] = to_display([ORIGIN[0] + right, ORIGIN[1] + bottom]);
                Some(Label {
                    text,
                    size,
                    rect: [left, top, right, bottom],
                    shift: [0.0, slide * SCALE],
                    slant: 0.0,
                    colour,
                    opacity: placed.opacity * alpha,
                    centred: !edit,
                    caret,
                })
            })
            .collect()
    }
}

fn open_alpha(opened: Micros, time: Micros) -> f32 {
    Tween {
        start: opened,
        duration: FADE,
        from: 0.0,
        to: 1.0,
        ease: Ease::OutCubic,
    }
    .at(time)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dialog::to_display;

    const BUTTONS_SVG: &str = "<svg width='640px' height='360px'><g transform='scale(0.8)'>
        <ui:button tabstop='true' id='yes_btn' x='325' y='295' width='310' height='69' off='#y'/>
        <ui:button tabstop='true' id='no_btn' x='647' y='295' width='310' height='69' off='#n'/>
        <ui:richtext id='message' x='325' y='102' width='632' height='176' fontsize='24' color=''/>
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

    fn opened() -> YesNo {
        let mut yes_no = YesNo::new("prompt".to_owned());
        yes_no.draw(0, 0, &mut Svg, &mut Vec::new());
        yes_no
    }

    fn centre(x: f32) -> [f32; 2] {
        to_display([(x + 155.0) * 0.8, (295.0 + 34.5) * 0.8])
    }

    struct NoticeSvg;

    impl Pictures for NoticeSvg {
        fn picture(&mut self, name: &str) -> Result<Option<Layer>, String> {
            Err(format!("no picture {name}"))
        }

        fn mask(&mut self, name: &str) -> Result<Option<scene::Mask>, crate::MaskError> {
            Err(crate::MaskError::Failed(format!("no mask {name}")))
        }

        fn screen(&mut self, path: &str) -> Result<Option<String>, String> {
            assert_eq!(path, NOTICE_SVG);
            Ok(Some(
                "<svg width='640px' height='360px'><g transform='scale(0.8)'>
                <ui:button tabstop='true' id='ok_btn' x='486' y='295' width='310' height='69' off='#o'/>
                </g></svg>"
                    .to_owned(),
            ))
        }
    }

    #[test]
    fn a_timed_notice_closes_itself_2500_ms_after_the_command() {
        let late = 400_000;
        let mut timed = YesNo::timed_notice("prompt".to_owned(), 0);
        let mut plain = YesNo::notice("prompt".to_owned());
        for notice in [&mut timed, &mut plain] {
            notice.tick(TIMEOUT);
            assert_eq!(notice.answer(), None, "not before it is drawn");
            notice.draw(0, late, &mut NoticeSvg, &mut Vec::new());
            notice.tick(TIMEOUT - 1);
            assert_eq!(notice.answer(), None);
            notice.tick(TIMEOUT);
        }
        assert_eq!(timed.answer(), Some(Answer::Yes));
        assert!(timed.closed(TIMEOUT + FADE));
        assert_eq!(plain.answer(), None);
    }

    #[test]
    fn a_notice_closes_on_any_click_return_or_escape() {
        let inputs = [
            (Input::Tap { x: 1.0, y: 1.0 }, SystemSe::Ok, Answer::Yes),
            (Input::Confirm, SystemSe::Ok, Answer::Yes),
            (Input::Cancel, SystemSe::Cancel, Answer::No),
        ];
        for (input, sound, answer) in inputs {
            let mut notice = YesNo::notice("prompt".to_owned());
            notice.draw(0, 0, &mut NoticeSvg, &mut Vec::new());
            assert_eq!(notice.input(1, input), Some(sound));
            assert_eq!(notice.answer(), Some(answer));
        }
    }

    const YES: f32 = 325.0;
    const NO: f32 = 647.0;

    #[test]
    fn the_prompt_draws_in_the_message_box_at_the_boxs_alpha() {
        let mut yes_no = opened();
        let time = FADE / 2;
        yes_no.draw(1, time, &mut Svg, &mut Vec::new());
        let [left, top] = to_display([325.0 * 0.8, 102.0 * 0.8]);
        let [right, bottom] = to_display([957.0 * 0.8, 278.0 * 0.8]);
        assert_eq!(
            yes_no.labels,
            [Label {
                text: "prompt".to_owned(),
                size: 24,
                rect: [left, top, right, bottom],
                shift: [0.0, 10.0 * (1.0 - yes_no.alpha(time)) * SCALE],
                slant: 0.0,
                colour: [1.0; 4],
                opacity: yes_no.alpha(time),
                centred: true,
                caret: None,
            }]
        );
    }

    #[test]
    fn return_at_open_answers_yes() {
        let mut yes_no = opened();
        assert_eq!(yes_no.input(1, Input::Confirm), Some(SystemSe::Ok));
        assert_eq!(yes_no.answer(), Some(Answer::Yes));
    }

    #[test]
    fn the_arrows_move_the_focus_and_wrap() {
        let mut yes_no = opened();
        assert_eq!(yes_no.input(1, Input::Forward), Some(SystemSe::Focus));
        assert_eq!(yes_no.input(2, Input::Forward), Some(SystemSe::Focus));
        assert_eq!(yes_no.input(3, Input::Back), Some(SystemSe::Focus));
        assert_eq!(yes_no.input(4, Input::Confirm), Some(SystemSe::Cancel));
        assert_eq!(yes_no.answer(), Some(Answer::No));
    }

    #[test]
    fn escape_is_no() {
        let mut yes_no = opened();
        assert_eq!(yes_no.input(1, Input::Cancel), Some(SystemSe::Cancel));
        assert_eq!(yes_no.answer(), Some(Answer::No));
    }

    #[test]
    fn the_pointer_lights_a_button_without_moving_the_focus() {
        let mut yes_no = opened();
        let [x, y] = centre(NO);
        assert_eq!(
            yes_no.input(1, Input::Hover { x, y }),
            Some(SystemSe::Mouseover)
        );
        assert_eq!(yes_no.input(2, Input::Hover { x, y: y + 1.0 }), None);
        assert_eq!(yes_no.state("no_btn", 2).0, "off_over");
        assert_eq!(yes_no.input(3, Input::Confirm), Some(SystemSe::Ok));
        assert_eq!(yes_no.answer(), Some(Answer::Yes));
    }

    #[test]
    fn a_tap_answers_the_button_under_it() {
        for (x, answer, sound) in [
            (YES, Answer::Yes, SystemSe::Ok),
            (NO, Answer::No, SystemSe::Cancel),
        ] {
            let mut yes_no = opened();
            let [x, y] = centre(x);
            assert_eq!(yes_no.input(1, Input::Tap { x, y: y - 100.0 }), None);
            assert_eq!(yes_no.input(2, Input::Tap { x, y }), Some(sound));
            assert_eq!(yes_no.answer(), Some(answer));
        }
    }

    #[test]
    fn nothing_is_taken_after_the_answer() {
        let mut yes_no = opened();
        yes_no.input(1, Input::Cancel);
        assert_eq!(yes_no.input(2, Input::Confirm), None);
        assert_eq!(yes_no.answer(), Some(Answer::No));
        assert!(!yes_no.closed(1 + FADE - 1));
        assert!(yes_no.closed(1 + FADE));
    }

    struct CommentSvg;

    impl Pictures for CommentSvg {
        fn picture(&mut self, name: &str) -> Result<Option<Layer>, String> {
            Err(format!("no picture {name}"))
        }

        fn mask(&mut self, name: &str) -> Result<Option<scene::Mask>, crate::MaskError> {
            Err(crate::MaskError::Failed(format!("no mask {name}")))
        }

        fn screen(&mut self, path: &str) -> Result<Option<String>, String> {
            assert_eq!(path, COMMENT_SVG);
            Ok(Some(BUTTONS_SVG.replace(
                "<ui:richtext",
                "<ui:textedit tabstop='true' id='edit' x='330' y='231' width='622' height='42' fontsize='39' color='white'/><ui:richtext",
            )))
        }
    }

    #[test]
    fn a_tap_on_the_field_asks_and_a_long_text_is_held_to_the_limit() {
        let mut comment = YesNo::comment("prompt".to_owned(), "old".to_owned(), 4);
        comment.draw(0, 0, &mut CommentSvg, &mut Vec::new());
        let [x, y] = to_display([400.0 * 0.8, 250.0 * 0.8]);
        assert_eq!(comment.input(1, Input::Tap { x, y }), None);
        assert_eq!(comment.text_wanted(), Some(("old", 4)));
        comment.give_text(2, Some("abcdef".to_owned()));
        comment.draw(3, FADE, &mut CommentSvg, &mut Vec::new());
        let field = comment.labels.iter().find(|label| !label.centred).unwrap();
        assert_eq!((field.text.as_str(), field.size), ("abcd", 39));
        assert_eq!(field.rect[0], to_display([330.0 * 0.8, 0.0])[0]);
        assert_eq!(comment.input(4, Input::Confirm), Some(SystemSe::Ok));
        assert_eq!(comment.saved_comment(), Some("abcd"));
    }

    #[test]
    fn the_fields_caret_blinks_at_windows_default_rate() {
        let mut comment = YesNo::comment("prompt".to_owned(), String::new(), 4);
        let shown = |comment: &mut YesNo, time: Micros| {
            comment.draw(1, time, &mut CommentSvg, &mut Vec::new());
            assert!(
                comment
                    .labels
                    .iter()
                    .filter(|label| label.centred)
                    .all(|label| label.caret.is_none())
            );
            comment
                .labels
                .iter()
                .find(|label| !label.centred)
                .unwrap()
                .caret
        };
        let caret = shown(&mut comment, 0).expect("on as the box opens");
        assert_eq!(caret.size, [2.0 * 0.8 * SCALE, 41.0 * 0.8 * SCALE]);
        assert_eq!(caret.top, to_display([0.0, 231.0 * 0.8])[1]);
        let on: Vec<bool> = [BLINK - 1, BLINK, 2 * BLINK - 1, 2 * BLINK, 3 * BLINK]
            .into_iter()
            .map(|time| shown(&mut comment, time).is_some())
            .collect();
        assert_eq!(on, [true, false, false, true, false]);
    }

    /// The PC's curves, within 2 of 255.
    #[test]
    fn the_fades_follow_the_pcs_fits() {
        let mut yes_no = opened();
        let answered = 2 * FADE;
        for frame in 0..=15_u32 {
            let us = frame * 1_000_000 / 30;
            let ms = f64::from(us) / 1000.0;
            let time = Micros::from(us);
            let fit = 1.0 - (1.0 - ms / 500.0).powi(3);
            let off = (f64::from(yes_no.alpha(time)) - fit).abs() * 255.0;
            assert!(off <= 2.0, "open frame {frame}: {off}");
        }
        yes_no.input(answered, Input::Cancel);
        for frame in 0..=15_u32 {
            let us = frame * 1_000_000 / 30;
            let ms = f64::from(us) / 1000.0;
            let time = answered + Micros::from(us);
            let fit = (-10.0 * ms / 500.0).exp2();
            let off = (f64::from(yes_no.alpha(time)) - fit).abs() * 255.0;
            assert!(off <= 2.0, "close frame {frame}: {off}");
        }
        assert_eq!(yes_no.alpha(answered + FADE), 0.0);
    }
}

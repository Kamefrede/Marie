//! The Save and Load screen, `file/file.svg`: one screen for both modes.
//!
//! Six slots a page, eight pages, and what a pick on a slot asks of its caller (research/screens.md, "The Save
//! screen, drawn" and "A load from the menu").

use saves::slot::{Kind, SLOTS, Slot, State};
use scene::{Ease, Micros, Tween};

use crate::dialog::{Buttons, Dialog, to_display};
use crate::{Input, Pictures, SystemSe};

pub const SVG: &str = "screen/file/file.svg";
pub const PER_PAGE: u32 = 6;
pub const PAGES: u32 = SLOTS / PER_PAGE;
/// The screen's open and close: the `overlap` mask effect, 0.5 s, linear in time (screens-9, frames 3025-3033).
pub const MASK: Micros = 500_000;
/// A load's black over everything, linear from the click's frame (screens-11, frames 2074-2082).
pub const LOAD_BLACK: Micros = 500_000;
/// The focus cursor's pulse: 0.5 to 1 and back, each half a 1,000 ms sine in-out (screens-9, frames 2133 and 2140).
const PULSE_HALF: Micros = 1_000_000;
/// The hover cursor's `expo` in, 300 ms (screens-9, `tween_ease` 57409).
const HOVER: Micros = 300_000;
/// The slot grid's step, 2 columns by 3 rows, in the page's units: 522 x 164 of the file's px under its `scale(0.8)`
/// (screens-9, frame 2132's slot origins). `FILELIST` computes it in code the exe read has not reached, and the file
/// holds no step: its `save_1`-`save_4` pictures sit 520 px apart, so the PC's draw list sets it.
const SLOT_STEP: [f32; 2] = [522.0 * 0.8, 164.0 * 0.8];
/// The template's hit box, the first slot's place: `cursor` and `hit` share it.
const HIT: &str = "hit";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Save,
    Load,
}

/// What a pick asks of the screen's caller.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Command {
    /// An empty slot in Save mode: save at once, with no comment (the comment box needs a keyboard).
    Save(Slot),
    /// A slot holding a file in Save mode: ask before saving over it. How the PC asks is unread: `mb_yesno` is
    /// assumed (`exe+0x3181d8`).
    AskOverwrite(Slot),
    /// A filled slot in Load mode: the 500 ms black, then the load.
    Load(Slot),
    /// Back, Escape or Circle: the screen closes.
    Back,
}

/// A place on the screen the focus and the pointer reach.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Target {
    /// A slot of the page on show, 0 to 5.
    Slot(u32),
    Prev,
    Next,
    Back,
}

pub struct FileScreen {
    pub mode: Mode,
    /// The page on show, 0 to 7.
    pub page: u32,
    /// The page's six slots as the store holds them.
    pub slots: Vec<State>,
    /// The newest save, which wears the `new` badge.
    pub newest: Option<Slot>,
    /// The focused slot and the target under the pointer, each from the time it entered its state: the pulse and
    /// the hover run from there.
    buttons: Buttons<Target>,
    dialog: Option<Dialog>,
    pub opened: Micros,
    /// The pick and when it was made: the close or the load's black runs from there.
    pub picked: Option<(Command, Micros)>,
}

impl FileScreen {
    #[must_use]
    pub fn new(mode: Mode, opened: Micros) -> Self {
        Self {
            mode,
            page: 0,
            slots: Vec::new(),
            newest: None,
            buttons: Buttons::new(Self::targets(), Some(Target::Slot(0)), opened),
            dialog: None,
            opened,
            picked: None,
        }
    }

    fn targets() -> impl Iterator<Item = Target> {
        (0..PER_PAGE)
            .map(Target::Slot)
            .chain([Target::Prev, Target::Next, Target::Back])
    }

    /// Reads [`SVG`]; true once it is read, false while it is still loading.
    ///
    /// # Errors
    /// The file failed to load, to parse, or holds no `hit` rect.
    pub fn load(&mut self, pictures: &mut impl Pictures) -> Result<bool, String> {
        if self.dialog.is_some() {
            return Ok(true);
        }
        let Some(dialog) = Dialog::load(pictures, SVG)? else {
            return Ok(false);
        };
        if dialog.rect(HIT).is_none() {
            return Err(format!("{SVG}: no `{HIT}` rect"));
        }
        self.dialog = Some(dialog);
        Ok(true)
    }

    /// The focused slot of the page.
    #[must_use]
    pub const fn focus(&self) -> u32 {
        match self.buttons.focus() {
            Some(Target::Slot(index)) => index,
            _ => 0,
        }
    }

    /// The slot numbers of the page on show, from 1.
    #[must_use]
    pub const fn page_slots(&self) -> std::ops::Range<u32> {
        self.page * PER_PAGE + 1..(self.page + 1) * PER_PAGE + 1
    }

    /// Slot `index`'s offset from the template's place, in the page's units.
    #[must_use]
    pub fn slot_offset(index: u32) -> [f32; 2] {
        let column = f32::from(u8::try_from(index % 2).unwrap_or(0));
        let row = f32::from(u8::try_from(index / 2).unwrap_or(0));
        [column * SLOT_STEP[0], row * SLOT_STEP[1]]
    }

    /// Slot `index` of the page's hit box in display pixels; none before the file is read.
    #[must_use]
    pub fn slot_box(&self, index: u32) -> Option<[f32; 4]> {
        let [left, top, right, bottom] = self.dialog.as_ref()?.rect(HIT)?;
        let [dx, dy] = Self::slot_offset(index);
        let [left, top] = to_display([left + dx, top + dy]);
        let [right, bottom] = to_display([right + dx, bottom + dy]);
        Some([left, top, right, bottom])
    }

    /// The target under display point `x`, `y`: a slot by the template, the rest by the file's buttons.
    fn target_at(&self, x: f32, y: f32) -> Option<Target> {
        let slot = (0..PER_PAGE).find(|index| {
            self.slot_box(*index)
                .is_some_and(|[left, top, right, bottom]| {
                    (left..right).contains(&x) && (top..bottom).contains(&y)
                })
        });
        if let Some(index) = slot {
            return Some(Target::Slot(index));
        }
        self.dialog
            .as_ref()?
            .hits([0.0, 0.0], x, y)
            .find_map(|id| match id {
                "pageprev_btn" => Some(Target::Prev),
                "pagenext_btn" => Some(Target::Next),
                "back_btn" => Some(Target::Back),
                _ => None,
            })
    }

    /// Shows page `page` with `slots`, as the store read them, the focus on its first slot.
    pub fn show(&mut self, time: Micros, page: u32, slots: Vec<State>) {
        self.page = page % PAGES;
        self.slots = slots;
        self.buttons
            .set(time, Some(Target::Slot(0)), self.buttons.over());
    }

    /// Takes one input at `time`; returns the sound it plays and the page the caller must read before the next
    /// frame. A pick lands in [`Self::picked`]. Pointer input before the file is read finds nothing.
    pub fn input(&mut self, time: Micros, input: Input) -> (Option<SystemSe>, Option<u32>) {
        if self.picked.is_some() {
            return (None, None);
        }
        let picked = match input {
            // The PC plays nothing when the pointer enters a slot (screens-9, 57358.7).
            Input::Hover { x, y } => {
                self.buttons.hover(time, self.target_at(x, y));
                return (None, None);
            }
            Input::Back | Input::Forward => {
                let stops: Vec<Target> = (0..PER_PAGE).map(Target::Slot).collect();
                let moves = self.buttons.step(time, &stops, input == Input::Forward);
                return (moves.then_some(SystemSe::Focus), None);
            }
            Input::Skip => return (None, None),
 Target::Back,=>            // A right click closes the PC's screen, with no sound (screens-8 run 4, 75460.7).
            Input::Cancel | Input::Menu => Target::Back,=> Target::Back,
            Input::Confirm => Target::Slot(self.focus()),
            Input::Tap { x, y } => match self.target_at(x, y) {
                Some(target) => target,
                None => return (None, None),
            },
        };
        let command = match picked {
            Target::Prev => return (None, Some((self.page + PAGES - 1) % PAGES)),
            Target::Next => return (None, Some((self.page + 1) % PAGES)),
            Target::Back => Command::Back,
            Target::Slot(index) => {
                let slot = Slot {
                    kind: Kind::Save,
                    number: self.page * PER_PAGE + index + 1,
                };
                let state = self.slots.get(index as usize).unwrap_or(&State::Empty);
                match (self.mode, state) {
                    (Mode::Save, State::Empty) => Command::Save(slot),
                    (Mode::Save, _) => Command::AskOverwrite(slot),
                    (Mode::Load, State::Filled { .. }) => Command::Load(slot),
                    (Mode::Load, _) => return (Some(SystemSe::Cancel), None),
                }
            }
        };
        if let Target::Slot(_) = picked {
            self.buttons.set(time, Some(picked), self.buttons.over());
        }
        self.picked = Some((command, time));
        (None, None)
    }

    /// The focus cursor's alpha at `time`: `0.75 - 0.25 cos(pi t / 1 s)` from the focus's start.
    #[must_use]
    pub fn pulse(&self, time: Micros) -> f32 {
        let (_, since) = self.buttons.state(Target::Slot(self.focus()), time, true);
        let since = since % (2 * PULSE_HALF);
        #[expect(
            clippy::cast_precision_loss,
            reason = "under two seconds of microseconds"
        )]
        let phase = since as f32 / PULSE_HALF as f32;
        0.25f32.mul_add(-(std::f32::consts::PI * phase).cos(), 0.75)
    }

    /// The hover cursor's alpha on `target` at `time`: `expo` in over 300 ms from entering it.
    #[must_use]
    pub fn hover(&self, target: Target, time: Micros) -> f32 {
        if self.buttons.over() != Some(target) {
            return 0.0;
        }
        let (_, since) = self.buttons.state(target, time, true);
        Tween {
            start: time - since,
            duration: HOVER,
            from: 0.0,
            to: 1.0,
            ease: Ease::OutExpo,
        }
        .at(time)
        .min(1.0)
    }

    /// How much of the screen the mask shows at `time`: 0 to 1 linear over 0.5 s from the open, and back to 0 over
    /// 0.5 s from a Back.
    #[must_use]
    pub fn mask(&self, time: Micros) -> f32 {
        let open = linear(self.opened, MASK, time);
        match self.picked {
            Some((Command::Back, at)) => open.min(1.0 - linear(at, MASK, time)),
            _ => open,
        }
    }

    /// The black over everything after a load's pick at `time`: 0 to 1 linear over 500 ms.
    #[must_use]
    pub fn load_black(&self, time: Micros) -> f32 {
        match self.picked {
            Some((Command::Load(_), at)) => linear(at, LOAD_BLACK, time),
            _ => 0.0,
        }
    }

    /// Whether the screen has done its part by `time`: Back's mask closed, or the load's black whole. A save or an
    /// overwrite's question hands back at once.
    #[must_use]
    pub const fn done(&self, time: Micros) -> bool {
        match self.picked {
            None => false,
            Some((Command::Back, at)) => time >= at + MASK,
            Some((Command::Load(_), at)) => time >= at + LOAD_BLACK,
            Some(_) => true,
        }
    }
}

fn linear(start: Micros, duration: Micros, time: Micros) -> f32 {
    Tween {
        start,
        duration,
        from: 0.0,
        to: 1.0,
        ease: Ease::Linear,
    }
    .at(time)
}

#[cfg(test)]
mod tests {
    use saves::slot::{Head, Thumbnail};

    use super::*;

    /// `file.svg`'s template rects, its arrows and back, under its root scale.
    const FILE_SVG: &str = "<svg width='640px' height='360px'><g transform='scale(0.8)'>
        <g id='list_base'><image id='hit' x='124' y='172' width='508' height='148' xlink:href='./cursor.png'/></g>
        <defs><rect id='item_thumbnl' x='143' y='190' width='197' height='111' fill=''/></defs>
        <ui:button tabstop='' id='pagenext_btn' x='1214' y='380' width='42' height='62' off='#n'/>
        <ui:button tabstop='' id='pageprev_btn' x='25' y='380' width='42' height='62' off='#p'/>
        <ui:button tabstop='' id='back_btn' x='944' y='673' width='284' height='47' off='#b'/>
        </g></svg>";

    struct Svg;

    impl Pictures for Svg {
        fn picture(&mut self, name: &str) -> Result<Option<scene::Layer>, String> {
            Err(format!("no picture {name}"))
        }

        fn mask(&mut self, name: &str) -> Result<Option<scene::Mask>, crate::MaskError> {
            Err(crate::MaskError::Failed(format!("no mask {name}")))
        }

        fn screen(&mut self, path: &str) -> Result<Option<String>, String> {
            assert_eq!(path, SVG);
            Ok(Some(FILE_SVG.to_owned()))
        }
    }

    /// The display centre of the file's px box `x`, `y`, `width`, `height`.
    fn px_centre(x: f32, y: f32, width: f32, height: f32) -> (f32, f32) {
        to_display([(x + width / 2.0) * 0.8, (y + height / 2.0) * 0.8]).into()
    }

    fn filled() -> State {
        State::Filled {
            head: Head {
                comment: String::new(),
                label: 0,
                thumbnail: Thumbnail(Vec::new()),
            },
            time: 1,
        }
    }

    fn centre(file: &FileScreen, index: u32) -> (f32, f32) {
        let [left, top, right, bottom] = file.slot_box(index).unwrap();
        (f32::midpoint(left, right), f32::midpoint(top, bottom))
    }

    fn screen(mode: Mode) -> FileScreen {
        let mut screen = FileScreen::new(mode, 0);
        assert!(screen.load(&mut Svg).unwrap());
        screen.show(
            0,
            0,
            vec![
                State::Empty,
                filled(),
                State::Unreadable,
                State::Empty,
                State::Empty,
                State::Empty,
            ],
        );
        screen
    }

    #[test]
    fn save_saves_an_empty_slot_at_once_and_asks_over_a_held_one() {
        for (index, command) in [
            (0, Command::Save(Slot::save(1))),
            (1, Command::AskOverwrite(Slot::save(2))),
            (2, Command::AskOverwrite(Slot::save(3))),
        ] {
            let mut file = screen(Mode::Save);
            let (x, y) = centre(&file, index);
            file.input(10, Input::Tap { x, y });
            assert_eq!(file.picked, Some((command, 10)));
        }
    }

    #[test]
    fn load_loads_a_filled_slot_and_refuses_the_rest() {
        let mut file = screen(Mode::Load);
        let (x, y) = centre(&file, 0);
        assert_eq!(
            file.input(1, Input::Tap { x, y }),
            (Some(SystemSe::Cancel), None)
        );
        assert_eq!(file.picked, None);
        file.input(2, Input::Forward);
        file.input(3, Input::Confirm);
        assert_eq!(file.picked, Some((Command::Load(Slot::save(2)), 3)));
        assert!(!file.done(3 + LOAD_BLACK - 1));
        assert!(file.done(3 + LOAD_BLACK));
    }

    /// The file's `hit` rect placed on the PC's 522 x 164 px step (screens-9, frame 2132).
    #[test]
    fn the_slots_sit_on_the_pcs_grid() {
        let file = screen(Mode::Save);
        let [left, top, ..] = file.slot_box(3).unwrap();
        let [x, y] = to_display([(124.0 + 522.0) * 0.8, (172.0 + 164.0) * 0.8]);
        assert!(
            (left - x).abs() < 1e-3 && (top - y).abs() < 1e-3,
            "{left},{top}"
        );
        assert_eq!(file.target_at(left + 1.0, top + 1.0), Some(Target::Slot(3)));
    }

    #[test]
    fn the_arrows_turn_the_page_and_wrap() {
        let mut file = screen(Mode::Save);
        let (x, y) = px_centre(25.0, 380.0, 42.0, 62.0);
        assert_eq!(file.input(1, Input::Tap { x, y }).1, Some(PAGES - 1));
        let (x, y) = px_centre(1214.0, 380.0, 42.0, 62.0);
        assert_eq!(file.input(1, Input::Tap { x, y }).1, Some(1));
        let (x, y) = px_centre(944.0, 673.0, 284.0, 47.0);
        file.input(1, Input::Tap { x, y });
        assert_eq!(file.picked, Some((Command::Back, 1)));
        file.show(2, 7, Vec::new());
        assert_eq!(file.page_slots(), 43..49);
    }

    /// The PC's cursor alphas at 172 and 439 ms into the pulse (screens-9, frames 2133 and 2140).
    #[test]
    fn the_focus_pulses_as_the_pcs() {
        let file = screen(Mode::Save);
        assert!((file.pulse(172_000) - 0.536).abs() < 0.002);
        assert!((file.pulse(439_000) - 0.7024).abs() < 0.002);
        assert!((file.pulse(1_000_000) - 1.0).abs() < 1e-4);
        assert!((file.pulse(2_000_000) - 0.5).abs() < 1e-4);
    }

    /// The PC's black at its frames' clock from the click (screens-11, frames 2075-2082), within 0.005.
    #[test]
    fn the_loads_black_is_linear_as_the_pcs() {
        let mut file = screen(Mode::Load);
        file.picked = Some((Command::Load(Slot::save(2)), 0));
        for (ms, alpha) in [
            (68, 0.134),
            (152, 0.302),
            (242, 0.482),
            (440, 0.878),
            (603, 1.0),
        ] {
            assert!(
                (file.load_black(ms * 1000) - alpha).abs() < 0.005,
                "{ms} ms"
            );
        }
    }

    #[test]
    fn back_closes_through_the_mask() {
        let mut file = screen(Mode::Save);
        assert!((file.mask(MASK / 2) - 0.5).abs() < 1e-4);
        file.input(MASK, Input::Cancel);
        assert_eq!(file.picked, Some((Command::Back, MASK)));
        assert!((file.mask(MASK + 239_000) - 0.522).abs() < 0.001);
        assert!(file.done(2 * MASK));
    }

    /// The hover's expo in, with no sound: the PC plays none on entering a slot (screens-9, 57358.7).
    #[test]
    fn the_hover_eases_in_as_the_pcs_and_plays_nothing() {
        let mut file = screen(Mode::Save);
        let (x, y) = centre(&file, 0);
        assert_eq!(file.input(0, Input::Hover { x, y }), (None, None));
        assert!((file.hover(Target::Slot(0), 29_000) - 0.4888).abs() < 0.002);
        assert_eq!(file.hover(Target::Slot(1), 29_000), 0.0);
    }
}

//! The PC's keys (research/controls.md, "The PC bindings"). Ctrl and Shift are the window's own.

use engine::{Input, menu};
use winit::keyboard::{Key, KeyLocation, NamedKey};

/// Config's "text during auto", which `M` turns.
pub const AUTO_TEXT: &str = "IsAutoMSG";

/// What a key does.
#[derive(Debug, PartialEq)]
pub enum Pressed {
    Input(Input),
    /// Turns [`AUTO_TEXT`].
    AutoText,
}

/// What `key` does, over a screen of its own (the title, the menu, a dialog) or at the reader. `F12`'s list of the keys
/// has no screen of ours.
pub fn pressed(
    key: &Key,
    location: KeyLocation,
    shift: bool,
    in_a_screen: bool,
) -> Option<Pressed> {
    let input = match key {
        Key::Named(NamedKey::Enter) => Input::Confirm,
        Key::Named(NamedKey::Space) if in_a_screen => Input::Confirm,
        Key::Named(NamedKey::Space) => Input::Hide,
        Key::Named(NamedKey::Escape | NamedKey::Backspace) => Input::Cancel,
        Key::Named(NamedKey::ContextMenu) => Input::Menu,
        Key::Named(NamedKey::Tab) if shift => Input::Back,
        Key::Named(NamedKey::Tab | NamedKey::ArrowDown) => Input::Forward,
        Key::Named(NamedKey::ArrowUp) => Input::Back,
        Key::Named(NamedKey::ArrowLeft) => Input::Left,
        Key::Named(NamedKey::ArrowRight) => Input::Right,
        Key::Named(NamedKey::PageUp) if in_a_screen => Input::PagePrev,
        Key::Named(NamedKey::PageUp) => Input::Shortcut(menu::Command::Backlog),
        Key::Named(NamedKey::PageDown) if in_a_screen => Input::PageNext,
        Key::Named(NamedKey::PageDown) => Input::ScrollDown,
        Key::Named(NamedKey::F8) => Input::Shortcut(menu::Command::Skip),
        Key::Named(NamedKey::F9) => Input::Shortcut(menu::Command::QSave),
        Key::Named(NamedKey::F10) => Input::Shortcut(menu::Command::QLoad),
        Key::Named(NamedKey::Insert) if location == KeyLocation::Numpad => Input::Cancel,
        Key::Character(letter) => match letter.to_lowercase().as_str() {
            "z" => Input::Confirm,
            "x" => Input::Cancel,
            "0" if location == KeyLocation::Numpad => Input::Cancel,
            "h" => Input::Hide,
            "b" => Input::Shortcut(menu::Command::Backlog),
            "s" => Input::Shortcut(menu::Command::Save),
            "l" => Input::Shortcut(menu::Command::Load),
            "c" => Input::Shortcut(menu::Command::Config),
            "t" | "e" => Input::Shortcut(menu::Command::Title),
            "a" => Input::Auto,
            "v" => Input::Voice,
            "m" => return Some(Pressed::AutoText),
            _ => return None,
        },
        _ => return None,
    };
    Some(Pressed::Input(input))
}

/// Whether a held key's repeats go on doing `input`: the moves of a cursor or a page, as the Vita's D-pad repeats.
pub const fn repeats(input: Input) -> bool {
    matches!(
        input,
        Input::Back
            | Input::Forward
            | Input::Left
            | Input::Right
            | Input::PagePrev
            | Input::PageNext
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn space_and_the_page_keys_act_on_the_screen_that_is_open() {
        let press =
            |key, in_a_screen| pressed(&Key::Named(key), KeyLocation::Standard, false, in_a_screen);
        let input = |input| Some(Pressed::Input(input));
        assert_eq!(press(NamedKey::Space, true), input(Input::Confirm));
        assert_eq!(press(NamedKey::Space, false), input(Input::Hide));
        assert_eq!(press(NamedKey::PageDown, true), input(Input::PageNext));
        assert_eq!(press(NamedKey::PageDown, false), input(Input::ScrollDown));
        assert_eq!(
            press(NamedKey::PageUp, false),
            input(Input::Shortcut(menu::Command::Backlog))
        );
    }

    #[test]
    fn a_letter_acts_with_shift_or_caps_lock_too_and_only_the_number_pads_0_cancels() {
        let press = |letter: &str, location| {
            pressed(&Key::Character(letter.into()), location, false, false)
        };
        let auto = Some(Pressed::Input(Input::Auto));
        assert_eq!(press("a", KeyLocation::Standard), auto);
        assert_eq!(press("A", KeyLocation::Standard), auto);
        assert_eq!(press("0", KeyLocation::Standard), None);
        assert_eq!(
            press("0", KeyLocation::Numpad),
            Some(Pressed::Input(Input::Cancel))
        );
    }
}

//! The system's message boxes, one at a time. The system holds one dialog, and one told to close is gone only some
//! frames later: a box asked for before then is refused, so it is asked for again at each frame.

/// How long a box is asked for again before the caller goes on without it: far past a closing dialog's frames.
const ASKED_FRAMES: u32 = 600;
/// How long a closing box is waited for.
const CLOSING_FRAMES: u32 = 300;

/// The system's dialog and the frames it is drawn over.
pub trait System {
    type Box;
    /// Opens a box with an OK button.
    fn open(&mut self, text: &str) -> Result<Self::Box, String>;
    /// Tells a box to close.
    fn close(&mut self, message: &mut Self::Box) -> Result<(), String>;
    /// Whether the box is gone, closed by the player or by [`System::close`].
    fn gone(&mut self, message: &mut Self::Box) -> Result<bool, String>;
    /// Shows one frame, and with it the dialog's next one.
    fn frame(&mut self) -> Result<(), String>;
}

/// Shows `text` until the player closes it.
pub fn tell<S: System>(system: &mut S, text: &str) -> Result<(), String> {
    let mut asked = 1;
    let mut message = loop {
        match system.open(text) {
            Ok(message) => break message,
            Err(error) if asked == ASKED_FRAMES => {
                return Err(format!("refused {asked} times: {error}"));
            }
            Err(_) => asked += 1,
        }
        system.frame()?;
    };
    while !system.gone(&mut message)? {
        system.frame()?;
    }
    Ok(())
}

/// Closes `message` and shows frames until it is gone.
pub fn close<S: System>(system: &mut S, mut message: S::Box) -> Result<(), String> {
    system.close(&mut message)?;
    for _ in 0..CLOSING_FRAMES {
        if system.gone(&mut message)? {
            return Ok(());
        }
        system.frame()?;
    }
    Err("the box does not close".to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A system whose dialog takes `closing` frames to go, and whose player presses OK after 5 frames of a box.
    struct Fake {
        closing: u32,
        /// The box up: its text, and the frames until it is gone.
        up: Option<(String, u32)>,
        shown: Vec<String>,
    }

    impl System for Fake {
        type Box = ();

        fn open(&mut self, text: &str) -> Result<(), String> {
            if self.up.is_some() {
                return Err("busy".to_owned());
            }
            self.shown.push(text.to_owned());
            self.up = Some((text.to_owned(), 5 + self.closing));
            Ok(())
        }

        fn close(&mut self, (): &mut ()) -> Result<(), String> {
            let (_, left) = self.up.as_mut().ok_or("no box")?;
            *left = self.closing;
            Ok(())
        }

        fn gone(&mut self, (): &mut ()) -> Result<bool, String> {
            Ok(self.up.is_none())
        }

        fn frame(&mut self) -> Result<(), String> {
            self.up = self
                .up
                .take()
                .filter(|(_, left)| *left > 1)
                .map(|(text, left)| (text, left - 1));
            Ok(())
        }
    }

    fn system(closing: u32) -> Fake {
        Fake {
            closing,
            up: None,
            shown: Vec::new(),
        }
    }

    #[test]
    fn a_second_box_opens_once_the_first_is_gone() {
        let mut system = system(20);
        system.open("checking").unwrap();
        close(&mut system, ()).unwrap();
        assert!(system.up.is_none(), "gone before the caller goes on");
        tell(&mut system, "incomplete").unwrap();
        assert_eq!(system.shown, ["checking", "incomplete"]);
        assert!(system.up.is_none(), "the player closed it");
    }

    /// The box before is still going away, told to close by something that did not wait, as a dropped keyboard.
    #[test]
    fn a_refused_box_is_asked_for_again_until_it_shows() {
        let mut system = system(20);
        system.open("before").unwrap();
        tell(&mut system, "fatal").unwrap();
        assert_eq!(system.shown, ["before", "fatal"]);
    }

    #[test]
    fn a_box_never_given_ends_with_an_error() {
        let mut system = system(u32::MAX - 5);
        system.open("stuck").unwrap();
        assert!(tell(&mut system, "fatal").is_err());
        assert!(close(&mut system, ()).is_err());
    }
}

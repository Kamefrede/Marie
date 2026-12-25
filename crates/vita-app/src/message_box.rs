//! The system's message boxes. The system holds one dialog, and a dialog told to close is gone only some frames later.
//! A box requested before then is refused, so it is requested again on each frame.

const ASKED_FRAMES: u32 = 600;

pub trait System {
    type Box;
    fn open(&mut self, text: &str) -> Result<Self::Box, String>;
    fn gone(&mut self, message: &mut Self::Box) -> Result<bool, String>;
    fn frame(&mut self) -> Result<(), String>;
}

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

#[cfg(test)]
mod tests {
    use super::*;

    struct Fake {
        closing: u32,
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
    }
}

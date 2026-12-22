//! Checks shared by the flow tests.

use engine::{Engine, Pictures};
use format::exec::Exec;
use gfx::TextureId;
use trace::{Event, Sink};

#[derive(Default)]
struct Events(Vec<String>);

impl Sink for Events {
    fn event(&mut self, event: &Event<'_>) {
        self.0.push(format!("{event:?}"));
    }
}

/// Loads `save` into `played`, an engine that ran on past it, and into a fresh one, then steps both `frames` times:
/// they trace the same events, draw the same lists and play the same sounds, so nothing of the game left behind outlives the load.
pub fn a_load_starts_clean<'a>(
    exec: &'a Exec,
    mut played: Engine<'a>,
    save: &[u8],
    frames: u64,
    pictures: &mut impl Pictures,
) {
    let mut fresh = Engine::new(exec, Vec::new(), TextureId(0)).unwrap();
    for engine in [&mut played, &mut fresh] {
        let loaded = saves::Save::from_bytes(save).unwrap();
        engine.load(loaded, pictures).unwrap();
    }
    steps_alike(&mut played, &mut fresh, frames, pictures);
}

/// Steps `left` and `right` `frames` times: they trace the same events, draw the same lists and play the same sounds.
pub fn steps_alike<'a>(
    left: &mut Engine<'a>,
    right: &mut Engine<'a>,
    frames: u64,
    pictures: &mut impl Pictures,
) {
    for _ in 0..frames {
        let mut events = [Events::default(), Events::default()];
        let lists = [
            left.step(&mut events[0], pictures).unwrap(),
            right.step(&mut events[1], pictures).unwrap(),
        ];
        assert_eq!(left.frame, right.frame);
        assert_eq!(events[0].0, events[1].0, "frame {}: the trace", right.frame);
        assert_eq!(lists[0], lists[1], "frame {}: the draw list", right.frame);
        let audio = [&mut *left, &mut *right].map(|engine| std::mem::take(&mut engine.audio));
        assert_eq!(audio[0], audio[1], "frame {}: the audio", right.frame);
    }
}

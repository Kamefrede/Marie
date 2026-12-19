//! The frame step: the VM runs until it waits or spends its budget, the natives' commands change the scene, and the
//! scene gives the frame's draw list. Frames run at 30 per second of logical time. Waits resume by the clock
//! (scripted durations) or by input (the reader's advance, which headless runs give on the next frame).

use format::exec::Exec;
use gfx::{CaptureSlot, DrawList, TextureId};
use natives::{Command, Natives, Wait};
use scene::{Content, Layer, Micros, Scene, Tween};
use trace::Sink;
use vm::{Stop, Vm};

/// Instructions per frame before the VM yields to the frame step.
const STEP_BUDGET: u32 = 200_000;
/// The dialog `main` opens for the title screen. The reference's title starts the game by running label
/// `maliescenario` afresh (step 4's report: its trace shows none of `main@adv`'s natives after the dialog).
const TITLE_DIALOG: u32 = 441;
const OVERLAP_SLOT: CaptureSlot = CaptureSlot(0);

/// The time of frame `frame`.
#[must_use]
pub const fn frame_time(frame: u64) -> Micros {
    frame * 1_000_000 / 30
}

/// The first frame whose time is `time` or later.
#[must_use]
pub const fn first_frame_at(time: Micros) -> u64 {
    (time * 30).div_ceil(1_000_000)
}

/// Where the platform's resources come in: pictures by script name, made drawable.
pub trait Pictures {
    /// The full-screen layer for picture `name`, every tile resident.
    ///
    /// # Errors
    /// When the picture cannot be found, read or decoded.
    fn picture(&mut self, name: &str) -> Result<Layer, String>;

    /// The transition mask `name`.
    ///
    /// # Errors
    /// When the mask cannot be found, read or decoded.
    fn mask(&mut self, name: &str) -> Result<TextureId, String>;
}

/// A picture change the frame step made: when its transition starts and ends, and its picture.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Change {
    pub frame: u64,
    pub end: Micros,
    pub src: String,
}

/// Why a run stopped.
#[derive(Debug, PartialEq, Eq)]
pub enum End {
    Script,
    Unanswered,
}

pub struct Engine<'a> {
    vm: Vm<'a>,
    pub natives: Natives<'a>,
    pub scene: Scene,
    pub frame: u64,
    resume_at: Option<u64>,
    title_done: bool,
    pub changes: Vec<Change>,
    /// Picture changes the platform could not supply, with the reason.
    pub missing: Vec<(u64, String)>,
    /// Masks the platform could not supply; the change fades evenly instead, as the PC carries on without them.
    pub missing_masks: Vec<(u64, String)>,
    /// Set when the script stops; later frames draw the scene as it was left.
    pub end: Option<End>,
}

impl<'a> Engine<'a> {
    /// Starts at label `main` with `globals` set, choices answered from `picks`.
    ///
    /// # Errors
    /// When a global or the label does not exist.
    pub fn new(
        exec: &'a Exec,
        globals: &[(&str, u32)],
        picks: Vec<u32>,
        white: TextureId,
    ) -> Result<Self, String> {
        let mut vm = Vm::new(exec);
        for &(name, value) in globals {
            let variable = exec
                .variable(name)
                .ok_or_else(|| format!("exec.dat has no variable {name}"))?;
            vm.set_variable(variable.address, value)
                .map_err(|error| error.to_string())?;
        }
        vm.start_label("main").map_err(|error| error.to_string())?;
        Ok(Self {
            vm,
            natives: Natives::new(exec, picks),
            scene: Scene {
                white,
                layers: Vec::new(),
                overlap: None,
            },
            frame: 0,
            resume_at: None,
            title_done: false,
            changes: Vec::new(),
            missing: Vec::new(),
            missing_masks: Vec::new(),
            end: None,
        })
    }

    /// Runs one frame and returns its draw list.
    ///
    /// # Errors
    /// A VM error.
    pub fn step(
        &mut self,
        sink: &mut impl Sink,
        pictures: &mut impl Pictures,
    ) -> Result<DrawList, String> {
        let time = frame_time(self.frame);
        let due = self.resume_at.is_none_or(|at| self.frame >= at);
        if self.end.is_none() && due {
            self.resume_at = None;
            let stop = self
                .vm
                .run(&mut self.natives, sink, STEP_BUDGET)
                .map_err(|error| format!("frame {}: VM error {error}", self.frame))?;
            let changes_before = self.changes.len();
            self.apply(time, pictures);
            match stop {
                Stop::Wait(Wait::Transition) => {
                    let end = self.changes[changes_before..]
                        .last()
                        .map(|change| change.end);
                    self.resume_at = Some(end.map_or(self.frame + 1, first_frame_at));
                }
                Stop::Wait(Wait::Time(ms)) => {
                    let frames = u64::from(ms).div_ceil(1000 / 30).max(1);
                    self.resume_at = Some(self.frame + frames);
                }
                Stop::Wait(Wait::Dialog(TITLE_DIALOG)) if !self.title_done => {
                    self.title_done = true;
                    self.vm
                        .start_label("maliescenario")
                        .map_err(|error| error.to_string())?;
                }
                Stop::Wait(Wait::Unanswered) => self.end = Some(End::Unanswered),
                Stop::End => self.end = Some(End::Script),
                Stop::Wait(Wait::Key | Wait::Dialog(_)) | Stop::Budget => {}
            }
        }
        let list = self.scene.frame(time);
        self.frame += 1;
        Ok(list)
    }

    fn apply(&mut self, time: Micros, pictures: &mut impl Pictures) {
        for command in std::mem::take(&mut self.natives.commands) {
            match command {
                Command::LayerClear => self.scene.layers.truncate(1),
                Command::Cg { src, mask, ms } => {
                    let layer = if src == "black" {
                        Ok(Layer {
                            content: Content::Fill([0, 0, 0, 255]),
                            scale: 1.0,
                            offset: [0.0, 0.0],
                            opacity: Tween::constant(1.0),
                        })
                    } else {
                        pictures.picture(&src)
                    };
                    let layer = match layer {
                        Ok(layer) => layer,
                        Err(error) => {
                            self.missing.push((self.frame, error));
                            continue;
                        }
                    };
                    let mask = mask.and_then(|name| {
                        pictures
                            .mask(&name)
                            .map_err(|error| self.missing_masks.push((self.frame, error)))
                            .ok()
                    });
                    let duration = Micros::from(ms) * 1000;
                    self.scene.begin_overlap(time, duration, OVERLAP_SLOT, mask);
                    self.scene.layers.push(layer);
                    self.changes.push(Change {
                        frame: self.frame,
                        end: time + duration,
                        src,
                    });
                }
            }
        }
    }
}

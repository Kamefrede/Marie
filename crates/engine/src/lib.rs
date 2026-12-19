//! The frame step: the VM runs until it waits or spends its budget, the natives' commands change the scene, and the
//! scene gives the frame's draw list. Frames run at 30 per second of logical time. Waits resume by the clock
//! (scripted durations) or by input (the reader's advance, which headless runs give on the next frame).

use std::collections::BTreeMap;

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
/// The 800x600 page every picture SVG lays out in, as the platforms place it: fit to the display's width and centred
/// in the 540 px picture area 2 px below the top (architecture §2.5, an assumption).
const PAGE_SCALE: f32 = 960.0 / 800.0;
const PAGE_OFFSET: [f32; 2] = [0.0, 2.0 - 600.0f32.mul_add(PAGE_SCALE, -540.0) / 2.0];
/// The page x a character's picture SVG centres it on.
const CHARA_CENTRE: f32 = 400.0;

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

    /// Character `name` in `dress` showing `expression`, every tile resident, placed as its picture SVG places it
    /// on the page.
    ///
    /// # Errors
    /// When the picture cannot be found, read or decoded, or the platform does not draw characters yet (the
    /// default; `vita-app` has no character packs yet).
    fn chara(&mut self, name: &str, dress: &str, expression: &str) -> Result<Layer, String> {
        Err(format!(
            "character {name} {dress} {expression}: not drawn on this platform yet"
        ))
    }
}

/// A story layer: its picture as placed on the page, moved so page point `center` lies at `position`, scaled by
/// `scale` about it.
struct Story {
    base: Option<Layer>,
    center: [f32; 2],
    position: [Tween; 2],
    scale: Tween,
    opacity: Tween,
}

impl Story {
    fn end(&self) -> Micros {
        [
            &self.position[0],
            &self.position[1],
            &self.scale,
            &self.opacity,
        ]
        .iter()
        .map(|tween| tween.start + tween.duration)
        .max()
        .unwrap_or(0)
    }

    fn layer(&self, time: Micros) -> Option<Layer> {
        let base = self.base.as_ref()?;
        let scale = self.scale.at(time);
        let position = [self.position[0].at(time), self.position[1].at(time)];
        let place = |axis: usize| {
            let moved = scale.mul_add(-self.center[axis], position[axis]);
            let page = PAGE_SCALE.mul_add(moved, PAGE_OFFSET[axis]);
            scale.mul_add(base.offset[axis] - PAGE_OFFSET[axis], page)
        };
        Some(Layer {
            content: base.content.clone(),
            scale: base.scale * scale,
            offset: [place(0), place(1)],
            opacity: self.opacity,
        })
    }
}

/// A character on screen; `leaving` holds its previous pictures, drawn under the new one until `shown`'s fade ends.
struct Chara {
    name: String,
    dress: String,
    x: f32,
    shown: Layer,
    leaving: Vec<Layer>,
}

/// A tween from the value `from` holds at `time` to `to` over `ms`.
fn retarget(from: &Tween, to: f32, time: Micros, ms: u32) -> Tween {
    Tween {
        start: time,
        duration: Micros::from(ms) * 1000,
        from: from.at(time),
        to,
    }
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
    /// The `<cg>` picture under every other layer.
    back: Option<Layer>,
    stories: BTreeMap<String, Story>,
    /// Drawn in arrival order.
    charas: Vec<Chara>,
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
            back: None,
            stories: BTreeMap::new(),
            charas: Vec::new(),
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
                Stop::Wait(Wait::Layers) => {
                    let end = self.layers_end();
                    self.resume_at = Some(first_frame_at(end).max(self.frame + 1));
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
        self.scene.layers = self.compose(time);
        let list = self.scene.frame(time);
        self.frame += 1;
        Ok(list)
    }

    /// When the last running layer or character tween ends.
    fn layers_end(&self) -> Micros {
        let stories = self.stories.values().map(Story::end);
        let charas = self
            .charas
            .iter()
            .map(|chara| chara.shown.opacity.start + chara.shown.opacity.duration);
        stories.chain(charas).max().unwrap_or(0)
    }

    /// The scene's layers at `time`, bottom first: the `<cg>` picture, story layers by id, then characters.
    fn compose(&mut self, time: Micros) -> Vec<Layer> {
        for chara in &mut self.charas {
            let fade = chara.shown.opacity;
            if time >= fade.start + fade.duration {
                chara.leaving.clear();
            }
        }
        let stories = self.stories.values().filter_map(|story| story.layer(time));
        let charas = self
            .charas
            .iter()
            .flat_map(|chara| chara.leaving.iter().chain([&chara.shown]).cloned());
        self.back
            .iter()
            .cloned()
            .chain(stories)
            .chain(charas)
            .collect()
    }

    fn layer(&mut self, command: Command, time: Micros, pictures: &mut impl Pictures) {
        let Command::Layer {
            id,
            src,
            position,
            center,
            scale,
            opacity,
            ms,
        } = command
        else {
            return;
        };
        let base = match src.map(|src| pictures.picture(&src)) {
            Some(Ok(layer)) => Some(layer),
            Some(Err(error)) => {
                self.missing
                    .push((self.frame, format!("layer {id}: {error}")));
                return;
            }
            None => None,
        };
        let story = self.stories.entry(id).or_insert_with(|| {
            let centre = center.unwrap_or([0.0, 0.0]);
            Story {
                base: None,
                center: centre,
                position: centre.map(Tween::constant),
                scale: Tween::constant(1.0),
                opacity: Tween::constant(1.0),
            }
        });
        if base.is_some() {
            story.base = base;
        }
        if let Some(center) = center {
            story.center = center;
        }
        if let Some([x, y]) = position {
            story.position = [
                retarget(&story.position[0], x, time, ms),
                retarget(&story.position[1], y, time, ms),
            ];
        }
        if let Some(scale) = scale {
            story.scale = retarget(&story.scale, scale, time, ms);
        }
        if let Some(opacity) = opacity {
            story.opacity = retarget(&story.opacity, opacity, time, ms);
        }
    }

    fn chara(&mut self, command: Command, time: Micros, pictures: &mut impl Pictures) {
        let Command::Char {
            name,
            dress,
            expression,
            place,
            ms,
        } = command
        else {
            return;
        };
        let at = self.charas.iter().position(|chara| chara.name == name);
        let worn = at.map(|at| self.charas[at].dress.clone());
        let Some(dress) = dress.or(worn) else {
            self.missing
                .push((self.frame, format!("character {name}: no dress yet")));
            return;
        };
        let mut shown = match pictures.chara(&name, &dress, &expression) {
            Ok(layer) => layer,
            Err(error) => {
                self.missing.push((self.frame, error));
                return;
            }
        };
        shown.opacity = Tween {
            start: time,
            duration: Micros::from(ms) * 1000,
            from: 0.0,
            to: 1.0,
        };
        let x = place
            .or_else(|| at.map(|at| self.charas[at].x))
            .unwrap_or(CHARA_CENTRE);
        shown.offset[0] = PAGE_SCALE.mul_add(x - CHARA_CENTRE, shown.offset[0]);
        let mut leaving = Vec::new();
        if let Some(at) = at {
            let old = self.charas.remove(at);
            let mut last = old.shown;
            last.opacity = Tween::constant(last.opacity.at(time));
            leaving.extend(old.leaving);
            leaving.push(last);
            for layer in &mut leaving {
                layer.offset[0] = PAGE_SCALE.mul_add(x - old.x, layer.offset[0]);
            }
        }
        self.charas.push(Chara {
            name,
            dress,
            x,
            shown,
            leaving,
        });
    }

    fn apply(&mut self, time: Micros, pictures: &mut impl Pictures) {
        for command in std::mem::take(&mut self.natives.commands) {
            match command {
                Command::LayerClear => {
                    self.stories.clear();
                    self.charas.clear();
                }
                Command::CharClear => self.charas.clear(),
                command @ Command::Layer { .. } => self.layer(command, time, pictures),
                command @ Command::Char { .. } => self.chara(command, time, pictures),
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
                    self.back = Some(layer);
                    self.charas.clear();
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

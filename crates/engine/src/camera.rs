//! The `<layercamera>` over the stage (research/layers-and-characters.md, the PC's ortho camera `0x656ca0`).

use natives::Curve;
use scene::{Content, Ease, Layer, Micros, Tween};

use crate::{PAGE_OFFSET, PAGE_SCALE};

/// The page point the identity view centres: the middle of the 800x600 page.
const PAGE_CENTRE: [f32; 2] = [400.0, 300.0];

/// The camera: the page point at the display's centre, the zoom and the turn in degrees, each a tween the PC's animator
/// runs (`0x656af0`).
#[derive(Clone, Debug, PartialEq)]
pub struct Camera {
    pub position: [Tween; 2],
    pub zoom: Tween,
    pub rotate: Tween,
    /// How far the camera's clock runs ahead of the frame clock: the skip's extra time ([`Camera::hurry`]).
    pub ahead: Micros,
}

impl Default for Camera {
    /// The view the `<cg>` macro's `<layercamera zoom='1' rotate='0' position='400 300 -300'>` resets to.
    fn default() -> Self {
        Self {
            position: PAGE_CENTRE.map(Tween::constant),
            zoom: Tween::constant(1.0),
            rotate: Tween::constant(0.0),
            ahead: 0,
        }
    }
}

impl Camera {
    /// Tweens to `position`, `zoom` and `rotate` where given, over `ms` from `time`. Each tween runs from its animator's last
    /// target, not from where it shows now; a time of 0 jumps.
    pub fn set(
        &mut self,
        position: Option<[f32; 2]>,
        zoom: Option<f32>,
        rotate: Option<f32>,
        ms: u32,
        curve: Curve,
        time: Micros,
    ) {
        let ease = match curve {
            Curve::Linear => Ease::Linear,
            Curve::OutSine => Ease::OutSine,
            Curve::InSine => Ease::InSine,
            Curve::InOutSine => Ease::InOutSine,
        };
        let retarget = |tween: &Tween, to: f32| Tween {
            start: time + self.ahead,
            duration: Micros::from(ms) * 1000,
            from: if ms == 0 { to } else { tween.to },
            to,
            ease,
        };
        if let Some(target) = position {
            self.position = [0, 1].map(|axis| retarget(&self.position[axis], target[axis]));
        }
        if let Some(target) = zoom {
            self.zoom = retarget(&self.zoom, target);
        }
        if let Some(target) = rotate {
            self.rotate = retarget(&self.rotate, target);
        }
    }

    /// When its last tween ends on the frame clock: `<layerwait>` waits for it with the layers' (`0x65a160` takes the
    /// latest of the layers' ends and the camera's, `0x657340`).
    #[must_use]
    pub fn end(&self) -> Micros {
        let tweens = [
            &self.position[0],
            &self.position[1],
            &self.zoom,
            &self.rotate,
        ];
        let end = tweens
            .into_iter()
            .map(|tween| tween.start + tween.duration)
            .max()
            .unwrap_or(0);
        end.saturating_sub(self.ahead)
    }

    /// Moves the camera's clock `extra` further than the frame clock: the PC's animators (`0x6568d0`) read the clock
    /// `0x7e56fc`, which its frame loop (`0x53e200` -> `0x50ef10`) moves by the wall time passed, doubled while the
    /// skip check `0x5096f0` holds and doubled again under `SkipSpeedHigh` (`0x629700`). A tween's first frame still
    /// shows its start, as the PC's starts on its first evaluation.
    pub const fn hurry(&mut self, extra: Micros) {
        self.ahead += extra;
    }

    /// The view at `time` with the page moved by `shake`. The ortho view (`0x656f2b`) shows an 800/z x 450/z window of
    /// the page centred on the position (the PC's projection at frames 3548-3549 of layer-camera's run: 2/800 and 2/450
    /// at zoom 1, three times both at zoom 3), the same uniform scale as the display's page fit, turned by the camera's
    /// world `RotationZ(r) * Translation(p)`: the view applies `RotationZ(-r)`, so the page turns r counter-clockwise
    /// about the display's centre. A zoom running with a pan corrects the centre to `from + (p - from) * zE / z`, zE
    /// the zoom at the pan's end, so the pan runs straight on the display.
    fn view(&self, time: Micros, shake: [f32; 2]) -> View {
        let time = time + self.ahead;
        let zoom = self.zoom.at(time);
        let centre = self.position.map(|pan| {
            let end_zoom = self.zoom.at(pan.start + pan.duration);
            (pan.at(time) - pan.from).mul_add(end_zoom / zoom, pan.from)
        });
        View {
            zoom,
            turn: -self.rotate.at(time).to_radians(),
            looked_at: [0, 1]
                .map(|axis| PAGE_SCALE.mul_add(centre[axis] - shake[axis], PAGE_OFFSET[axis])),
            shown: [0, 1].map(|axis| PAGE_SCALE.mul_add(PAGE_CENTRE[axis], PAGE_OFFSET[axis])),
        }
    }

    /// Moves, scales and turns `layers` by the view at `time`, the page moved by `shake` page units; a crossfade's
    /// pictures move inside its slot.
    pub fn apply(&self, layers: &mut [Layer], time: Micros, shake: [f32; 2]) {
        let view = self.view(time, shake);
        for layer in layers {
            view.layer(layer);
        }
    }
}

/// The camera's view on the display: display point `d` shows at `shown + zoom * turned(d - looked_at)`.
struct View {
    zoom: f32,
    /// Radians clockwise on the display.
    turn: f32,
    looked_at: [f32; 2],
    shown: [f32; 2],
}

impl View {
    fn layer(&self, layer: &mut Layer) {
        if let Content::Crossfade(crossfade) = &mut layer.content {
            for picture in crossfade.old.iter_mut().chain(&mut crossfade.new) {
                self.layer(picture);
            }
            return;
        }
        let [x, y] = [0, 1].map(|axis| layer.offset[axis] - self.looked_at[axis]);
        let (sin, cos) = self.turn.sin_cos();
        let turned = [cos.mul_add(x, -sin * y), sin.mul_add(x, cos * y)];
        layer.scale = layer.scale.map(|scale| scale * self.zoom);
        layer.turn += self.turn;
        layer.offset = [0, 1].map(|axis| self.zoom.mul_add(turned[axis], self.shown[axis]));
    }
}

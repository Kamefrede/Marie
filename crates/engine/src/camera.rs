use natives::Curve;
use scene::{Content, Ease, Layer, Micros, Tween};

use crate::{PAGE_OFFSET, PAGE_SCALE};

const PAGE_CENTRE: [f32; 2] = [400.0, 300.0];

/// The page point at the display's centre, the zoom and the turn in degrees.
#[derive(Clone, Debug, PartialEq)]
pub struct Camera {
    pub position: [Tween; 2],
    pub zoom: Tween,
    pub rotate: Tween,
    /// How far the camera's clock runs ahead of the frame clock during a skip.
    pub ahead: Micros,
}

impl Default for Camera {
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
    /// Each tween runs from the last target, not from where it shows now, as on the PC. A time of 0 jumps.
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

    pub const fn hurry(&mut self, extra: Micros) {
        self.ahead += extra;
    }

    /// The view turns by the opposite of the camera's rotation. A zoom running with a pan corrects the centre, so the
    /// pan runs straight on the display.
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

    pub fn apply(&self, layers: &mut [Layer], time: Micros, shake: [f32; 2]) {
        let view = self.view(time, shake);
        for layer in layers {
            view.layer(layer);
        }
    }
}

/// Display point `d` shows at `shown + zoom * turned(d - looked_at)`.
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

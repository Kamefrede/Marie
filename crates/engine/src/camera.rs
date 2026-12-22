//! The `<layercamera>` over the stage (research/layers-and-characters.md, the PC's ortho camera `0x656ca0`).

use natives::Curve;
use scene::{Content, Ease, Layer, Micros, Tween};

use crate::{PAGE_OFFSET, PAGE_SCALE};

/// The page point the identity view centres: the middle of the 800x600 page.
const PAGE_CENTRE: [f32; 2] = [400.0, 300.0];

/// The camera: the page point at the display's centre and the zoom, each a tween the PC's animator runs (`0x656af0`).
#[derive(Clone, Debug, PartialEq)]
pub struct Camera {
    pub position: [Tween; 2],
    pub zoom: Tween,
}

impl Default for Camera {
    /// The view the `<cg>` macro's `<layercamera zoom='1' rotate='0' position='400 300 -300'>` resets to.
    fn default() -> Self {
        Self {
            position: PAGE_CENTRE.map(Tween::constant),
            zoom: Tween::constant(1.0),
        }
    }
}

impl Camera {
    /// Tweens to `position` and `zoom` where given, over `ms` from `time`. Each tween runs from its animator's last
    /// target, not from where it shows now; a time of 0 jumps.
    pub fn set(
        &mut self,
        position: Option<[f32; 2]>,
        zoom: Option<f32>,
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
            start: time,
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
    }

    /// The display's scale and offset at `time`, a display point `d` showing at `scale * d + offset`, with the page
    /// moved by `shake`. The ortho view shows an 800/z x 450/z window of the page centred on the position (the PC's
    /// projection at frames 3548-3549 of layer-camera's run: 2/800 and 2/450 at zoom 1, three times both at zoom
    /// 3), the same uniform scale as the display's page fit. A zoom running with a pan corrects the centre to
    /// `from + (p - from) * zE / z`, zE the zoom at the pan's end, so the pan runs straight on the display.
    fn view(&self, time: Micros, shake: [f32; 2]) -> (f32, [f32; 2]) {
        let zoom = self.zoom.at(time);
        let centre = self.position.map(|pan| {
            let end_zoom = self.zoom.at(pan.start + pan.duration);
            (pan.at(time) - pan.from).mul_add(end_zoom / zoom, pan.from)
        });
        let centre = [0, 1].map(|axis| centre[axis] - shake[axis]);
        let offset = [0, 1].map(|axis| {
            let shown = PAGE_SCALE.mul_add(PAGE_CENTRE[axis], PAGE_OFFSET[axis]);
            let looked_at = PAGE_SCALE.mul_add(centre[axis], PAGE_OFFSET[axis]);
            zoom.mul_add(-looked_at, shown)
        });
        (zoom, offset)
    }

    /// Moves and scales `layers` by the view at `time`, the page moved by `shake` page units; a crossfade's
    /// pictures move inside its slot.
    pub fn apply(&self, layers: &mut [Layer], time: Micros, shake: [f32; 2]) {
        let (zoom, offset) = self.view(time, shake);
        for layer in layers {
            view_layer(layer, zoom, offset);
        }
    }
}

fn view_layer(layer: &mut Layer, zoom: f32, offset: [f32; 2]) {
    if let Content::Crossfade(crossfade) = &mut layer.content {
        for picture in crossfade.old.iter_mut().chain(&mut crossfade.new) {
            view_layer(picture, zoom, offset);
        }
        return;
    }
    layer.scale = layer.scale.map(|scale| scale * zoom);
    layer.offset = [0, 1].map(|axis| zoom.mul_add(layer.offset[axis], offset[axis]));
}

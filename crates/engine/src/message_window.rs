//! The message window's frame art, drawn as the PC draws it: `screen/messageframe/<frame>.svg` behind the page text
//! (`research/system-screens.md`, "The message window").

use format::screen;
use gfx::Blend;
use scene::{Layer, Tween};

use crate::{Pictures, Window};

const DIR: &str = "screen/messageframe";
/// The frame the window shows before any `<msgframe src>`. **Assumed**: `novel`, whose `message` box (203, 58,
/// 868x609) holds message 173's text container [203, 58, 1069, 665].
const DEFAULT_FRAME: &str = "novel";
/// The page's logical width and the display's scale and bar, as the choice screen's (architecture §2.5).
const SCALE: f32 = 960.0 / 1024.0;
const TOP: f32 = 2.0;
/// The `SYSTEM` config's `MessageOpacity` over 100, default 80 (`0x62ada5`). **Assumed** to apply to the frame art as
/// it applies to the choice's options; the page text stays opaque.
const OPACITY: f32 = 0.8;

#[derive(Default)]
pub struct MessageWindow {
    /// Each frame's SVG by name, parsed once; `None` when it failed.
    screens: Vec<(String, Option<screen::Screen>)>,
    /// What failed to load, reported once each.
    reported: Vec<String>,
    /// The layers last drawn, so their textures stay resident.
    pub layers: Vec<Layer>,
}

impl MessageWindow {
    /// The frame art `window` shows on frame `frame`, bottom first: none while the window is hidden or `shown` is
    /// false. Pictures still loading are left out; failures join `missing` once.
    pub fn draw(
        &mut self,
        frame: u64,
        window: &Window,
        shown: bool,
        pictures: &mut impl Pictures,
        missing: &mut Vec<(u64, String)>,
    ) -> &[Layer] {
        self.layers.clear();
        if window.hidden || !shown {
            return &self.layers;
        }
        let name = window.frame.as_deref().unwrap_or(DEFAULT_FRAME);
        let mut report = |reported: &mut Vec<String>, error: String| {
            if !reported.contains(&error) {
                missing.push((frame, format!("message window: {error}")));
                reported.push(error);
            }
        };
        if !self.screens.iter().any(|(loaded, _)| loaded == name) {
            let path = format!("{DIR}/{name}.svg");
            match pictures.screen(&path) {
                Ok(Some(text)) => {
                    let parsed = screen::parse(&text)
                        .inspect_err(|error| report(&mut self.reported, format!("{path}: {error}")))
                        .ok();
                    self.screens.push((name.to_owned(), parsed));
                }
                Ok(None) => return &self.layers,
                Err(error) => {
                    report(&mut self.reported, error);
                    self.screens.push((name.to_owned(), None));
                }
            }
        }
        let Some(parsed) = self
            .screens
            .iter()
            .find_map(|(loaded, parsed)| (loaded == name).then_some(parsed.as_ref()))
            .flatten()
        else {
            return &self.layers;
        };
        for placed in scene::screen::resolve(parsed, |_| ("off", 0.0)) {
            let scene::screen::Paint::Picture(href) = placed.paint else {
                continue;
            };
            let picture = href.trim_start_matches("./").trim_end_matches(".png");
            let path = format!("{DIR}/{picture}.dzi");
            let picture = match pictures.screen_picture(&path) {
                Ok(Some(picture)) => picture,
                Ok(None) => continue,
                Err(error) => {
                    report(&mut self.reported, error);
                    continue;
                }
            };
            let [left, top, right, _] = placed.rect;
            self.layers.push(Layer {
                scale: picture.scale.map(|scale| (right - left) * SCALE * scale),
                offset: [left * SCALE, top.mul_add(SCALE, TOP)],
                opacity: Tween::constant(placed.opacity * OPACITY),
                blend: if placed.add {
                    Blend::Screen
                } else {
                    Blend::Alpha
                },
                content: picture.content,
            });
        }
        &self.layers
    }
}

/// The page text's colour for `<message color>`'s `name`, an SVG colour keyword as `0x65f050` parses it.
///
/// `user` and none are the player's colour setting, **assumed** white by default; a name not listed is white too.
#[must_use]
pub fn text_colour(name: Option<&str>) -> [f32; 3] {
    match name {
        Some("red") => [1.0, 0.0, 0.0],
        _ => [1.0, 1.0, 1.0],
    }
}

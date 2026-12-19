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
    /// The frame whose every picture `layers` holds: drawn again as is while the window stays shown.
    complete: Option<String>,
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
        let name = window.frame.as_deref().unwrap_or(DEFAULT_FRAME);
        if window.hidden || !shown {
            self.complete = None;
            self.layers.clear();
            return &self.layers;
        }
        if self.complete.as_deref() == Some(name) {
            return &self.layers;
        }
        self.layers.clear();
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
        let mut complete = true;
        for placed in scene::screen::resolve(parsed, |_| ("off", 0.0)) {
            let scene::screen::Paint::Picture(href) = placed.paint else {
                continue;
            };
            let picture = href.trim_start_matches("./").trim_end_matches(".png");
            let path = format!("{DIR}/{picture}.dzi");
            let picture = match pictures.screen_picture(&path) {
                Ok(Some(picture)) => picture,
                Ok(None) => {
                    complete = false;
                    continue;
                }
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
        self.complete = complete.then(|| name.to_owned());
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

#[cfg(test)]
mod tests {
    use gfx::{Blend, TextureId};
    use scene::{Content, Layer, Tile, Tween};

    use super::MessageWindow;
    use crate::{Pictures, Window};

    const FRAME: &str = "<svg width='1280px' height='720px'>
        <image id='base' x='0' y='0' width='1280' height='720' xlink:href='./base.png'/>
        </svg>";

    /// The frame art, its picture loading on the first ask; counts each ask.
    #[derive(Default)]
    struct Loading {
        asks: usize,
    }

    impl Pictures for Loading {
        fn picture(&mut self, name: &str) -> Result<Option<Layer>, String> {
            Err(format!("no picture {name}"))
        }

        fn mask(&mut self, name: &str) -> Result<Option<TextureId>, String> {
            Err(format!("no mask {name}"))
        }

        fn screen(&mut self, path: &str) -> Result<Option<String>, String> {
            assert_eq!(path, "screen/messageframe/novel.svg");
            Ok(Some(FRAME.to_owned()))
        }

        fn screen_picture(&mut self, path: &str) -> Result<Option<Layer>, String> {
            assert_eq!(path, "screen/messageframe/base.dzi");
            self.asks += 1;
            if self.asks == 1 {
                return Ok(None);
            }
            Ok(Some(Layer {
                content: Content::Picture(vec![Tile {
                    texture: TextureId(1),
                    x: 0,
                    y: 0,
                    width: 1,
                    height: 1,
                }]),
                scale: [1.0, 1.0],
                offset: [0.0, 0.0],
                opacity: Tween::constant(1.0),
                blend: Blend::Alpha,
            }))
        }
    }

    #[test]
    fn a_shown_frame_is_resolved_once_until_hidden() {
        let mut window = MessageWindow::default();
        let mut pictures = Loading::default();
        let mut missing = Vec::new();
        let shown = Window::default();
        let hidden = Window {
            hidden: true,
            ..Window::default()
        };
        let mut draw = |frame, look: &Window, pictures: &mut Loading| {
            window.draw(frame, look, true, pictures, &mut missing).len()
        };

        assert_eq!(draw(0, &shown, &mut pictures), 0, "still loading");
        assert_eq!(draw(1, &shown, &mut pictures), 1);
        assert_eq!(draw(2, &shown, &mut pictures), 1);
        assert_eq!(pictures.asks, 2, "the loaded frame is drawn again as is");

        assert_eq!(draw(3, &hidden, &mut pictures), 0);
        assert_eq!(draw(4, &shown, &mut pictures), 1);
        assert_eq!(pictures.asks, 3, "shown again, asked again");
        assert_eq!(missing, Vec::<(u64, String)>::new());
    }
}

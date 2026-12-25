//! The message window's frame art, drawn as the PC draws it: `screen/messageframe/<frame>.svg` behind the page text
//! (`research/system-screens.md`, "The message window").

use format::screen;
use gfx::Blend;
use scene::text::{Boxes, Frame};
use scene::{Layer, Micros, Tween};

use crate::dialog::Buttons;
use crate::{Pictures, Window};

const DIR: &str = "screen/messageframe";
/// The frame the window shows before any `<msgframe src>`.
///
/// The PC's engine start runs its `clear` (`0x64e250`), whose last tag is `<msgframe src='normal' visibility='hidden'>` (tall-pc-2 run 1, seq 1956-1964). A story the prologue
/// reaches sets `novel` itself.
pub const DEFAULT_FRAME: &str = "normal";
/// The box the story's own text stands in under `window`'s frame.
#[must_use]
pub fn column(window: &Window) -> scene::story::Column {
    frame_column(window.frame.as_deref().unwrap_or(DEFAULT_FRAME))
}

/// The box the story's own text stands in under the frame `name`.
#[must_use]
pub fn frame_column(name: &str) -> scene::story::Column {
    match name {
        DEFAULT_FRAME => scene::story::SHORT,
        _ => scene::story::TALL,
    }
}

/// `messages` as `window` lays them out, with `speaker` in the frame that has a name box.
#[must_use]
pub fn shown(
    messages: &[u32],
    window: &Window,
    font_size: u32,
    align: scene::text::Align,
    speaker: Option<&str>,
) -> scene::page::Shown {
    let column = column(window);
    scene::page::Shown {
        messages: messages.to_vec(),
        column,
        style: scene::story::Style::new(Some(font_size)),
        align,
        name: speaker
            .filter(|_| column == scene::story::SHORT)
            .map(str::to_owned),
    }
}

/// The page's logical width and the display's scale and bar, as the choice screen's (architecture §2.5).
const SCALE: f32 = 960.0 / 1024.0;
const TOP: f32 = 2.0;
/// The frame art's opacity once shown at a fresh install: `0x6505c0` sets frame element 4 to the window's alpha times
/// `0x6201c0()`, Config's `MessageOpacity` (getter `0x629550`) over 100, 70 as data4's `malie.ini` ships it
/// (drawlist-4 run-1 `frame_alpha`: element 4 over element 5 is 0.7 on every fade frame; the shown `novel_base` draws at
/// `dl_window` alpha 0.7). `0x6201c0` returns a float at `0x7bd318` instead when it is at least the one at `0x7a3170`:
/// what sets it is unread.
const OPACITY: f32 = 0.7;
/// The frame's close button: a move onto it shows `close_o`, a click turns the page and hides the window.
const CLOSE_ID: &str = "close_btn";
/// How long `close_over`'s `animate` runs: `close_o`'s opacity 0 to 1 over 0.2 s, frozen (both frame SVGs). The
/// frame art is resolved again on every frame until then.
const CLOSE_ANIMATE: Micros = 200_000;
/// How long the window's show and hide take: `0x661df0` tweens its alpha over `time` 0.3 (`0x3e99999a`).
pub const FADE: Micros = 300_000;

pub struct MessageWindow {
    /// Each frame's SVG by name, parsed once, and its text boxes; `None` when it failed.
    screens: Vec<(String, Option<(screen::Screen, Boxes)>)>,
    /// What failed to load, reported once each.
    reported: Vec<String>,
    /// The layers last drawn, so their textures stay resident.
    pub layers: Vec<Layer>,
    /// The frame whose every picture `layers` holds: drawn again as is while the window stays shown.
    complete: Option<String>,
    /// The frame art faded part way, while a show or hide runs.
    faded: Vec<Layer>,
    /// The window's alpha tween, as `0x661df0` builds it: from the alpha it had, to 1 (shown) or 0 (hidden), from
    /// engine time `start`, easeOutSine.
    fade: Fade,
    /// The frame art's opacity once shown, Config's `MessageOpacity` over 100.
    opacity: f32,
    /// Config's `EnableShowAnimation`: off, a show or hide lands at once, as under skip (`0x661df0` and its hide take
    /// the same branch for `0x629650` 0 as for `0x5096f0` set).
    pub animated: bool,
    /// The close button, over or not since when.
    close: Buttons<()>,
}

impl Default for MessageWindow {
    fn default() -> Self {
        Self {
            screens: Vec::new(),
            reported: Vec::new(),
            layers: Vec::new(),
            complete: None,
            faded: Vec::new(),
            fade: Fade::default(),
            opacity: OPACITY,
            animated: true,
            close: Buttons::new([()], None, 0),
        }
    }
}

#[derive(Clone, Copy)]
struct Fade {
    start: Micros,
    /// [`FADE`], or 0 for a show or hide under skip.
    length: Micros,
    from: f32,
    shown: bool,
    /// The curve: [`out_sine`], or [`in_sine`] for the player's hide.
    ease: fn(f32) -> f32,
}

impl Default for Fade {
    fn default() -> Self {
        Self {
            start: 0,
            length: 0,
            from: 0.0,
            shown: false,
            ease: out_sine,
        }
    }
}

impl Fade {
    /// The alpha at engine time `time` along its curve, which maps the fade's progress to its share of the change; `from`
    /// until the fade starts.
    fn alpha(&self, time: Micros) -> f32 {
        let to = if self.shown { 1.0 } else { 0.0 };
        if time >= self.start + self.length {
            return to;
        }
        #[expect(
            clippy::cast_precision_loss,
            reason = "the fade lasts 300,000 us, far under 2^24"
        )]
        let progress = time.saturating_sub(self.start) as f32 / self.length as f32;
        (to - self.from)
            .mul_add((self.ease)(progress), self.from)
            .clamp(0.0, 1.0)
    }
}

/// easeOutSine (`0x640080`), the window's curve.
fn out_sine(progress: f32) -> f32 {
    (progress * std::f32::consts::FRAC_PI_2).sin()
}

/// easeInSine (`0x63f280`: `b + c - c cos(t/d pi/2)`), the curve of the player's hide (reader-1 `hide1`'s tween).
fn in_sine(progress: f32) -> f32 {
    1.0 - (progress * std::f32::consts::FRAC_PI_2).cos()
}

/// easeOutExpo (`0x63f860`) in Caurina's form, `1.001 (1 - 2^(-10 t/d))`: the 1.001 overshoots just before the end,
/// which [`Fade::alpha`]'s clamp cuts as the PC's alpha does.
pub(crate) fn out_expo(progress: f32) -> f32 {
    1.001 * (1.0 - (-10.0 * progress).exp2())
}

impl MessageWindow {
    /// Starts showing (`shown`) or hiding the window at engine time `time`, from the alpha it has then, and returns
    /// when `0x661df0` would return: once the fade has run. Nothing starts when it already goes that way, as
    /// `0x661df0` returns at once when `[0x8912fc]` already equals `shown`. Under `skip` the window goes there at
    /// once: the PC at high skip turns 230 of 238 pages in 0 or 1 of its frames (dialog-26 `pc-high-frames.txt`), so
    /// its show does not wait out the fade (dialog-27). That is a read of frame counts, not of the PC's window code.
    pub fn show(&mut self, shown: bool, time: Micros, skip: bool) -> Micros {
        if self.fade.shown == shown {
            return time;
        }
        let length = if skip || !self.animated { 0 } else { FADE };
        self.fade = Fade {
            start: time,
            length,
            from: self.fade.alpha(time),
            shown,
            ease: out_sine,
        };
        time + length
    }

    /// The player's hide at a page wait: [`MessageWindow::show`]'s hide on easeInSine, as the PC's `0x3ec` runs it.
    pub fn hide_for_player(&mut self, time: Micros) {
        self.show(false, time, false);
        self.fade.ease = in_sine;
    }

    /// The frame art's alpha, before [`OPACITY`], drawn when the two tween passes before ran at `prev` and `prevprev`:
    /// the window's alpha at `prev` times element 4's, which `0x6505c0` sets from the window's alpha a pass earlier and
    /// which inherits element 5's, set the same way. The tick of the drawn frame itself comes after its draw
    /// (mask-fix-6 run 2 frames 1556-1564: the drawn `novel_base` alpha is 0.7 `v[n-2]^2 v[n-1]` over the tween's
    /// values `v`). The fade so starts slower than its easeOutSine. The PC's pass is one of its frames, so the lag is
    /// frames of whatever engine runs.
    fn art_alpha(&self, prev: Micros, prevprev: Micros) -> f32 {
        let late = self.fade.alpha(prevprev);
        self.fade.alpha(prev) * late * late
    }

    /// The page text's alpha drawn when the two tween passes before ran at `prev` and `prevprev`: the text window's
    /// own alpha, set a pass late as the frame elements', times the window's alpha (mask-fix-6 run 2: `RICHTEXT3D`
    /// draws at `v[n-2] v[n-1]`).
    #[must_use]
    pub fn text_alpha(&self, prev: Micros, prevprev: Micros) -> f32 {
        self.fade.alpha(prevprev) * self.fade.alpha(prev)
    }

    /// The frame art [`Self::draw`] last drew, faded for a draw list record between frames whose two passes before ran
    /// at `prev` and `prevprev`.
    pub fn faded_at(&self, prev: Micros, prevprev: Micros) -> impl Iterator<Item = Layer> + '_ {
        let alpha = self.art_alpha(prev, prevprev);
        self.layers.iter().map(move |layer| Layer {
            opacity: Tween::constant(layer.opacity.to * alpha),
            ..layer.clone()
        })
    }

    /// Sets the frame art's opacity to Config's `MessageOpacity` `percent`, from the next draw: the PC reads it on every
    /// tween pass (`0x6505c0`). The page text and the choice's options keep theirs (choice-opacity: options at alpha 1).
    pub fn set_opacity(&mut self, percent: u32) {
        #[expect(clippy::cast_precision_loss, reason = "at most 100")]
        let opacity = percent.min(100) as f32 / 100.0;
        if opacity.to_bits() != self.opacity.to_bits() {
            self.opacity = opacity;
            self.complete = None;
        }
    }

    /// The frame art's opacity once shown.
    #[must_use]
    pub const fn opacity(&self) -> f32 {
        self.opacity
    }

    /// When the window's latest show or hide started.
    #[must_use]
    pub const fn fade_start(&self) -> Micros {
        self.fade.start
    }

    /// Whether the window is shown or showing.
    #[must_use]
    pub const fn shown(&self) -> bool {
        self.fade.shown
    }

    /// The frame art `window` shows on frame `frame`, the two frames before at `prev` and `prevprev`, bottom first,
    /// at the window's alpha: none once it is hidden or while `allowed` is false. Pictures still loading are left out;
    /// failures join `missing` once.
    #[expect(
        clippy::too_many_arguments,
        reason = "the frame's times, look, gate and loaders"
    )]
    pub fn draw(
        &mut self,
        frame: u64,
        prev: Micros,
        prevprev: Micros,
        window: &Window,
        allowed: bool,
        pictures: &mut impl Pictures,
        missing: &mut Vec<(u64, String)>,
    ) -> &[Layer] {
        let alpha = self.art_alpha(prev, prevprev);
        // A show's first frame keeps its art at alpha 0: a record between it and the next frame fades it in.
        if !allowed || (alpha <= 0.0 && !self.fade.shown) {
            self.complete = None;
            self.layers.clear();
            return &self.layers;
        }
        self.resolve(frame, window, pictures, missing);
        if alpha >= 1.0 {
            return &self.layers;
        }
        self.faded.clone_from(&self.layers);
        for layer in &mut self.faded {
            layer.opacity = Tween::constant(layer.opacity.to * alpha);
        }
        &self.faded
    }

    /// The frame art of `window` at its full alpha; none while a picture of it loads.
    pub fn whole_art(
        &mut self,
        frame: u64,
        window: &Window,
        pictures: &mut impl Pictures,
        missing: &mut Vec<(u64, String)>,
    ) -> Option<Vec<Layer>> {
        self.resolve(frame, window, pictures, missing)
            .then(|| self.layers.clone())
    }

    /// The frame's close button in display px, once `window`'s SVG is read.
    #[must_use]
    pub fn close_rect(&self, window: &Window) -> Option<[f32; 4]> {
        let name = window.frame.as_deref().unwrap_or(DEFAULT_FRAME);
        let (parsed, _) = self.parsed(name)?;
        let (_, [left, top, right, bottom], _) = scene::screen::buttons(parsed)
            .into_iter()
            .find(|(id, _, _)| *id == CLOSE_ID)?;
        Some([
            left * SCALE,
            top.mul_add(SCALE, TOP),
            right * SCALE,
            bottom.mul_add(SCALE, TOP),
        ])
    }

    /// Whether display point `x`, `y` stands on the shown window's close button.
    #[must_use]
    pub fn on_close(&self, window: &Window, x: f32, y: f32) -> bool {
        self.fade.shown
            && self
                .close_rect(window)
                .is_some_and(|[left, top, right, bottom]| {
                    (left..=right).contains(&x) && (top..=bottom).contains(&y)
                })
    }

    /// The pointer at display point `x`, `y` at `time`: true when it moved onto the close button, which plays
    /// `mouseover` (reader-4 `hide4`: `OVER`, then `mouseover.ogg`, then `close_o.dzi`).
    pub fn hover(&mut self, window: &Window, time: Micros, x: f32, y: f32) -> bool {
        let over = self.on_close(window, x, y).then_some(());
        if over != self.close.over() {
            self.complete = None;
        }
        self.close.hover(time, over)
    }

    /// Reads and parses frame `name`'s SVG once: true once it is parsed or failed, false while it loads. Failures join
    /// `missing` once.
    pub fn load(
        &mut self,
        name: &str,
        frame: u64,
        pictures: &mut impl Pictures,
        missing: &mut Vec<(u64, String)>,
    ) -> bool {
        if self.screens.iter().any(|(loaded, _)| loaded == name) {
            return true;
        }
        let path = svg_path(name);
        let parsed = match pictures.screen(&path) {
            Ok(Some(text)) => screen::parse(&text)
                .map(|parsed| {
                    let boxes = boxes(&parsed);
                    (parsed, boxes)
                })
                .map_err(|error| format!("{path}: {error}")),
            Ok(None) => return false,
            Err(error) => Err(error),
        };
        if let Err(error) = &parsed {
            self.report(frame, error.clone(), missing);
        }
        self.screens.push((name.to_owned(), parsed.ok()));
        true
    }

    fn report(&mut self, frame: u64, error: String, missing: &mut Vec<(u64, String)>) {
        if !self.reported.contains(&error) {
            missing.push((frame, format!("message window: {error}")));
            self.reported.push(error);
        }
    }

    fn parsed(&self, name: &str) -> Option<&(screen::Screen, Boxes)> {
        self.screens
            .iter()
            .find_map(|(loaded, parsed)| (loaded == name).then_some(parsed.as_ref()))
            .flatten()
    }

    /// Where `window`'s frame lays out text: its SVG's boxes once read, the `novel` message box and no name box
    /// before.
    #[must_use]
    pub fn boxes(&self, window: &Window) -> Boxes {
        let name = window.frame.as_deref().unwrap_or(DEFAULT_FRAME);
        self.parsed(name).map_or(
            Boxes {
                message: scene::text::MESSAGE,
                name: None,
            },
            |(_, boxes)| *boxes,
        )
    }

    /// Fills `layers` with `window`'s frame art, unless they already hold all of it.
    fn resolve(
        &mut self,
        frame: u64,
        window: &Window,
        pictures: &mut impl Pictures,
        missing: &mut Vec<(u64, String)>,
    ) -> bool {
        let name = window.frame.as_deref().unwrap_or(DEFAULT_FRAME);
        if self.complete.as_deref() == Some(name) {
            return true;
        }
        self.layers.clear();
        if !self.load(name, frame, pictures, missing) {
            return false;
        }
        let Some((parsed, _)) = self.parsed(name) else {
            return true;
        };
        let time = crate::frame_time(frame);
        let (close, since) = self.close.state((), time, true);
        #[expect(
            clippy::cast_precision_loss,
            reason = "a state's age in seconds, well under f32's exact range"
        )]
        let seconds = since as f32 / 1e6;
        let placed: Vec<(String, [f32; 4], f32, bool)> = scene::screen::resolve(parsed, |id| {
            if id == CLOSE_ID {
                (close, seconds)
            } else {
                ("off", 0.0)
            }
        })
        .into_iter()
        .filter_map(|placed| match placed.paint {
            scene::screen::Paint::Picture(href) => {
                Some((href.to_owned(), placed.rect, placed.opacity, placed.add))
            }
            scene::screen::Paint::Fill(_) | scene::screen::Paint::Text { .. } => None,
        })
        .collect();
        let mut complete = true;
        for (href, rect, opacity, add) in placed {
            let picture = href.trim_start_matches("./").trim_end_matches(".png");
            let path = format!("{DIR}/{picture}.dzi");
            let picture = match pictures.screen_picture(&path) {
                Ok(Some(picture)) => picture,
                Ok(None) => {
                    complete = false;
                    continue;
                }
                Err(error) => {
                    self.report(frame, error, missing);
                    continue;
                }
            };
            let [left, top, right, _] = rect;
            self.layers.push(Layer {
                scale: picture.scale.map(|scale| (right - left) * SCALE * scale),
                turn: 0.0,
                offset: [left * SCALE, top.mul_add(SCALE, TOP)],
                opacity: Tween::constant(opacity * self.opacity),
                blend: if add { Blend::Screen } else { Blend::Alpha },
                content: picture.content,
                filter: None,
                standard: None,
            });
        }
        let animating = close != "off" && since < CLOSE_ANIMATE;
        self.complete = (complete && !animating).then(|| name.to_owned());
        complete
    }
}

/// Frame `name`'s SVG, below `data/`.
#[must_use]
pub fn svg_path(name: &str) -> String {
    format!("{DIR}/{name}.svg")
}

/// The frame's `ui:custom` `message` and `name` boxes, in the 1280x720 art's units the PC lays text out in.
fn boxes(parsed: &screen::Screen) -> Boxes {
    let custom = |id| match screen::find(&parsed.nodes, id).map(|node| &node.kind) {
        Some(screen::Kind::Custom { rect }) => {
            #[expect(clippy::cast_possible_truncation, reason = "whole-pixel boxes")]
            let rect = rect.map(|value| value as i32);
            Some(Frame::from_box(rect))
        }
        _ => None,
    };
    Boxes {
        message: custom("message").unwrap_or(scene::text::MESSAGE),
        name: custom("name"),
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

    use scene::text::Frame;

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

        fn mask(&mut self, name: &str) -> Result<Option<scene::Mask>, crate::MaskError> {
            Err(crate::MaskError::Failed(format!("no mask {name}")))
        }

        fn screen(&mut self, path: &str) -> Result<Option<String>, String> {
            assert_eq!(path, "screen/messageframe/normal.svg");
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
                    shown: [1, 1],
                    border: 0,
                }]),
                scale: [1.0, 1.0],
                turn: 0.0,
                offset: [0.0, 0.0],
                opacity: Tween::constant(1.0),
                blend: Blend::Alpha,
                filter: None,
                standard: None,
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
        window.show(true, 0, false);
        let mut draw = |frame, look: &Window, pictures: &mut Loading| {
            window
                .draw(
                    frame,
                    300_000,
                    266_667,
                    look,
                    !look.hidden,
                    pictures,
                    &mut missing,
                )
                .len()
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

    /// The player's hide runs easeInSine (`0x63f280`), slow then fast; the show after it easeOutSine again.
    #[test]
    fn the_players_hide_fades_on_an_in_sine_and_its_show_on_an_out_sine() {
        let mut window = MessageWindow::default();
        window.show(true, 0, true);
        window.hide_for_player(1_000_000);
        let half = window.fade.alpha(1_150_000);
        assert!(
            (half - std::f32::consts::FRAC_1_SQRT_2).abs() < 1e-3,
            "1 - (1 - cos(pi/4)): {half}"
        );
        let early = window.fade.alpha(1_090_000);
        assert!(early > 0.88, "slow at first: {early}");
        window.show(true, 2_000_000, false);
        let shown = window.fade.alpha(2_090_000);
        assert!(shown > 0.45, "fast at first: {shown}");
    }

    #[test]
    fn show_and_hide_fade_over_300_ms_on_an_out_sine() {
        let mut window = MessageWindow::default();
        assert!(
            (window.fade.alpha(0)).abs() < f32::EPSILON,
            "hidden before any segment"
        );

        window.show(true, 1_000_000, false);
        let alpha = |window: &MessageWindow, ms: u64| window.fade.alpha(1_000_000 + ms * 1000);
        assert!(alpha(&window, 0).abs() < 1e-6);
        assert!((alpha(&window, 150) - 0.707).abs() < 1e-3, "sin(pi/4)");
        assert!((alpha(&window, 300) - 1.0).abs() < 1e-6);

        window.show(true, 1_100_000, false);
        assert!(
            (alpha(&window, 150) - 0.707).abs() < 1e-3,
            "showing again starts nothing"
        );

        window.show(false, 1_150_000, false);
        assert!(
            (alpha(&window, 150) - 0.707).abs() < 1e-3,
            "the hide starts from the alpha it had"
        );
        assert!(alpha(&window, 450).abs() < 1e-6);
    }

    #[test]
    fn a_frame_lays_out_text_in_its_svg_message_and_name_boxes() {
        let svg = "<svg width='640px' height='360px'><g transform='scale(0.8)'>
            <ui:custom id='message' x='203' y='485' width='868' height='160'/>
            <ui:custom id='name' x='203' y='444' width='290' height='27'/>
            </g></svg>";
        let parsed = format::screen::parse(svg).expect("frame SVG");
        let boxes = super::boxes(&parsed);
        let rect = |frame: Frame| {
            [
                frame.left,
                frame.top,
                frame.left + frame.wrap,
                frame.top + frame.height,
            ]
        };
        assert_eq!(
            rect(boxes.message),
            [203, 485, 1069, 643],
            "the PC's normal container"
        );
        assert_eq!(
            boxes.name.map(rect),
            Some([203, 444, 491, 469]),
            "the PC's name box"
        );
    }

    #[test]
    fn a_fading_window_draws_its_frame_slow_first_then_at_0_7() {
        let mut window = MessageWindow::default();
        let mut pictures = Loading { asks: 1 };
        let mut missing = Vec::new();
        let look = Window::default();
        window.show(true, 0, false);

        let mut opacity =
            |window: &mut MessageWindow, frame, time, prev, pictures: &mut Loading| {
                window
                    .draw(frame, time, prev, &look, true, pictures, &mut missing)
                    .first()
                    .map_or(0.0, |layer| layer.opacity.to)
            };
        // mask-fix-6 run 2 frames 1556-1559: passes 3, 6, 10 and 13 ms into the show, tween values 0.015707, 0.031411,
        // 0.052336, 0.068015. Frame 1558 draws `novel_base` at 5.4248e-6 and the page text at 0.00049338, on the
        // passes of frames 1556 and 1557; frame 1559 the text at 0.0016439.
        let first = opacity(&mut window, 0, 6_000, 3_000, &mut pictures);
        assert!((first - 5.4248e-6).abs() < 1e-8, "{first}");
        let text = window.text_alpha(6_000, 3_000);
        assert!((text - 0.000_493_38).abs() < 1e-7, "{text}");
        let text = window.text_alpha(10_000, 6_000);
        assert!((text - 0.001_643_9).abs() < 1e-7, "{text}");
        // drawlist-4 run-1 frame 975: its two passes before 118 ms and 126 ms into the fade, tween values 0.5793 then
        // 0.6129, draw `novel_base` at 0.14397 and the page text at 0.5793 x 0.6129.
        let pc = opacity(&mut window, 0, 126_000, 118_000, &mut pictures);
        assert!((pc - 0.14397).abs() < 1e-4, "{pc}");
        let text = window.text_alpha(126_000, 118_000);
        let pc_text = 0.5793_f32 * 0.6129;
        assert!((text - pc_text).abs() < 1e-4, "{text}");
        // Live at 30 fps the passes before are the two frames before.
        let half = opacity(&mut window, 1, 150_000, 116_667, &mut pictures);
        let (now, late) = (super::out_sine(0.5), super::out_sine(116_667.0 / 300_000.0));
        let expected = 0.7 * late * late * now;
        assert!((half - expected).abs() < 1e-6, "{half}");
        assert!(half < 0.21, "well under easeOutSine's 0.7 x 0.707: {half}");
        let whole = opacity(&mut window, 2, 333_333, 300_000, &mut pictures);
        assert!(
            (whole - 0.7).abs() < 1e-6,
            "drawlist-4 run-1 frame 994: 0.70000"
        );
        // Config's window slider moves the shown art at the next draw.
        window.set_opacity(40);
        let lighter = opacity(&mut window, 3, 366_667, 333_333, &mut pictures);
        assert!((lighter - 0.4).abs() < 1e-6, "MessageOpacity 40: {lighter}");
        let refused = window.draw(
            4,
            333_333,
            300_000,
            &look,
            false,
            &mut pictures,
            &mut missing,
        );
        assert!(refused.is_empty(), "not at the title");
    }

    #[test]
    fn a_show_draws_its_art_from_its_first_frame_so_a_record_after_it_fades_in() {
        let mut window = MessageWindow::default();
        let mut pictures = Loading { asks: 1 };
        let mut missing = Vec::new();
        window.show(true, 1_000_000, false);
        let drawn = window.draw(
            0,
            1_000_000,
            966_667,
            &Window::default(),
            true,
            &mut pictures,
            &mut missing,
        );
        assert_eq!(drawn.first().map(|layer| layer.opacity.to), Some(0.0));
        let record: Vec<f32> = window
            .faded_at(1_126_000, 1_118_000)
            .map(|layer| layer.opacity.to)
            .collect();
        assert_eq!(record.len(), 1);
        assert!((record[0] - 0.14397).abs() < 1e-4, "{record:?}");
    }

    #[test]
    fn the_page_text_fades_out_with_the_window_passes_late() {
        let mut window = MessageWindow::default();
        window.show(true, 0, false);
        assert!((window.text_alpha(333_333, 300_000) - 1.0).abs() < 1e-6);
        window.show(false, 1_000_000, false);
        let text = window.text_alpha(1_150_000, 1_116_667);
        let (now, late) = (
            1.0 - super::out_sine(0.5),
            1.0 - super::out_sine(116_667.0 / 300_000.0),
        );
        let expected = now * late;
        assert!((text - expected).abs() < 1e-6, "{text}");
        assert!(window.text_alpha(1_300_000, 1_266_667).abs() < 1e-6);
    }
}

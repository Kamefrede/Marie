//! The message window's frame art, drawn as the PC draws it: `screen/messageframe/<frame>.svg` behind the page text
//! (`research/system-screens.md`, "The message window").

use format::screen;
use gfx::Blend;
use scene::text::{Boxes, Frame};
use scene::{Layer, Micros, Tween};

use crate::{Pictures, Window};

const DIR: &str = "screen/messageframe";
/// The frame the window shows before any `<msgframe src>`.
///
/// The PC's engine start runs its `clear` (`0x64e250`), whose last tag is `<msgframe src='normal' visibility='hidden'>` (tall-pc-2 run 1, seq 1956-1964). A story the prologue
/// reaches sets `novel` itself.
pub const DEFAULT_FRAME: &str = "normal";
/// The page's logical width and the display's scale and bar, as the choice screen's (architecture §2.5).
const SCALE: f32 = 960.0 / 1024.0;
const TOP: f32 = 2.0;
/// The frame art's opacity once shown: `0x6505c0` sets frame element 4 to the window's alpha times `0x6201c0()`, 0.7
/// (drawlist-4 run-1 `frame_alpha`: element 4 over element 5 is 0.7 on every fade frame; the shown `novel_base` draws at
/// `dl_window` alpha 0.7).
const OPACITY: f32 = 0.7;
/// How long the window's show and hide take: `0x661df0` tweens its alpha over `time` 0.3 (`0x3e99999a`).
const FADE: Micros = 300_000;

#[derive(Default)]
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
    /// The speaker name plate's fade and the name it shows, kept through its hide: easeOutExpo over 0.3 s, the tween
    /// default (`0x63f860`), from the frame the window's own fade ends (recorder-wine-16: `0x662600` calls the window's
    /// `0x661df0`, which returns once its fade has run, then the plate's `0x662330`).
    ///
    /// **Assumed**, the plate's open points in one place: the name glyphs show at the plate's alpha, as if composited
    /// under frame elements 6 and 7 (recorder-wine-16 logged P on those elements and the glyph colour at full alpha in
    /// 10 of 14 shows, but took no pixel capture), and so the plate shows alone for 0.3 s after the window hides.
    name_fade: Fade,
    name: Option<String>,
}

#[derive(Clone, Copy, Default)]
struct Fade {
    start: Micros,
    from: f32,
    shown: bool,
}

impl Fade {
    /// The alpha at engine time `time` along `ease`, which maps the fade's progress to its share of the change; `from`
    /// until the fade starts.
    fn alpha(&self, time: Micros, ease: fn(f32) -> f32) -> f32 {
        let to = if self.shown { 1.0 } else { 0.0 };
        if time >= self.start + FADE {
            return to;
        }
        #[expect(
            clippy::cast_precision_loss,
            reason = "the fade lasts 300,000 us, far under 2^24"
        )]
        let progress = time.saturating_sub(self.start) as f32 / FADE as f32;
        (to - self.from)
            .mul_add(ease(progress), self.from)
            .clamp(0.0, 1.0)
    }
}

/// easeOutSine (`0x640080`), the window's curve.
fn out_sine(progress: f32) -> f32 {
    (progress * std::f32::consts::FRAC_PI_2).sin()
}

/// easeOutExpo (`0x63f860`) in Caurina's form, `1.001 (1 - 2^(-10 t/d))`: the 1.001 overshoots just before the end,
/// which [`Fade::alpha`]'s clamp cuts as the PC's alpha does.
pub(crate) fn out_expo(progress: f32) -> f32 {
    1.001 * (1.0 - (-10.0 * progress).exp2())
}

impl MessageWindow {
    /// Starts showing (`shown`) or hiding the window at engine time `time`, from the alpha it has then, and returns
    /// when `0x661df0` would return: once the fade has run. Nothing starts when it already goes that way, as
    /// `0x661df0` returns at once when `[0x8912fc]` already equals `shown`. A hide hides the name plate after it.
    pub fn show(&mut self, shown: bool, time: Micros) -> Micros {
        if self.fade.shown == shown {
            return time;
        }
        self.fade = Fade {
            start: time,
            from: self.fade.alpha(time, out_sine),
            shown,
        };
        let end = time + FADE;
        if !shown {
            self.show_name(None, end);
        }
        end
    }

    /// Shows the name plate with `name`, or hides it on `None`, at engine time `time`, as the PC does at each
    /// segment's reveal start (recorder-wine-14: `name_show` on `_ms_out`'s show frame, 7 of 8 hides there too), once
    /// the window's own show has returned.
    pub fn show_name(&mut self, name: Option<&str>, time: Micros) {
        if let Some(name) = name {
            self.name = Some(name.to_owned());
        }
        let shown = name.is_some();
        if self.name_fade.shown == shown {
            return;
        }
        self.name_fade = Fade {
            start: time,
            from: self.name_fade.alpha(time, out_expo),
            shown,
        };
    }

    /// The name plate's name and alpha at engine time `time`, its own and not the window's (`0x6505c0` sets frame
    /// elements 6 and 7 to the plate's alpha alone); none while it is hidden.
    #[must_use]
    pub fn name_plate(&self, time: Micros) -> Option<(&str, f32)> {
        let alpha = self.name_fade.alpha(time, out_expo);
        let name = self.name.as_deref()?;
        (alpha > 0.0).then_some((name, alpha))
    }

    /// The frame art's alpha, before [`OPACITY`], drawn when the two tween passes before ran at `prev` and `prevprev`:
    /// the window's alpha at `prev` times element 4's, which `0x6505c0` sets from the window's alpha a pass earlier and
    /// which inherits element 5's, set the same way. The tick of the drawn frame itself comes after its draw
    /// (mask-fix-6 run 2 frames 1556-1564: the drawn `novel_base` alpha is 0.7 `v[n-2]^2 v[n-1]` over the tween's
    /// values `v`). The fade so starts slower than its easeOutSine. The PC's pass is one of its frames, so the lag is
    /// frames of whatever engine runs.
    fn art_alpha(&self, prev: Micros, prevprev: Micros) -> f32 {
        let late = self.fade.alpha(prevprev, out_sine);
        self.fade.alpha(prev, out_sine) * late * late
    }

    /// The page text's alpha drawn when the two tween passes before ran at `prev` and `prevprev`: the text window's
    /// own alpha, set a pass late as the frame elements', times the window's alpha (mask-fix-6 run 2: `RICHTEXT3D`
    /// draws at `v[n-2] v[n-1]`).
    #[must_use]
    pub fn text_alpha(&self, prev: Micros, prevprev: Micros) -> f32 {
        self.fade.alpha(prevprev, out_sine) * self.fade.alpha(prev, out_sine)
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
    ) {
        let name = window.frame.as_deref().unwrap_or(DEFAULT_FRAME);
        if self.complete.as_deref() == Some(name) {
            return;
        }
        self.layers.clear();
        if !self.load(name, frame, pictures, missing) {
            return;
        }
        let Some((parsed, _)) = self.parsed(name) else {
            return;
        };
        let placed: Vec<(String, [f32; 4], f32, bool)> =
            scene::screen::resolve(parsed, |_| ("off", 0.0))
                .into_iter()
                .filter_map(|placed| match placed.paint {
                    scene::screen::Paint::Picture(href) => {
                        Some((href.to_owned(), placed.rect, placed.opacity, placed.add))
                    }
                    scene::screen::Paint::Fill(_) => None,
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
                offset: [left * SCALE, top.mul_add(SCALE, TOP)],
                opacity: Tween::constant(opacity * OPACITY),
                blend: if add { Blend::Screen } else { Blend::Alpha },
                content: picture.content,
            });
        }
        self.complete = complete.then(|| name.to_owned());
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
        window.show(true, 0);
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

    #[test]
    fn show_and_hide_fade_over_300_ms_on_an_out_sine() {
        let mut window = MessageWindow::default();
        assert!(
            (window.fade.alpha(0, super::out_sine)).abs() < f32::EPSILON,
            "hidden before any segment"
        );

        window.show(true, 1_000_000);
        let alpha = |window: &MessageWindow, ms: u64| {
            window.fade.alpha(1_000_000 + ms * 1000, super::out_sine)
        };
        assert!(alpha(&window, 0).abs() < 1e-6);
        assert!((alpha(&window, 150) - 0.707).abs() < 1e-3, "sin(pi/4)");
        assert!((alpha(&window, 300) - 1.0).abs() < 1e-6);

        window.show(true, 1_100_000);
        assert!(
            (alpha(&window, 150) - 0.707).abs() < 1e-3,
            "showing again starts nothing"
        );

        window.show(false, 1_150_000);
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

    /// recorder-wine-16's alpha per ms for the plate's show (its hide is one minus it), from the tween's start.
    const PLATE_SHOW: [(u64, f32); 13] = [
        (0, 0.000),
        (17, 0.325),
        (33, 0.534),
        (50, 0.686),
        (67, 0.788),
        (83, 0.854),
        (100, 0.902),
        (133, 0.955),
        (167, 0.980),
        (200, 0.991),
        (233, 0.996),
        (267, 0.999),
        (300, 1.000),
    ];

    fn plate_alpha(window: &MessageWindow, time: u64) -> f32 {
        window.name_plate(time).map_or(0.0, |(_, alpha)| alpha)
    }

    #[test]
    fn the_plate_fades_on_an_out_expo_after_the_window_fades_in_and_out() {
        let mut window = MessageWindow::default();
        let shown = window.show(true, 1_000_000);
        assert_eq!(
            shown, 1_300_000,
            "the window's show returns once its fade has run"
        );
        window.show_name(Some("A"), shown);
        assert_eq!(
            window.name_plate(1_150_000),
            None,
            "nothing while the window fades in"
        );
        for (ms, alpha) in PLATE_SHOW {
            let got = plate_alpha(&window, shown + ms * 1000);
            assert!(
                (got - alpha).abs() < 1e-3,
                "show at {ms} ms: {got}, not {alpha}"
            );
        }

        let hidden = window.show(false, 2_000_000);
        assert_eq!(hidden, 2_300_000);
        assert!(
            (plate_alpha(&window, 2_150_000) - 1.0).abs() < 1e-6,
            "the plate keeps its alpha, not the window's, while the window fades out"
        );
        for (ms, alpha) in PLATE_SHOW {
            let got = plate_alpha(&window, hidden + ms * 1000);
            assert!((got - (1.0 - alpha)).abs() < 1e-3, "hide at {ms} ms: {got}");
        }
        assert_eq!(window.name_plate(hidden + 300_000), None);
    }

    #[test]
    fn the_name_plate_shows_with_a_speaker_and_hides_at_the_next_segment_without_one() {
        let mut window = MessageWindow::default();
        let shown = window.show(true, 0);
        window.show_name(Some("A"), shown);
        let plate = |window: &MessageWindow, ms: u64| {
            window
                .name_plate(ms * 1000)
                .map(|(name, alpha)| (name.to_owned(), (alpha * 1000.0).round()))
        };
        assert_eq!(plate(&window, 300), None, "fades in from nothing");
        assert_eq!(plate(&window, 600), Some(("A".to_owned(), 1000.0)));

        let shown = window.show(true, 700_000);
        assert_eq!(shown, 700_000, "an already shown window returns at once");
        window.show_name(Some("B"), shown);
        assert_eq!(
            plate(&window, 700),
            Some(("B".to_owned(), 1000.0)),
            "a new speaker swaps the name"
        );

        window.show_name(None, 800_000);
        assert_eq!(
            plate(&window, 850),
            Some(("B".to_owned(), 314.0)),
            "the hide keeps the name while it fades"
        );
        assert_eq!(plate(&window, 1100), None);
    }

    #[test]
    fn a_fading_window_draws_its_frame_slow_first_then_at_0_7() {
        let mut window = MessageWindow::default();
        let mut pictures = Loading { asks: 1 };
        let mut missing = Vec::new();
        let look = Window::default();
        window.show(true, 0);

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
        let refused = window.draw(
            3,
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
        window.show(true, 1_000_000);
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
        window.show(true, 0);
        assert!((window.text_alpha(333_333, 300_000) - 1.0).abs() < 1e-6);
        window.show(false, 1_000_000);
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

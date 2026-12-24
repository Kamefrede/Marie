//! Extra's music tab, `extra/music.svg` (research/screens.md, "Music tab" and "A track played").
//!
//! `music.csv`'s tracks show as `title_NN` pictures, three columns of ten a page, the bar under the focused row, and `prev`, `stop`, `play`,
//! `next` and the page arrows.
//!
//! A row's click focuses it and plays its track at once, silent. `play` pauses (`check`, the volume to 0 over 0.29 s,
//! then the track holds where it is) and resumes (`check`, from silence to the volume over 0.25 s). `next` and `prev`
//! fade the track out over 0.29 s, then start their row's. `stop` fades out over 0.3 s.

use scene::screen::{Paint, Placed};
use scene::{Layer, Micros, Tween};

use crate::dialog::{Dialog, to_display};
use crate::title_screen::layer;
use crate::{Audio, Input, Pictures, SystemSe};

pub const SVG: &str = "screen/extra/music.svg";
/// Rows a page: three columns of [`COLUMN`].
const PAGE: usize = 30;
const COLUMN: usize = 10;
/// The pause's fade and the skip's (`next`, `prev`): 45 to 0 a step a frame over 0.29 s (extra-3 music, 37.50 s).
const OUT: Micros = 290_000;
/// The resume's rise: 8 to 45 over 0.25 s (extra-3 music).
const RESUME_S: f32 = 0.25;
const STOP_S: f32 = 0.3;
/// A movie's close starts the held track again from its place with a 300 ms rise (extra-13, 182.24 s: `a5`).
const AFTER_MOVIE_MS: u32 = 300;
/// The bar under a row: 368×20, 21 below the row's `item` rect's top (`cursor` 84,184 under `item01` 84,163).
const BAR: [f32; 2] = [368.0, 20.0];
const BAR_DROP: f32 = 21.0;
/// `cursor`'s own size, the CG grid's (extra-3).
const CURSOR: [f32; 2] = [200.0, 116.0];
/// The root's units per 1280x720 frame unit: `music.svg`'s `scale(0.8)`.
const TO_ROOT: f32 = 0.8;
/// The glow sits 5 page px above its title: PC y 155 for 160 (extra-12), 579 for 584 (extra-13, frame 2310).
const GLOW_RISE: f32 = 5.0 * TO_ROOT;
/// The buttons the pad's focus reaches below the rows, left to right.
const BUTTONS: [&str; 4] = ["prev_btn", "stop_btn", "play_chk", "next_btn"];
const PREV_PAGE: &str = "pageprev_btn";
const NEXT_PAGE: &str = "pagenext_btn";

/// Where the pad's focus is on the tab.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Focus {
    Row,
    /// One of [`BUTTONS`], by place.
    Button(usize),
}

struct Playing {
    row: usize,
    paused: bool,
    /// Whether a movie of the movie tab holds the track where it was.
    held: bool,
    /// Whether the mixer has reported the track sounding: its end is the report going silent after.
    sounded: bool,
}

pub struct Music {
    /// Each row's `bgm/` track, `music.csv`'s fields in order.
    tracks: Vec<String>,
    dialog: Option<Dialog>,
    /// The focused row: the bar is under it.
    pub row: usize,
    pub page: usize,
    /// The row under the pointer: its title glows.
    hover: Option<usize>,
    /// The pad's focus when the tab holds it.
    pub focus: Option<Focus>,
    playing: Option<Playing>,
    /// What the mixer is asked next, and what it is asked once a fade ends.
    audio: Vec<Audio>,
    due: Option<(Micros, Audio)>,
}

/// The tracks of `music.csv`'s text: every field of every line, in order, padded to two digits as the PC opens the
/// first row's `1` as `bgm/01.ogg` (extra-3 music, 34.50 s).
#[must_use]
pub fn tracks(csv: &str) -> Vec<String> {
    csv.trim_start_matches('\u{feff}')
        .lines()
        .flat_map(|line| line.split(','))
        .map(str::trim)
        .filter(|field| !field.is_empty())
        .map(|field| format!("{field:0>2}"))
        .collect()
}

impl Music {
    /// Every place a tap takes: an id and its hit box in display pixels.
    #[must_use]
    pub fn tap_targets(&self) -> Vec<(String, [f32; 4])> {
        let rows = self.shown().filter_map(|row| {
            let [left, top, right, bottom] = self.item(row)?;
            let [left, top] = to_display([left, top]);
            let [right, bottom] = to_display([right, bottom]);
            Some((format!("row{row}"), [left, top, right, bottom]))
        });
        let buttons = self
            .dialog
            .iter()
            .flat_map(|dialog| dialog.boxes([0.0, 0.0]))
            .map(|(id, rect)| (id.to_owned(), rect));
        rows.chain(buttons).collect()
    }

    #[must_use]
    pub const fn new(tracks: Vec<String>) -> Self {
        Self {
            tracks,
            dialog: None,
            row: 0,
            page: 0,
            hover: None,
            focus: None,
            playing: None,
            audio: Vec::new(),
            due: None,
        }
    }

    /// Loads `music.svg`: whether it is ready.
    ///
    /// # Errors
    /// The file failed to load or parse.
    pub fn load(&mut self, pictures: &mut impl Pictures) -> Result<bool, String> {
        if self.dialog.is_none() {
            self.dialog = Dialog::load(pictures, SVG)?;
        }
        Ok(self.dialog.is_some())
    }

    fn pages(&self) -> usize {
        self.tracks.len().div_ceil(PAGE).max(1)
    }

    fn shown(&self) -> std::ops::Range<usize> {
        let first = self.page * PAGE;
        first..(first + PAGE).min(self.tracks.len())
    }

    /// Row `row`'s `item` rect in the root's units, left, top, right, bottom.
    fn item(&self, row: usize) -> Option<[f32; 4]> {
        self.dialog.as_ref()?.rect(&format!("item{:02}", row + 1))
    }

    /// The shown page's row under display point `x`, `y`.
    fn row_at(&self, x: f32, y: f32) -> Option<usize> {
        self.shown().find(|&row| {
            self.item(row).is_some_and(|[left, top, right, bottom]| {
                let [left, top] = to_display([left, top]);
                let [right, bottom] = to_display([right, bottom]);
                (left..right).contains(&x) && (top..bottom).contains(&y)
            })
        })
    }

    fn button_at(&self, x: f32, y: f32) -> Option<&str> {
        self.dialog.as_ref()?.hits([0.0, 0.0], x, y).next()
    }

    /// Whether a track sounds, not paused: `play` draws `play_c`.
    #[must_use]
    pub fn sounds(&self) -> bool {
        self.playing.as_ref().is_some_and(|playing| !playing.paused)
    }

    /// The row playing or paused.
    #[must_use]
    pub fn playing(&self) -> Option<usize> {
        self.playing.as_ref().map(|playing| playing.row)
    }

    /// What the mixer is asked by `time`: the inputs' asks, then a fade's end once due.
    pub fn audio(&mut self, time: Micros) -> Vec<Audio> {
        if self.due.as_ref().is_some_and(|(at, _)| time >= *at)
            && let Some((_, audio)) = self.due.take()
        {
            self.audio.push(audio);
        }
        std::mem::take(&mut self.audio)
    }

    /// Takes one input on the tab: `None` when the tab does not take it (a tab, close, Up out of the top row).
    pub fn input(&mut self, time: Micros, input: Input) -> Option<Option<SystemSe>> {
        match input {
            Input::Hover { x, y } => {
                self.hover = self.row_at(x, y);
                self.hover.map(|_| None)
            }
            Input::Tap { x, y } => {
                if let Some(row) = self.row_at(x, y) {
                    self.focus = None;
                    self.play(row);
                    return Some(None);
                }
                let id = self.button_at(x, y)?.to_owned();
                self.focus = None;
                Some(self.press(time, &id))
            }
            Input::PagePrev | Input::PageNext => {
                self.turn(input == Input::PageNext);
                Some(None)
            }
            Input::Confirm => match self.focus? {
                Focus::Row => {
                    self.play(self.row);
                    Some(None)
                }
                Focus::Button(at) => Some(self.press(time, BUTTONS[at])),
            },
            Input::Back | Input::Forward | Input::Left | Input::Right => {
                self.step(input).then_some(Some(SystemSe::Focus))
            }
            _ => None,
        }
    }

    /// A pad direction over the rows, down from a column's foot to the buttons and up from them back: whether it
    /// moved. Up out of a column's top leaves the tab.
    fn step(&mut self, input: Input) -> bool {
        let Some(focus) = self.focus else {
            return false;
        };
        let shown = self.shown();
        match (focus, input) {
            (Focus::Row, Input::Back) if self.row.is_multiple_of(COLUMN) => {
                self.focus = None;
                false
            }
            (Focus::Row, Input::Back) => {
                self.row -= 1;
                true
            }
            (Focus::Row, Input::Forward)
                if self.row % COLUMN == COLUMN - 1 || self.row + 1 >= shown.end =>
            {
                self.focus = Some(Focus::Button(2));
                true
            }
            (Focus::Row, Input::Forward) => {
                self.row += 1;
                true
            }
            (Focus::Row, Input::Left) if self.row >= shown.start + COLUMN => {
                self.row -= COLUMN;
                true
            }
            (Focus::Row, Input::Right) if self.row + COLUMN < shown.end => {
                self.row += COLUMN;
                true
            }
            (Focus::Button(_), Input::Back) => {
                self.focus = Some(Focus::Row);
                true
            }
            (Focus::Button(at), Input::Left) if at > 0 => {
                self.focus = Some(Focus::Button(at - 1));
                true
            }
            (Focus::Button(at), Input::Right) if at + 1 < BUTTONS.len() => {
                self.focus = Some(Focus::Button(at + 1));
                true
            }
            _ => false,
        }
    }

    /// Takes the pad's focus from the tab above, on the focused row.
    pub const fn enter(&mut self) {
        self.focus = Some(Focus::Row);
    }

    /// Turns the page, silent: the focus goes to the new page's first row.
    fn turn(&mut self, next: bool) {
        let pages = self.pages();
        self.page = if next {
            (self.page + 1) % pages
        } else {
            (self.page + pages - 1) % pages
        };
        self.row = self.page * PAGE;
        self.hover = None;
    }

    /// Focuses `row` and starts its track at once, at full play volume (the kind volume is Config's music).
    fn play(&mut self, row: usize) {
        let Some(track) = self.tracks.get(row) else {
            return;
        };
        self.row = row;
        self.page = row / PAGE;
        self.due = None;
        self.audio.push(start(track));
        self.playing = Some(Playing {
            row,
            paused: false,
            held: false,
            sounded: false,
        });
    }

    /// Takes the mixer's report that the music channel `sounds`: a playing track that sounded and fell silent has
    /// ended, so the focus moves to the next row, wrapping, with `focus`, and its track starts at once (extra-13,
    /// row 21 from 72.93 s). A pause or a fade under way is no end.
    pub fn tick(&mut self, sounds: bool) -> Option<SystemSe> {
        let playing = self
            .playing
            .as_mut()
            .filter(|playing| !playing.paused && !playing.held)?;
        if sounds {
            playing.sounded = true;
            return None;
        }
        if !playing.sounded || self.due.is_some() {
            return None;
        }
        let next = (playing.row + 1) % self.tracks.len().max(1);
        self.play(next);
        Some(SystemSe::Focus)
    }

    fn press(&mut self, time: Micros, id: &str) -> Option<SystemSe> {
        match id {
            "play_chk" => return self.pause_or_resume(time),
            "stop_btn" => {
                if self.playing.take().is_some() {
                    self.due = None;
                    self.audio.push(Audio::MusicStop { fade: STOP_S });
                }
            }
            "prev_btn" | "next_btn" => return self.skip(time, id == "next_btn"),
            PREV_PAGE | NEXT_PAGE => self.turn(id == NEXT_PAGE),
            _ => {}
        }
        None
    }

    /// `play`: pauses a sounding track, resumes a paused one, and starts the focused row, silent, when none plays
    /// (extra-13's PC run).
    fn pause_or_resume(&mut self, time: Micros) -> Option<SystemSe> {
        let Some(playing) = &mut self.playing else {
            self.play(self.row);
            return None;
        };
        if playing.paused {
            playing.paused = false;
            // The held channel's silence is no end: the end waits for the track to sound again.
            playing.sounded = false;
            self.due = None;
            self.audio.push(Audio::MusicHold { held: false });
            self.audio.push(Audio::Music {
                src: None,
                volume: Some(1.0),
                fade: RESUME_S,
                rise_ms: 0,
                looping: true,
            });
        } else {
            playing.paused = true;
            self.fade_and_hold(time);
        }
        Some(SystemSe::Check)
    }

    /// `next` or `prev`: the row beside the playing one (or the focused one), wrapping, silent; a sounding track
    /// fades out first. With no track playing or paused it only moves the focus, with `focus` (extra-13's PC run).
    fn skip(&mut self, time: Micros, next: bool) -> Option<SystemSe> {
        let count = self.tracks.len();
        if count == 0 {
            return None;
        }
        let from = self.playing().unwrap_or(self.row);
        let row = if next {
            (from + 1) % count
        } else {
            (from + count - 1) % count
        };
        if self.playing.is_none() {
            self.row = row;
            self.page = row / PAGE;
            return Some(SystemSe::Focus);
        }
        if !self.sounds() {
            self.play(row);
            return None;
        }
        self.row = row;
        self.page = row / PAGE;
        self.playing = Some(Playing {
            row,
            paused: false,
            held: false,
            sounded: false,
        });
        self.audio.push(fade_out());
        self.due = Some((time + OUT, start(&self.tracks[row])));
        None
    }

    /// Fades the track out and holds it at the place the fade started.
    fn fade_and_hold(&mut self, time: Micros) {
        self.audio.push(Audio::MusicMark);
        self.audio.push(fade_out());
        self.due = Some((time + OUT, Audio::MusicHold { held: true }));
    }

    /// A movie of the movie tab opens: a sounding track pauses as `play` pauses it (extra-13, 170.87 s: `pasue_time`,
    /// then 45 to 0 by 171.16 s), until [`Music::after_movie`].
    pub fn hold_for_movie(&mut self, time: Micros) {
        let Some(playing) = self.playing.as_mut().filter(|playing| !playing.paused) else {
            return;
        };
        playing.held = true;
        self.fade_and_hold(time);
    }

    /// A movie's close: the track [`Music::hold_for_movie`] held starts again from its place, rising over 300 ms
    /// (extra-13, 182.24 s: the last played track from `a3` 82562 ms with `a5` 300).
    pub fn after_movie(&mut self) {
        let Some(playing) = self.playing.as_mut().filter(|playing| playing.held) else {
            return;
        };
        playing.held = false;
        // The held channel's silence is no end: the end waits for the track to sound again.
        playing.sounded = false;
        self.due = None;
        self.audio.push(Audio::MusicHold { held: false });
        self.audio.push(Audio::Music {
            src: None,
            volume: Some(1.0),
            fade: 0.0,
            rise_ms: AFTER_MOVIE_MS,
            looping: true,
        });
    }

    /// Stops the track at once, no fade: the PC does so when a CG opens (extra-13's PC run).
    pub fn stop_now(&mut self) {
        if self.playing.take().is_some() {
            self.due = None;
            self.audio.push(Audio::MusicStop { fade: 0.0 });
        }
    }

    /// The tab's layers at `time` in the PC's order: the bar, each title (the playing one's and the pointer's glowing
    /// over it), `music_frame`, then the buttons. `found` gives a screen picture by path.
    pub fn draw(&self, time: Micros, found: &mut impl FnMut(&str) -> Option<Layer>) -> Vec<Layer> {
        let Some(dialog) = &self.dialog else {
            return Vec::new();
        };
        let mut layers = Vec::new();
        let page = f32::from(u8::try_from(self.page).unwrap_or(u8::MAX));
        let shift = page * 1280.0 * TO_ROOT;
        let mut picture =
            |name: &str, [left, top, right, bottom]: [f32; 4], opacity: f32, add: bool| {
                let rect = [left - shift, top, right - shift, bottom];
                let href = format!("./{name}.png");
                let placed = Placed {
                    paint: Paint::Picture(&href),
                    rect,
                    opacity,
                    add,
                    button: None,
                };
                if let Some(picture) = found(&dialog.picture(&href)) {
                    let mut drawn = layer(&placed, rect, Tween::constant(opacity), picture);
                    if name == "cursor" {
                        // `cursor` is the grid's 200x116 picture, stretched to the bar's 368x20.
                        let kept = (right - left) * CURSOR[1] / CURSOR[0];
                        drawn.scale[1] *= (bottom - top) / kept;
                    }
                    layers.push(drawn);
                }
            };
        if let Some([left, top, ..]) = self.item(self.row) {
            let [width, height] = BAR.map(|size| size * TO_ROOT);
            let top = BAR_DROP.mul_add(TO_ROOT, top);
            picture(
                "cursor",
                [left + shift, top, left + shift + width, top + height],
                1.0,
                false,
            );
        }
        // Every page's titles, as the PC draws them: the other pages' sit beside the view.
        for row in 0..self.tracks.len() {
            let name = format!("title_{:02}", row + 1);
            let Some(rect) = dialog.rect(&format!("{name}_n")) else {
                continue;
            };
            picture(&name, rect, 1.0, false);
            if self.playing() == Some(row) || self.hover == Some(row) {
                let [left, top, right, bottom] = rect;
                picture(
                    &name,
                    [left, top - GLOW_RISE, right, bottom - GLOW_RISE],
                    0.5,
                    true,
                );
            }
        }
        if let Some(rect) = dialog.rect("music_frame") {
            picture(
                "music_frame",
                [rect[0] + shift, rect[1], rect[2] + shift, rect[3]],
                1.0,
                false,
            );
        }
        let state = |id: &str| -> (&'static str, f32) {
            let on = id == "play_chk" && self.sounds();
            let focused = self
                .focus
                .is_some_and(|focus| matches!(focus, Focus::Button(at) if BUTTONS[at] == id));
            let name = match (on, focused) {
                (true, true) => "on_focus",
                (true, false) => "on",
                (false, true) => "off_focus",
                (false, false) => "off",
            };
            #[expect(
                clippy::cast_precision_loss,
                reason = "an animate's seconds, far below 2^24 us"
            )]
            let seconds = time as f32 / 1_000_000.0;
            (name, seconds)
        };
        for placed in dialog.resolve(state) {
            let (Paint::Picture(href), Some(_)) = (placed.paint, placed.button) else {
                continue;
            };
            if let Some(picture) = found(&dialog.picture(href)) {
                layers.push(layer(
                    &placed,
                    placed.rect,
                    Tween::constant(placed.opacity),
                    picture,
                ));
            }
        }
        layers
    }
}

fn start(track: &str) -> Audio {
    Audio::Music {
        src: Some(track.to_owned()),
        volume: Some(1.0),
        fade: 0.0,
        rise_ms: 0,
        // The PC's sound call's last argument, 0 for a track and 1 for the title's (extra-13, 72.93 s and 191.86 s).
        looping: false,
    }
}

fn fade_out() -> Audio {
    #[expect(clippy::cast_precision_loss, reason = "0.29 s of microseconds")]
    let fade = OUT as f32 / 1_000_000.0;
    Audio::Music {
        src: None,
        volume: Some(0.0),
        fade,
        rise_ms: 0,
        looping: true,
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use gfx::Blend;
    use scene::Content;

    /// Three rows in the first column, the four buttons, `play_chk` drawing `c` while on.
    pub struct Svg;

    impl Pictures for Svg {
        fn picture(&mut self, name: &str) -> Result<Option<Layer>, String> {
            Err(format!("no picture {name}"))
        }

        fn mask(&mut self, name: &str) -> Result<Option<scene::Mask>, crate::MaskError> {
            Err(crate::MaskError::Failed(format!("no mask {name}")))
        }

        fn screen(&mut self, path: &str) -> Result<Option<String>, String> {
            assert_eq!(path, SVG);
            let rows = (1..=3)
                .map(|row| {
                    let y = 163 + 47 * (row - 1);
                    format!(
                        "<rect id='item{row:02}' x='84' y='{y}' width='352' height='44'/>
                        <image id='title_{row:02}_n' x='84' y='{}' width='100' height='44' xlink:href='./title_{row:02}.png'/>",
                        y - 3
                    )
                })
                .collect::<Vec<_>>()
                .concat();
            let buttons = BUTTONS
                .iter()
                .enumerate()
                .map(|(at, id)| {
                    format!(
                        "<ui:button id='{id}' x='{}' y='650' width='182' height='50' off='#n' on='#c'/>",
                        52 + 196 * at
                    )
                })
                .collect::<Vec<_>>()
                .concat();
            Ok(Some(format!(
                "<svg width='640px' height='360px'><g transform='scale(0.8)'><defs>{rows}
                <image id='music_frame' x='0' y='96' width='1228' height='48' xlink:href='./music_frame.png'/></defs>
                {buttons}
                <g id='n'><image x='0' y='0' width='10' height='10' xlink:href='./n.png'/></g>
                <g id='c'><image x='0' y='0' width='10' height='10' xlink:href='./c.png'/></g>
                </g></svg>"
            )))
        }

        fn screen_picture(&mut self, path: &str) -> Result<Option<Layer>, String> {
            let shade = match path {
                "screen/extra/cursor.dzi" => 1,
                "screen/extra/title_01.dzi" => 11,
                "screen/extra/title_02.dzi" => 12,
                "screen/extra/title_03.dzi" => 13,
                "screen/extra/music_frame.dzi" => 2,
                "screen/extra/n.dzi" => 3,
                "screen/extra/c.dzi" => 4,
                _ => return Err(format!("no picture {path}")),
            };
            Ok(Some(Layer {
                content: Content::Fill {
                    colour: [shade, 0, 0, 255],
                    rect: [0.0; 4],
                },
                scale: [1.0, 1.0],
                turn: 0.0,
                offset: [0.0, 0.0],
                opacity: Tween::constant(1.0),
                blend: Blend::Alpha,
                filter: None,
                standard: None,
            }))
        }

        fn story_picture(&mut self, path: &str) -> Result<Option<Layer>, String> {
            Err(format!("no picture {path}"))
        }
    }

    fn music() -> Music {
        let mut music = Music::new(tracks("\u{feff}01,02,03\n"));
        assert!(music.load(&mut Svg).unwrap());
        music
    }

    /// The middle of root rect `id` on the display.
    fn tap(music: &Music, id: &str) -> Input {
        let [left, top, right, bottom] = music.dialog.as_ref().unwrap().rect(id).unwrap();
        let [x, y] = to_display([f32::midpoint(left, right), f32::midpoint(top, bottom)]);
        Input::Tap { x, y }
    }

    fn button(at: usize) -> Input {
        let left = [52.0, 248.0, 444.0, 640.0][at];
        let [x, y] = to_display([(left + 91.0) * 0.8, 675.0 * 0.8]);
        Input::Tap { x, y }
    }

    fn draws(music: &Music) -> Vec<(u8, f32, bool)> {
        let mut found = |path: &str| Svg.screen_picture(path).ok().flatten();
        music
            .draw(0, &mut found)
            .iter()
            .filter_map(|layer| match layer.content {
                Content::Fill { colour, .. } => {
                    Some((colour[0], layer.opacity.at(0), layer.blend == Blend::Screen))
                }
                _ => None,
            })
            .collect()
    }

    fn started(track: &str) -> Audio {
        super::start(track)
    }

    #[test]
    fn tracks_are_every_field_in_order() {
        assert_eq!(tracks("\u{feff}1,02,,13\r\n4\n"), ["01", "02", "13", "04"]);
    }

    /// A row's click focuses it and plays its track at once, silent; the bar and the glow follow it; `play` then
    /// draws its `on` look.
    #[test]
    fn a_rows_click_plays_its_track_at_once() {
        let mut music = music();
        assert_eq!(
            draws(&music),
            [
                (1, 1.0, false),
                (11, 1.0, false),
                (12, 1.0, false),
                (13, 1.0, false),
                (2, 1.0, false),
                (3, 1.0, false),
                (3, 1.0, false),
                (3, 1.0, false),
                (3, 1.0, false)
            ]
        );
        assert_eq!(music.input(0, tap(&music, "item02")), Some(None));
        assert_eq!(music.audio(0), [started("02")]);
        assert_eq!(
            (music.row, music.playing(), music.sounds()),
            (1, Some(1), true)
        );
        let shades: Vec<u8> = draws(&music).iter().map(|(shade, ..)| *shade).collect();
        assert_eq!(shades, [1, 11, 12, 12, 13, 2, 3, 3, 4, 3]);
    }

    /// `play` pauses with `check`: the volume to 0 over 0.29 s, then the track holds; again, it resumes with `check`
    /// from where it held, rising over 0.25 s.
    #[test]
    fn play_pauses_and_resumes() {
        let mut music = music();
        music.input(0, tap(&music, "item01"));
        music.audio(0);
        assert_eq!(
            music.input(1_000_000, button(2)),
            Some(Some(SystemSe::Check))
        );
        assert_eq!(music.audio(1_000_000), [Audio::MusicMark, fade_out()]);
        assert!(!music.sounds());
        assert_eq!(music.audio(1_289_999), []);
        assert_eq!(music.audio(1_290_000), [Audio::MusicHold { held: true }]);
        assert_eq!(
            music.input(2_000_000, button(2)),
            Some(Some(SystemSe::Check))
        );
        assert_eq!(
            music.audio(2_000_000),
            [
                Audio::MusicHold { held: false },
                Audio::Music {
                    src: None,
                    volume: Some(1.0),
                    fade: 0.25,
                    rise_ms: 0,
                    looping: true,
                }
            ]
        );
        assert!(music.sounds());
    }

    /// A track does not loop: once the mixer has reported it sounding and then silent, the focus moves to the next row
    /// with `focus` and its track starts, wrapping; a paused track's silence and a fade under way are no end.
    #[test]
    fn a_tracks_end_starts_the_next_row() {
        let mut music = music();
        music.input(0, tap(&music, "item03"));
        assert_eq!(music.audio(0), [started("03")]);
        assert_eq!(music.tick(false), None, "not open yet");
        assert_eq!(music.tick(true), None);
        assert_eq!(music.tick(false), Some(SystemSe::Focus));
        assert_eq!(music.audio(0), [started("01")]);
        assert_eq!((music.row, music.playing()), (0, Some(0)));
        assert_eq!(music.tick(true), None);
        music.input(1_000_000, button(2));
        assert_eq!(music.tick(false), None, "paused");
        music.input(2_000_000, button(2));
        assert_eq!(music.tick(false), None, "resumed, not sounding yet");
        assert_eq!(music.tick(true), None);
        assert_eq!(music.tick(false), Some(SystemSe::Focus));
    }

    /// A movie fades a sounding track out over 0.29 s and holds it, and its silence then is no end; the movie's close starts the track
    /// again from its place with a 300 ms rise (extra-13, 181.90 s). A paused track stays paused through a movie.
    #[test]
    fn a_movie_holds_the_track_and_its_close_starts_it_again_from_its_place() {
        let mut music = music();
        music.input(0, tap(&music, "item03"));
        music.audio(0);
        music.tick(true);
        music.hold_for_movie(0);
        assert_eq!(music.audio(0), [Audio::MusicMark, fade_out()]);
        assert_eq!(music.audio(OUT), [Audio::MusicHold { held: true }]);
        assert_eq!(music.tick(false), None, "held, not ended");
        music.after_movie();
        assert_eq!(
            music.audio(0),
            [
                Audio::MusicHold { held: false },
                Audio::Music {
                    src: None,
                    volume: Some(1.0),
                    fade: 0.0,
                    rise_ms: 300,
                    looping: true,
                },
            ]
        );
        assert_eq!(music.tick(false), None, "not sounding again yet");
        assert_eq!(music.tick(true), None);
        assert_eq!(
            music.tick(false),
            Some(SystemSe::Focus),
            "its end still moves on"
        );

        music.input(1_000_000, button(2));
        music.audio(2_000_000);
        music.hold_for_movie(2_000_000);
        music.after_movie();
        assert_eq!(music.audio(2_000_000), [], "a paused track stays paused");
    }

    /// `next` fades the track out over 0.29 s, then starts the next row's; `prev` wraps; `stop` fades out over 0.3 s.
    #[test]
    fn next_and_prev_fade_then_start_and_stop_fades_out() {
        let mut music = music();
        music.input(0, tap(&music, "item03"));
        music.audio(0);
        assert_eq!(music.input(0, button(3)), Some(None));
        assert_eq!(music.audio(0), [fade_out()]);
        assert_eq!(music.audio(OUT), [started("01")]);
        assert_eq!(music.row, 0);
        music.input(OUT, button(0));
        assert_eq!(music.audio(2 * OUT), [fade_out(), started("03")]);
        music.input(2 * OUT, button(1));
        assert_eq!(music.audio(2 * OUT), [Audio::MusicStop { fade: 0.3 }]);
        assert_eq!(music.playing(), None);
    }

    /// As the PC (extra-13): `play` with nothing played starts the focused row, silent; with the track stopped,
    /// `prev` and `next` only move the focus, with `focus`, wrapping; a CG's open stops the track at once.
    #[test]
    fn stopped_play_starts_the_focused_row_and_stopped_steps_only_move_the_focus() {
        let mut music = music();
        assert_eq!(music.input(0, button(2)), Some(None));
        assert_eq!(music.audio(0), [started("01")]);
        music.input(0, button(1));
        music.audio(0);
        assert_eq!(music.input(0, button(0)), Some(Some(SystemSe::Focus)));
        assert_eq!(music.audio(0), []);
        assert_eq!((music.row, music.playing()), (music.tracks.len() - 1, None));
        assert_eq!(music.input(0, button(3)), Some(Some(SystemSe::Focus)));
        assert_eq!((music.row, music.audio(0)), (0, vec![]));
        music.input(0, button(3));
        music.input(0, button(2));
        assert_eq!(music.audio(0), [started("02")]);
        music.stop_now();
        assert_eq!(music.audio(0), [Audio::MusicStop { fade: 0.0 }]);
        assert_eq!(music.playing(), None);
    }

    /// The pad: down the rows and on to the buttons, Confirm plays the focused row or presses the focused button,
    /// and Up out of the top row leaves the tab.
    #[test]
    fn the_pad_walks_the_rows_and_the_buttons() {
        let mut music = music();
        assert_eq!(music.input(0, Input::Forward), None);
        music.enter();
        assert_eq!(music.input(0, Input::Forward), Some(Some(SystemSe::Focus)));
        assert_eq!(music.input(0, Input::Confirm), Some(None));
        assert_eq!(music.audio(0), [started("02")]);
        music.input(0, Input::Forward);
        music.input(0, Input::Forward);
        assert_eq!(music.focus, Some(Focus::Button(2)));
        assert_eq!(music.input(0, Input::Confirm), Some(Some(SystemSe::Check)));
        music.input(0, Input::Back);
        assert_eq!(music.focus, Some(Focus::Row));
        music.input(0, Input::Back);
        music.input(0, Input::Back);
        assert_eq!(music.input(0, Input::Back), None);
        assert_eq!(music.focus, None);
    }
}

//! A system screen read from its SVG: the states, hit boxes and text boxes the PC reads from the file
//! (`research/screens.md`, "The design"). What a screen does with a pick is its own.

use format::screen::{self, Screen};
use scene::screen::Placed;

use crate::Pictures;

/// The page's 1024x576 units drawn at 960x540 below a 2 px bar, for every screen (architecture §2.5, an assumption
/// until the reference's title frame is captured).
pub const SCALE: f32 = 960.0 / 1024.0;
pub const TOP: f32 = 2.0;

/// Page point `x`, `y` on the display.
#[must_use]
pub fn to_display([x, y]: [f32; 2]) -> [f32; 2] {
    [x * SCALE, y.mul_add(SCALE, TOP)]
}

pub struct Dialog {
    screen: Screen,
    /// Each `ui:button` in document order: its id, its hit box in the root's units and whether it is a tab stop.
    buttons: Vec<(String, [f32; 4], bool)>,
    /// The SVG's directory, where its `./name.png` pictures sit as `name.dzi`.
    dir: String,
}

impl Dialog {
    /// The dialog in `path`, `None` while it is still loading.
    ///
    /// # Errors
    /// The file failed to load or to parse.
    pub fn load(pictures: &mut impl Pictures, path: &str) -> Result<Option<Self>, String> {
        let Some(text) = pictures.screen(path)? else {
            return Ok(None);
        };
        let screen = screen::parse(&text).map_err(|error| format!("{path}: {error}"))?;
        let dir = path.rsplit_once('/').map_or("", |(dir, _)| dir).to_owned();
        let buttons = scene::screen::buttons(&screen)
            .into_iter()
            .map(|(id, rect, tabstop)| (id.to_owned(), rect, tabstop))
            .collect();
        Ok(Some(Self {
            screen,
            buttons,
            dir,
        }))
    }

    /// The root's `width` and `height`: a template's place and step on the page.
    #[must_use]
    pub const fn size(&self) -> [f32; 2] {
        self.screen.size
    }

    /// What the dialog shows with each button in `state(button id)`.
    pub fn resolve(&self, state: impl Fn(&str) -> (&'static str, f32)) -> Vec<Placed<'_>> {
        scene::screen::resolve(&self.screen, state)
    }

    /// The picture path a placed `./name.png` href stands for.
    #[must_use]
    pub fn picture(&self, href: &str) -> String {
        let name = href.trim_start_matches("./").trim_end_matches(".png");
        format!("{}/{name}.dzi", self.dir)
    }

    /// The tab stops' button ids in document order: the pad's focus order, the first focused at open.
    pub fn tab_stops(&self) -> impl Iterator<Item = &str> {
        self.buttons
            .iter()
            .filter(|(_, _, tabstop)| *tabstop)
            .map(|(id, _, _)| id.as_str())
    }

    /// Button `index`'s hit box in document order, the dialog placed at page point `origin`, in display pixels.
    #[must_use]
    pub fn button_box(&self, [x, y]: [f32; 2], index: usize) -> Option<[f32; 4]> {
        let (_, [left, top, right, bottom], _) = self.buttons.get(index)?;
        let [left, top] = to_display([x + left, y + top]);
        let [right, bottom] = to_display([x + right, y + bottom]);
        Some([left, top, right, bottom])
    }

    /// The ids of the buttons holding display point `x`, `y`, the dialog placed at page point `origin`, in document
    /// order.
    pub fn hits(&self, origin: [f32; 2], x: f32, y: f32) -> impl Iterator<Item = &str> {
        self.buttons
            .iter()
            .enumerate()
            .filter(move |&(index, _)| {
                self.button_box(origin, index)
                    .is_some_and(|[left, top, right, bottom]| {
                        (left..right).contains(&x) && (top..bottom).contains(&y)
                    })
            })
            .map(|(_, (id, _, _))| id.as_str())
    }
}

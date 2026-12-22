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
        Ok(Some(Self { screen, dir }))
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

    /// The first button's hit box, the dialog placed at page point `origin`, in display pixels.
    #[must_use]
    pub fn button_box(&self, [x, y]: [f32; 2]) -> Option<[f32; 4]> {
        let (_, [left, top, right, bottom], _) =
            scene::screen::buttons(&self.screen).into_iter().next()?;
        let [left, top] = to_display([x + left, y + top]);
        let [right, bottom] = to_display([x + right, y + bottom]);
        Some([left, top, right, bottom])
    }

    /// Whether display point `x`, `y` is on the first button, the dialog placed at page point `origin`.
    #[must_use]
    pub fn hits(&self, origin: [f32; 2], x: f32, y: f32) -> bool {
        self.button_box(origin)
            .is_some_and(|[left, top, right, bottom]| {
                (left..right).contains(&x) && (top..bottom).contains(&y)
            })
    }
}

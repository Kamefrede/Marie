use format::splice::RENAMED_PICTURES;
use saves::system::System;

pub const CG_LIST: &str = "data/extra/cg.csv";
/// `data3`'s own list, which `data4`'s hides.
pub const AMANTES_CG_LIST: &str = "data/extra/cg.aa.csv";
pub const MOVIE_LIST: &str = "data/extra/movie.csv";
pub const MUSIC_LIST: &str = "data/extra/music.csv";
pub const SCENE_LIST: &str = "data/extra/scene.csv";
pub const STORY_LIST: &str = "data/extra/story.csv";
pub const TITLE_MOVIE: &str = "mv_101";
/// In the game's data but not in `movie.csv`.
pub const PROLOGUE_MOVIE: &str = "mv_301";
/// Variants the 18+ script draws but `cg.csv` omits.
pub const OMITTED_VARIANTS: [&str; 3] = ["82_d", "89_f", "30_d"];
/// Groups that stand in for 18+ pictures. The gallery lists them only with the 18+ scenes off.
const STAND_INS: [&str; 2] = ["322", "324"];

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Gallery {
    /// Each row's variants.
    pub cgs: Vec<Vec<String>>,
    /// The rows with the 18+ scenes off.
    pub all_ages_cgs: Vec<Vec<String>>,
    pub movies: Vec<String>,
    pub music: Vec<String>,
    pub scenes: Vec<Scene>,
    pub stories: Vec<Story>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Story {
    pub label: String,
    pub flag: String,
}

#[must_use]
pub fn stories(csv: &str) -> Vec<Story> {
    rows(csv)
        .filter_map(|row| {
            let [label, flag] = row.try_into().ok()?;
            Some(Story { label, flag })
        })
        .collect()
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Scene {
    pub label: String,
    pub picture: String,
}

/// Fields: a constant, the label, an id, the picture, the caption.
#[must_use]
pub fn scenes(csv: &str) -> Vec<Scene> {
    rows(csv)
        .filter_map(|row| {
            let label = row.get(1)?.clone();
            let picture = row.get(3)?;
            let picture = picture.rsplit('/').next().unwrap_or(picture).to_owned();
            Some(Scene { label, picture })
        })
        .collect()
}

/// Any read mark of the label opens its scene.
#[must_use]
pub fn scene_open(system: &System, label: &str) -> bool {
    system.read.iter().any(|(name, _)| name == label)
}

impl Gallery {
    /// Also returns an error for each list that did not read. Only `data3` holds [`STORY_LIST`] and
    /// [`AMANTES_CG_LIST`], so their absence is no error.
    pub fn read(
        has: impl Fn(&str) -> bool,
        read: impl Fn(&str) -> Result<Vec<u8>, String>,
    ) -> (Self, Vec<String>) {
        let mut errors = Vec::new();
        let mut text = |path: &str| match read(path) {
            Ok(bytes) => String::from_utf8_lossy(&bytes).into_owned(),
            Err(error) => {
                errors.push(error);
                String::new()
            }
        };
        let mut gallery = Self::new(&text(CG_LIST), &text(MOVIE_LIST));
        gallery.music = crate::extra_music::tracks(&text(MUSIC_LIST));
        gallery.scenes = scenes(&text(SCENE_LIST));
        if has(STORY_LIST) {
            gallery.stories = stories(&text(STORY_LIST));
        }
        if has(AMANTES_CG_LIST) {
            gallery.add_amantes_cgs(&text(AMANTES_CG_LIST));
        }
        (gallery, errors)
    }

    #[must_use]
    pub fn new(cg_csv: &str, movie_csv: &str) -> Self {
        let mut cgs: Vec<Vec<String>> = cg_rows(cg_csv).collect();
        for variant in OMITTED_VARIANTS {
            if let Some(at) = row_of_group(&cgs, group(variant))
                && let Some(row) = cgs.get_mut(at)
                && !row.iter().any(|cg| cg == variant)
            {
                row.push(variant.to_owned());
            }
        }
        let mut movies: Vec<String> = rows(movie_csv)
            .filter_map(|row| row.into_iter().next())
            .collect();
        if !movies.iter().any(|movie| movie == PROLOGUE_MOVIE) {
            movies.push(PROLOGUE_MOVIE.to_owned());
        }
        Self {
            all_ages_cgs: cgs.clone(),
            cgs,
            movies,
            music: Vec::new(),
            scenes: Vec::new(),
            stories: Vec::new(),
        }
    }

    /// A variant its group's row lacks goes to that row's end. A new group follows the row `data3` lists before it.
    fn add_amantes_cgs(&mut self, csv: &str) {
        self.join_amantes_cgs(csv);
        self.all_ages_cgs = self
            .cgs
            .iter()
            .filter(|row| !row.first().is_some_and(|cg| adult_group(group(cg))))
            .cloned()
            .collect();
        let mut next = 0;
        for variants in cg_rows(csv) {
            let Some(name) = variants.first().map(|first| group(first)) else {
                continue;
            };
            if let Some(at) = row_of_group(&self.all_ages_cgs, name) {
                next = at + 1;
            } else {
                let kept = variants.iter().map(|cg| kept_name(cg)).collect();
                self.all_ages_cgs.insert(next, kept);
                next += 1;
            }
        }
    }

    fn join_amantes_cgs(&mut self, csv: &str) {
        let mut next = 0;
        for variants in cg_rows(csv) {
            let Some(name) = variants.first().map(|first| group(first)) else {
                continue;
            };
            if STAND_INS.contains(&name) {
                continue;
            }
            if let Some(at) = row_of_group(&self.cgs, name) {
                let row = &mut self.cgs[at];
                for variant in variants {
                    if !row.contains(&variant) {
                        row.push(variant);
                    }
                }
                next = at + 1;
            } else {
                self.cgs.insert(next, variants);
                next += 1;
            }
        }
    }

    #[must_use]
    pub fn lists(&self, name: &str) -> bool {
        let cgs = self.cgs.iter().chain(&self.all_ages_cgs);
        self.movies.iter().any(|movie| movie == name) || cgs.flatten().any(|cg| cg == name)
    }

    #[must_use]
    pub fn cgs_shown(&self, adult_scenes: bool) -> &[Vec<String>] {
        if adult_scenes {
            &self.cgs
        } else {
            &self.all_ages_cgs
        }
    }
}

pub fn mark(system: &mut System, gallery: &Gallery, name: &str) -> bool {
    if system.seen.iter().any(|seen| seen == name) || !gallery.lists(name) {
        return false;
    }
    system.seen.push(name.to_owned());
    true
}

pub fn mark_scene(system: &mut System, caption: &str) -> bool {
    if caption.is_empty() || system.scenes.iter().any(|scene| scene == caption) {
        return false;
    }
    system.scenes.push(caption.to_owned());
    true
}

/// Floored, but 1 when at least one variant is seen, as on the PC.
#[must_use]
pub fn percent(system: &System, cgs: &[Vec<String>]) -> u32 {
    let variants = cgs.iter().flatten();
    let total = variants.clone().count();
    let seen = variants.filter(|cg| system.seen.contains(cg)).count();
    if total == 0 {
        return 0;
    }
    let floor = u32::try_from(seen * 100 / total).unwrap_or(100);
    if floor == 0 && seen > 0 { 1 } else { floor }
}

fn cg_rows(csv: &str) -> impl Iterator<Item = Vec<String>> + '_ {
    rows(csv)
        .map(|row| row.into_iter().skip(1).collect::<Vec<_>>())
        .filter(|variants| !variants.is_empty())
}

fn group(variant: &str) -> &str {
    variant.rsplit_once('_').map_or(variant, |(group, _)| group)
}

/// `h` and a number, as the game names the 18+ groups.
fn adult_group(name: &str) -> bool {
    name.strip_prefix('h')
        .is_some_and(|rest| rest.starts_with(|digit: char| digit.is_ascii_digit()))
}

fn kept_name(cg: &str) -> String {
    RENAMED_PICTURES
        .iter()
        .find(|(name, _)| *name == cg)
        .map_or(cg, |(_, kept)| *kept)
        .to_owned()
}

fn row_of_group(cgs: &[Vec<String>], name: &str) -> Option<usize> {
    cgs.iter()
        .position(|row| row.iter().any(|cg| group(cg) == name))
}

fn rows(csv: &str) -> impl Iterator<Item = Vec<String>> + '_ {
    csv.trim_start_matches('\u{feff}')
        .lines()
        .map(|line| {
            line.split(',')
                .map(str::trim)
                .filter(|field| !field.is_empty())
                .map(str::to_owned)
                .collect::<Vec<_>>()
        })
        .filter(|row| !row.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn story_csv_gives_a_row_per_label_and_flag() {
        let story = |label: &str, flag: &str| Story {
            label: label.to_owned(),
            flag: flag.to_owned(),
        };
        assert_eq!(
            stories("\u{feff}r_x,g_x\r\n\r\nr_alone\r\nr_y,g_y\r\n"),
            [story("r_x", "g_x"), story("r_y", "g_y")]
        );
        assert_eq!(stories(""), []);
    }

    #[test]
    fn the_gallery_reads_every_list_and_tells_the_ones_it_cannot() {
        let files = |path: &str| match path {
            CG_LIST => Ok(b"cg,ev_a1\n".to_vec()),
            MOVIE_LIST => Ok(b"mv_1\n".to_vec()),
            SCENE_LIST => Ok(b"scene,r_s,1,event/ev_s_a,caption\n".to_vec()),
            STORY_LIST => Ok(b"r_x,g_x\n".to_vec()),
            _ => Err(format!("{path} is not there")),
        };
        let (gallery, errors) = Gallery::read(|path| path != AMANTES_CG_LIST, files);
        assert!(gallery.lists("ev_a1") && gallery.lists("mv_1"));
        assert_eq!(gallery.scenes[0].label, "r_s");
        assert_eq!(gallery.stories[0].flag, "g_x");
        assert_eq!(errors, [format!("{MUSIC_LIST} is not there")]);

        let (gallery, errors) =
            Gallery::read(|path| ![STORY_LIST, AMANTES_CG_LIST].contains(&path), files);
        assert_eq!(gallery.stories, []);
        assert_eq!(errors.len(), 1);
    }

    #[test]
    fn data3s_pictures_join_the_cg_tab_and_its_percent() {
        let files = |path: &str| {
            match path {
            CG_LIST => {
                Ok(b"other,220_a,,\nother,h04_a,,\nother,250_a,,\nother,249_a,249_b,\nother,cut01,,\n".to_vec())
            }
            AMANTES_CG_LIST => Ok(
                b"cg,220_a\ncg,322_a,322_b\ncg,250_a,250_c\ncg,249_b,249_a\ncg,301_a,301_b\ncg,319_a\ncg,cut01\ncg,324_a\n"
                    .to_vec(),
            ),
            _ => Ok(Vec::new()),
        }
        };
        let (gallery, errors) = Gallery::read(|_| true, files);
        assert_eq!(errors, [""; 0]);
        assert_eq!(
            gallery.cgs,
            [
                ["220_a"].as_slice(),
                &["h04_a"],
                &["250_a", "250_c"],
                &["249_a", "249_b"],
                &["301_a", "301_b"],
                &["319_a"],
                &["cut01"],
            ]
        );

        let mut system = System::default();
        for cg in ["220_a", "h04_a", "250_a", "249_a", "249_b", "cut01"] {
            assert!(mark(&mut system, &gallery, cg));
        }
        assert_eq!(percent(&system, &gallery.cgs), 60);
        for cg in ["250_c", "301_a", "301_b", "319_a"] {
            assert!(mark(&mut system, &gallery, cg));
        }
        assert_eq!(percent(&system, &gallery.cgs), 100);
    }

    #[test]
    fn the_all_ages_cg_tab_has_the_stand_ins_and_no_18_plus_group() {
        let files = |path: &str| match path {
            CG_LIST => Ok(b"other,220_a\nother,h04_a\nother,h18_a,h18_b\nother,249_a\n".to_vec()),
            AMANTES_CG_LIST => {
                Ok(b"cg,220_a\ncg,322_a,322_b\ncg,h18_a\ncg,324_a\ncg,249_a\n".to_vec())
            }
            _ => Ok(Vec::new()),
        };
        let (gallery, _) = Gallery::read(|_| true, files);
        assert_eq!(
            gallery.cgs_shown(true),
            [
                ["220_a"].as_slice(),
                &["h04_a"],
                &["h18_a", "h18_b"],
                &["249_a"]
            ]
        );
        assert_eq!(
            gallery.cgs_shown(false),
            [
                ["220_a"].as_slice(),
                &["322_a", "322_b"],
                &["h18aa_a"],
                &["324_a"],
                &["249_a"]
            ]
        );

        let mut system = System::default();
        for cg in ["h04_a", "322_a", "h18aa_a", "220_a"] {
            assert!(mark(&mut system, &gallery, cg), "{cg}");
        }
        assert_eq!(percent(&system, gallery.cgs_shown(true)), 40);
        assert_eq!(percent(&system, gallery.cgs_shown(false)), 50);
    }
}

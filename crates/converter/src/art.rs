//! The home screen's pictures, made from the title screen of the player's own `data4.dat`: the bubble is the D of the
//! title's logo on its sky, the `LiveArea` shows the title's background, and the gate and the picture shown while the
//! game starts add the logo.

use codec::tiles::Level;
use install::Job;
use res::{Storage, Vfs};

const BACKGROUND: &str = "data/screen/title/frame.dzi";
const LOGO: &str = "data/screen/title/title.dzi";
/// Where `title.svg` puts the logo on the background.
const LOGO_AT: [i32; 2] = [264, 12];

/// The pictures by their names in a VPK, as 8-bit paletted PNGs: the home screen takes no other kind.
///
/// # Errors
/// When a picture of the title is not in the archives or cannot be decoded.
pub fn pictures(vfs: &Vfs<impl Storage>) -> Result<Vec<(&'static str, Vec<u8>)>, String> {
    let read = |dzi: &str| {
        install::source_picture(
            vfs,
            &Job {
                dzi: dzi.to_owned(),
                level: 0,
                blur: None,
            },
        )
        .map(|level| Picture::from_level(&level))
        .map_err(|error| format!("{dzi}: {error}"))
    };
    draw(&read(BACKGROUND)?, &read(LOGO)?)
}

fn draw(background: &Picture, logo: &Picture) -> Result<Vec<(&'static str, Vec<u8>)>, String> {
    let black = Picture::filled(background.width, background.height, [0.0, 0.0, 0.0, 1.0]);
    let background = &black.with(background, [0, 0]);

    let mut letter = logo.crop([20, 5], [192, 210]);
    letter.fade_right(14);
    let letter = letter.resize(384, 420);
    let bubble = background
        .crop([560, 130], [450, 450])
        .with(&letter, [40, 30])
        .resize(128, 128);

    let gate = background
        .crop([180, 0], [920, 519])
        .with(logo, [LOGO_AT[0] - 180, 70])
        .cover(280, 158);
    let title = background.with(logo, LOGO_AT).cover(960, 544);

    Ok(vec![
        ("sce_sys/icon0.png", bubble.paletted_png()?),
        ("sce_sys/pic0.png", title.paletted_png()?),
        (
            "sce_sys/livearea/contents/bg0.png",
            background.cover(840, 500).paletted_png()?,
        ),
        (
            "sce_sys/livearea/contents/startup.png",
            gate.paletted_png()?,
        ),
    ])
}

/// Premultiplied RGBA from 0 to 1, row by row.
#[derive(Clone)]
struct Picture {
    width: usize,
    height: usize,
    texels: Vec<[f32; 4]>,
}

impl Picture {
    fn filled(width: usize, height: usize, texel: [f32; 4]) -> Self {
        Self {
            width,
            height,
            texels: vec![texel; width * height],
        }
    }

    fn from_level(level: &Level) -> Self {
        let texels = level.rgba.as_chunks::<4>().0.iter();
        Self {
            width: level.width as usize,
            height: level.height as usize,
            texels: texels
                .map(|texel| {
                    let [r, g, b, a] = texel.map(|channel| f32::from(channel) / 255.0);
                    [r * a, g * a, b * a, a]
                })
                .collect(),
        }
    }

    /// The part of `size` at `at`; what lies outside the picture is transparent.
    fn crop(&self, at: [usize; 2], size: [usize; 2]) -> Self {
        let mut part = Self::filled(size[0], size[1], [0.0; 4]);
        for (y, row) in part.texels.chunks_exact_mut(size[0]).enumerate() {
            for (x, texel) in row.iter_mut().enumerate() {
                let (x, y) = (at[0] + x, at[1] + y);
                if x < self.width && y < self.height {
                    *texel = self.texels[y * self.width + x];
                }
            }
        }
        part
    }

    /// This picture with `over` drawn on it at `at`.
    fn with(&self, over: &Self, at: [i32; 2]) -> Self {
        let mut drawn = self.clone();
        let inside = |start: i32, offset: usize, end: usize| {
            start
                .checked_add_unsigned(u32::try_from(offset).ok()?)
                .and_then(|place| usize::try_from(place).ok())
                .filter(|place| *place < end)
        };
        for (row, texels) in over.texels.chunks_exact(over.width).enumerate() {
            let Some(y) = inside(at[1], row, self.height) else {
                continue;
            };
            for (column, texel) in texels.iter().enumerate() {
                let Some(x) = inside(at[0], column, self.width) else {
                    continue;
                };
                let under = &mut drawn.texels[y * self.width + x];
                *under = std::array::from_fn(|channel| {
                    under[channel].mul_add(1.0 - texel[3], texel[channel])
                });
            }
        }
        drawn
    }

    /// Fades the last `columns` out to the right edge, where a crop cuts through the next letter's flourish.
    fn fade_right(&mut self, columns: u16) {
        let width = self.width;
        for row in self.texels.chunks_exact_mut(width) {
            for (left, texel) in (0..columns).zip(row.iter_mut().rev()) {
                let kept = f32::from(left) / f32::from(columns);
                *texel = texel.map(|channel| channel * kept);
            }
        }
    }

    /// Scaled to fill `width` x `height`, the middle kept.
    fn cover(&self, width: usize, height: usize) -> Self {
        let by_width = self.height * width >= height * self.width;
        let (scaled_width, scaled_height) = if by_width {
            (width, (self.height * width).div_ceil(self.width))
        } else {
            ((self.width * height).div_ceil(self.height), height)
        };
        self.resize(scaled_width, scaled_height).crop(
            [(scaled_width - width) / 2, (scaled_height - height) / 2],
            [width, height],
        )
    }

    fn resize(&self, width: usize, height: usize) -> Self {
        self.scale_columns(width)
            .transposed()
            .scale_columns(height)
            .transposed()
    }

    fn transposed(&self) -> Self {
        let mut turned = Self::filled(self.height, self.width, [0.0; 4]);
        for (y, row) in self.texels.chunks_exact(self.width).enumerate() {
            for (x, texel) in row.iter().enumerate() {
                turned.texels[x * self.height + y] = *texel;
            }
        }
        turned
    }

    /// Scales each row to `width` through a Lanczos window of three lobes, widened when it shrinks.
    // A picture's side is far below f32's 24 bits.
    #[allow(
        clippy::cast_precision_loss,
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss
    )]
    fn scale_columns(&self, width: usize) -> Self {
        let step = self.width as f32 / width as f32;
        let stretch = step.max(1.0);
        let reach = 3.0 * stretch;
        let taps: Vec<(usize, Vec<f32>)> = (0..width)
            .map(|x| {
                let centre = (x as f32 + 0.5) * step;
                let first = (centre - reach).max(0.0) as usize;
                let last = ((centre + reach).ceil() as usize).min(self.width);
                let mut weights: Vec<f32> = (first..last)
                    .map(|from| lanczos((from as f32 + 0.5 - centre) / stretch))
                    .collect();
                let sum: f32 = weights.iter().sum();
                for weight in &mut weights {
                    *weight /= sum;
                }
                (first, weights)
            })
            .collect();
        let mut scaled = Self::filled(width, self.height, [0.0; 4]);
        let rows = self.texels.chunks_exact(self.width);
        for (to, from) in scaled.texels.chunks_exact_mut(width).zip(rows) {
            for (texel, (first, weights)) in to.iter_mut().zip(&taps) {
                for (source, weight) in from[*first..].iter().zip(weights) {
                    for (sum, channel) in texel.iter_mut().zip(source) {
                        *sum = channel.mul_add(*weight, *sum);
                    }
                }
                *texel = texel.map(|channel| channel.clamp(0.0, 1.0));
            }
        }
        scaled
    }

    /// The picture on black as an 8-bit PNG of 256 colours at most, its error spread over the neighbours
    /// (Floyd-Steinberg) so the sky shows no bands.
    fn paletted_png(&self) -> Result<Vec<u8>, String> {
        let palette = self.palette();
        let mut indices = Vec::with_capacity(self.texels.len());
        let mut below = vec![[0.0f32; 3]; self.width + 2];
        for row in self.texels.chunks_exact(self.width) {
            // Both lines hold the error of the texel at `x` in their cell `x + 1`.
            let mut here = std::mem::replace(&mut below, vec![[0.0f32; 3]; self.width + 2]);
            for (x, texel) in row.iter().enumerate() {
                let wanted: [f32; 3] = std::array::from_fn(|channel| {
                    (texel[channel] + here[x + 1][channel]).clamp(0.0, 1.0)
                });
                let index = nearest(&palette, wanted);
                for channel in 0..3 {
                    let error = (wanted[channel] - palette[index][channel]) / 16.0;
                    here[x + 2][channel] = error.mul_add(7.0, here[x + 2][channel]);
                    below[x][channel] = error.mul_add(3.0, below[x][channel]);
                    below[x + 1][channel] = error.mul_add(5.0, below[x + 1][channel]);
                    below[x + 2][channel] += error;
                }
                indices.push(u8::try_from(index).map_err(|_| "over 256 colours")?);
            }
        }

        let side = |side: usize| u32::try_from(side).map_err(|_| "a side over 4 Gi texels");
        let mut file = Vec::new();
        let mut encoder = png::Encoder::new(&mut file, side(self.width)?, side(self.height)?);
        encoder.set_color(png::ColorType::Indexed);
        encoder.set_depth(png::BitDepth::Eight);
        encoder.set_palette(palette.concat().into_iter().map(byte).collect::<Vec<u8>>());
        let mut writer = encoder.write_header().map_err(|error| error.to_string())?;
        writer
            .write_image_data(&indices)
            .and_then(|()| writer.finish())
            .map_err(|error| error.to_string())?;
        Ok(file)
    }

    /// 256 colours at most: the box of colours that spreads widest is cut at its middle texel until there are enough,
    /// and each box gives its mean.
    fn palette(&self) -> Vec<[f32; 3]> {
        let colours = self
            .texels
            .iter()
            .map(|texel| std::array::from_fn(|channel| texel[channel]))
            .collect();
        let mut boxes = vec![ColourBox::new(colours)];
        while boxes.len() < 256 {
            let widest = (0..boxes.len())
                .max_by(|&a, &b| boxes[a].spread.total_cmp(&boxes[b].spread))
                .filter(|&widest| boxes[widest].spread > 0.0);
            let Some(widest) = widest else { break };
            let halves = boxes.swap_remove(widest).cut();
            boxes.extend(halves);
        }
        boxes
            .iter()
            .map(|colours| colours.mean.map(|channel| f32::from(byte(channel)) / 255.0))
            .collect()
    }
}

struct ColourBox {
    colours: Vec<[f32; 3]>,
    mean: [f32; 3],
    /// The channel that varies most, and the sum of its squared distances to the mean.
    channel: usize,
    spread: f32,
}

impl ColourBox {
    // A picture holds far fewer texels than f32's 24 bits count.
    #[allow(clippy::cast_precision_loss)]
    fn new(colours: Vec<[f32; 3]>) -> Self {
        let mean = std::array::from_fn(|channel| {
            let sum: f64 = colours.iter().map(|c| f64::from(c[channel])).sum();
            #[allow(clippy::cast_possible_truncation)]
            let mean = (sum / colours.len() as f64) as f32;
            mean
        });
        let spreads: [f32; 3] = std::array::from_fn(|channel| {
            let distance = |colour: &[f32; 3]| (colour[channel] - mean[channel]).powi(2);
            colours.iter().map(distance).sum()
        });
        // A mean's rounding leaves a flat box a little spread.
        let same = colours.iter().all(|colour| {
            let first = colours[0].map(f32::to_bits);
            colour.map(f32::to_bits) == first
        });
        let channel = (0..3)
            .max_by(|&a, &b| spreads[a].total_cmp(&spreads[b]))
            .unwrap_or(0);
        Self {
            mean,
            channel,
            spread: if same { 0.0 } else { spreads[channel] },
            colours,
        }
    }

    fn cut(mut self) -> [Self; 2] {
        let channel = self.channel;
        let middle = self.colours.len() / 2;
        self.colours
            .select_nth_unstable_by(middle, |a, b| a[channel].total_cmp(&b[channel]));
        let high = self.colours.split_off(middle);
        [Self::new(self.colours), Self::new(high)]
    }
}

fn nearest(palette: &[[f32; 3]], wanted: [f32; 3]) -> usize {
    let distance = |colour: &[f32; 3]| -> f32 {
        let apart = colour.iter().zip(wanted);
        apart.map(|(a, b)| (a - b).powi(2)).sum()
    };
    (0..palette.len())
        .min_by(|&a, &b| distance(&palette[a]).total_cmp(&distance(&palette[b])))
        .unwrap_or(0)
}

fn lanczos(x: f32) -> f32 {
    let sinc = |x: f32| {
        let turn = x * std::f32::consts::PI;
        if x == 0.0 { 1.0 } else { turn.sin() / turn }
    };
    if x.abs() < 3.0 {
        sinc(x) * sinc(x / 3.0)
    } else {
        0.0
    }
}

// Clamped to a byte's range first.
#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
fn byte(channel: f32) -> u8 {
    (channel.clamp(0.0, 1.0) * 255.0).round() as u8
}

#[cfg(test)]
mod tests {
    use codec::tiles::Level;

    use super::{Picture, draw};

    fn level(width: u32, height: u32, texel: impl Fn(u32, u32) -> [u8; 4]) -> Picture {
        let rgba = (0..height)
            .flat_map(|y| (0..width).map(move |x| (x, y)))
            .flat_map(|(x, y)| texel(x, y))
            .collect();
        Picture::from_level(&Level {
            width,
            height,
            rgba,
        })
    }

    fn decoded(file: &[u8]) -> (codec::Image, Vec<u8>) {
        let mut rgba = Vec::new();
        let image = codec::decode_png(file, &mut rgba).unwrap();
        (image, rgba)
    }

    /// A blue-to-red sky and a green logo, whose D is all of its first 212 columns.
    #[test]
    fn each_picture_has_its_size_its_palette_and_its_part_of_the_title() {
        let sky = level(1280, 720, |x, _| {
            let red = u8::try_from(x * 255 / 1279).unwrap();
            [red, 0, 255 - red, 255]
        });
        let logo = level(756, 340, |_, _| [0, 255, 0, 255]);
        let art = draw(&sky, &logo).unwrap();
        let texel = |name: &str, x: usize, y: usize| {
            let (_, file) = art.iter().find(|(path, _)| path.ends_with(name)).unwrap();
            let (image, rgba) = decoded(file);
            let at = (y * image.width as usize + x) * 4;
            <[u8; 4]>::try_from(&rgba[at..at + 4]).unwrap()
        };
        for (name, width, height) in [
            ("icon0.png", 128, 128),
            ("pic0.png", 960, 544),
            ("bg0.png", 840, 500),
            ("startup.png", 280, 158),
        ] {
            let (_, file) = art.iter().find(|(path, _)| path.ends_with(name)).unwrap();
            let (image, _) = decoded(file);
            assert_eq!((image.width, image.height), (width, height), "{name}");
            // IHDR's bit depth and colour type: 8 bits, indexed.
            assert_eq!(file[24..26], [8, 3], "{name}");
        }
        let green = [0, 255, 0, 255];
        assert_eq!(texel("icon0.png", 64, 64), green);
        assert_eq!(texel("pic0.png", 480, 100), green);
        assert_eq!(texel("startup.png", 140, 70), green);
        assert_ne!(texel("icon0.png", 4, 64), green);
        assert_eq!(texel("bg0.png", 420, 100)[1], 0);
        let [red, _, blue, _] = texel("bg0.png", 830, 250);
        assert!(red > 200 && blue < 50, "{red} {blue}");
    }

    #[test]
    fn scaling_keeps_a_flat_colour_and_lends_none_from_clear_texels() {
        let half = level(40, 20, |x, _| {
            if x < 20 {
                [200, 0, 0, 255]
            } else {
                [0, 0, 255, 0]
            }
        });
        for (width, height) in [(11, 7), (90, 50)] {
            let scaled = half.resize(width, height);
            assert!(scaled.texels.iter().all(|texel| texel[2] == 0.0));
            assert!((scaled.texels[0][0] - 200.0 / 255.0).abs() < 0.001);
        }
    }

    #[test]
    fn few_colours_come_back_exact() {
        let colours = [[9, 8, 7, 255], [250, 1, 128, 255], [0, 0, 0, 255]];
        let picture = level(30, 9, |x, y| colours[((x + y) % 3) as usize]);
        let (_, rgba) = decoded(&picture.paletted_png().unwrap());
        for (index, texel) in rgba.as_chunks::<4>().0.iter().enumerate() {
            assert_eq!(*texel, colours[(index % 30 + index / 30) % 3]);
        }
    }
}

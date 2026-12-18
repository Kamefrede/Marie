//! FreeType 2.7.1's smooth rasteriser, ported to safe Rust.
//!
//! The port covers `ftgrays.c` (the 32-bit `!FT_LONG64` path), the outline walk of `ftoutln.c` and the placement
//! rules of `ftsmooth.c`. All coordinate arithmetic is i32, as `long` is on the 32-bit build the PC game used.
//! Portions copyright The FreeType Project, used under the FreeType License (FTL).
#![forbid(unsafe_code)]

pub const TAG_ON: u8 = 1;
pub const TAG_CUBIC: u8 = 2;
pub const EVEN_ODD_FILL: i32 = 0x2;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Vector {
    pub x: i32,
    pub y: i32,
}

/// An `FT_Outline` in 26.6 units, as FreeType's glyph loader leaves it.
pub struct Outline<'a> {
    pub points: &'a [Vector],
    pub tags: &'a [u8],
    /// The index of each contour's last point.
    pub contours: &'a [u16],
    pub flags: i32,
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Bitmap {
    pub left: i32,
    pub top: i32,
    pub width: u32,
    pub rows: u32,
    pub buffer: Vec<u8>,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Error {
    InvalidOutline,
    TooLarge,
}

const PIXEL_BITS: i32 = 8;
const ONE_PIXEL: i32 = 1 << PIXEL_BITS;

/// Cell and pixel indices are non-negative by construction: the clip box starts at 0.
const fn index(value: i32) -> usize {
    value.cast_unsigned() as usize
}

const fn trunc(x: i32) -> i32 {
    x >> PIXEL_BITS
}
const fn subpixels(x: i32) -> i32 {
    x * ONE_PIXEL
}
const fn upscale(x: i32) -> i32 {
    x * (ONE_PIXEL >> 6)
}

/// C's truncating division, with the remainder folded positive (`FT_DIV_MOD`).
const fn div_mod(dividend: i32, divisor: i32) -> (i32, i32) {
    let q = dividend / divisor;
    let r = dividend % divisor;
    if r < 0 { (q - 1, r + divisor) } else { (q, r) }
}

fn cbox(points: &[Vector]) -> (i32, i32, i32, i32) {
    let Some(first) = points.first() else {
        return (0, 0, 0, 0);
    };
    points.iter().fold(
        (first.x, first.y, first.x, first.y),
        |(x0, y0, x1, y1), p| (x0.min(p.x), y0.min(p.y), x1.max(p.x), y1.max(p.y)),
    )
}

/// `FT_Render_Glyph(.., FT_RENDER_MODE_NORMAL)` for an outline glyph, origin (0, 0).
///
/// # Errors
/// When the outline's arrays disagree, a contour starts on a cubic control point, or the box is too large.
pub fn render(outline: &Outline) -> Result<Bitmap, Error> {
    validate(outline)?;
    let (x_min, y_min, x_max, y_max) = cbox(outline.points);
    let x_min = x_min & -64;
    let y_min = y_min & -64;
    let x_max = (x_max + 63) & -64;
    let y_max = (y_max + 63) & -64;
    let width = (x_max - x_min) >> 6;
    let rows = (y_max - y_min) >> 6;
    if width > 0x7FFF || rows > 0x7FFF {
        return Err(Error::TooLarge);
    }
    let mut bitmap = Bitmap {
        left: x_min >> 6,
        top: y_max >> 6,
        width: width.cast_unsigned(),
        rows: rows.cast_unsigned(),
        buffer: vec![0; index(width) * index(rows)],
    };
    if outline.points.is_empty() || width == 0 || rows == 0 {
        return Ok(bitmap);
    }
    let shifted: Vec<Vector> = outline
        .points
        .iter()
        .map(|p| Vector {
            x: p.x - x_min,
            y: p.y - y_min,
        })
        .collect();
    let moved = Outline {
        points: &shifted,
        tags: outline.tags,
        contours: outline.contours,
        flags: outline.flags,
    };
    raster_render(&moved, &mut bitmap)?;
    Ok(bitmap)
}

fn validate(outline: &Outline) -> Result<(), Error> {
    let n = outline.points.len();
    if outline.tags.len() != n {
        return Err(Error::InvalidOutline);
    }
    let Some(&last) = outline.contours.last() else {
        return if n == 0 {
            Ok(())
        } else {
            Err(Error::InvalidOutline)
        };
    };
    if usize::from(last) + 1 != n {
        return Err(Error::InvalidOutline);
    }
    let mut first = 0;
    for &end in outline.contours {
        let end = usize::from(end);
        if end < first || end >= n {
            return Err(Error::InvalidOutline);
        }
        first = end + 1;
    }
    Ok(())
}

fn raster_render(outline: &Outline, bitmap: &mut Bitmap) -> Result<(), Error> {
    let (x0, y0, x1, y1) = cbox(outline.points);
    if x0 < -0x100_0000 || x1 > 0x100_0000 || y0 < -0x100_0000 || y1 > 0x100_0000 {
        return Err(Error::InvalidOutline);
    }
    let (x_min, y_min) = ((x0 >> 6).max(0), (y0 >> 6).max(0));
    let x_max = ((x1 + 63) >> 6).min(bitmap.width.cast_signed());
    let y_max = ((y1 + 63) >> 6).min(bitmap.rows.cast_signed());
    if x_max <= x_min || y_max <= y_min {
        return Ok(());
    }
    let mut ras = Worker::new(x_min, x_max, y_min, y_max);
    decompose(outline, &mut ras)?;
    if !ras.invalid {
        ras.record_cell();
    }
    ras.sweep(outline.flags & EVEN_ODD_FILL != 0, bitmap);
    Ok(())
}

/// One accumulated cell per pixel of the clip box, plus column 0 for the
/// `min_ex - 1` cell that collects everything left of the box. 2.7.1 keeps
/// sparse sorted cell lists and bands; the sums and their sweep order are the same.
struct Worker {
    ex: i32,
    ey: i32,
    min_ex: i32,
    max_ex: i32,
    min_ey: i32,
    max_ey: i32,
    area: i32,
    cover: i32,
    invalid: bool,
    x: i32,
    y: i32,
    stride: usize,
    cells: Vec<(i32, i32)>,
}

impl Worker {
    fn new(left: i32, right: i32, bottom: i32, top: i32) -> Self {
        let stride = index(right - left + 1);
        Self {
            ex: 0,
            ey: 0,
            min_ex: left,
            max_ex: right,
            min_ey: bottom,
            max_ey: top,
            area: 0,
            cover: 0,
            invalid: true,
            x: 0,
            y: 0,
            stride,
            cells: vec![(0, 0); stride * index(top - bottom)],
        }
    }

    fn record_cell(&mut self) {
        let cell = index(self.ey - self.min_ey) * self.stride + index(self.ex - self.min_ex + 1);
        let cell = &mut self.cells[cell];
        cell.0 += self.cover;
        cell.1 += self.area;
    }

    fn set_cell(&mut self, ex: i32, ey: i32) {
        let ex = if ex < self.min_ex {
            self.min_ex - 1
        } else {
            ex
        };
        if !self.invalid {
            self.record_cell();
        }
        self.area = 0;
        self.cover = 0;
        self.ex = ex;
        self.ey = ey;
        self.invalid = ey >= self.max_ey || ey < self.min_ey || ex >= self.max_ex;
    }

    fn render_scanline(&mut self, ey: i32, x1: i32, y1: i32, x2: i32, y2: i32) {
        let mut ex1 = trunc(x1);
        let ex2 = trunc(x2);
        if y1 == y2 {
            self.set_cell(ex2, ey);
            return;
        }
        let fx1 = x1 - subpixels(ex1);
        let fx2 = x2 - subpixels(ex2);
        let mut delta = y2 - y1;
        if ex1 == ex2 {
            self.area += (fx1 + fx2) * delta;
            self.cover += delta;
            return;
        }
        let mut dx = x2 - x1;
        let (p, first, incr) = if dx > 0 {
            ((ONE_PIXEL - fx1) * delta, ONE_PIXEL, 1)
        } else {
            dx = -dx;
            (fx1 * delta, 0, -1)
        };
        let (d, mut modulo) = div_mod(p, dx);
        delta = d;
        self.area += (fx1 + first) * delta;
        self.cover += delta;
        ex1 += incr;
        self.set_cell(ex1, ey);
        let mut y1 = y1 + delta;
        if ex1 != ex2 {
            let (lift, rem) = div_mod(ONE_PIXEL * (y2 - y1 + delta), dx);
            modulo -= dx;
            loop {
                delta = lift;
                modulo += rem;
                if modulo >= 0 {
                    modulo -= dx;
                    delta += 1;
                }
                self.area += ONE_PIXEL * delta;
                self.cover += delta;
                y1 += delta;
                ex1 += incr;
                self.set_cell(ex1, ey);
                if ex1 == ex2 {
                    break;
                }
            }
        }
        delta = y2 - y1;
        self.area += (fx2 + ONE_PIXEL - first) * delta;
        self.cover += delta;
    }

    fn render_line(&mut self, to_x: i32, to_y: i32) {
        self.draw_line(to_x, to_y);
        self.x = to_x;
        self.y = to_y;
    }

    fn draw_line(&mut self, to_x: i32, to_y: i32) {
        let mut ey1 = trunc(self.y);
        let ey2 = trunc(to_y);
        if (ey1 >= self.max_ey && ey2 >= self.max_ey) || (ey1 < self.min_ey && ey2 < self.min_ey) {
            return;
        }
        let fy1 = self.y - subpixels(ey1);
        let fy2 = to_y - subpixels(ey2);
        if ey1 == ey2 {
            self.render_scanline(ey1, self.x, fy1, to_x, fy2);
            return;
        }
        let dx = to_x - self.x;
        let mut dy = to_y - self.y;
        if dx == 0 {
            let ex = trunc(self.x);
            let two_fx = (self.x - subpixels(ex)) << 1;
            let (first, incr) = if dy > 0 { (ONE_PIXEL, 1) } else { (0, -1) };
            let mut delta = first - fy1;
            self.area += two_fx * delta;
            self.cover += delta;
            ey1 += incr;
            self.set_cell(ex, ey1);
            delta = first + first - ONE_PIXEL;
            let area = two_fx * delta;
            while ey1 != ey2 {
                self.area += area;
                self.cover += delta;
                ey1 += incr;
                self.set_cell(ex, ey1);
            }
            delta = fy2 - ONE_PIXEL + first;
            self.area += two_fx * delta;
            self.cover += delta;
            return;
        }
        let (p, first, incr) = if dy > 0 {
            ((ONE_PIXEL - fy1) * dx, ONE_PIXEL, 1)
        } else {
            dy = -dy;
            (fy1 * dx, 0, -1)
        };
        let (delta, mut modulo) = div_mod(p, dy);
        let mut x = self.x + delta;
        self.render_scanline(ey1, self.x, fy1, x, first);
        ey1 += incr;
        self.set_cell(trunc(x), ey1);
        if ey1 != ey2 {
            let (lift, rem) = div_mod(ONE_PIXEL * dx, dy);
            modulo -= dy;
            loop {
                let mut delta = lift;
                modulo += rem;
                if modulo >= 0 {
                    modulo -= dy;
                    delta += 1;
                }
                let x2 = x + delta;
                self.render_scanline(ey1, x, ONE_PIXEL - first, x2, first);
                x = x2;
                ey1 += incr;
                self.set_cell(trunc(x), ey1);
                if ey1 == ey2 {
                    break;
                }
            }
        }
        self.render_scanline(ey1, x, ONE_PIXEL - first, to_x, fy2);
    }

    fn all_outside_band(&self, arc: &[Vector]) -> bool {
        arc.iter().all(|p| trunc(p.y) >= self.max_ey)
            || arc.iter().all(|p| trunc(p.y) < self.min_ey)
    }

    fn render_conic(&mut self, control: Vector, to: Vector) {
        let mut arc = [Vector::default(); 16 * 2 + 1];
        arc[0] = Vector {
            x: upscale(to.x),
            y: upscale(to.y),
        };
        arc[1] = Vector {
            x: upscale(control.x),
            y: upscale(control.y),
        };
        arc[2] = Vector {
            x: self.x,
            y: self.y,
        };
        if self.all_outside_band(&arc[..3]) {
            self.x = arc[0].x;
            self.y = arc[0].y;
            return;
        }
        let mut dx = (arc[2].x + arc[0].x - 2 * arc[1].x).abs();
        let dy = (arc[2].y + arc[0].y - 2 * arc[1].y).abs();
        if dx < dy {
            dx = dy;
        }
        let mut draw: u32 = 1;
        while dx > ONE_PIXEL / 4 && draw < 1 << 16 {
            dx >>= 2;
            draw <<= 1;
        }
        let mut top = 0;
        loop {
            let mut split = 1;
            while draw & split == 0 {
                split_conic(&mut arc[top..top + 5]);
                top += 2;
                split <<= 1;
            }
            self.render_line(arc[top].x, arc[top].y);
            draw -= 1;
            if draw == 0 {
                break;
            }
            top -= 2;
        }
    }

    fn render_cubic(&mut self, control1: Vector, control2: Vector, to: Vector) {
        const DEPTH: usize = 16;
        let mut arc = [Vector::default(); DEPTH * 3 + 1];
        arc[0] = Vector {
            x: upscale(to.x),
            y: upscale(to.y),
        };
        arc[1] = Vector {
            x: upscale(control2.x),
            y: upscale(control2.y),
        };
        arc[2] = Vector {
            x: upscale(control1.x),
            y: upscale(control1.y),
        };
        arc[3] = Vector {
            x: self.x,
            y: self.y,
        };
        if self.all_outside_band(&arc[..4]) {
            self.x = arc[0].x;
            self.y = arc[0].y;
            return;
        }
        let mut top = 0;
        loop {
            let a = &arc[top..top + 4];
            let flat = top + 3 >= DEPTH * 3 || cubic_is_flat(a);
            if !flat {
                split_cubic(&mut arc[top..top + 7]);
                top += 3;
                continue;
            }
            self.render_line(arc[top].x, arc[top].y);
            if top == 0 {
                return;
            }
            top -= 3;
        }
    }

    fn sweep(&self, even_odd: bool, bitmap: &mut Bitmap) {
        let pitch = bitmap.width as usize;
        for y in self.min_ey..self.max_ey {
            let row_start = index(bitmap.rows.cast_signed() - 1 - y) * pitch;
            let row = &mut bitmap.buffer[row_start..row_start + pitch];
            let cells = &self.cells[index(y - self.min_ey) * self.stride..][..self.stride];
            let mut cover = 0;
            for (x, &(cell_cover, cell_area)) in (self.min_ex - 1..).zip(cells) {
                cover += cell_cover;
                let area = cover * (ONE_PIXEL * 2) - cell_area;
                if area != 0 && x >= self.min_ex {
                    row[index(x)] = coverage(area, even_odd);
                }
            }
        }
    }
}

/// `gray_hline`'s area-to-coverage rule from 2.7.1: `-c` for negative areas, not 2.8's `-c - 1`.
const fn coverage(area: i32, even_odd: bool) -> u8 {
    let mut c = (area >> (PIXEL_BITS * 2 + 1 - 8)).abs();
    if even_odd {
        c &= 511;
        if c > 256 {
            c = 512 - c;
        } else if c == 256 {
            c = 255;
        }
    } else if c >= 256 {
        c = 255;
    }
    c.to_le_bytes()[0]
}

const fn split_conic(base: &mut [Vector]) {
    base[4].x = base[2].x;
    let b = base[1].x;
    let a = i32::midpoint(base[2].x, b);
    base[3].x = a;
    let b = i32::midpoint(base[0].x, b);
    base[1].x = b;
    base[2].x = i32::midpoint(a, b);

    base[4].y = base[2].y;
    let b = base[1].y;
    let a = i32::midpoint(base[2].y, b);
    base[3].y = a;
    let b = i32::midpoint(base[0].y, b);
    base[1].y = b;
    base[2].y = i32::midpoint(a, b);
}

/// 2.7.1's bisection: `/ 2` at every step, truncating toward zero.
const fn split_cubic(base: &mut [Vector]) {
    base[6].x = base[3].x;
    let c = base[1].x;
    let d = base[2].x;
    let a = i32::midpoint(base[0].x, c);
    base[1].x = a;
    let b = i32::midpoint(base[3].x, d);
    base[5].x = b;
    let c = i32::midpoint(c, d);
    let a = i32::midpoint(a, c);
    base[2].x = a;
    let b = i32::midpoint(b, c);
    base[4].x = b;
    base[3].x = i32::midpoint(a, b);

    base[6].y = base[3].y;
    let c = base[1].y;
    let d = base[2].y;
    let a = i32::midpoint(base[0].y, c);
    base[1].y = a;
    let b = i32::midpoint(base[3].y, d);
    base[5].y = b;
    let c = i32::midpoint(c, d);
    let a = i32::midpoint(a, c);
    base[2].y = a;
    let b = i32::midpoint(b, c);
    base[4].y = b;
    base[3].y = i32::midpoint(a, b);
}

/// 2.7.1's Hain chord-distance test, with `FT_HYPOT`'s octagon approximation.
const fn cubic_is_flat(arc: &[Vector]) -> bool {
    let dx = arc[3].x - arc[0].x;
    let dy = arc[3].y - arc[0].y;
    let (ax, ay) = (dx.abs(), dy.abs());
    let l = if ax > ay {
        ax + ((3 * ay) >> 3)
    } else {
        ay + ((3 * ax) >> 3)
    };
    if l > 32767 {
        return false;
    }
    let s_limit = l * (ONE_PIXEL / 6);
    let dx1 = arc[1].x - arc[0].x;
    let dy1 = arc[1].y - arc[0].y;
    if (dy * dx1 - dx * dy1).abs() > s_limit {
        return false;
    }
    let dx2 = arc[2].x - arc[0].x;
    let dy2 = arc[2].y - arc[0].y;
    if (dy * dx2 - dx * dy2).abs() > s_limit {
        return false;
    }
    !(dx1 * (dx1 - dx) + dy1 * (dy1 - dy) > 0 || dx2 * (dx2 - dx) + dy2 * (dy2 - dy) > 0)
}

/// C's `(a + b) / 2` per axis. `i32::midpoint` rounds toward zero as C's division does.
const fn midpoint(a: Vector, b: Vector) -> Vector {
    Vector {
        x: i32::midpoint(a.x, b.x),
        y: i32::midpoint(a.y, b.y),
    }
}

const fn tag(t: u8) -> u8 {
    t & 3
}

/// `FT_Outline_Decompose` with shift 0 and delta 0, driving the worker directly.
fn decompose(outline: &Outline, ras: &mut Worker) -> Result<(), Error> {
    let pts = outline.points;
    let tags = outline.tags;
    let mut first = 0usize;
    for &last in outline.contours {
        let last = usize::from(last);
        let mut limit = last;
        let mut v_start = pts[first];
        let v_last = pts[last];
        let mut v_control;
        let mut point = first;
        let first_tag = tag(tags[first]);
        if first_tag == TAG_CUBIC {
            return Err(Error::InvalidOutline);
        }
        // `point` indexes the last consumed point; `None` before the first, for a conic start.
        let mut cursor = if first_tag == 0 {
            if tag(tags[last]) == TAG_ON {
                v_start = v_last;
                limit -= 1;
            } else {
                v_start = midpoint(v_start, v_last);
            }
            point.checked_sub(1)
        } else {
            Some(point)
        };
        ras.move_to(v_start);
        let mut closed = false;
        while cursor.is_none_or(|c| c < limit) {
            point = cursor.map_or(first, |c| c + 1);
            cursor = Some(point);
            match tag(tags[point]) {
                TAG_ON => ras.line_to(pts[point]),
                TAG_CUBIC => {
                    if point + 1 > limit || tag(tags[point + 1]) != TAG_CUBIC {
                        return Err(Error::InvalidOutline);
                    }
                    let vec1 = pts[point];
                    let vec2 = pts[point + 1];
                    let end = point + 2;
                    cursor = Some(end);
                    if end <= limit {
                        ras.cubic_to(vec1, vec2, pts[end]);
                        continue;
                    }
                    ras.cubic_to(vec1, vec2, v_start);
                    closed = true;
                    break;
                }
                _ => {
                    v_control = pts[point];
                    loop {
                        let c = cursor.unwrap_or(first);
                        if c >= limit {
                            ras.conic_to(v_control, v_start);
                            closed = true;
                            break;
                        }
                        let next = c + 1;
                        cursor = Some(next);
                        let vec = pts[next];
                        match tag(tags[next]) {
                            TAG_ON => {
                                ras.conic_to(v_control, vec);
                                break;
                            }
                            0 => {
                                let middle = midpoint(v_control, vec);
                                ras.conic_to(v_control, middle);
                                v_control = vec;
                            }
                            _ => return Err(Error::InvalidOutline),
                        }
                    }
                    if closed {
                        break;
                    }
                }
            }
        }
        if !closed {
            ras.line_to(v_start);
        }
        first = last + 1;
    }
    Ok(())
}

impl Worker {
    fn move_to(&mut self, to: Vector) {
        let x = upscale(to.x);
        let y = upscale(to.y);
        self.set_cell(trunc(x), trunc(y));
        self.x = x;
        self.y = y;
    }
    fn line_to(&mut self, to: Vector) {
        self.render_line(upscale(to.x), upscale(to.y));
    }
    fn conic_to(&mut self, control: Vector, to: Vector) {
        self.render_conic(control, to);
    }
    fn cubic_to(&mut self, control1: Vector, control2: Vector, to: Vector) {
        self.render_cubic(control1, control2, to);
    }
}

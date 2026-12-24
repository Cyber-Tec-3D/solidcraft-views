//! Reads a photo of a flat part lying on the marker sheet (docs/marker-sheet-a4.pdf, made by
//! tools/make_marker_sheet.py) as the part's outline, to scale. No AI: geometry and image
//! processing only.
//!
//! 1. The sheet's four black squares are found: dark, filled, squarish blobs, the four that make
//!    the biggest four-sided shape. Their centres are refined at full resolution, and corrected
//!    for perspective (a square's centre is not the centre of its picture when seen at an angle).
//! 2. The homography from the sheet to the photo follows from the four centres. From it, the
//!    camera: its focal length (from the JPEG's EXIF, else from the perspective, else a usual
//!    phone lens), then where it is and how it is turned.
//! 3. The part's top face is `thickness` above the sheet, so the photo is mapped back onto that
//!    plane, square, at 0.2 mm a pixel, over the area the sheet marks for the part. Light falling
//!    off across the sheet is evened out (a smooth surface fitted to the paper), and the part is
//!    what is darker than the paper.
//! 4. A wall of the part shows on the side facing the camera's foot. Where the top face is, the
//!    foot is too, seen a little nearer the camera's foot (by (height - thickness) / height), so
//!    only what is part both here and there is kept: the top face.
//! 5. The biggest blob is the part; small holes in it are noise and filled. Its edges are traced
//!    between pixels, placed to a fraction of a pixel by where the brightness crosses the
//!    threshold, and fitted with lines, arcs and circles as a scan's are. The outline is turned
//!    square to the axes.

use crate::map::HashMap;

use crate::dxf::{Drawing, Entity, Layer, Point, ReadError, Shape, Style, Units};
use crate::scan;

/// The marker squares' centres on the sheet, mm, counter-clockwise from the bottom left (y up).
pub const CENTRES: [Point; 4] = [[25.0, 25.0], [185.0, 25.0], [185.0, 272.0], [25.0, 272.0]];
/// The squares' side, mm.
const SIDE: f64 = 20.0;
/// The area looked at, mm: lower left and upper right corners: the sheet, short of its edges.
const AREA: [Point; 2] = [[8.0, 8.0], [202.0, 289.0]];
/// What is printed on the sheet, left out of the area looked at: the squares (with a margin),
/// the notes and scale bar between the bottom squares, and the corner ticks.
const PRINTED: [[Point; 2]; 9] = [
    [[13.0, 13.0], [37.0, 37.0]],
    [[173.0, 13.0], [197.0, 37.0]],
    [[173.0, 260.0], [197.0, 284.0]],
    [[13.0, 260.0], [37.0, 284.0]],
    [[40.0, 8.0], [170.0, 39.0]],
    [[9.0, 37.0], [17.0, 45.0]],
    [[193.0, 37.0], [201.0, 45.0]],
    [[193.0, 252.0], [201.0, 260.0]],
    [[9.0, 252.0], [17.0, 260.0]],
];
/// The mapped image's pixel size, mm.
const STEP: f64 = 0.2;
/// A phone's main camera, as a 35 mm equivalent focal length: when nothing better is known.
const USUAL_FOCAL_35: f64 = 26.0;

/// Where the focal length came from.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Focal {
    Exif,
    Perspective,
    Assumed,
}

/// What the reader says about the photo, for the report.
#[derive(Debug, Clone, PartialEq)]
pub struct Read {
    pub width: usize,
    pub height: usize,
    pub focal_from: Focal,
    /// The 35 mm equivalent focal length used.
    pub focal_35: f64,
    /// The camera's height above the sheet, mm, and how far it leaned from straight down.
    pub camera_height: f64,
    pub lean: f64,
    /// The thickness the top face was taken at, mm (0: none given, the outline is the foot's).
    pub thickness: f64,
    /// The sheet's size as printed, against the sheet's own (1 at 100%), and where that came
    /// from.
    pub print_scale: f64,
    pub printed: Printed,
    /// How far the part was turned to square it up, degrees.
    pub turned: f64,
    /// Other blobs on the sheet, set aside.
    pub others: usize,
    /// Everything on the sheet, the part first: measured, for checking against known sizes
    /// (coins, gauge blocks) and for photographing several small parts at once.
    pub things: Vec<Thing>,
    /// The part reaches the edge of the area, so some of it may be cut off.
    pub at_edge: bool,
    /// How much of what looked like part was its walls, set aside, mm².
    pub wall_mm2: f64,
    /// The step sizes were rounded to, mm (0 for none).
    pub rounded: f64,
}

/// Something on the sheet, measured: where its middle is on the sheet (mm, from the sheet's
/// lower left corner), its width and height along the sheet, and, if it is round, its diameter
/// and how far its edge strays from a circle (rms, mm).
#[derive(Debug, Clone, PartialEq)]
pub struct Thing {
    pub centre: Point,
    pub size: [f64; 2],
    pub round: Option<(f64, f64)>,
}

/// Reads a photo of a part on the marker sheet. None when the photo has no marker sheet in it.
/// `thickness` is the part's, mm (0 if not known); `spacing`, the distance measured between the
/// centres of the bottom two squares, mm, if the sheet did not print at 100%.
pub fn read(bytes: &[u8], thickness: f64, spacing: Option<f64>) -> Result<Option<(Drawing, Read)>, ReadError> {
    let (w, h, grey, _) = scan::decode(bytes)?;
    let Some(found) = find_markers(&grey, w, h) else { return Ok(None) };
    // 1. The squares' centres, corrected for perspective. The sheet's size as printed: from the
    // marker spacing given, else from the paper's edges (A4 is 210 mm across, so if the paper
    // measures wider against the squares, the printer shrank them to fit), else 100%.
    let nominal = locate(&found, 1.0).ok_or_else(no_sheet)?;
    let (print_scale, scale_from) = match spacing.filter(|s| *s > 0.0) {
        Some(s) => (s / (CENTRES[1][0] - CENTRES[0][0]), Printed::Given),
        None => match paper_width(&grey, w, h, &nominal) {
            Some(pw) if (0.85..0.99).contains(&(A4_WIDTH / pw)) => (A4_WIDTH / pw, Printed::Paper),
            _ => (1.0, Printed::Assumed),
        },
    };
    let area = AREA.map(|c| [c[0] * print_scale, c[1] * print_scale]);
    let hom = locate(&found, print_scale).ok_or_else(no_sheet)?;

    // 2. The camera.
    let exif = exif_focal_35(bytes);
    let cam = camera(&hom, w, h, exif);
    let diag = (w as f64).hypot(h as f64);
    let focal_35 = cam.f / diag * 43.27;

    // 3. The photo mapped onto the top face's plane.
    let z = if cam.centre[2] >= 0.0 { thickness } else { -thickness };
    let (x0, y1) = (area[0][0], area[1][1]);
    let nx = ((area[1][0] - area[0][0]) / STEP).round() as usize;
    let ny = ((area[1][1] - area[0][1]) / STEP).round() as usize;
    let at = |i: usize, j: usize| -> Point { [x0 + (i as f64 + 0.5) * STEP, y1 - (j as f64 + 0.5) * STEP] };
    let mut val = vec![f32::NAN; nx * ny];
    for j in 0..ny {
        for i in 0..nx {
            let p = at(i, j);
            let [u, v] = cam.project([p[0], p[1], z]);
            let printed = PRINTED.iter().any(|b| p[0] >= b[0][0] * print_scale && p[0] <= b[1][0] * print_scale && p[1] >= b[0][1] * print_scale && p[1] <= b[1][1] * print_scale);
            val[j * nx + i] = if printed { f32::NAN } else { bilinear(&grey, w, h, u, v) };
        }
    }
    drop(grey);
    let norm = even_light(&val, nx, ny);
    let thr = otsu(&norm);

    // 4. The top face: dark here, and dark where its foot shows too, nearer the camera's foot
    // (by (height - thickness) / height). Brightness is taken as the lighter of the two, so the
    // edge on the wall's side is placed between pixels as finely as the others.
    let height = cam.centre[2].abs();
    let sample = |x: f64, y: f64| -> f32 {
        let (fi, fj) = ((x - x0) / STEP - 0.5, (y1 - y) / STEP - 0.5);
        if fi < 0.0 || fj < 0.0 || fi >= (nx - 1) as f64 || fj >= (ny - 1) as f64 {
            return f32::NAN;
        }
        let (i, j) = (fi as usize, fj as usize);
        let (dx, dy) = ((fi - i as f64) as f32, (fj - j as f64) as f32);
        let g = |a: usize, b: usize| norm[b * nx + a];
        let top = g(i, j) * (1.0 - dx) + g(i + 1, j) * dx;
        let bot = g(i, j + 1) * (1.0 - dx) + g(i + 1, j + 1) * dx;
        top * (1.0 - dy) + bot * dy
    };
    let mut field = norm.clone();
    let mut wall = 0usize;
    if thickness > 0.0 && height > thickness {
        let k = (height - thickness) / height;
        let foot = [cam.centre[0], cam.centre[1]];
        for j in 0..ny {
            for i in 0..nx {
                let here = norm[j * nx + i];
                if !(here < thr) {
                    continue;
                }
                let p = at(i, j);
                let below = sample(foot[0] + (p[0] - foot[0]) * k, foot[1] + (p[1] - foot[1]) * k);
                let v = if below.is_finite() { here.max(below) } else { 1.0 };
                if !(v < thr) {
                    wall += 1;
                }
                field[j * nx + i] = v;
            }
        }
    }
    let norm = field;
    let part: Vec<bool> = norm.iter().map(|&n| n.is_finite() && n < thr).collect();

    // 5. The biggest blob, its pinholes filled.
    let (labels, sizes) = components(&part, nx, ny, true);
    let Some(biggest) = (0..sizes.len()).max_by_key(|&k| sizes[k]) else {
        return Err(ReadError::Malformed("the marker sheet was found, but no part on it: lay the part between the corner ticks, and photograph it in even light".into()));
    };
    let px_area = STEP * STEP;
    let others = sizes.iter().enumerate().filter(|&(k, &n)| k != biggest && n as f64 * px_area > 25.0).count();
    // Everything bigger than 25 mm², measured by its outer edge: the part first, then the rest
    // by size.
    let mut order: Vec<usize> = (0..sizes.len()).filter(|&k| sizes[k] as f64 * px_area > 25.0).collect();
    order.sort_by_key(|&k| (k != biggest, std::cmp::Reverse(sizes[k])));
    let things: Vec<Thing> = order.iter().filter_map(|&k| measure(&labels, k as u32 + 1, &norm, thr, nx, ny, [x0, y1])).collect();
    let mut mask: Vec<bool> = labels.iter().map(|&l| l == biggest as u32 + 1).collect();
    // At the edge: touching the area's edge, or what is printed on the sheet (left out, so the
    // part may be cut there).
    let at_edge = (0..nx * ny).any(|k| {
        let (i, j) = (k % nx, k / nx);
        mask[k] && (i == 0 || j == 0 || i == nx - 1 || j == ny - 1 || !val[k - 1].is_finite() || !val[k + 1].is_finite() || !val[k - nx].is_finite() || !val[k + nx].is_finite())
    });
    let inverse: Vec<bool> = mask.iter().map(|m| !m).collect();
    let (holes, hole_sizes) = components(&inverse, nx, ny, false);
    let mut touches = vec![false; hole_sizes.len()];
    for j in 0..ny {
        for i in 0..nx {
            if i == 0 || j == 0 || i == nx - 1 || j == ny - 1 {
                let l = holes[j * nx + i];
                if l > 0 {
                    touches[l as usize - 1] = true;
                }
            }
        }
    }
    for (m, &l) in mask.iter_mut().zip(&holes) {
        if l > 0 && !touches[l as usize - 1] && (hole_sizes[l as usize - 1] as f64) * px_area < 2.0 {
            *m = true;
        }
    }

    // 6. Its edges, fitted.
    let loops = contours(&mask, &norm, thr, nx, ny);
    let mut out: Vec<Entity> = Vec::new();
    // Edges placed to a fraction of a pixel are steadier than a scan's: fitted as if pixels were
    // half as big again, so a fillet is a few segments of the simplified outline, not many.
    let fit_px = 2.0 * STEP;
    for lp in loops.iter().filter(|l| l.len() >= 12) {
        let pts: Vec<Point> = lp.iter().map(|&[i, j]| [x0 + (i + 0.5) * STEP, y1 - (j + 0.5) * STEP]).collect();
        out.extend(scan::fit(&start_on_a_straight(pts, fit_px), true, fit_px, 1.5));
    }
    if out.is_empty() {
        return Err(ReadError::Malformed("the part on the marker sheet has no clear edge: photograph it against the white paper in even light".into()));
    }
    let turned = square_to_axes(&mut out) + scan::straighten(&mut out);
    // A sharp corner comes out blunted by a few tenths (blur, and the corner of a hole seen past
    // its walls): diagonals under 2 mm across a corner are taken as square.
    scan::square_corners(&mut out, 2.0, false);
    scan::square_up(&mut out, 1.5 * STEP);
    scan::join_straight(&mut out, 1.5 * STEP);
    // Pieces of one edge, each levelled on its own, are one line now: level it as a whole.
    scan::square_up(&mut out, 1.5 * STEP);
    scan::merge_arcs(&mut out, 2.0 * STEP);
    scan::complete_circles(&mut out, 1.5 * STEP);
    scan::drop_scraps_on_circles(&mut out, 1.5 * STEP);
    // Scraps: lines shorter than a pixel, left where pieces were joined.
    out.retain(|e| !matches!(e.shape, Shape::Line { a, b } if (a[0] - b[0]).hypot(a[1] - b[1]) < STEP));
    for e in out.iter_mut() {
        e.layer = "0".into();
        e.style = Style::Solid;
    }
    let mut layers = HashMap::default();
    layers.insert("0".to_string(), Layer { linetype: "CONTINUOUS".into(), shown: true });
    let drawing = Drawing { units: Units::Millimetres, precision: STEP, layers, entities: out, printed: false };
    let lean = cam.lean;
    Ok(Some((
        drawing,
        Read {
            width: w,
            height: h,
            focal_from: cam.from,
            focal_35,
            camera_height: height,
            lean,
            thickness,
            print_scale,
            printed: scale_from,
            turned,
            others,
            things,
            at_edge,
            wall_mm2: wall as f64 * px_area,
            rounded: 0.0,
        },
    )))
}

/// One blob's outer edge, measured (see `Thing`): its edge traced as the part's is, within
/// the box around it.
fn measure(labels: &[u32], label: u32, norm: &[f32], thr: f32, nx: usize, ny: usize, origin: Point) -> Option<Thing> {
    let (mut i0, mut i1, mut j0, mut j1) = (usize::MAX, 0, usize::MAX, 0);
    for j in 0..ny {
        for i in 0..nx {
            if labels[j * nx + i] == label {
                i0 = i0.min(i);
                i1 = i1.max(i);
                j0 = j0.min(j);
                j1 = j1.max(j);
            }
        }
    }
    if i0 > i1 {
        return None;
    }
    // The box, a pixel bigger all round.
    let (i0, j0) = (i0.saturating_sub(1), j0.saturating_sub(1));
    let (i1, j1) = ((i1 + 1).min(nx - 1), (j1 + 1).min(ny - 1));
    let (bw, bh) = (i1 - i0 + 1, j1 - j0 + 1);
    let mut mask = vec![false; bw * bh];
    let mut val = vec![f32::NAN; bw * bh];
    for j in 0..bh {
        for i in 0..bw {
            let k = (j0 + j) * nx + i0 + i;
            mask[j * bw + i] = labels[k] == label;
            val[j * bw + i] = norm[k];
        }
    }
    let outer = contours(&mask, &val, thr, bw, bh).into_iter().max_by_key(|l| l.len())?;
    let pts: Vec<Point> = outer.iter().map(|&[i, j]| [origin[0] + (i0 as f64 + i + 0.5) * STEP, origin[1] - (j0 as f64 + j + 0.5) * STEP]).collect();
    let (lo, hi) = pts.iter().fold(([f64::MAX; 2], [f64::MIN; 2]), |(lo, hi), p| ([lo[0].min(p[0]), lo[1].min(p[1])], [hi[0].max(p[0]), hi[1].max(p[1])]));
    let round = scan::fit_circle(&pts).filter(|&(_, r, rms)| rms < 0.03 * r).map(|(_, r, rms)| (2.0 * r, rms));
    Some(Thing { centre: [(lo[0] + hi[0]) / 2.0, (lo[1] + hi[1]) / 2.0], size: [hi[0] - lo[0], hi[1] - lo[1]], round })
}

/// The width of A4 paper, mm.
const A4_WIDTH: f64 = 210.0;

/// Where the sheet's size as printed came from.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Printed {
    Given,
    Paper,
    Assumed,
}

fn no_sheet() -> ReadError {
    ReadError::Malformed("the marker sheet's squares were found but do not make a sheet: photograph it from above with all four in view".into())
}

/// The homography from the sheet (printed at `scale`) to the photo, its squares' centres
/// `found` corrected for perspective: a square's centroid in the photo is not its centre's
/// picture when seen at an angle.
fn locate(found: &[Point; 4], scale: f64) -> Option<[f64; 9]> {
    let centres = CENTRES.map(|c| [c[0] * scale, c[1] * scale]);
    let side = SIDE * scale;
    let mut pts = *found;
    let mut hom = None;
    for _ in 0..4 {
        let hm = homography(&centres, &pts)?;
        hom = Some(hm);
        for i in 0..4 {
            let c = centres[i];
            let corners = [[-1.0, -1.0], [1.0, -1.0], [1.0, 1.0], [-1.0, 1.0]].map(|[a, b]| apply(&hm, [c[0] + a * side / 2.0, c[1] + b * side / 2.0]));
            let g = polygon_centroid(&corners);
            let q = apply(&hm, c);
            pts[i] = [found[i][0] - (g[0] - q[0]), found[i][1] - (g[1] - q[1])];
        }
    }
    hom
}

/// The paper's width against the sheet's own millimetres, from its left and right edges where
/// they meet the table, along three lines clear of the squares, the part and the notes. None if
/// an edge is out of the photo, or the lines disagree.
fn paper_width(grey: &[u8], w: usize, h: usize, hom: &[f64; 9]) -> Option<f64> {
    let at = |x: f64, y: f64| {
        let p = apply(hom, [x, y]);
        bilinear(grey, w, h, p[0], p[1])
    };
    // From `from` outward by `dir`: first where the brightness falls under 70% of the paper's,
    // then, with the table's brightness just beyond, where it is half way between the two (the
    // edge itself, however blurred).
    let edge = |y: f64, from: f64, dir: f64| -> Option<f64> {
        let median = |mut v: Vec<f32>| -> Option<f32> {
            v.retain(|x| x.is_finite());
            if v.len() < 10 {
                return None;
            }
            v.sort_by(f32::total_cmp);
            Some(v[v.len() / 2])
        };
        let paper = median((0..20).map(|k| at(from - dir * k as f64 * 0.25, y)).collect())?;
        let cross = |thr: f32| -> Option<f64> {
            let mut prev = (from, at(from, y));
            for k in 1..=500 {
                let x = from + dir * k as f64 * 0.1;
                let v = at(x, y);
                if !v.is_finite() {
                    return None;
                }
                if v < thr {
                    let t = ((prev.1 - thr) / (prev.1 - v)).clamp(0.0, 1.0) as f64;
                    return Some(prev.0 + (x - prev.0) * t);
                }
                prev = (x, v);
            }
            None
        };
        let rough = cross(0.7 * paper)?;
        let table = median((0..20).map(|k| at(rough + dir * (3.0 + k as f64 * 0.25), y)).collect())?;
        if table > 0.6 * paper {
            return Some(rough);
        }
        cross((paper + table) / 2.0)
    };
    let widths: Vec<f64> = [60.0, 148.5, 240.0]
        .iter()
        .map(|&y| Some(edge(y, A4_WIDTH - 8.0, 1.0)? - edge(y, 8.0, -1.0)?))
        .collect::<Option<Vec<f64>>>()?;
    let (lo, hi) = (widths.iter().cloned().fold(f64::MAX, f64::min), widths.iter().cloned().fold(0.0, f64::max));
    (hi - lo < 1.0).then(|| widths.iter().sum::<f64>() / widths.len() as f64)
}

/// The four marker squares' centres in the photo, pixels, in the order of `CENTRES`.
fn find_markers(grey: &[u8], w: usize, h: usize) -> Option<[Point; 4]> {
    // Find them on a smaller copy: about a million pixels.
    let d = (((w * h) as f64 / 1.0e6).sqrt().ceil() as usize).max(1);
    let (sw, sh) = (w / d, h / d);
    if sw < 40 || sh < 40 {
        return None;
    }
    let mut small = vec![0f32; sw * sh];
    for y in 0..sh {
        for x in 0..sw {
            let mut s = 0u32;
            for yy in 0..d {
                for xx in 0..d {
                    s += grey[(y * d + yy) * w + x * d + xx] as u32;
                }
            }
            small[y * sw + x] = s as f32 / (d * d) as f32;
        }
    }
    // Dark against the paper near it: under half the brightest there is within a few blocks (a
    // square always has paper round it; a dark table beside the sheet does not pull the
    // threshold down, as a mean would).
    let bs = (sw.max(sh) / 60).max(4);
    let (bw, bh) = (sw.div_ceil(bs), sh.div_ceil(bs));
    let mut block = vec![0f32; bw * bh];
    for y in 0..sh {
        for x in 0..sw {
            let k = (y / bs) * bw + x / bs;
            block[k] = block[k].max(small[y * sw + x]);
        }
    }
    let reach = 3isize;
    let mut bright = vec![0f32; bw * bh];
    for by in 0..bh as isize {
        for bx in 0..bw as isize {
            let mut m = 0f32;
            for dy in -reach..=reach {
                for dx in -reach..=reach {
                    let (x, y) = (bx + dx, by + dy);
                    if x >= 0 && y >= 0 && x < bw as isize && y < bh as isize {
                        m = m.max(block[y as usize * bw + x as usize]);
                    }
                }
            }
            bright[by as usize * bw + bx as usize] = m;
        }
    }
    let dark: Vec<bool> = (0..sw * sh).map(|i| small[i] < 0.5 * bright[(i / sw / bs) * bw + (i % sw) / bs]).collect();
    let (labels, sizes) = components(&dark, sw, sh, true);
    // Each blob's moments.
    let n = sizes.len();
    let mut m = vec![[0f64; 9]; n]; // count, sx, sy, sxx, syy, sxy, minx, maxx, (miny,maxy packed below)
    let mut bb = vec![[usize::MAX, 0, usize::MAX, 0]; n];
    for y in 0..sh {
        for x in 0..sw {
            let l = labels[y * sw + x];
            if l == 0 {
                continue;
            }
            let k = l as usize - 1;
            let (fx, fy) = (x as f64, y as f64);
            let s = &mut m[k];
            s[0] += 1.0;
            s[1] += fx;
            s[2] += fy;
            s[3] += fx * fx;
            s[4] += fy * fy;
            s[5] += fx * fy;
            let b = &mut bb[k];
            b[0] = b[0].min(x);
            b[1] = b[1].max(x);
            b[2] = b[2].min(y);
            b[3] = b[3].max(y);
        }
    }
    let total = (sw * sh) as f64;
    let mut cands: Vec<(Point, f64, [usize; 4], u32)> = Vec::new();
    for k in 0..n {
        let s = m[k];
        let cnt = s[0];
        if cnt < 30.0 || cnt > 0.02 * total {
            continue;
        }
        let (cx, cy) = (s[1] / cnt, s[2] / cnt);
        let (vxx, vyy, vxy) = (s[3] / cnt - cx * cx, s[4] / cnt - cy * cy, s[5] / cnt - cx * cy);
        let tr = vxx + vyy;
        let det = vxx * vyy - vxy * vxy;
        if det <= 0.0 {
            continue;
        }
        let disc = (tr * tr / 4.0 - det).max(0.0).sqrt();
        let (l1, l2) = (tr / 2.0 + disc, tr / 2.0 - disc);
        if l2 <= 0.0 || l1 / l2 > 2.5 {
            continue;
        }
        // Filled: a filled square (or rectangle) has exactly 12 * sqrt(det) of area.
        let fill = cnt / (12.0 * det.sqrt());
        let b = bb[k];
        let box_fill = cnt / (((b[1] - b[0] + 1) * (b[3] - b[2] + 1)) as f64);
        if !(0.85..=1.15).contains(&fill) || box_fill < 0.45 {
            continue;
        }
        cands.push(([cx, cy], cnt, b, k as u32 + 1));
    }
    cands.sort_by(|a, b| b.1.total_cmp(&a.1));
    cands.truncate(30);
    // The four, of like size, that make the biggest convex four-sided shape.
    let mut best: Option<(f64, [usize; 4])> = None;
    let c = cands.len();
    for a in 0..c {
        for b in a + 1..c {
            for e in b + 1..c {
                for f in e + 1..c {
                    let set = [a, b, e, f];
                    let sizes: Vec<f64> = set.iter().map(|&i| cands[i].1).collect();
                    let (lo, hi) = (sizes.iter().cloned().fold(f64::MAX, f64::min), sizes.iter().cloned().fold(0.0, f64::max));
                    if hi > 4.0 * lo {
                        continue;
                    }
                    let quad = order(set.map(|i| cands[i].0));
                    let Some(area) = convex_area(&quad) else { continue };
                    if best.is_none_or(|(ar, _)| area > ar) {
                        best = Some((area, set));
                    }
                }
            }
        }
    }
    let (_, set) = best?;
    // At full resolution: each square's centre, weighted by how dark each pixel is between the
    // paper's and the square's brightness.
    let refined = set.map(|i| {
        let (p, cnt, _, label) = cands[i];
        let side = cnt.sqrt() * d as f64;
        let half = 1.1 * side;
        let (cx, cy) = ((p[0] + 0.5) * d as f64, (p[1] + 0.5) * d as f64);
        let (xa, xb) = (((cx - half).max(0.0)) as usize, ((cx + half) as usize).min(w - 1));
        let (ya, yb) = (((cy - half).max(0.0)) as usize, ((cy + half) as usize).min(h - 1));
        let mut vals: Vec<u8> = Vec::new();
        for y in ya..=yb {
            vals.extend_from_slice(&grey[y * w + xa..=y * w + xb]);
        }
        vals.sort_unstable();
        let black = vals[vals.len() / 20] as f64;
        let white = vals[vals.len() * 19 / 20] as f64;
        if white - black < 20.0 {
            return [cx, cy];
        }
        // Something else dark in the window (a part or a coin laid near the square)? Then only
        // the square itself and its edge count.
        let crowded = (ya / d..=(yb / d).min(sh - 1)).any(|yy| (xa / d..=(xb / d).min(sw - 1)).any(|xx| labels[yy * sw + xx] != 0 && labels[yy * sw + xx] != label));
        let (mut sw_, mut sx, mut sy) = (0.0, 0.0, 0.0);
        for y in ya..=yb {
            for x in xa..=xb {
                let (sx_, sy_) = ((x / d).min(sw - 1), (y / d).min(sh - 1));
                let ours = || (sy_.saturating_sub(1)..=(sy_ + 1).min(sh - 1)).any(|yy| (sx_.saturating_sub(1)..=(sx_ + 1).min(sw - 1)).any(|xx| labels[yy * sw + xx] == label));
                if crowded && !ours() {
                    continue;
                }
                let v = grey[y * w + x] as f64;
                let wt = ((white - v) / (white - black)).clamp(0.0, 1.0);
                // Ignore the faint: only clearly dark pixels and the edge's grey count.
                let wt = if wt < 0.15 { 0.0 } else { wt };
                sw_ += wt;
                sx += wt * (x as f64 + 0.5);
                sy += wt * (y as f64 + 0.5);
            }
        }
        if sw_ > 0.0 { [sx / sw_, sy / sw_] } else { [cx, cy] }
    });
    let quad = order(refined);
    // Matched to the sheet's squares: the short sides (160 mm) first.
    let len = |a: Point, b: Point| (a[0] - b[0]).hypot(a[1] - b[1]);
    let short_first = len(quad[0], quad[1]) + len(quad[2], quad[3]) < len(quad[1], quad[2]) + len(quad[3], quad[0]);
    Some(if short_first { quad } else { [quad[1], quad[2], quad[3], quad[0]] })
}

/// Four points in the order the sheet's corners go (counter-clockwise on the sheet, which is
/// clockwise in the photo's own pixel coordinates, y down).
fn order(p: [Point; 4]) -> [Point; 4] {
    let c = [(p[0][0] + p[1][0] + p[2][0] + p[3][0]) / 4.0, (p[0][1] + p[1][1] + p[2][1] + p[3][1]) / 4.0];
    let mut q = p;
    q.sort_by(|a, b| {
        let ta = (a[1] - c[1]).atan2(a[0] - c[0]);
        let tb = (b[1] - c[1]).atan2(b[0] - c[0]);
        tb.total_cmp(&ta)
    });
    q
}

/// The area of a quadrilateral, if it is convex.
fn convex_area(q: &[Point; 4]) -> Option<f64> {
    let mut sign = 0.0;
    let mut area = 0.0;
    for i in 0..4 {
        let (a, b, c) = (q[i], q[(i + 1) % 4], q[(i + 2) % 4]);
        let cross = (b[0] - a[0]) * (c[1] - b[1]) - (b[1] - a[1]) * (c[0] - b[0]);
        if cross.abs() < 1e-9 || (sign != 0.0 && cross.signum() != sign) {
            return None;
        }
        sign = cross.signum();
        area += a[0] * b[1] - b[0] * a[1];
    }
    Some(area.abs() / 2.0)
}

fn polygon_centroid(p: &[Point; 4]) -> Point {
    let (mut a, mut cx, mut cy) = (0.0, 0.0, 0.0);
    for i in 0..4 {
        let (p0, p1) = (p[i], p[(i + 1) % 4]);
        let cr = p0[0] * p1[1] - p1[0] * p0[1];
        a += cr;
        cx += (p0[0] + p1[0]) * cr;
        cy += (p0[1] + p1[1]) * cr;
    }
    [cx / (3.0 * a), cy / (3.0 * a)]
}

/// The homography taking `src` to `dst` (four points each), as nine numbers, row by row.
pub(crate) fn homography(src: &[Point; 4], dst: &[Point; 4]) -> Option<[f64; 9]> {
    let mut a = [[0f64; 9]; 8];
    for i in 0..4 {
        let ([x, y], [u, v]) = (src[i], dst[i]);
        a[2 * i] = [x, y, 1.0, 0.0, 0.0, 0.0, -u * x, -u * y, u];
        a[2 * i + 1] = [0.0, 0.0, 0.0, x, y, 1.0, -v * x, -v * y, v];
    }
    // Gaussian elimination with partial pivoting.
    for col in 0..8 {
        let piv = (col..8).max_by(|&r, &s| a[r][col].abs().total_cmp(&a[s][col].abs()))?;
        if a[piv][col].abs() < 1e-12 {
            return None;
        }
        a.swap(col, piv);
        for r in 0..8 {
            if r != col {
                let f = a[r][col] / a[col][col];
                for k in col..9 {
                    a[r][k] -= f * a[col][k];
                }
            }
        }
    }
    let hv: Vec<f64> = (0..8).map(|i| a[i][8] / a[i][i]).collect();
    Some([hv[0], hv[1], hv[2], hv[3], hv[4], hv[5], hv[6], hv[7], 1.0])
}

pub(crate) fn apply(hm: &[f64; 9], p: Point) -> Point {
    let wz = hm[6] * p[0] + hm[7] * p[1] + hm[8];
    [(hm[0] * p[0] + hm[1] * p[1] + hm[2]) / wz, (hm[3] * p[0] + hm[4] * p[1] + hm[5]) / wz]
}

/// A pinhole camera: focal length in pixels, its axes (r1, r2, r3: the sheet's x, y and z in
/// the camera's frame), its translation, the principal point, and where it is on the sheet.
struct Camera {
    f: f64,
    r: [[f64; 3]; 3],
    t: [f64; 3],
    c: Point,
    centre: [f64; 3],
    lean: f64,
    from: Focal,
}

impl Camera {
    fn project(&self, p: [f64; 3]) -> Point {
        let q: Vec<f64> = (0..3).map(|k| self.r[0][k] * p[0] + self.r[1][k] * p[1] + self.r[2][k] * p[2] + self.t[k]).collect();
        [self.f * q[0] / q[2] + self.c[0], self.f * q[1] / q[2] + self.c[1]]
    }
}

fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn norm3(a: [f64; 3]) -> f64 {
    dot(a, a).sqrt()
}

fn cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}

/// The camera from the sheet-to-photo homography: the principal point is taken at the photo's
/// middle and the pixels square, as phones' are.
fn camera(hm: &[f64; 9], w: usize, h: usize, exif_35: Option<f64>) -> Camera {
    let c = [w as f64 / 2.0, h as f64 / 2.0];
    let diag = (w as f64).hypot(h as f64);
    // The homography with the principal point moved to the origin; its columns.
    let g = [
        [hm[0] - c[0] * hm[6], hm[1] - c[0] * hm[7], hm[2] - c[0] * hm[8]],
        [hm[3] - c[1] * hm[6], hm[4] - c[1] * hm[7], hm[5] - c[1] * hm[8]],
        [hm[6], hm[7], hm[8]],
    ];
    let col = |k: usize| [g[0][k], g[1][k], g[2][k]];
    let (a, b) = (col(0), col(1));
    // The sheet's x and y axes are square to each other and the same length in the camera's
    // frame: two estimates of the focal length, when the photo is in enough perspective.
    let mut estimates = Vec::new();
    let den1 = a[2] * b[2];
    if den1.abs() > 1e-12 {
        estimates.push(-(a[0] * b[0] + a[1] * b[1]) / den1);
    }
    let den2 = b[2] * b[2] - a[2] * a[2];
    if den2.abs() > 1e-12 {
        estimates.push((a[0] * a[0] + a[1] * a[1] - b[0] * b[0] - b[1] * b[1]) / den2);
    }
    let fits = |f: f64| (0.3 * diag..=3.0 * diag).contains(&f);
    let persp: Vec<f64> = estimates.into_iter().filter(|f2| *f2 > 0.0).map(f64::sqrt).filter(|f| fits(*f)).collect();
    let usual = USUAL_FOCAL_35 / 43.27 * diag;
    let cam = match exif_35 {
        Some(f35) if fits(f35 / 43.27 * diag) => pose(&col, c, f35 / 43.27 * diag, Focal::Exif),
        _ if persp.len() == 2 && (persp[0] / persp[1] - 1.0).abs() < 0.25 => {
            // Worked out from the perspective, it is only good when there is plenty of it: a
            // photo taken nearly straight down says little about the lens.
            let cam = pose(&col, c, (persp[0] * persp[1]).sqrt(), Focal::Perspective);
            if cam.lean >= MIN_LEAN { cam } else { pose(&col, c, usual, Focal::Assumed) }
        }
        _ => pose(&col, c, usual, Focal::Assumed),
    };
    cam
}

/// A photo leaning less than this from straight down (degrees) does not say its focal length.
const MIN_LEAN: f64 = 12.0;

/// The camera's pose from the homography's columns, for a focal length `f`.
fn pose(col: &dyn Fn(usize) -> [f64; 3], c: Point, f: f64, from: Focal) -> Camera {
    let kinv = |v: [f64; 3]| [v[0] / f, v[1] / f, v[2]];
    let (a, b, t) = (kinv(col(0)), kinv(col(1)), kinv(col(2)));
    let mut lambda = 2.0 / (norm3(a) + norm3(b));
    if t[2] * lambda < 0.0 {
        lambda = -lambda;
    }
    let r1 = a.map(|v| v * lambda);
    let r1 = r1.map(|v| v / norm3(r1));
    let r2 = b.map(|v| v * lambda);
    let d = dot(r1, r2);
    let r2 = [r2[0] - d * r1[0], r2[1] - d * r1[1], r2[2] - d * r1[2]];
    let r2 = r2.map(|v| v / norm3(r2));
    let r3 = cross(r1, r2);
    let t = t.map(|v| v * lambda);
    let centre = [-dot(r1, t), -dot(r2, t), -dot(r3, t)];
    let lean = r3[2].abs().clamp(0.0, 1.0).acos().to_degrees();
    Camera { f, r: [r1, r2, r3], t, c, centre, lean, from }
}

pub(crate) fn bilinear(grey: &[u8], w: usize, h: usize, u: f64, v: f64) -> f32 {
    let (x, y) = (u - 0.5, v - 0.5);
    if x < 0.0 || y < 0.0 || x >= (w - 1) as f64 || y >= (h - 1) as f64 {
        return f32::NAN;
    }
    let (xi, yi) = (x as usize, y as usize);
    let (fx, fy) = ((x - xi as f64) as f32, (y - yi as f64) as f32);
    let g = |xx: usize, yy: usize| grey[yy * w + xx] as f32;
    let top = g(xi, yi) * (1.0 - fx) + g(xi + 1, yi) * fx;
    let bot = g(xi, yi + 1) * (1.0 - fx) + g(xi + 1, yi + 1) * fx;
    top * (1.0 - fy) + bot * fy
}

/// Brightness as a fraction of the paper's there: a smooth (quadratic) surface fitted to the
/// brightest of each 5 mm block, leaving out blocks well under it (the part).
fn even_light(val: &[f32], nx: usize, ny: usize) -> Vec<f32> {
    let b = (5.0 / STEP) as usize;
    let mut samples: Vec<(f64, f64, f64)> = Vec::new();
    for by in (0..ny).step_by(b) {
        for bx in (0..nx).step_by(b) {
            let mut v: Vec<f32> = Vec::new();
            for y in by..(by + b).min(ny) {
                for x in bx..(bx + b).min(nx) {
                    let s = val[y * nx + x];
                    if s.is_finite() {
                        v.push(s);
                    }
                }
            }
            if v.len() < b * b / 2 {
                continue;
            }
            v.sort_by(f32::total_cmp);
            let p90 = v[v.len() * 9 / 10] as f64;
            samples.push(((bx + b / 2) as f64 / nx as f64, (by + b / 2) as f64 / ny as f64, p90));
        }
    }
    let terms = |x: f64, y: f64| [1.0, x, y, x * x, y * y, x * y];
    let mut coef = [samples.iter().map(|s| s.2).fold(0.0, f64::max), 0.0, 0.0, 0.0, 0.0, 0.0];
    let surface = |c: &[f64; 6], x: f64, y: f64| terms(x, y).iter().zip(c).map(|(t, k)| t * k).sum::<f64>();
    for _ in 0..4 {
        let keep: Vec<&(f64, f64, f64)> = samples.iter().filter(|s| s.2 > 0.8 * surface(&coef, s.0, s.1)).collect();
        if keep.len() < 12 {
            break;
        }
        // Least squares: the normal equations, 6 x 6.
        let mut m = [[0f64; 7]; 6];
        for s in &keep {
            let t = terms(s.0, s.1);
            for i in 0..6 {
                for j in 0..6 {
                    m[i][j] += t[i] * t[j];
                }
                m[i][6] += t[i] * s.2;
            }
        }
        let Some(c) = solve6(m) else { break };
        coef = c;
    }
    let mut out = vec![f32::NAN; nx * ny];
    for y in 0..ny {
        for x in 0..nx {
            let paper = surface(&coef, (x as f64 + 0.5) / nx as f64, (y as f64 + 0.5) / ny as f64);
            let v = val[y * nx + x];
            if v.is_finite() && paper > 1.0 {
                out[y * nx + x] = (v as f64 / paper) as f32;
            }
        }
    }
    out
}

fn solve6(mut m: [[f64; 7]; 6]) -> Option<[f64; 6]> {
    for col in 0..6 {
        let piv = (col..6).max_by(|&r, &s| m[r][col].abs().total_cmp(&m[s][col].abs()))?;
        if m[piv][col].abs() < 1e-12 {
            return None;
        }
        m.swap(col, piv);
        for r in 0..6 {
            if r != col {
                let f = m[r][col] / m[col][col];
                for k in col..7 {
                    m[r][k] -= f * m[col][k];
                }
            }
        }
    }
    Some([0, 1, 2, 3, 4, 5].map(|i| m[i][6] / m[i][i]))
}

/// Otsu's threshold on brightness relative to the paper, kept between 0.25 and 0.85.
fn otsu(norm: &[f32]) -> f32 {
    let bins = 256usize;
    let mut hist = vec![0f64; bins];
    let mut n = 0.0;
    for &v in norm.iter().filter(|v| v.is_finite()) {
        let k = ((v / 1.5).clamp(0.0, 0.999) * bins as f32) as usize;
        hist[k] += 1.0;
        n += 1.0;
    }
    let total: f64 = hist.iter().enumerate().map(|(k, c)| k as f64 * c).sum();
    let (mut wb, mut sb, mut best, mut at) = (0.0, 0.0, -1.0, bins / 2);
    for k in 0..bins {
        wb += hist[k];
        if wb == 0.0 || wb == n {
            continue;
        }
        sb += k as f64 * hist[k];
        let (mb, mf) = (sb / wb, (total - sb) / (n - wb));
        let between = wb * (n - wb) * (mb - mf) * (mb - mf);
        if between > best {
            best = between;
            at = k;
        }
    }
    ((at as f32 + 1.0) / bins as f32 * 1.5).clamp(0.25, 0.85)
}

/// Connected blobs of `true` (4-connected, or 8 when `eight`): each pixel's blob (0 for none,
/// else 1 on) and each blob's size.
pub(crate) fn components(img: &[bool], w: usize, h: usize, eight: bool) -> (Vec<u32>, Vec<usize>) {
    let mut labels = vec![0u32; w * h];
    let mut sizes = Vec::new();
    let mut stack = Vec::new();
    for start in 0..w * h {
        if !img[start] || labels[start] != 0 {
            continue;
        }
        let label = sizes.len() as u32 + 1;
        labels[start] = label;
        stack.push(start);
        let mut count = 0;
        while let Some(i) = stack.pop() {
            count += 1;
            let (x, y) = ((i % w) as isize, (i / w) as isize);
            for (dx, dy) in [(1, 0), (-1, 0), (0, 1), (0, -1), (1, 1), (1, -1), (-1, 1), (-1, -1)].iter().take(if eight { 8 } else { 4 }) {
                let (xx, yy) = (x + dx, y + dy);
                if xx < 0 || yy < 0 || xx >= w as isize || yy >= h as isize {
                    continue;
                }
                let j = yy as usize * w + xx as usize;
                if img[j] && labels[j] == 0 {
                    labels[j] = label;
                    stack.push(j);
                }
            }
        }
        sizes.push(count);
    }
    (labels, sizes)
}

/// The edges of `mask` as closed loops, in pixel coordinates (pixel centres at whole numbers),
/// each point where brightness crosses `thr` between a pixel in and one out (marching squares,
/// the mask's blobs taken 8-connected).
fn contours(mask: &[bool], norm: &[f32], thr: f32, nx: usize, ny: usize) -> Vec<Vec<[f64; 2]>> {
    // Lattice points are pixel centres, padded by one all round with "out".
    let (lw, lh) = (nx + 2, ny + 2);
    let inside = |x: usize, y: usize| x >= 1 && y >= 1 && x <= nx && y <= ny && mask[(y - 1) * nx + x - 1];
    let value = |x: usize, y: usize| if x >= 1 && y >= 1 && x <= nx && y <= ny { norm[(y - 1) * nx + x - 1] } else { f32::NAN };
    // An edge of the lattice: horizontal from (x, y) to (x + 1, y), or vertical to (x, y + 1).
    let hid = |x: usize, y: usize| 2 * (y * lw + x);
    let vid = |x: usize, y: usize| 2 * (y * lw + x) + 1;
    let crossing = |a: (usize, usize), b: (usize, usize)| -> [f64; 2] {
        let (ia, va, vb) = (inside(a.0, a.1), value(a.0, a.1), value(b.0, b.1));
        let (p, q, vp, vq) = if ia { (a, b, va, vb) } else { (b, a, vb, va) };
        let mut t = 0.5f32;
        if vp.is_finite() && vq.is_finite() && vp < thr && vq >= thr && vq > vp {
            t = ((thr - vp) / (vq - vp)).clamp(0.1, 0.9);
        }
        let t = t as f64;
        [p.0 as f64 + t * (q.0 as f64 - p.0 as f64) - 1.0, p.1 as f64 + t * (q.1 as f64 - p.1 as f64) - 1.0]
    };
    let mut links: HashMap<usize, Vec<usize>> = HashMap::default();
    let mut points: HashMap<usize, [f64; 2]> = HashMap::default();
    for y in 0..lh - 1 {
        for x in 0..lw - 1 {
            // Corners: top left, top right, bottom right, bottom left.
            let c = [inside(x, y), inside(x + 1, y), inside(x + 1, y + 1), inside(x, y + 1)];
            let n = c.iter().filter(|&&b| b).count();
            if n == 0 || n == 4 {
                continue;
            }
            // Edges: top, right, bottom, left, with their lattice ends.
            let edges = [
                (hid(x, y), (x, y), (x + 1, y)),
                (vid(x + 1, y), (x + 1, y), (x + 1, y + 1)),
                (hid(x, y + 1), (x, y + 1), (x + 1, y + 1)),
                (vid(x, y), (x, y), (x, y + 1)),
            ];
            let crossed: Vec<usize> = (0..4).filter(|&k| c[k] != c[(k + 1) % 4]).collect();
            for &k in &crossed {
                let (id, a, b) = edges[k];
                points.entry(id).or_insert_with(|| crossing(a, b));
            }
            let pairs: Vec<(usize, usize)> = if crossed.len() == 2 {
                vec![(crossed[0], crossed[1])]
            } else if c[0] && c[2] {
                // Diagonal: joined (8-connected), so the two "out" corners are cut off.
                vec![(0, 1), (2, 3)]
            } else {
                vec![(1, 2), (3, 0)]
            };
            for (p, q) in pairs {
                let (ip, iq) = (edges[p].0, edges[q].0);
                links.entry(ip).or_default().push(iq);
                links.entry(iq).or_default().push(ip);
            }
        }
    }
    let mut seen: HashMap<usize, bool> = HashMap::default();
    let mut loops = Vec::new();
    let mut keys: Vec<usize> = links.keys().copied().collect();
    keys.sort_unstable();
    for start in keys {
        if seen.contains_key(&start) {
            continue;
        }
        let mut lp = Vec::new();
        let (mut prev, mut cur) = (usize::MAX, start);
        loop {
            seen.insert(cur, true);
            lp.push(points[&cur]);
            let next = links[&cur].iter().copied().find(|&n| n != prev && !seen.contains_key(&n));
            match next {
                Some(n) => {
                    prev = cur;
                    cur = n;
                }
                None => break,
            }
        }
        loops.push(lp);
    }
    loops
}

/// A closed loop started half way along its longest straight stretch, so no corner is split
/// between its end and its start.
fn start_on_a_straight(pts: Vec<Point>, tol: f64) -> Vec<Point> {
    let n = pts.len();
    // The longest run of points within `tol` of the chord between its ends, grown greedily.
    let (mut best, mut at) = (0usize, 0usize);
    let mut i = 0;
    while i < n {
        let mut j = i + 2;
        while j < i + n {
            let (a, b) = (pts[i % n], pts[j % n]);
            let len = (b[0] - a[0]).hypot(b[1] - a[1]).max(1e-12);
            let off = (i + 1..j).map(|k| pts[k % n]).map(|p| (((p[0] - a[0]) * (b[1] - a[1]) - (p[1] - a[1]) * (b[0] - a[0])) / len).abs()).fold(0.0, f64::max);
            if off > tol {
                break;
            }
            j += 1;
        }
        if j - 1 - i > best {
            best = j - 1 - i;
            at = (i + best / 2) % n;
        }
        // Skip ahead: a run starting inside this one is shorter.
        i = if j - 1 - i > 4 { i + (j - 1 - i) / 2 } else { i + 1 };
    }
    let mut out = pts[at..].to_vec();
    out.extend_from_slice(&pts[..at]);
    out
}

/// Turns the outline so its edges run along the axes: by the length-weighted median of its
/// lines' directions, taken a quarter turn round. Returns the turn, degrees.
fn square_to_axes(entities: &mut [Entity]) -> f64 {
    let mut samples: Vec<(f64, f64)> = entities
        .iter()
        .filter_map(|e| match e.shape {
            Shape::Line { a, b } => {
                let ang = (b[1] - a[1]).atan2(b[0] - a[0]).to_degrees();
                Some(((ang + 45.0).rem_euclid(90.0) - 45.0, (a[0] - b[0]).hypot(a[1] - b[1])))
            }
            _ => None,
        })
        .collect();
    let longest = samples.iter().map(|s| s.1).fold(0.0, f64::max);
    samples.retain(|s| s.1 > 0.2 * longest);
    let total: f64 = samples.iter().map(|s| s.1).sum();
    if total <= 0.0 {
        return 0.0;
    }
    samples.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut acc = 0.0;
    let tilt = samples.iter().find(|s| {
        acc += s.1;
        acc >= total / 2.0
    }).map_or(0.0, |s| s.0);
    let (c, s) = ((-tilt).to_radians().cos(), (-tilt).to_radians().sin());
    let turn = |p: Point| [c * p[0] - s * p[1], s * p[0] + c * p[1]];
    for e in entities.iter_mut() {
        e.shape = match std::mem::replace(&mut e.shape, Shape::Other(String::new())) {
            Shape::Line { a, b } => Shape::Line { a: turn(a), b: turn(b) },
            Shape::Circle { centre, radius } => Shape::Circle { centre: turn(centre), radius },
            Shape::Arc { centre, radius, start, end } => Shape::Arc { centre: turn(centre), radius, start: (start - tilt).rem_euclid(360.0), end: (end - tilt).rem_euclid(360.0) },
            other => other,
        };
    }
    tilt
}

/// The 35 mm equivalent focal length a JPEG's EXIF gives (tag 0xA405), if it does.
fn exif_focal_35(bytes: &[u8]) -> Option<f64> {
    if !bytes.starts_with(&[0xFF, 0xD8]) {
        return None;
    }
    let mut i = 2;
    while i + 4 <= bytes.len() && bytes[i] == 0xFF {
        let marker = bytes[i + 1];
        let len = u16::from_be_bytes([bytes[i + 2], bytes[i + 3]]) as usize;
        if marker == 0xDA || len < 2 {
            break;
        }
        let seg = bytes.get(i + 4..i + 2 + len)?;
        if marker == 0xE1 && seg.starts_with(b"Exif\0\0") {
            return exif_tag(&seg[6..]);
        }
        i += 2 + len;
    }
    None
}

fn exif_tag(tiff: &[u8]) -> Option<f64> {
    let le = tiff.get(0..2)? == b"II";
    let u16_at = |o: usize| tiff.get(o..o + 2).map(|b| if le { u16::from_le_bytes([b[0], b[1]]) } else { u16::from_be_bytes([b[0], b[1]]) });
    let u32_at = |o: usize| tiff.get(o..o + 4).map(|b| if le { u32::from_le_bytes([b[0], b[1], b[2], b[3]]) } else { u32::from_be_bytes([b[0], b[1], b[2], b[3]]) });
    let find = |ifd: usize, tag: u16| -> Option<usize> {
        let n = u16_at(ifd)? as usize;
        (0..n).map(|k| ifd + 2 + 12 * k).find(|&e| u16_at(e) == Some(tag))
    };
    let ifd0 = u32_at(4)? as usize;
    let exif = u32_at(find(ifd0, 0x8769)? + 8)? as usize;
    let entry = find(exif, 0xA405)?;
    let v = u16_at(entry + 8)? as f64;
    (v > 0.0).then_some(v)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_homography_maps_its_four_points() {
        let src = CENTRES;
        let dst = [[100.0, 900.0], [700.0, 950.0], [650.0, 80.0], [120.0, 60.0]];
        let hm = homography(&src, &dst).unwrap();
        for i in 0..4 {
            let p = apply(&hm, src[i]);
            assert!((p[0] - dst[i][0]).abs() < 1e-6 && (p[1] - dst[i][1]).abs() < 1e-6);
        }
    }

    #[test]
    fn the_camera_comes_back_from_its_homography() {
        // A camera 300 mm over (40, 90) on the sheet, leaning about 16 degrees: project the
        // corners, then find it again from them.
        let (w, h) = (1800usize, 2400usize);
        let f = 26.0 / 43.27 * (w as f64).hypot(h as f64);
        let cam_pos = [40.0, 90.0, 300.0];
        let target = [105.0, 150.0, 0.0];
        let fwd = {
            let d = [target[0] - cam_pos[0], target[1] - cam_pos[1], target[2] - cam_pos[2]];
            d.map(|v| v / norm3(d))
        };
        let right = cross(fwd, [0.0, 1.0, 0.0]);
        let right = right.map(|v| v / norm3(right));
        let down = cross(fwd, right);
        // World to camera: rows right, down, forward; r1, r2, r3 are its columns.
        let rows = [right, down, fwd];
        let r = [[rows[0][0], rows[1][0], rows[2][0]], [rows[0][1], rows[1][1], rows[2][1]], [rows[0][2], rows[1][2], rows[2][2]]];
        let t = [-dot(rows[0], cam_pos), -dot(rows[1], cam_pos), -dot(rows[2], cam_pos)];
        let truth = Camera { f, r, t, c: [w as f64 / 2.0, h as f64 / 2.0], centre: cam_pos, lean: 0.0, from: Focal::Assumed };
        let pts = CENTRES.map(|p| truth.project([p[0], p[1], 0.0]));
        let hm = homography(&CENTRES, &pts).unwrap();
        let cam = camera(&hm, w, h, None);
        assert_eq!(cam.from, Focal::Perspective);
        assert!((cam.f / f - 1.0).abs() < 1e-3, "{} vs {f}", cam.f);
        for k in 0..3 {
            assert!((cam.centre[k] - cam_pos[k]).abs() < 0.5, "{:?}", cam.centre);
        }
        // A point on the top face of a part 6 thick projects where the true camera puts it.
        let p = [100.0, 140.0, 6.0];
        let (a, b) = (cam.project(p), truth.project(p));
        assert!((a[0] - b[0]).abs() < 0.05 && (a[1] - b[1]).abs() < 0.05);
    }
}

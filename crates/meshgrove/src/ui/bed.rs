//! The print bed under a model in the 3D views, at true scale: which printer's bed it is, how it
//! lies under the model (centred, the model standing on it, turned where the model only fits
//! turned), and drawing it round the picture of the model: what lies behind the model before the
//! picture, what lies in front of it after.

use egui::{Color32, Painter, Pos2, Rect, Shape, Stroke, pos2};
use glam::{Mat4, Vec3, Vec4};
use meshgrove_core::Aabb;
use meshgrove_core::printer::{self, Fit, Printer};

/// Fine grid lines, in mm.
const FINE: f32 = 10.0;
/// Coarse grid lines, in mm.
const COARSE: f32 = 50.0;
/// The colour of what sticks out, as the frame round a plugin's model has it.
const OVER: Color32 = Color32::from_rgb(0xFF, 0x4D, 0x4D);

/// The printer whose bed shows under a model of `size` (mm): the one named `chosen` where it is
/// among `printers`, else the first the model fits on ([`printer::best_fit`]), and how it fits.
pub fn choose<'a>(size: [f32; 3], printers: &'a [Printer], chosen: Option<&str>) -> Option<(&'a Printer, Fit)> {
    if let Some(p) = chosen.and_then(|name| printers.iter().find(|p| p.name == name)) {
        return Some((p, printer::fit(size, &p.bed())));
    }
    printer::best_fit(size, printers).map(|(fit, p)| (p, fit))
}

/// A bed as it lies under the model, in the mesh's recentred coordinates (the model's box is
/// centred on the origin).
#[derive(Debug, Clone, PartialEq)]
pub struct PlacedBed {
    /// The printer's name; empty for a plugin's bed.
    pub name: String,
    /// Width and depth of the plate and height of the build volume (0: none), in mm.
    pub size: [f32; 3],
    /// How far the bed is turned under the model (degrees): as far as the model has to be turned
    /// on it to fit.
    pub turn_deg: f32,
    /// The height of the plate: the model's bottom.
    pub z: f32,
    pub fit: Fit,
    /// The sides of the build volume the model sticks out of: −x, +x, −y, +y, bottom, top (in the
    /// bed's own directions).
    pub over: [bool; 6],
}

impl PlacedBed {
    /// The bed of `printer` under a model with the bounds `model`, placed as `fit` says.
    pub fn of(printer: &Printer, fit: Fit, model: &Aabb) -> PlacedBed {
        let turn_deg = match fit {
            Fit::Rotated(angle) => angle,
            _ => 0.0,
        };
        let mut bed = PlacedBed {
            name: printer.name.clone(),
            size: [printer.x, printer.y, printer.z],
            turn_deg,
            z: model.min.z,
            fit,
            over: [false; 6],
        };
        bed.over = bed.sticking_out(model);
        bed
    }

    /// A plugin's plate of `size` (mm) under the model, straight, without a build volume.
    pub fn plate(size: [f32; 2], model: &Aabb) -> PlacedBed {
        PlacedBed {
            name: String::new(),
            size: [size[0], size[1], 0.0],
            turn_deg: 0.0,
            z: model.min.z,
            fit: Fit::Fits,
            over: [false; 6],
        }
    }

    /// A point of the bed (`x`, `y` from its centre along its own sides, `h` above the plate) in
    /// the mesh's coordinates.
    fn point(&self, x: f32, y: f32, h: f32) -> Vec3 {
        let (s, c) = (-self.turn_deg.to_radians()).sin_cos();
        Vec3::new(x * c - y * s, x * s + y * c, self.z + h)
    }

    /// A direction of the bed in the mesh's coordinates.
    fn direction(&self, d: Vec3) -> Vec3 {
        self.point(d.x, d.y, 0.0).with_z(d.z)
    }

    /// The corners of the plate, round it.
    fn plate_corners(&self) -> [Vec3; 4] {
        let [hx, hy] = [self.size[0] / 2.0, self.size[1] / 2.0];
        [(-hx, -hy), (hx, -hy), (hx, hy), (-hx, hy)].map(|(x, y)| self.point(x, y, 0.0))
    }

    /// The box round the plate, for the camera to keep it in the picture.
    pub fn plate_bounds(&self) -> Aabb {
        let corners = self.plate_corners();
        let min = corners.iter().fold(Vec3::splat(f32::INFINITY), |m, c| m.min(*c));
        let max = corners.iter().fold(Vec3::splat(f32::NEG_INFINITY), |m, c| m.max(*c));
        Aabb { min, max }
    }

    /// The sides of the build volume a model with the bounds `model` sticks out of (by more than
    /// a twentieth of a millimetre), measured along the bed's own sides.
    fn sticking_out(&self, model: &Aabb) -> [bool; 6] {
        // The model's footprint turned into the bed's directions.
        let (s, c) = self.turn_deg.to_radians().sin_cos();
        let (mut lo, mut hi) = (glam::Vec2::splat(f32::INFINITY), glam::Vec2::splat(f32::NEG_INFINITY));
        for (x, y) in [
            (model.min.x, model.min.y),
            (model.max.x, model.min.y),
            (model.max.x, model.max.y),
            (model.min.x, model.max.y),
        ] {
            let p = glam::Vec2::new(x * c - y * s, x * s + y * c);
            (lo, hi) = (lo.min(p), hi.max(p));
        }
        let [hx, hy, height] = [self.size[0] / 2.0, self.size[1] / 2.0, self.size[2]];
        const EPS: f32 = 0.05;
        [
            lo.x < -hx - EPS,
            hi.x > hx + EPS,
            lo.y < -hy - EPS,
            hi.y > hy + EPS,
            false,
            height > 0.0 && model.max.z - model.min.z > height + EPS,
        ]
    }

    /// Whether the plate lies behind the model for a camera at `eye`: it looks at it from above.
    pub fn seen_from_above(&self, eye: Vec3) -> bool {
        eye.z >= self.z
    }

    /// Draws the bed: with `front` false what lies behind the picture of the model (the plate seen
    /// from above, the far sides of the build volume), with `front` true what lies in front of it.
    /// `ink` is the colour of its lines; `volume` adds the build volume.
    pub fn paint(&self, painter: &Painter, screen: &Screen, ink: Color32, front: bool, volume: bool) {
        let above = self.seen_from_above(screen.eye);
        // The plate is behind the model seen from above and in front of it seen from below,
        // where it lets the model show through.
        if above != front {
            self.paint_plate(painter, screen, ink, if above { 1.0 } else { 0.45 });
        }
        if volume && self.size[2] > 0.0 {
            self.paint_volume(painter, screen, ink, front);
        }
    }

    fn paint_plate(&self, painter: &Painter, screen: &Screen, ink: Color32, strength: f32) {
        let corners = self.plate_corners();
        let outline = screen.polygon(&corners);
        if outline.len() >= 3 {
            painter.add(Shape::convex_polygon(outline, ink.gamma_multiply(0.22 * strength), Stroke::NONE));
        }
        let [w, d] = [self.size[0], self.size[1]];
        let (hx, hy) = (w / 2.0, d / 2.0);
        // How far apart the fine lines come on the screen, across each side: they fade before they
        // would run together.
        let fade = |along: Vec3| {
            let gap = screen.distance(self.point(0.0, 0.0, 0.0), self.point(along.x, along.y, 0.0));
            ((gap.unwrap_or(0.0) - 4.0) / 6.0).clamp(0.0, 1.0)
        };
        let (fade_x, fade_y) = (fade(Vec3::X * FINE), fade(Vec3::Y * FINE));
        let line = |painter: &Painter, a: Vec3, b: Vec3, stroke: Stroke| {
            if let Some(ends) = screen.segment(a, b) {
                painter.line_segment(ends, stroke);
            }
        };
        let fine = |fade: f32| Stroke::new(0.5, ink.gamma_multiply(0.5 * fade * strength));
        let coarse = Stroke::new(1.0, ink.gamma_multiply(0.85 * strength));
        for (at, major) in grid_lines(w) {
            if major || fade_x > 0.0 {
                line(
                    painter,
                    self.point(at, -hy, 0.0),
                    self.point(at, hy, 0.0),
                    if major { coarse } else { fine(fade_x) },
                );
            }
        }
        for (at, major) in grid_lines(d) {
            if major || fade_y > 0.0 {
                line(
                    painter,
                    self.point(-hx, at, 0.0),
                    self.point(hx, at, 0.0),
                    if major { coarse } else { fine(fade_y) },
                );
            }
        }
        // The edge, red where the model sticks out over it.
        let sides = [(0, 1, 2), (1, 2, 1), (2, 3, 3), (3, 0, 0)];
        for (a, b, side) in sides {
            let stroke = if self.over[side] {
                Stroke::new(2.0, OVER.gamma_multiply(strength.max(0.8)))
            } else {
                Stroke::new(1.5, ink.gamma_multiply(strength))
            };
            line(painter, corners[a], corners[b], stroke);
        }
    }

    /// The build volume's edges: those between two sides turned away from the camera behind the
    /// model, the others in front of it; the edges of a side the model comes through red.
    fn paint_volume(&self, painter: &Painter, screen: &Screen, ink: Color32, front: bool) {
        let [hx, hy, height] = [self.size[0] / 2.0, self.size[1] / 2.0, self.size[2]];
        let corner = |i: usize| {
            let pick = |bit: usize, half: f32| if i >> bit & 1 == 1 { half } else { -half };
            self.point(pick(0, hx), pick(1, hy), if i & 4 == 4 { height } else { 0.0 })
        };
        let away: [bool; 6] = std::array::from_fn(|side| {
            let (axis, far) = (side / 2, side % 2 == 1);
            let mut local = Vec3::new(0.0, 0.0, height / 2.0);
            let half = [hx, hy, height / 2.0][axis];
            local[axis] += if far { half } else { -half };
            let on_side = self.point(local.x, local.y, local.z);
            let sign = if far { 1.0 } else { -1.0 };
            let outward = self.direction(Vec3::AXES[axis] * sign);
            outward.dot(on_side - screen.eye) > 0.0
        });
        for along in 0..3 {
            let (b, c) = ((along + 1) % 3, (along + 2) % 3);
            for k in 0..4 {
                let (far_b, far_c) = (k & 1, k >> 1);
                let start = far_b << b | far_c << c;
                let sides = [2 * b + far_b, 2 * c + far_c];
                // The plate's own edges are drawn with the plate.
                if along != 2 && start & 4 == 0 {
                    continue;
                }
                let red = sides.iter().any(|&s| self.over[s]);
                let behind = sides.iter().all(|&s| away[s]) && !red;
                if behind == front {
                    continue;
                }
                let stroke = match (red, front) {
                    (true, _) => Stroke::new(1.5, OVER),
                    (false, true) => Stroke::new(1.0, ink.gamma_multiply(0.55)),
                    (false, false) => Stroke::new(1.0, ink.gamma_multiply(0.35)),
                };
                if let Some(ends) = screen.segment(corner(start), corner(start | 1 << along)) {
                    painter.line_segment(ends, stroke);
                }
            }
        }
    }
}

/// Where the grid lines cross one side of a bed `length` mm long, from its centre, and whether
/// each is a coarse one: counted from the bed's corner, as the slicers draw it, every 10 mm and
/// every 50 mm the stronger, the edges left to the outline.
pub fn grid_lines(length: f32) -> Vec<(f32, bool)> {
    let steps = (length / FINE - 1e-3).floor() as i32;
    (1..=steps)
        .map(|i| i as f32 * FINE)
        .filter(|&at| at < length - 0.01)
        .map(|at| (at - length / 2.0, (at / COARSE).fract().abs() < 1e-4))
        .collect()
}

/// Puts the mesh's coordinates on the screen for one frame of the view: the camera's matrix,
/// where the camera is, and the rectangle the picture fills.
pub struct Screen {
    matrix: Mat4,
    rect: Rect,
    pub eye: Vec3,
}

impl Screen {
    pub fn new(matrix: Mat4, rect: Rect) -> Screen {
        Screen { matrix, rect, eye: eye_of(&matrix) }
    }

    fn clip(&self, p: Vec3) -> Vec4 {
        self.matrix * p.extend(1.0)
    }

    fn at(&self, clip: Vec4) -> Pos2 {
        let (c, half) = (self.rect.center(), self.rect.size() * 0.5);
        pos2(c.x + clip.x / clip.w * half.x, c.y - clip.y / clip.w * half.y)
    }

    /// The line between two points on the screen, cut off where it passes in front of the near
    /// plane; `None` when all of it does.
    pub fn segment(&self, a: Vec3, b: Vec3) -> Option<[Pos2; 2]> {
        let (a, b) = clip_segment(self.clip(a), self.clip(b))?;
        Some([self.at(a), self.at(b)])
    }

    /// A flat polygon on the screen, cut off where it passes in front of the near plane.
    pub fn polygon(&self, points: &[Vec3]) -> Vec<Pos2> {
        let clipped: Vec<Vec4> = points.iter().map(|&p| self.clip(p)).collect();
        clip_polygon(&clipped).into_iter().map(|c| self.at(c)).collect()
    }

    /// How far apart two points are on the screen, in points; `None` when either is behind the
    /// camera.
    fn distance(&self, a: Vec3, b: Vec3) -> Option<f32> {
        let (ca, cb) = (self.clip(a), self.clip(b));
        (ca.w > 1e-6 && cb.w > 1e-6).then(|| self.at(ca).distance(self.at(cb)))
    }
}

/// Where the camera of a view-projection matrix is: the point it takes to w = 0 at the centre
/// of the view.
fn eye_of(matrix: &Mat4) -> Vec3 {
    let h = matrix.inverse() * Vec4::new(0.0, 0.0, 1.0, 0.0);
    if h.w.abs() < 1e-12 { Vec3::ZERO } else { h.truncate() / h.w }
}

/// What lies of a line in clip space behind the near plane (depth ≥ 0, the depth range of wgpu).
fn clip_segment(a: Vec4, b: Vec4) -> Option<(Vec4, Vec4)> {
    match (a.z >= 0.0, b.z >= 0.0) {
        (true, true) => Some((a, b)),
        (false, false) => None,
        (true, false) => Some((a, a + (b - a) * (a.z / (a.z - b.z)))),
        (false, true) => Some((b + (a - b) * (b.z / (b.z - a.z)), b)),
    }
}

/// What lies of a polygon in clip space behind the near plane (one plane of Sutherland–Hodgman).
fn clip_polygon(points: &[Vec4]) -> Vec<Vec4> {
    let mut out = Vec::with_capacity(points.len() + 1);
    for (i, &a) in points.iter().enumerate() {
        let b = points[(i + 1) % points.len()];
        if a.z >= 0.0 {
            out.push(a);
        }
        if (a.z >= 0.0) != (b.z >= 0.0) {
            out.push(a + (b - a) * (a.z / (a.z - b.z)));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use meshgrove_render::{Framing, ViewParams, view_projection};

    fn printer(name: &str, side: f32) -> Printer {
        Printer {
            name: name.into(),
            x: side,
            y: side,
            z: side,
            nozzle: None,
            materials: Vec::new(),
            gcode_names: Vec::new(),
        }
    }

    fn model(size: [f32; 3]) -> Aabb {
        let half = Vec3::from(size) / 2.0;
        Aabb { min: -half, max: half }
    }

    #[test]
    fn the_grid_counts_from_the_corner_with_a_coarse_line_every_fifty() {
        let coarse = |length| grid_lines(length).into_iter().filter(|l| l.1).map(|l| l.0).collect::<Vec<f32>>();
        assert_eq!(coarse(250.0), [-75.0, -25.0, 25.0, 75.0]);
        assert_eq!(coarse(220.0), [-60.0, -10.0, 40.0, 90.0]);
        assert_eq!(grid_lines(250.0).len(), 24, "every 10 mm, not on the edges");
        assert_eq!(grid_lines(255.0).len(), 25);
        assert!(grid_lines(5.0).is_empty());
    }

    #[test]
    fn the_bed_is_the_chosen_printers_else_the_first_the_model_fits_on() {
        let printers = [printer("Bambu Lab A1 mini", 180.0), printer("Anycubic Kobra S1", 250.0)];
        let name = |size, chosen| choose(size, &printers, chosen).map(|(p, f)| (p.name.as_str(), f));
        // The main printer first, where the model fits on it.
        assert_eq!(name([100.0, 100.0, 50.0], None), Some(("Bambu Lab A1 mini", Fit::Fits)));
        // Fitting straight on another one beats fitting turned on the main one.
        assert_eq!(name([200.0, 30.0, 20.0], None), Some(("Anycubic Kobra S1", Fit::Fits)));
        // Chosen by hand, even where it only fits turned.
        assert!(matches!(name([200.0, 30.0, 20.0], Some("Bambu Lab A1 mini")), Some((_, Fit::Rotated(_)))));
        // A printer that is gone: as if none was chosen.
        assert_eq!(name([200.0, 30.0, 20.0], Some("Prusa MK4")), Some(("Anycubic Kobra S1", Fit::Fits)));
        assert_eq!(choose([1.0; 3], &[], None), None);
    }

    #[test]
    fn a_model_that_only_fits_turned_gets_the_bed_turned_under_it() {
        let mini = printer("Bambu Lab A1 mini", 180.0);
        let rod = model([200.0, 30.0, 20.0]);
        let fit = printer::fit([200.0, 30.0, 20.0], &mini.bed());
        let bed = PlacedBed::of(&mini, fit, &rod);
        assert!(bed.turn_deg > 10.0 && bed.turn_deg < 80.0, "{}", bed.turn_deg);
        assert_eq!(bed.over, [false; 6], "turned, it fits");
        assert_eq!(bed.z, -10.0, "the plate at the model's bottom");
        // Straight it would stick out on both ends.
        let straight = PlacedBed { turn_deg: 0.0, ..bed.clone() };
        assert_eq!(straight.sticking_out(&rod), [true, true, false, false, false, false]);
        // Too tall: the top is red.
        let tower = model([20.0, 20.0, 200.0]);
        let too_tall = PlacedBed::of(&mini, printer::fit([20.0, 20.0, 200.0], &mini.bed()), &tower);
        assert_eq!(too_tall.over, [false, false, false, false, false, true]);
        // The camera keeps the turned plate in the picture.
        let b = bed.plate_bounds();
        assert!(b.size().x > 180.0 && b.size().y > 180.0 && b.min.z == -10.0 && b.max.z == -10.0);
    }

    #[test]
    fn lines_behind_the_camera_are_cut_off_at_the_near_plane() {
        let (a, b) = (Vec4::new(0.0, 0.0, 0.5, 1.0), Vec4::new(0.0, 0.0, -0.5, 0.2));
        let (a2, b2) = clip_segment(a, b).unwrap();
        assert_eq!(a2, a);
        assert!(b2.z.abs() < 1e-6, "{b2}");
        assert_eq!(clip_segment(b, a).map(|(p, q)| (p.z.abs() < 1e-6, q)), Some((true, a)));
        assert_eq!(clip_segment(b, b), None);
        // A square half behind the camera keeps its front half, with two new corners.
        let square = [
            Vec4::new(-1.0, 0.0, 0.5, 1.0),
            Vec4::new(1.0, 0.0, 0.5, 1.0),
            Vec4::new(1.0, 0.0, -0.5, 1.0),
            Vec4::new(-1.0, 0.0, -0.5, 1.0),
        ];
        let kept = clip_polygon(&square);
        assert_eq!(kept.len(), 4);
        assert!(kept.iter().all(|p| p.z >= -1e-6));
    }

    #[test]
    fn the_plate_is_behind_the_model_from_above_and_in_front_from_below() {
        let rod = model([200.0, 30.0, 20.0]);
        let bed = PlacedBed::of(&printer("Anycubic Kobra S1", 250.0), Fit::Fits, &rod);
        let fitted = Aabb { min: rod.min.min(bed.plate_bounds().min), max: rod.max.max(bed.plate_bounds().max) };
        let rect = Rect::from_min_size(Pos2::ZERO, egui::vec2(400.0, 300.0));
        let screen = |elevation_deg| {
            let view = ViewParams { elevation_deg, framing: Framing::Orbit, ..Default::default() };
            Screen::new(view_projection(&fitted, &view, rect.aspect_ratio()), rect)
        };
        assert!(bed.seen_from_above(screen(25.0).eye));
        assert!(!bed.seen_from_above(screen(-30.0).eye));
        // The whole plate is in the picture.
        let s = screen(25.0);
        for corner in bed.plate_corners() {
            let at = s.segment(corner, corner).unwrap()[0];
            assert!(rect.contains(at), "{at:?}");
        }
    }
}

//! Sizes on a plugin's 3D view, as in a drawing: extension lines from the edges of a box, a line
//! with arrows between them, the number in the middle on a backing in the axis colour (x red,
//! y green, z blue). Each size stands on an edge of its box that faces the camera, on the side
//! away from the box, so it never runs across the model; it moves as the camera turns. A click
//! on an editable number turns it into a field: Enter takes the new size, Esc keeps the old,
//! Tab takes it and goes on to the next.

use egui::{Color32, CursorIcon, Key, Pos2, Rect, Sense, Shape, Stroke, Ui, Vec2, pos2, vec2};
use glam::Vec3;
use meshgrove_core::config::DisplayUnits;

use crate::i18n::Lang;

/// How far the dimension line stands from its edge, in points.
const OFFSET: f32 = 26.0;
/// Extension lines run this far past the dimension line.
const OVERSHOOT: f32 = 6.0;
const ARROW: f32 = 8.0;

/// One size, in the viewer's recentred coordinates.
#[derive(Debug, Clone, PartialEq)]
pub struct Dimension {
    pub id: String,
    pub min: Vec3,
    pub max: Vec3,
    /// 0, 1, 2 for x, y, z.
    pub axis: usize,
    /// Millimetres.
    pub value: f64,
    pub decimals: u8,
    /// The range a typed size is kept to; none: shown only.
    pub edit: Option<[f64; 2]>,
    pub dashed: bool,
}

/// Where a dimension stands on screen.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Placed {
    /// The ends of the edge it measures.
    pub from: Pos2,
    pub to: Pos2,
    /// From the edge to the dimension line.
    pub out: Vec2,
}

impl Placed {
    /// The dimension line's ends.
    pub fn line(&self) -> [Pos2; 2] {
        [self.from + self.out, self.to + self.out]
    }
}

/// Where `d` stands: on the edge of its box along its axis that faces the camera, out to the
/// side away from the box. `project` puts a point on the screen; `towards` is the direction
/// the camera looks along at a point. `None` when no edge can be seen (the camera inside the
/// box, or the box flat towards it).
pub fn place(
    d: &Dimension,
    project: &dyn Fn(Vec3) -> Option<Pos2>,
    towards: &dyn Fn(Vec3) -> Vec3,
    view: Rect,
) -> Option<Placed> {
    let (a, u, v) = (d.axis, (d.axis + 1) % 3, (d.axis + 2) % 3);
    let corners = box_corners(d.min, d.max);
    let hull = convex_hull(&corners.iter().filter_map(|&c| project(c)).collect::<Vec<_>>());
    if hull.len() < 3 {
        return None;
    }
    let centre = hull.iter().fold(Vec2::ZERO, |s, p| s + p.to_vec2()) / hull.len() as f32;
    let size = d.max - d.min;
    let mut best: Option<(f32, Placed)> = None;
    for (su, sv) in [(false, false), (true, false), (false, true), (true, true)] {
        let mut start = d.min;
        start[u] = if su { d.max[u] } else { d.min[u] };
        start[v] = if sv { d.max[v] } else { d.min[v] };
        let mut end = start;
        end[a] = d.max[a];
        start[a] = d.min[a];
        let mid = (start + end) * 0.5;
        let (Some(from), Some(to), Some(at)) = (project(start), project(end), project(mid)) else { continue };
        let look = towards(mid);
        // The two faces the edge lies between: whether each faces the camera.
        let normal = |axis: usize, high: bool| Vec3::AXES[axis] * if high { 1.0 } else { -1.0 };
        let faces = [(u, su), (v, sv)];
        let seen = faces.map(|(axis, high)| normal(axis, high).dot(-look) > 1e-4);
        if !seen[0] && !seen[1] {
            continue;
        }
        for (axis, high) in faces {
            // Out along the normal of one of the two faces, by a step the screen shows.
            let step = size.max_element().max(1.0) * 0.05;
            let Some(ahead) = project(mid + normal(axis, high) * step) else { continue };
            let screen = ahead - at;
            if screen.length() < 1e-3 {
                continue;
            }
            let dir = screen.normalized();
            let away = (at.to_vec2() - centre).normalized();
            let mut score = dir.dot(away);
            // Pointing back over the box: only when nothing better is there.
            if score < 0.15 {
                score -= 1.5;
            }
            // An edge on the outline (one face seen, the other not) is where a drawing puts it.
            if seen[0] != seen[1] {
                score += 1.0;
            }
            // Lengths across the floor lie on the floor, as on a drawing's plan.
            if a != 2 && axis != 2 {
                score += 0.4;
            }
            if a != 2
                && !(if u == 2 {
                    su
                } else if v == 2 {
                    sv
                } else {
                    true
                })
            {
                score += 0.3;
            }
            // How square the line stands to its edge: a slanted one reads worse.
            let along = (to - from).normalized();
            score += 0.3 * (1.0 - along.dot(dir).abs());
            // A second set (dashed) stands further out, beyond the model's own sizes.
            let distance = if d.dashed { OFFSET * 2.3 } else { OFFSET };
            let placed = Placed { from, to, out: dir * distance };
            let [p, q] = placed.line();
            let middle = pos2((p.x + q.x) / 2.0, (p.y + q.y) / 2.0);
            if inside(&hull, p) || inside(&hull, q) || inside(&hull, middle) {
                score -= 2.0;
            }
            // The number (about 70 points wide) and the line stay in the view.
            let room = view.shrink2(vec2(36.0, 12.0));
            if !room.contains(middle + dir * 4.0) || !view.contains(p) || !view.contains(q) {
                score -= 1.0;
            }
            if best.as_ref().is_none_or(|(s, _)| score > *s) {
                best = Some((score, placed));
            }
        }
    }
    best.map(|(_, p)| p)
}

fn box_corners(min: Vec3, max: Vec3) -> [Vec3; 8] {
    std::array::from_fn(|i| {
        Vec3::new(
            if i & 1 == 0 { min.x } else { max.x },
            if i & 2 == 0 { min.y } else { max.y },
            if i & 4 == 0 { min.z } else { max.z },
        )
    })
}

/// The convex outline of points, counter-clockwise on screen (y down).
fn convex_hull(points: &[Pos2]) -> Vec<Pos2> {
    let mut p: Vec<Pos2> = points.to_vec();
    p.sort_by(|a, b| a.x.total_cmp(&b.x).then(a.y.total_cmp(&b.y)));
    p.dedup_by(|a, b| (*a - *b).length() < 1e-3);
    if p.len() < 3 {
        return p;
    }
    let cross = |o: Pos2, a: Pos2, b: Pos2| (a - o).x * (b - o).y - (a - o).y * (b - o).x;
    let mut hull: Vec<Pos2> = Vec::new();
    for pass in 0..2 {
        let start = hull.len();
        let items: Box<dyn Iterator<Item = &Pos2>> =
            if pass == 0 { Box::new(p.iter()) } else { Box::new(p.iter().rev()) };
        for &q in items {
            while hull.len() >= start + 2 && cross(hull[hull.len() - 2], hull[hull.len() - 1], q) <= 0.0 {
                hull.pop();
            }
            hull.push(q);
        }
        hull.pop();
    }
    hull
}

/// Whether a point lies inside a convex outline (a little inside its border).
fn inside(hull: &[Pos2], p: Pos2) -> bool {
    let n = hull.len();
    let side = |i: usize| {
        let (a, b) = (hull[i], hull[(i + 1) % n]);
        (b - a).x * (p - a).y - (b - a).y * (p - a).x
    };
    let first = side(0);
    (0..n).all(|i| {
        let s = side(i);
        s * first > 0.0 && s.abs() > 2.0 * (hull[(i + 1) % n] - hull[i]).length()
    })
}

/// The colour of an axis.
pub fn axis_colour(axis: usize) -> Color32 {
    match axis {
        0 => Color32::from_rgb(214, 48, 49),
        1 => Color32::from_rgb(39, 160, 72),
        _ => Color32::from_rgb(24, 52, 220),
    }
}

/// A number field open on one of the sizes.
#[derive(Debug, Default, Clone)]
pub struct Editing {
    pub id: String,
    pub text: String,
    /// The field still has to take the focus (it just opened).
    focus: bool,
}

/// What the sizes keep between frames.
#[derive(Debug, Default, Clone)]
pub struct DimensionsUi {
    pub editing: Option<Editing>,
}

/// The number of a size in the user's units: "163,6 mm", "6.44 in".
pub fn number(value: f64, decimals: u8, units: DisplayUnits, lang: Lang) -> String {
    let (shown, places) = match units {
        DisplayUnits::Metric => (value, usize::from(decimals)),
        DisplayUnits::Imperial => (value / 25.4, usize::from(decimals) + 2),
    };
    format!("{shown:.places$}").replace('.', &lang.decimal_sep().to_string())
}

/// What the user typed, in millimetres: a number in their units ("170", "170,5 mm", "6.7 in").
pub fn parse(text: &str, units: DisplayUnits) -> Option<f64> {
    let t = text.trim().to_lowercase();
    let (t, inches) = if let Some(t) = t.strip_suffix("mm") {
        (t.trim().to_owned(), false)
    } else if let Some(t) = t.strip_suffix("in").or_else(|| t.strip_suffix('"')) {
        (t.trim().to_owned(), true)
    } else {
        (t, units == DisplayUnits::Imperial)
    };
    let v: f64 = t.replace(',', ".").parse().ok()?;
    let mm = if inches { v * 25.4 } else { v };
    (mm.is_finite() && mm > 0.0).then_some(mm)
}

/// Draws the sizes over the view in `rect` and handles typing into them; returns the sizes
/// typed (id, millimetres, kept to the dimension's range).
pub fn show(
    ui: &mut Ui,
    rect: Rect,
    dims: &[Dimension],
    placed: &[Option<Placed>],
    state: &mut DimensionsUi,
    units: DisplayUnits,
) -> Vec<(String, f64)> {
    let painter = ui.painter_at(rect);
    let lang = Lang::current();
    let unit = units.label();
    let font = egui::FontId::proportional(13.0);
    let mut typed = Vec::new();
    let mut open_next: Option<usize> = None;
    // The numbers drawn so far: a number that would cover one slides along its line.
    let mut taken: Vec<Rect> = Vec::new();
    for (i, (d, place)) in dims.iter().zip(placed).enumerate() {
        let Some(place) = place else { continue };
        let colour = axis_colour(d.axis);
        let stroke = Stroke::new(1.0, colour);
        let [p, q] = place.line();
        let over = place.out.normalized() * OVERSHOOT;
        for (edge, line) in [(place.from, p), (place.to, q)] {
            painter.line_segment([edge, line + over], stroke);
        }
        let line_stroke = Stroke::new(1.6, colour);
        if d.dashed {
            painter.extend(Shape::dashed_line(&[p, q], line_stroke, 6.0, 4.0));
        } else {
            painter.line_segment([p, q], line_stroke);
        }
        let along = (q - p).normalized();
        let label = format!("{} {unit}", number(d.value, d.decimals, units, lang));
        let galley = painter.layout_no_wrap(label, font.clone(), Color32::WHITE);
        let length = (q - p).length();
        // Arrows point out of the line when it is too short for them and the number.
        let fits = length > galley.size().x + 2.0 * ARROW + 12.0;
        for (tip, back) in [(p, along), (q, -along)] {
            let back = if fits { back } else { -back };
            let side = vec2(-back.y, back.x) * (ARROW * 0.38);
            painter.add(Shape::convex_polygon(
                vec![tip, tip + back * ARROW + side, tip + back * ARROW - side],
                colour,
                Stroke::NONE,
            ));
        }
        let size = galley.size() + vec2(12.0, 6.0);
        let spots: Vec<Pos2> = if fits {
            [0.5, 0.33, 0.67, 0.2, 0.8].iter().map(|t| p + (q - p) * *t).collect()
        } else {
            [1.0, 2.0, 3.0].iter().map(|k| q + along * (ARROW + 8.0 + size.x * (k - 0.5))).collect()
        };
        let free = |c: &Pos2| !taken.iter().any(|t| t.expand(3.0).intersects(Rect::from_center_size(*c, size)));
        let centre = spots.iter().copied().find(free).unwrap_or(spots[0]);
        let label_rect = Rect::from_center_size(centre, size);
        taken.push(label_rect);
        let editing = state.editing.as_ref().is_some_and(|e| e.id == d.id);
        if !editing {
            painter.rect_filled(label_rect, 4.0, colour);
            painter.galley(label_rect.center() - galley.size() / 2.0, galley, Color32::WHITE);
            if d.edit.is_some() {
                let response = ui.interact(label_rect, ui.make_persistent_id(("dimension", &d.id)), Sense::click());
                if response.hovered() {
                    ui.ctx().set_cursor_icon(CursorIcon::Text);
                }
                if response.clicked() {
                    state.editing =
                        Some(Editing { id: d.id.clone(), text: number(d.value, d.decimals, units, lang), focus: true });
                }
            }
            continue;
        }
        // The field, where the number stood, and what the keys do under it.
        let field_rect = Rect::from_center_size(centre, vec2(label_rect.width().max(96.0), label_rect.height() + 4.0));
        let Some(edit) = state.editing.as_mut() else { continue };
        let (enter, escape, tab) = ui.input_mut(|i| {
            (
                i.consume_key(egui::Modifiers::NONE, Key::Enter),
                i.consume_key(egui::Modifiers::NONE, Key::Escape),
                i.consume_key(egui::Modifiers::NONE, Key::Tab),
            )
        });
        let value = parse(&edit.text, units);
        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(field_rect));
        let response = child.add(
            egui::TextEdit::singleline(&mut edit.text)
                .id(ui.make_persistent_id(("dimension field", &d.id)))
                .desired_width(field_rect.width() - 8.0)
                .font(font.clone())
                .text_color(if value.is_some() {
                    child.visuals().text_color()
                } else {
                    Color32::from_rgb(255, 90, 90)
                }),
        );
        child.painter().rect_stroke(
            response.rect.expand(1.0),
            4.0,
            Stroke::new(1.5, colour),
            egui::StrokeKind::Outside,
        );
        if std::mem::take(&mut edit.focus) {
            response.request_focus();
            // The number selected: typing replaces it.
            let id = response.id;
            if let Some(mut field) = egui::TextEdit::load_state(ui.ctx(), id) {
                let all = egui::text::CCursorRange::two(
                    egui::text::CCursor::new(0),
                    egui::text::CCursor::new(edit.text.chars().count()),
                );
                field.cursor.set_char_range(Some(all));
                field.store(ui.ctx(), id);
            }
        }
        let hint = t!("viewer.dimension_hint", old = format!("{} {unit}", number(d.value, d.decimals, units, lang)));
        let hint_galley =
            painter.layout_no_wrap(hint.into_owned(), egui::FontId::proportional(12.0), Color32::from_gray(215));
        let hint_rect = Rect::from_center_size(
            pos2(centre.x, field_rect.bottom() + 4.0 + hint_galley.size().y / 2.0 + 3.0),
            hint_galley.size() + vec2(12.0, 6.0),
        );
        painter.rect_filled(hint_rect, 4.0, Color32::from_black_alpha(220));
        painter.galley(hint_rect.center() - hint_galley.size() / 2.0, hint_galley, Color32::from_gray(215));
        if escape {
            state.editing = None;
        } else if enter || tab {
            if let (Some(v), Some([lo, hi])) = (value, d.edit) {
                // Not `clamp`, which panics on a reversed range: plugin data never crashes the host.
                let v = v.max(lo.min(hi)).min(hi.max(lo));
                if (v - d.value).abs() > 1e-9 {
                    typed.push((d.id.clone(), v));
                }
                state.editing = None;
                if tab {
                    open_next = Some(i);
                }
            }
        } else if response.lost_focus() {
            // Clicked elsewhere: the old size stays.
            state.editing = None;
        }
    }
    if let Some(from) = open_next {
        let n = dims.len();
        if let Some(next) = (1..=n)
            .map(|k| (from + k) % n)
            .find(|&j| dims[j].edit.is_some() && placed.get(j).is_some_and(Option::is_some))
        {
            let d = &dims[next];
            state.editing =
                Some(Editing { id: d.id.clone(), text: number(d.value, d.decimals, units, lang), focus: true });
        }
    }
    typed
}

#[cfg(test)]
mod tests {
    use super::*;
    use glam::Vec2 as G2;
    use meshgrove_core::Aabb;
    use meshgrove_render::{Framing, ViewParams, project_point, view_ray};

    fn boxed(axis: usize) -> Dimension {
        Dimension {
            id: ["w", "d", "h"][axis].into(),
            min: Vec3::new(-81.8, -56.8, -32.2),
            max: Vec3::new(81.8, 56.8, 32.2),
            axis,
            value: [163.6, 113.6, 64.4][axis],
            decimals: 1,
            edit: Some([20.0, 400.0]),
            dashed: false,
        }
    }

    /// A camera looking from azimuth `az` and elevation `el` (degrees) at the box.
    fn camera(az: f32, el: f32, zoom: f32) -> (Aabb, ViewParams) {
        let bounds = Aabb { min: Vec3::new(-81.8, -56.8, -32.2), max: Vec3::new(81.8, 56.8, 32.2) };
        // As the viewer looks at a model.
        let view =
            ViewParams { azimuth_deg: az, elevation_deg: el, zoom, framing: Framing::Orbit, ..ViewParams::default() };
        (bounds, view)
    }

    /// For cameras all round the box and from above and below: every size finds an edge, the
    /// edge is one the camera sees (a face next to it faces the camera), and neither end of the
    /// dimension line lies over the box.
    #[test]
    fn every_size_stands_on_an_edge_in_sight_and_off_the_box() {
        let rect = Rect::from_min_size(Pos2::ZERO, vec2(800.0, 600.0));
        for (el, az, zoom) in [-30.0_f32, 10.0, 25.0, 45.0, 70.0]
            .into_iter()
            .flat_map(|el| (0..360).step_by(15).flat_map(move |az| [(el, az, 1.0), (el, az, 1.6)]))
        {
            {
                let (bounds, view) = camera(az as f32, el, zoom);
                let aspect = rect.aspect_ratio();
                let project = |p: Vec3| {
                    project_point(&bounds, &view, aspect, p).map(|n| {
                        pos2(rect.center().x + n.x * rect.width() * 0.5, rect.center().y - n.y * rect.height() * 0.5)
                    })
                };
                let towards = |p: Vec3| {
                    let ndc = project_point(&bounds, &view, aspect, p).unwrap_or(G2::ZERO);
                    view_ray(&bounds, &view, aspect, ndc).1
                };
                let corners = box_corners(bounds.min, bounds.max);
                let hull = convex_hull(&corners.iter().filter_map(|&c| project(c)).collect::<Vec<_>>());
                for axis in 0..3 {
                    let d = boxed(axis);
                    let placed = place(&d, &project, &towards, rect)
                        .unwrap_or_else(|| panic!("no edge for axis {axis} from {az}°/{el}°"));
                    let [p, q] = placed.line();
                    assert!(
                        !inside(&hull, p) && !inside(&hull, q),
                        "axis {axis} from {az}°/{el}°: the line {p:?}–{q:?} lies over the box"
                    );
                    assert!((placed.out.length() - OFFSET).abs() < 0.01);
                    // The edge's ends are corners of the box on screen.
                    for end in [placed.from, placed.to] {
                        assert!(corners.iter().filter_map(|&c| project(c)).any(|c| (c - end).length() < 0.01));
                    }
                }
            }
        }
    }

    #[test]
    fn numbers_follow_the_units_and_typing_reads_them() {
        assert_eq!(number(163.6, 1, DisplayUnits::Metric, Lang::De), "163,6");
        assert_eq!(number(163.6, 1, DisplayUnits::Metric, Lang::En), "163.6");
        assert_eq!(number(254.0, 1, DisplayUnits::Imperial, Lang::En), "10.000");
        assert_eq!(parse("170", DisplayUnits::Metric), Some(170.0));
        assert_eq!(parse(" 170,5 mm", DisplayUnits::Metric), Some(170.5));
        assert_eq!(parse("2 in", DisplayUnits::Metric), Some(50.8));
        assert_eq!(parse("2", DisplayUnits::Imperial), Some(50.8));
        assert_eq!(parse("20 mm", DisplayUnits::Imperial), Some(20.0));
        assert_eq!(parse("abc", DisplayUnits::Metric), None);
        assert_eq!(parse("-3", DisplayUnits::Metric), None);
    }

    /// Runs frames of the sizes over an 800 × 600 view; returns what was typed.
    fn frames(dims: &[Dimension], state: &mut DimensionsUi, inputs: Vec<Vec<egui::Event>>) -> Vec<(String, f64)> {
        let ctx = egui::Context::default();
        let placed: Vec<Option<Placed>> = dims
            .iter()
            .enumerate()
            .map(|(i, _)| {
                let y = 100.0 + 120.0 * i as f32;
                Some(Placed { from: pos2(100.0, y), to: pos2(500.0, y), out: vec2(0.0, OFFSET) })
            })
            .collect();
        let mut typed = Vec::new();
        for (n, events) in inputs.into_iter().enumerate() {
            let raw = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(800.0, 600.0))),
                time: Some(n as f64 * 0.05),
                events,
                ..Default::default()
            };
            let mut output = ctx.run_ui(raw, |ui| {
                typed.extend(show(ui, ui.max_rect(), dims, &placed, state, DisplayUnits::Metric));
            });
            // No renderer takes the font textures here.
            output.textures_delta.clear();
        }
        typed
    }

    fn click(at: Pos2) -> Vec<Vec<egui::Event>> {
        let press = |pressed| egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        vec![vec![egui::Event::PointerMoved(at)], vec![press(true)], vec![press(false)], vec![]]
    }

    fn key(key: Key) -> Vec<egui::Event> {
        vec![egui::Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        }]
    }

    /// A click on a number opens a field with it; typing and Enter send the new size, kept to
    /// the range; Esc sends nothing; Tab sends and opens the next size; a size shown only
    /// opens nothing.
    #[test]
    fn a_click_on_a_number_types_a_new_size() {
        let dims = vec![boxed(0), boxed(1), Dimension { edit: None, ..boxed(2) }];
        // The first size's number stands in the middle of its line: (300, 126).
        let label = pos2(300.0, 126.0);
        // The number opens selected: typing replaces it.
        let mut state = DimensionsUi::default();
        let mut steps = click(label);
        steps.push(vec![egui::Event::Text("170".into())]);
        steps.push(key(Key::Enter));
        steps.push(vec![]);
        let typed = frames(&dims, &mut state, steps);
        assert_eq!(typed, vec![("w".to_owned(), 170.0)]);
        assert!(state.editing.is_none());

        let mut state = DimensionsUi::default();
        let mut steps = click(label);
        steps.push(vec![egui::Event::Text("9".into())]);
        steps.push(key(Key::Escape));
        steps.push(vec![]);
        assert!(frames(&dims, &mut state, steps).is_empty(), "Esc keeps the size");
        assert!(state.editing.is_none());

        // Tab: the first size is taken as it is typed (5000 kept to 400), the second opens.
        let mut state = DimensionsUi::default();
        let mut steps = click(label);
        steps.push(vec![egui::Event::Key {
            key: Key::A,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::COMMAND,
        }]);
        steps.push(vec![egui::Event::Text("5000".into())]);
        steps.push(key(Key::Tab));
        steps.push(vec![]);
        assert_eq!(frames(&dims, &mut state, steps), vec![("w".to_owned(), 400.0)]);
        assert_eq!(state.editing.as_ref().map(|e| e.id.as_str()), Some("d"));

        // The height is shown only: a click opens no field.
        let mut state = DimensionsUi::default();
        assert!(frames(&dims, &mut state, click(pos2(300.0, 366.0))).is_empty());
        assert!(state.editing.is_none());
        // A plugin's reversed range does not crash the host: it keeps the size in it all the same.
        let reversed = vec![Dimension { edit: Some([400.0, 20.0]), ..boxed(0) }];
        let mut state = DimensionsUi::default();
        let mut steps = click(label);
        steps.push(vec![egui::Event::Text("5".into())]);
        steps.push(key(Key::Enter));
        steps.push(vec![]);
        assert_eq!(frames(&reversed, &mut state, steps), vec![("w".to_owned(), 20.0)]);
    }
}

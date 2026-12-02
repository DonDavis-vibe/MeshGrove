//! The smooth surface under the pointer, lit up before a click picks it (a plugin's click tool
//! with `surface_degrees`): the triangles reached from the one under the pointer over edges
//! whose faces differ by no more than so many degrees, each step measured from the face it
//! comes from. That is how a plugin picks a wall up to its sharp edges (Texgrove's
//! `select::surface`), so what lights up is what a click will mark.
//!
//! Kept apart from the view as plain functions over the triangle soup, so the rules can be
//! tested without a window.

use glam::Vec3;

/// No triangle across this edge: a rim, or a fin with more than two faces.
pub const NONE: u32 = u32::MAX;

/// For every triangle of `soup` (three corners each) the triangle across each of its edges
/// (corner `k` to corner `k + 1`), or [`NONE`]. Corners are the same point when their
/// coordinates are equal to the bit, as in a mesh a plugin sends with shared vertices.
pub fn neighbours(soup: &[[f32; 3]]) -> Vec<[u32; 3]> {
    let triangles = soup.len() / 3;
    // One number per distinct point.
    let mut ids: std::collections::HashMap<[u32; 3], u32> = std::collections::HashMap::with_capacity(soup.len());
    let point: Vec<u32> = soup
        .iter()
        .map(|p| {
            let key = p.map(|c| if c == 0.0 { 0 } else { c.to_bits() });
            let next = ids.len() as u32;
            *ids.entry(key).or_insert(next)
        })
        .collect();
    // Every edge once per triangle side, sorted so the sides of one edge stand together.
    let mut sides: Vec<(u64, u32)> = Vec::with_capacity(triangles * 3);
    for t in 0..triangles {
        for k in 0..3 {
            let (a, b) = (point[3 * t + k], point[3 * t + (k + 1) % 3]);
            if a == b {
                continue;
            }
            let key = (u64::from(a.min(b)) << 32) | u64::from(a.max(b));
            sides.push((key, (t * 3 + k) as u32));
        }
    }
    sides.sort_unstable();
    let mut out = vec![[NONE; 3]; triangles];
    let mut i = 0;
    while i < sides.len() {
        let mut j = i + 1;
        while j < sides.len() && sides[j].0 == sides[i].0 {
            j += 1;
        }
        // Exactly two faces meet: they are neighbours. One (a rim) or more (a fin): none.
        if j - i == 2 {
            let (x, y) = (sides[i].1, sides[i + 1].1);
            out[(x / 3) as usize][(x % 3) as usize] = y / 3;
            out[(y / 3) as usize][(y % 3) as usize] = x / 3;
        }
        i = j;
    }
    out
}

fn normal(soup: &[[f32; 3]], t: u32) -> Vec3 {
    let i = t as usize * 3;
    let [a, b, c] = [soup[i], soup[i + 1], soup[i + 2]].map(Vec3::from);
    (b - a).cross(c - a).normalize_or_zero()
}

/// The triangles of the smooth surface `start` lies on (ascending): see the module.
pub fn surface(soup: &[[f32; 3]], neighbours: &[[u32; 3]], start: u32, degrees: f32) -> Vec<u32> {
    let limit = degrees.clamp(0.0, 180.0).to_radians().cos() - 1e-5;
    let mut reached = vec![false; neighbours.len()];
    let mut found = Vec::new();
    if start as usize >= reached.len() {
        return found;
    }
    reached[start as usize] = true;
    let mut todo = vec![start];
    while let Some(t) = todo.pop() {
        found.push(t);
        let n = normal(soup, t);
        for &other in &neighbours[t as usize] {
            if other == NONE || reached[other as usize] {
                continue;
            }
            if n.dot(normal(soup, other)) >= limit {
                reached[other as usize] = true;
                todo.push(other);
            }
        }
    }
    found.sort_unstable();
    found
}

/// `base` with `light` laid over it at `share` (0..1), as the lit surface shows.
pub fn lit(base: [u8; 4], light: [u8; 3], share: f32) -> [u8; 4] {
    let mix = |b: u8, l: u8| (f32::from(b) + (f32::from(l) - f32::from(b)) * share).round() as u8;
    [mix(base[0], light[0]), mix(base[1], light[1]), mix(base[2], light[2]), 255]
}

/// `triangles` grouped by the colour `colour` gives each, for one write per colour.
pub fn by_colour(triangles: &[u32], colour: impl Fn(u32) -> [u8; 4]) -> Vec<([u8; 4], Vec<u32>)> {
    let mut groups: Vec<([u8; 4], Vec<u32>)> = Vec::new();
    for &t in triangles {
        let c = colour(t);
        match groups.iter_mut().find(|(g, _)| *g == c) {
            Some((_, list)) => list.push(t),
            None => groups.push((c, vec![t])),
        }
    }
    groups
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A closed box of 12 triangles, 2 per side, corners shared by their coordinates.
    fn cube() -> Vec<[f32; 3]> {
        let p = |x: f32, y: f32, z: f32| [x, y, z];
        let quads = [
            [p(0., 0., 0.), p(0., 1., 0.), p(1., 1., 0.), p(1., 0., 0.)], // bottom
            [p(0., 0., 1.), p(1., 0., 1.), p(1., 1., 1.), p(0., 1., 1.)], // top
            [p(0., 0., 0.), p(1., 0., 0.), p(1., 0., 1.), p(0., 0., 1.)], // front
            [p(0., 1., 0.), p(0., 1., 1.), p(1., 1., 1.), p(1., 1., 0.)], // back
            [p(0., 0., 0.), p(0., 0., 1.), p(0., 1., 1.), p(0., 1., 0.)], // left
            [p(1., 0., 0.), p(1., 1., 0.), p(1., 1., 1.), p(1., 0., 1.)], // right
        ];
        quads.iter().flat_map(|[a, b, c, d]| [*a, *b, *c, *a, *c, *d]).collect()
    }

    #[test]
    fn a_side_of_a_box_ends_at_its_sharp_edges() {
        let soup = cube();
        let n = neighbours(&soup);
        assert!(n.iter().flatten().all(|&t| t != NONE), "a closed box has a neighbour across every edge");
        for side in 0..6u32 {
            assert_eq!(surface(&soup, &n, 2 * side + 1, 30.0), [2 * side, 2 * side + 1]);
        }
        // With a wide angle the walk goes round the corners: the whole box.
        assert_eq!(surface(&soup, &n, 0, 95.0).len(), 12);
        // Out of range: nothing.
        assert!(surface(&soup, &n, 99, 30.0).is_empty());
    }

    #[test]
    fn a_round_wall_is_followed_all_the_way_round() {
        // A tube of 24 facets, 15° apart: each step is small, though the far side faces back.
        let segments = 24;
        let mut soup = Vec::new();
        for i in 0..segments {
            let a = i as f32 / segments as f32 * std::f32::consts::TAU;
            let b = (i + 1) as f32 / segments as f32 * std::f32::consts::TAU;
            let (p, q) = ([a.cos(), a.sin(), 0.0], [b.cos(), b.sin(), 0.0]);
            let (pu, qu) = ([p[0], p[1], 1.0], [q[0], q[1], 1.0]);
            soup.extend([p, q, qu, p, qu, pu]);
        }
        let n = neighbours(&soup);
        assert_eq!(surface(&soup, &n, 0, 30.0).len(), 2 * segments, "all the way round");
        assert_eq!(surface(&soup, &n, 0, 10.0), [0, 1], "a step steeper than the limit ends it");
    }

    #[test]
    fn rims_and_fins_end_a_surface() {
        // Two triangles sharing an edge, flat: one surface; a third on the same edge makes a fin.
        let flat = vec![[0., 0., 0.], [1., 0., 0.], [1., 1., 0.], [0., 0., 0.], [1., 1., 0.], [0., 1., 0.]];
        let n = neighbours(&flat);
        assert_eq!(surface(&flat, &n, 0, 30.0), [0, 1]);
        let mut fin = flat.clone();
        fin.extend([[0., 0., 0.], [1., 1., 0.], [0.5, 0.5, 1.0]]);
        let n = neighbours(&fin);
        assert_eq!(surface(&fin, &n, 0, 30.0), [0], "three faces on one edge: no way across");
        // A triangle with two corners on one point has no edge there, and does not panic.
        let bad = vec![[0., 0., 0.], [0., 0., 0.], [1., 0., 0.]];
        assert_eq!(surface(&bad, &neighbours(&bad), 0, 30.0), [0]);
    }

    #[test]
    fn the_light_lies_over_the_colour_beneath() {
        assert_eq!(lit([0, 0, 0, 255], [200, 100, 50], 0.5), [100, 50, 25, 255]);
        assert_eq!(lit([10, 20, 30, 128], [10, 20, 30], 1.0), [10, 20, 30, 255]);
        let groups = by_colour(&[1, 2, 3, 4], |t| if t % 2 == 0 { [1, 1, 1, 1] } else { [2, 2, 2, 2] });
        assert_eq!(groups, [([2, 2, 2, 2], vec![1, 3]), ([1, 1, 1, 1], vec![2, 4])]);
    }
}

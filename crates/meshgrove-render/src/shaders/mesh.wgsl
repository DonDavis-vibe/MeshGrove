// Flat-shaded mesh. Normals come from screen-space derivatives, so the vertex
// buffer only holds positions and the (often wrong) STL normals are ignored.
// Coloured meshes (3MF filaments, materials) add an sRGB colour per vertex.
// The vertex buffers hold the coordinates of the model's file; the mesh's centre is taken from
// them here.
// Wireframe: every triangle has three vertices of its own, so the number of a vertex
// says which corner it is, and that is all it takes to find the triangle's edges.
// G-code toolpaths: one instance per extruded line, a box made in `vs_path`.

struct Uniforms {
    view_proj: mat4x4<f32>,
    eye: vec4<f32>,          // xyz = camera position (world), w = 2 for studio lighting
    base_color: vec4<f32>,   // linear RGB
    key_dir: vec4<f32>,      // xyz = direction *towards* the key light (world)
    fill_dir: vec4<f32>,
    wire: vec4<f32>,         // x = width of the triangles' edges in pixels, 0 for none
    origin: vec4<f32>,       // xyz = the mesh's centre in its vertex buffers: 0 in the world
    path: vec4<f32>,         // toolpaths: x = line width, y = layer height, z = lit layer (< 0: none)
};

@group(0) @binding(0) var<uniform> u: Uniforms;

struct VsOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) world: vec3<f32>,
    @location(1) color: vec3<f32>,   // linear RGB, the same at all corners of a triangle
    @location(2) corner: vec3<f32>,  // 1 at one corner each: falls to 0 on the edge opposite
};

fn corner_of(index: u32) -> vec3<f32> {
    let c = index % 3u;
    return vec3<f32>(f32(c == 0u), f32(c == 1u), f32(c == 2u));
}

@vertex
fn vs_main(@builtin(vertex_index) index: u32, @location(0) pos: vec3<f32>) -> VsOut {
    var out: VsOut;
    out.world = pos - u.origin.xyz;
    out.clip = u.view_proj * vec4<f32>(out.world, 1.0);
    out.color = u.base_color.rgb;
    out.corner = corner_of(index);
    return out;
}

fn srgb_to_linear(c: vec3<f32>) -> vec3<f32> {
    let lo = c / 12.92;
    let hi = pow((c + vec3<f32>(0.055)) / 1.055, vec3<f32>(2.4));
    return select(hi, lo, c <= vec3<f32>(0.04045));
}

@vertex
fn vs_colored(
    @builtin(vertex_index) index: u32,
    @location(0) pos: vec3<f32>,
    @location(1) color: vec4<f32>,
) -> VsOut {
    var out: VsOut;
    out.world = pos - u.origin.xyz;
    out.clip = u.view_proj * vec4<f32>(out.world, 1.0);
    out.color = srgb_to_linear(color.rgb);
    out.corner = corner_of(index);
    return out;
}

struct PathIn {
    @location(0) start: vec3<f32>,  // the nozzle's path along the top of the line
    @location(1) end: vec3<f32>,
    @location(2) color: vec4<f32>,  // sRGB
    @location(3) layer: u32,
};

// A toolpath's line as a box: as wide as the line and a layer high, its top along the nozzle's
// path. 18 corners make its top and both sides, two triangles each; its ends reach half a width
// further, so that the boxes at a turn overlap instead of leaving a notch. Each corner is
// (along: 0 at `start`, 1 at `end`; across: -1 left, 1 right; up: 0 bottom, 1 top).
@vertex
fn vs_path(@builtin(vertex_index) index: u32, p: PathIn) -> VsOut {
    var corners = array<vec3<f32>, 18>(
        vec3<f32>(0.0, -1.0, 1.0), vec3<f32>(1.0, -1.0, 1.0), vec3<f32>(1.0, 1.0, 1.0),
        vec3<f32>(0.0, -1.0, 1.0), vec3<f32>(1.0, 1.0, 1.0), vec3<f32>(0.0, 1.0, 1.0),
        vec3<f32>(0.0, -1.0, 0.0), vec3<f32>(1.0, -1.0, 0.0), vec3<f32>(1.0, -1.0, 1.0),
        vec3<f32>(0.0, -1.0, 0.0), vec3<f32>(1.0, -1.0, 1.0), vec3<f32>(0.0, -1.0, 1.0),
        vec3<f32>(0.0, 1.0, 0.0), vec3<f32>(1.0, 1.0, 0.0), vec3<f32>(1.0, 1.0, 1.0),
        vec3<f32>(0.0, 1.0, 0.0), vec3<f32>(1.0, 1.0, 1.0), vec3<f32>(0.0, 1.0, 1.0),
    );
    let c = corners[index];
    let half = u.path.x * 0.5;
    let flat = p.end.xy - p.start.xy;
    let run = length(flat);
    var along = vec2<f32>(1.0, 0.0);
    if run > 1e-6 {
        along = flat / run;
    }
    let across = vec2<f32>(-along.y, along.x);
    let top = mix(p.start, p.end, c.x);
    let side = along * ((c.x * 2.0 - 1.0) * half) + across * (c.y * half);
    var out: VsOut;
    out.world = top + vec3<f32>(side, (c.z - 1.0) * u.path.y) - u.origin.xyz;
    out.clip = u.view_proj * vec4<f32>(out.world, 1.0);
    // Each line a shade darker at its foot, so that the layers show on the walls.
    var color = srgb_to_linear(p.color.rgb) * mix(0.72, 1.0, c.z);
    // The lit layer stands out from those below it, in any filament colour.
    if u.path.z >= 0.0 {
        if f32(p.layer) < u.path.z {
            color = color * 0.5;
        } else {
            color = mix(color, vec3<f32>(1.0), 0.3);
        }
    }
    out.color = color;
    out.corner = corner_of(index);
    return out;
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    var n = normalize(cross(dpdx(in.world), dpdy(in.world)));
    // How fast each corner's share changes per pixel: 1 / the triangle's height there.
    let slope = fwidth(in.corner);
    let to_eye = normalize(u.eye.xyz - in.world);
    // Two-sided: always shade the side we look at (STL winding is unreliable, meshes may be open).
    if dot(n, to_eye) < 0.0 {
        n = -n;
    }

    let key = max(dot(n, u.key_dir.xyz), 0.0);
    let fill = max(dot(n, u.fill_dir.xyz), 0.0);
    // Hemisphere ambient: brighter from above (Z-up), darker from below.
    let hemi = mix(0.18, 0.38, n.z * 0.5 + 0.5);
    let rim = pow(1.0 - max(dot(n, to_eye), 0.0), 3.0) * 0.25;
    let half_v = normalize(u.key_dir.xyz + to_eye);
    let spec = pow(max(dot(n, half_v), 0.0), 48.0) * 0.18;

    var lit = in.color * (hemi + key * 0.85 + fill * 0.12) + vec3<f32>(spec + rim);
    if u.eye.w > 1.5 {
        // Studio: a kicker from behind, a tight glossy highlight and a stronger edge glow.
        let kicker = max(dot(n, normalize(vec3<f32>(-u.key_dir.xy, 0.6))), 0.0);
        let gloss = pow(max(dot(n, half_v), 0.0), 160.0) * 0.45;
        let edge = pow(1.0 - max(dot(n, to_eye), 0.0), 4.0) * 0.45;
        lit = in.color * (hemi * 1.1 + key * 0.9 + fill * 0.2 + kicker * 0.18) + vec3<f32>(spec * 0.8 + gloss + edge);
    }
    if u.wire.x > 0.0 {
        // Pixels to each edge, and the triangle's height over it. Each of the two triangles at
        // an edge draws half the line.
        let per_pixel = max(slope, vec3<f32>(1e-6));
        let away = in.corner / per_pixel;
        let half = u.wire.x * 0.5;
        let drawn = vec3<f32>(1.0) - smoothstep(vec3<f32>(half - 0.5), vec3<f32>(half + 0.5), away);
        // Edges a few pixels apart would fill the surface: they fade, so that a fine mesh turns
        // a shade darker instead of solid.
        let fade = clamp(vec3<f32>(1.0) / (per_pixel * 6.0 * u.wire.x), vec3<f32>(0.2), vec3<f32>(1.0));
        let lines = drawn * fade;
        let line = max(lines.x, max(lines.y, lines.z));
        // Dark lines on a light surface, light ones on a dark one.
        let light = dot(in.color, vec3<f32>(0.2126, 0.7152, 0.0722));
        let ink = select(vec3<f32>(0.02), vec3<f32>(0.85), light < 0.12);
        lit = mix(lit, ink, line * 0.7);
    }
    return vec4<f32>(lit, 1.0);
}

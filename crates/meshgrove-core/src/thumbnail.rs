//! What a thumbnail shows for each kind of file — shared by the browser and the Dolphin
//! thumbnailer. Drawing meshes is left to the caller (`render`), which owns the GPU.

use std::path::Path;

use image::RgbaImage;

use crate::cache::{ThumbMeta, Thumbnail};
use crate::checks;
use crate::dedupe;
use crate::formats::Kind;
use crate::loaders;
use crate::mesh::Mesh;

#[derive(Debug)]
pub enum ThumbError {
    /// The file itself is unusable; worth remembering until it changes.
    Permanent(String),
    /// Disk or GPU trouble; try again later.
    Transient(String),
}

/// Kinds that get a picture (everything else shows an icon).
pub fn supported(kind: Kind) -> bool {
    kind.is_model() || matches!(kind, Kind::Image | Kind::Pdf | Kind::Gcode | Kind::Text)
}

/// Grey for drawn G-code paths when the slicer names no filament colour.
const GCODE_GREY: [u8; 3] = [204, 209, 217];

/// Builds the thumbnail of `path` (whose contents are `bytes`; empty for PDFs on disk, which
/// poppler reads itself) at `size` pixels.
pub fn make(
    path: &Path,
    kind: Kind,
    bytes: &[u8],
    size: u32,
    render: impl FnOnce(Mesh) -> Result<RgbaImage, String>,
) -> Result<Thumbnail, ThumbError> {
    let bad = |e: loaders::LoadError| ThumbError::Permanent(e.to_string());
    let rendered = |mesh: Mesh, meta: ThumbMeta| -> Result<Thumbnail, ThumbError> {
        Ok(Thumbnail { image: render(mesh).map_err(ThumbError::Transient)?, meta })
    };
    match kind {
        Kind::Stl => {
            let mesh = loaders::in_file_units(kind, loaders::stl::parse(bytes).map_err(bad)?);
            let meta = mesh_meta(kind, &mesh, bytes);
            rendered(mesh, meta)
        }
        Kind::Obj | Kind::Ply | Kind::Gltf => {
            // Materials, textures and buffers may sit next to the model.
            let sibling = |name: &str| crate::archive::read_sibling(path, name);
            let mesh = loaders::load_mesh_with(kind, bytes, &sibling).map_err(bad)?;
            let meta = mesh_meta(kind, &mesh, bytes);
            rendered(mesh, meta)
        }
        Kind::ThreeMf => {
            // The slicer's own plate picture is free and shows filament colours; render only without one.
            let parsed = loaders::threemf::parse(bytes);
            let meta = parsed
                .as_ref()
                .map(|m| ThumbMeta {
                    filaments: m.filaments.iter().map(|f| f.color).collect(),
                    ..mesh_meta(kind, &m.mesh, bytes)
                })
                .unwrap_or_default();
            if let Some(image) = loaders::threemf::embedded_thumbnail(bytes, size) {
                return Ok(Thumbnail { image, meta: ThumbMeta { embedded: true, ..meta } });
            }
            parsed.map_err(bad)?;
            // Painted areas only show in the split mesh the viewer uses as well.
            rendered(loaders::threemf::parse_plate(bytes, None).map_err(bad)?.mesh, meta)
        }
        Kind::Step => {
            // Tessellated by the OpenCascade helper (cached); the bytes are only hashed.
            let mesh = loaders::step::load(path).map_err(bad)?;
            let meta = mesh_meta(kind, &mesh, bytes);
            rendered(mesh, meta)
        }
        Kind::Pdf => {
            let image = if bytes.is_empty() {
                loaders::pdf::thumbnail_from_path(path, size)
            } else {
                loaders::pdf::thumbnail_from_bytes(bytes, size)
            };
            Ok(Thumbnail { image: image.map_err(bad)?, meta: ThumbMeta::default() })
        }
        Kind::Gcode if loaders::gcode_3mf::is_package(bytes) => {
            // A sliced project: the slicer's plate picture, the facts of all its plates.
            let picture = loaders::threemf::embedded_thumbnail(bytes, size);
            match loaders::gcode_3mf::read(bytes) {
                Ok(project) => gcode_thumbnail(project.first.gcode, project.colors, picture, bytes, size),
                // A project without G-code after all: its picture alone.
                Err(e) => match picture {
                    Some(image) => {
                        let meta = ThumbMeta {
                            content_hash: Some(dedupe::content_hash(bytes)),
                            embedded: true,
                            ..ThumbMeta::default()
                        };
                        Ok(Thumbnail { image, meta })
                    }
                    None => Err(bad(e)),
                },
            }
        }
        Kind::Gcode => {
            let gcode = loaders::gcode::parse(bytes);
            let colors = gcode.used_colors();
            gcode_thumbnail(gcode, colors, None, bytes, size)
        }
        Kind::Text => {
            let name = path.file_name().map(|n| n.to_string_lossy()).unwrap_or_default();
            let image = loaders::text::thumbnail(bytes, loaders::text::is_markdown(&name), size)
                .ok_or_else(|| ThumbError::Transient("bundled font unreadable".into()))?;
            // Hashed so readmes can be tagged and put on lists like everything else.
            let meta = ThumbMeta { content_hash: Some(dedupe::content_hash(bytes)), ..ThumbMeta::default() };
            Ok(Thumbnail { image, meta })
        }
        Kind::Image => {
            Ok(Thumbnail { image: loaders::image::thumbnail(bytes, size).map_err(bad)?, meta: ThumbMeta::default() })
        }
        other => Err(ThumbError::Permanent(format!("no thumbnail support for {other:?}"))),
    }
}

/// A G-code file's thumbnail: `picture` (a sliced project's plate picture) or the preview the
/// slicer embedded in the G-code, else the extruded paths drawn on the CPU; `colors` are the
/// filaments it prints with.
fn gcode_thumbnail(
    mut gcode: loaders::gcode::Gcode,
    colors: Vec<[u8; 3]>,
    picture: Option<RgbaImage>,
    bytes: &[u8],
    size: u32,
) -> Result<Thumbnail, ThumbError> {
    let embedded = picture.or_else(|| {
        let preview = gcode.preview.take().filter(|p| !loaders::threemf::is_blank(p));
        preview.map(|p| loaders::threemf::fit(p, size))
    });
    let image = match embedded.clone() {
        Some(picture) => picture,
        None => {
            // Each line in its filament's colour; one the file names no colour for in the first.
            let fallback = colors.first().copied().unwrap_or(GCODE_GREY);
            let color_of = |i: usize| {
                gcode.tools.get(i).and_then(|&t| gcode.colors.get(usize::from(t))).copied().unwrap_or(fallback)
            };
            loaders::gcode::render_paths(&gcode.paths, color_of, size)
                .ok_or_else(|| ThumbError::Permanent("no extruded paths and no preview picture".into()))?
        }
    };
    let meta = ThumbMeta {
        size_mm: gcode.size_mm(),
        content_hash: (!bytes.is_empty()).then(|| dedupe::content_hash(bytes)),
        embedded: embedded.is_some(),
        filaments: colors,
        gcode: Some(Box::new(gcode.facts)),
        ..ThumbMeta::default()
    };
    Ok(Thumbnail { image, meta })
}

fn mesh_meta(kind: Kind, mesh: &Mesh, bytes: &[u8]) -> ThumbMeta {
    // Larger meshes are checked later, in the background, so the thumbnail is not held up.
    let checks =
        (checks::checked(kind) && mesh.triangle_count() <= checks::INLINE_LIMIT).then(|| Box::new(checks::check(mesh)));
    ThumbMeta {
        triangles: Some(mesh.triangle_count()),
        size_mm: mesh.bounds().map(|b| b.size().to_array()),
        content_hash: (!bytes.is_empty()).then(|| dedupe::content_hash(bytes)),
        geo_sig: dedupe::geo_signature(mesh),
        embedded: false,
        filaments: Vec::new(),
        gcode: None,
        checks,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stl_goes_through_the_renderer_with_facts() {
        let bytes = loaders::stl::write_binary(&Mesh::cube(20.0), "x");
        let thumb = make(Path::new("/x/cube.stl"), Kind::Stl, &bytes, 64, |mesh| {
            assert_eq!(mesh.triangle_count(), 12);
            Ok(RgbaImage::new(64, 64))
        })
        .unwrap();
        assert_eq!(thumb.meta.triangles, Some(12));
        assert_eq!(thumb.meta.size_mm, Some([20.0; 3]));
        assert!(thumb.meta.content_hash.is_some() && thumb.meta.geo_sig.is_some());
    }

    #[test]
    fn errors_are_classified() {
        let broken = make(Path::new("/x/a.stl"), Kind::Stl, b"\x00\x01", 64, |_| unreachable!());
        assert!(matches!(broken, Err(ThumbError::Permanent(_))));
        let bytes = loaders::stl::write_binary(&Mesh::cube(1.0), "x");
        let gpu_down = make(Path::new("/x/a.stl"), Kind::Stl, &bytes, 64, |_| Err("no GPU".into()));
        assert!(matches!(gpu_down, Err(ThumbError::Transient(_))));
        assert!(!supported(Kind::Archive) && supported(Kind::Step) && supported(Kind::Gltf) && supported(Kind::Gcode));
    }

    #[test]
    fn obj_finds_its_materials_next_to_it() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("red.mtl"), "newmtl r\nKd 1 0 0\n").unwrap();
        let obj = b"mtllib red.mtl\nv 0 0 0\nv 10 0 0\nv 0 10 0\nusemtl r\nf 1 2 3\n";
        let path = dir.path().join("part.obj");
        let thumb = make(&path, Kind::Obj, obj, 64, |mesh| {
            assert_eq!(mesh.soup_colors().unwrap()[0], [255, 0, 0, 255]);
            Ok(RgbaImage::new(64, 64))
        })
        .unwrap();
        assert_eq!(thumb.meta.triangles, Some(1));
        assert_eq!(thumb.meta.size_mm, Some([10.0, 10.0, 0.0]));
    }

    #[test]
    fn gcode_without_a_picture_draws_its_paths() {
        let gcode = b"; generated by OrcaSlicer 2.3.1\n; filament_colour = #FF0000\nG90\nM83\n;LAYER_CHANGE\n\
            G1 Z0.2\nG1 X0 Y0\nG1 X20 Y0 E1\nG1 X20 Y10 E1\n";
        let thumb = make(Path::new("/x/a.gcode"), Kind::Gcode, gcode, 64, |_| unreachable!()).unwrap();
        assert_eq!(thumb.image.width(), 64);
        assert!(!thumb.meta.embedded && thumb.meta.content_hash.is_some());
        assert_eq!(thumb.meta.filaments, vec![[255, 0, 0]]);
        assert_eq!(thumb.meta.size_mm, Some([20.0, 10.0, 0.0]));
        assert_eq!(thumb.meta.gcode.unwrap().slicer.as_deref(), Some("OrcaSlicer 2.3.1"));
        let empty = make(Path::new("/x/b.gcode"), Kind::Gcode, b"; nothing\n", 64, |_| unreachable!());
        assert!(matches!(empty, Err(ThumbError::Permanent(_))));
    }

    #[test]
    fn a_sliced_project_shows_its_plate_and_tells_its_gcode() {
        use crate::loaders::gcode_3mf::tests_support::project;
        let plate = |time: &str| {
            format!(
                "; BambuStudio 01.10.01.50\n; total estimated time: {time}\n; total filament weight [g] : 4\n\
                 M83\n; CHANGE_LAYER\nG1 X0 Y0 Z0.2\nG1 X30 Y0 E1\nG1 X30 Y12 E1\n; filament_colour = #00AA00\n"
            )
        };
        let settings = r#"{"printer_model": "Bambu Lab A1 mini"}"#;
        let bytes = project(&[(1, &plate("40m 0s")), (2, &plate("20m 0s"))], settings);
        let path = Path::new("/x/Turm.gcode.3mf");
        let thumb = make(path, Kind::Gcode, &bytes, 64, |_| unreachable!()).unwrap();
        assert!(thumb.meta.embedded, "the slicer's plate picture");
        assert_eq!(thumb.image.dimensions(), (32, 32));
        let facts = thumb.meta.gcode.unwrap();
        assert_eq!(facts.print_time.as_deref(), Some("1h 0m 0s"), "both plates");
        assert_eq!((facts.filament_g, facts.printer.as_deref()), (Some(8.0), Some("Bambu Lab A1 mini")));
        assert_eq!(thumb.meta.size_mm, Some([30.0, 12.0, 0.0]));
        assert_eq!(thumb.meta.filaments, [[0, 170, 0]]);

        // Named so, with neither G-code nor a picture in it.
        let bare = make(path, Kind::Gcode, &project(&[], settings), 64, |_| unreachable!());
        assert!(matches!(bare, Err(ThumbError::Permanent(_))));
    }
}

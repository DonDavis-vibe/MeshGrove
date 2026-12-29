use std::path::Path;

/// What the browser knows how to show for a directory entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Kind {
    Folder,
    Stl,
    ThreeMf,
    Step,
    Obj,
    Ply,
    /// glTF 2.0, `.glb` or `.gltf`.
    Gltf,
    Archive,
    Image,
    Pdf,
    /// Sliced print job (`.gcode`, `.gco`, `.g`), also a sliced project of Bambu Studio or
    /// OrcaSlicer (`.gcode.3mf`): a 3MF package with the G-code of its plates.
    Gcode,
    /// Readmes, licences and notes: `.txt`, `.md`, `.markdown`, `.nfo`, and `README`,
    /// `LICENSE` or `COPYING` without an extension.
    Text,
    Other,
}

impl Kind {
    pub fn from_path(path: &Path) -> Kind {
        if path.is_dir() {
            return Kind::Folder;
        }
        Self::from_file_name(path.file_name().and_then(|n| n.to_str()).unwrap_or(""))
    }

    /// Classifies by extension only (no filesystem access), so it also works for archive entries.
    pub fn from_file_name(name: &str) -> Kind {
        let lower = name.to_ascii_lowercase();
        if lower.ends_with(".tar.gz") || lower.ends_with(".tar.xz") || lower.ends_with(".tar.bz2") {
            return Kind::Archive;
        }
        if is_sliced_project(&lower) {
            return Kind::Gcode;
        }
        let Some((_, ext)) = lower.rsplit_once('.') else {
            return match lower.as_str() {
                "readme" | "license" | "licence" | "copying" => Kind::Text,
                _ => Kind::Other,
            };
        };
        match ext {
            "stl" => Kind::Stl,
            "3mf" => Kind::ThreeMf,
            "step" | "stp" => Kind::Step,
            "obj" => Kind::Obj,
            "ply" => Kind::Ply,
            "glb" | "gltf" => Kind::Gltf,
            "zip" | "7z" | "rar" | "tar" | "tgz" => Kind::Archive,
            "png" | "jpg" | "jpeg" | "webp" | "gif" | "bmp" => Kind::Image,
            "pdf" => Kind::Pdf,
            "gcode" | "gco" | "g" => Kind::Gcode,
            "txt" | "md" | "markdown" | "nfo" => Kind::Text,
            _ => Kind::Other,
        }
    }

    /// Stable name used in the library database.
    pub fn as_str(self) -> &'static str {
        match self {
            Kind::Folder => "folder",
            Kind::Stl => "stl",
            Kind::ThreeMf => "3mf",
            Kind::Step => "step",
            Kind::Obj => "obj",
            Kind::Ply => "ply",
            Kind::Gltf => "gltf",
            Kind::Archive => "archive",
            Kind::Image => "image",
            Kind::Pdf => "pdf",
            Kind::Gcode => "gcode",
            Kind::Text => "text",
            Kind::Other => "other",
        }
    }

    pub fn parse(name: &str) -> Kind {
        match name {
            "folder" => Kind::Folder,
            "stl" => Kind::Stl,
            "3mf" => Kind::ThreeMf,
            "step" => Kind::Step,
            "obj" => Kind::Obj,
            "ply" => Kind::Ply,
            "gltf" => Kind::Gltf,
            "archive" => Kind::Archive,
            "image" => Kind::Image,
            "pdf" => Kind::Pdf,
            "gcode" => Kind::Gcode,
            "text" => Kind::Text,
            _ => Kind::Other,
        }
    }

    /// Files that become a 3D mesh (rendered thumbnail, viewer, hover turntable, duplicate geometry).
    pub fn is_model(self) -> bool {
        matches!(self, Kind::Stl | Kind::ThreeMf | Kind::Step | Kind::Obj | Kind::Ply | Kind::Gltf)
    }

    /// What gets printed: models and sliced G-code. These have a print status and pass the
    /// "models and G-code only" filter.
    pub fn is_printable(self) -> bool {
        self.is_model() || self == Kind::Gcode
    }

    /// Models the slicers open (Bambu Studio, OrcaSlicer, Anycubic Slicer Next, PrusaSlicer);
    /// PLY and glTF only show in Meshgrove.
    pub fn is_sliceable(self) -> bool {
        matches!(self, Kind::Stl | Kind::ThreeMf | Kind::Step | Kind::Obj)
    }
}

/// A sliced project of Bambu Studio or OrcaSlicer (`.gcode.3mf`), by its name.
pub fn is_sliced_project(name: &str) -> bool {
    name.to_ascii_lowercase().ends_with(".gcode.3mf")
}

/// Whether the slicers open the file `name`: the models they slice, and the sliced projects they
/// wrote themselves (Bambu Studio and OrcaSlicer show those ready to print).
pub fn opens_in_slicer(name: &str) -> bool {
    Kind::from_file_name(name).is_sliceable() || is_sliced_project(name)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classifies_by_extension_case_insensitively() {
        assert_eq!(Kind::from_file_name("Dragon.STL"), Kind::Stl);
        assert_eq!(Kind::from_file_name("plate.3mf"), Kind::ThreeMf);
        assert_eq!(Kind::from_file_name("bracket.stp"), Kind::Step);
        assert_eq!(Kind::from_file_name("pack.tar.gz"), Kind::Archive);
        assert_eq!(Kind::from_file_name("Archiv.zip"), Kind::Archive);
        assert_eq!(Kind::from_file_name("IMG_20260704.jpg"), Kind::Image);
        assert_eq!(Kind::from_file_name("Regelwerk.pdf"), Kind::Pdf);
        assert_eq!(Kind::from_file_name("notes"), Kind::Other);
        assert_eq!(Kind::from_file_name("scan.PLY"), Kind::Ply);
        assert_eq!(Kind::from_file_name("figure.glb"), Kind::Gltf);
        assert_eq!(Kind::from_file_name("figure.gltf"), Kind::Gltf);
        assert_eq!(Kind::from_file_name("part.obj"), Kind::Obj);
        assert_eq!(Kind::from_file_name("Deckel_PLA_1h7m.gcode"), Kind::Gcode);
        assert_eq!(Kind::from_file_name("plate.GCO"), Kind::Gcode);
        assert_eq!(Kind::from_file_name("Turm_plate_1.gcode.3mf"), Kind::Gcode);
        assert_eq!(Kind::from_file_name("Turm.GCODE.3MF"), Kind::Gcode);
        assert!(opens_in_slicer("Turm.gcode.3mf") && opens_in_slicer("rose.stl"));
        assert!(!opens_in_slicer("rose.gcode") && !opens_in_slicer("scan.ply"));
        assert_eq!(Kind::from_file_name("README"), Kind::Text);
        assert_eq!(Kind::from_file_name("License"), Kind::Text);
        assert_eq!(Kind::from_file_name("README.md"), Kind::Text);
        assert_eq!(Kind::from_file_name("Anleitung.TXT"), Kind::Text);
        assert_eq!(Kind::from_file_name("release.nfo"), Kind::Text);
        assert_eq!(Kind::from_file_name("Makefile"), Kind::Other);
        assert!(!Kind::Gcode.is_model() && !Kind::Gcode.is_sliceable() && Kind::Gcode.is_printable());
        assert!(Kind::Stl.is_printable() && !Kind::Image.is_printable());
        assert!(Kind::Step.is_model() && !Kind::Archive.is_model());
        assert!(Kind::Gltf.is_model() && !Kind::Gltf.is_sliceable() && Kind::Obj.is_sliceable());
        for k in [
            Kind::Folder,
            Kind::Stl,
            Kind::ThreeMf,
            Kind::Step,
            Kind::Obj,
            Kind::Ply,
            Kind::Gltf,
            Kind::Archive,
            Kind::Image,
            Kind::Pdf,
            Kind::Gcode,
            Kind::Text,
            Kind::Other,
        ] {
            assert_eq!(Kind::parse(k.as_str()), k);
        }
    }
}

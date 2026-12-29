//! Sliced projects (`.gcode.3mf`) of Bambu Studio, OrcaSlicer and the slicers built on them: a 3MF
//! package with the G-code of each sliced plate (`Metadata/plate_N.gcode`) beside its picture
//! (`Metadata/plate_N.png`) and the project's settings. The G-code is read like any other.

use std::io::{Cursor, Read};

use super::LoadError;
use super::gcode::{self, Gcode, GcodeFacts};

/// Whether `bytes` are a ZIP package (a sliced project) and not G-code text.
pub fn is_package(bytes: &[u8]) -> bool {
    bytes.starts_with(b"PK\x03\x04")
}

/// The G-code of one plate of a sliced project.
#[derive(Debug)]
pub struct Plate {
    /// Its number, as in `Metadata/plate_N.gcode`.
    pub number: usize,
    /// The numbers of all plates of the project that hold G-code, in order.
    pub plates: Vec<usize>,
    pub gcode: Gcode,
}

/// A sliced project as a whole: what its thumbnail and the library know of it.
#[derive(Debug)]
pub struct Project {
    /// The first plate's G-code (its paths and embedded picture), with the facts of all plates
    /// together: their print times, filament and costs added up.
    pub first: Plate,
    /// The colours of the filaments the plates print with, in slot order.
    pub colors: Vec<[u8; 3]>,
}

/// The plates of a sliced project that hold G-code, in order.
pub fn plates(bytes: &[u8]) -> Result<Vec<usize>, LoadError> {
    Ok(Package::open(bytes)?.plates.iter().map(|(n, _)| *n).collect())
}

/// The G-code of plate `plate`: the first plate when it is `None` or the project has no such
/// plate. Facts the G-code leaves out (the printer, the slicer) come from the project.
pub fn read_plate(bytes: &[u8], plate: Option<usize>) -> Result<Plate, LoadError> {
    let mut package = Package::open(bytes)?;
    let number = plate.filter(|p| package.plates.iter().any(|(n, _)| n == p)).or_else(|| package.first());
    let number = number.ok_or_else(no_gcode)?;
    let mut gcode = package.plate(number)?;
    package.complete(bytes, &mut gcode.facts);
    Ok(Plate { number, plates: package.numbers(), gcode })
}

/// The whole project: the first plate, with the facts of all.
pub fn read(bytes: &[u8]) -> Result<Project, LoadError> {
    let mut package = Package::open(bytes)?;
    let numbers = package.numbers();
    let (&first_number, others) = numbers.split_first().ok_or_else(no_gcode)?;
    let mut first = package.plate_all(first_number)?;
    let mut total = first.facts.clone();
    let mut tools: Vec<u8> = first.tools.clone();
    tools.sort_unstable();
    tools.dedup();
    for &number in others {
        let plate = package.plate_all(number)?;
        add(&mut total, &plate.facts);
        tools.extend(&plate.tools);
        tools.sort_unstable();
        tools.dedup();
    }
    total.materials = gcode::used(&total.materials, &tools);
    if !others.is_empty() {
        // Each plate has its own; the slider shows them.
        total.layers = None;
    }
    package.complete(bytes, &mut total);
    first.facts = total;
    let colors = gcode::used(&first.colors, &tools);
    Ok(Project { first: Plate { number: first_number, plates: numbers, gcode: first }, colors })
}

fn no_gcode() -> LoadError {
    LoadError::Malformed("no sliced plate (Metadata/plate_N.gcode) in this project".into())
}

/// Adds a further plate's facts to those of the plates before it.
fn add(total: &mut GcodeFacts, plate: &GcodeFacts) {
    let sum = |a: Option<f32>, b: Option<f32>| match (a, b) {
        (Some(a), Some(b)) => Some(a + b),
        (a, b) => a.or(b),
    };
    total.filament_g = sum(total.filament_g, plate.filament_g);
    total.filament_m = sum(total.filament_m, plate.filament_m);
    total.cost = sum(total.cost, plate.cost);
    let seconds = |time: &Option<String>| time.as_deref().and_then(gcode::print_seconds);
    total.print_time = match (seconds(&total.print_time), seconds(&plate.print_time)) {
        (Some(a), Some(b)) => Some(gcode::duration(u64::from(a) + u64::from(b))),
        _ => total.print_time.take().or_else(|| plate.print_time.clone()),
    };
}

struct Package<'a> {
    zip: zip::ZipArchive<Cursor<&'a [u8]>>,
    /// Plate number → the name of its G-code in the archive, in plate order.
    plates: Vec<(usize, String)>,
}

impl<'a> Package<'a> {
    fn open(bytes: &'a [u8]) -> Result<Package<'a>, LoadError> {
        let zip = zip::ZipArchive::new(Cursor::new(bytes))
            .map_err(|e| LoadError::Malformed(format!("not a 3MF/ZIP package: {e}")))?;
        let mut plates: Vec<(usize, String)> = zip
            .file_names()
            .filter_map(Result::ok)
            .filter_map(|name| {
                let lower = name.to_ascii_lowercase();
                let number = lower.trim_start_matches('/').strip_prefix("metadata/plate_")?.strip_suffix(".gcode")?;
                Some((number.parse().ok()?, name.into_owned()))
            })
            .collect();
        plates.sort();
        Ok(Package { zip, plates })
    }

    fn first(&self) -> Option<usize> {
        self.plates.first().map(|(n, _)| *n)
    }

    fn numbers(&self) -> Vec<usize> {
        self.plates.iter().map(|(n, _)| *n).collect()
    }

    fn read(&mut self, name: &str) -> Result<Vec<u8>, LoadError> {
        let mut file = self.zip.by_name(name).map_err(|e| LoadError::Malformed(e.to_string()))?;
        let mut data = Vec::with_capacity(file.size() as usize);
        file.read_to_end(&mut data)?;
        Ok(data)
    }

    /// The part `name` (any case, as slicers write it) when the package has it.
    fn read_any_case(&mut self, name: &str) -> Option<Vec<u8>> {
        let real = self.zip.file_names().filter_map(Result::ok).find(|n| n.eq_ignore_ascii_case(name))?.into_owned();
        self.read(&real).ok()
    }

    fn name_of(&self, plate: usize) -> Result<String, LoadError> {
        self.plates.iter().find(|(n, _)| *n == plate).map(|(_, name)| name.clone()).ok_or_else(no_gcode)
    }

    /// A plate's G-code as a file of its own reads.
    fn plate(&mut self, plate: usize) -> Result<Gcode, LoadError> {
        let name = self.name_of(plate)?;
        Ok(gcode::parse(&self.read(&name)?))
    }

    /// A plate's G-code with the materials of all filament slots (for adding up plates).
    fn plate_all(&mut self, plate: usize) -> Result<Gcode, LoadError> {
        let name = self.name_of(plate)?;
        Ok(gcode::parse_all_materials(&self.read(&name)?))
    }

    /// Fills in what the G-code did not say from the project: the printer from its settings,
    /// the slicer from the model's metadata.
    fn complete(&mut self, bytes: &[u8], facts: &mut GcodeFacts) {
        if facts.printer.is_none() {
            facts.printer = self.read_any_case("Metadata/project_settings.config").and_then(|s| settings_printer(&s));
        }
        if facts.slicer.is_none() {
            facts.slicer = super::threemf::metadata(bytes).ok().and_then(|m| m.application);
        }
    }
}

/// The printer in a project's settings (JSON): its model, else the name of its profile.
fn settings_printer(json: &[u8]) -> Option<String> {
    let settings: serde_json::Value = serde_json::from_slice(json).ok()?;
    ["printer_model", "printer_settings_id"].iter().find_map(|key| {
        let value = settings.get(key)?.as_str()?.trim();
        (!value.is_empty()).then(|| value.to_owned())
    })
}

#[cfg(test)]
pub(crate) mod tests_support {
    use std::io::Write;

    /// A sliced project as Bambu Studio writes it, with the G-code of `plates` (number, text), a
    /// picture for each plate and the project's settings.
    pub fn project(plates: &[(usize, &str)], settings: &str) -> Vec<u8> {
        let mut w = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        let mut part = |name: &str, data: &[u8]| {
            w.start_file(name, zip::write::SimpleFileOptions::default()).unwrap();
            w.write_all(data).unwrap();
        };
        part(
            "[Content_Types].xml",
            br#"<?xml version="1.0" encoding="UTF-8"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="model" ContentType="application/vnd.ms-package.3dmanufacturing-3dmodel+xml"/><Default Extension="png" ContentType="image/png"/><Default Extension="gcode" ContentType="text/x.gcode"/></Types>"#,
        );
        part(
            "_rels/.rels",
            br#"<?xml version="1.0" encoding="UTF-8"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Target="/3D/3dmodel.model" Id="rel-1" Type="http://schemas.microsoft.com/3dmanufacturing/2013/01/3dmodel"/><Relationship Target="/Metadata/plate_1.png" Id="rel-2" Type="http://schemas.openxmlformats.org/package/2006/relationships/metadata/thumbnail"/></Relationships>"#,
        );
        part(
            "3D/3dmodel.model",
            br#"<?xml version="1.0" encoding="UTF-8"?><model unit="millimeter" xml:lang="en-US" xmlns="http://schemas.microsoft.com/3dmanufacturing/core/2015/02"><metadata name="Application">BambuStudio-01.10.01.50</metadata><metadata name="Title">Testturm</metadata><resources></resources><build></build></model>"#,
        );
        for &(number, gcode) in plates {
            part(&format!("Metadata/plate_{number}.gcode"), gcode.as_bytes());
            part(&format!("Metadata/plate_{number}.png"), &picture(number as u8));
        }
        part("Metadata/project_settings.config", settings.as_bytes());
        w.finish().unwrap().into_inner()
    }

    /// A plate picture with something on it (blank pictures count as none).
    fn picture(seed: u8) -> Vec<u8> {
        let image = image::RgbaImage::from_fn(32, 32, |x, y| {
            if (8..24).contains(&x) && (8..24).contains(&y) {
                image::Rgba([200, 40 + seed * 50, 40, 255])
            } else {
                image::Rgba([30, 30, 30, 255])
            }
        });
        let mut out = Vec::new();
        image.write_to(&mut std::io::Cursor::new(&mut out), image::ImageFormat::Png).unwrap();
        out
    }
}

#[cfg(test)]
mod tests {
    use super::tests_support::project;
    use super::*;

    /// One plate of a Bambu Studio print: its header, two layers of a square with T0 or `tool`,
    /// and the settings block (the printer named only when `printer` is).
    fn bambu_plate(time: &str, grams: f32, tool: u8, printer: Option<&str>) -> String {
        let printer = printer.map(|p| format!("; printer_model = {p}\n")).unwrap_or_default();
        format!(
            "; HEADER_BLOCK_START
; BambuStudio 01.10.01.50
; model printing time: 50m 40s; total estimated time: {time}
; total layer number: 2
; total filament length [mm] : 3034.04
; total filament weight [g] : {grams}
; HEADER_BLOCK_END
M83
T1000
G1 X18 Y1 Z0.8 F18000
G1 X240 Y1 E25 ; purge line
T{tool}
; CHANGE_LAYER
; Z_HEIGHT: 0.2
G1 Z0.2
G1 X100 Y100
G1 X120 Y100 E1
G1 X120 Y120 E1
; CHANGE_LAYER
; Z_HEIGHT: 0.4
G1 Z0.4
G1 X100 Y120 E1
G1 X100 Y100 E1
M620 S255
T255
; CONFIG_BLOCK_START
; filament_colour = #FFFFFF;#000000;#FF0000
; filament_type = PLA;PETG;TPU
; layer_height = 0.2
; nozzle_diameter = 0.4
{printer}; CONFIG_BLOCK_END
"
        )
    }

    const SETTINGS: &str =
        r#"{"printer_model": "Bambu Lab A1 mini", "printer_settings_id": "Bambu Lab A1 mini 0.4 nozzle"}"#;

    #[test]
    fn plain_gcode_is_no_package() {
        assert!(!is_package(b"; generated by OrcaSlicer\nG1 X1"));
        assert!(is_package(&project(&[(1, "G1 X1")], "{}")));
        assert!(matches!(read(b"; just text"), Err(LoadError::Malformed(_))));
    }

    #[test]
    fn a_plate_reads_like_a_gcode_file() {
        let bytes = project(&[(1, &bambu_plate("1h 2m 3s", 8.96, 0, Some("Bambu Lab X1 Carbon")))], SETTINGS);
        let plate = read_plate(&bytes, None).unwrap();
        assert_eq!((plate.number, plate.plates.as_slice()), (1, &[1][..]));
        let facts = &plate.gcode.facts;
        assert_eq!(facts.slicer.as_deref(), Some("BambuStudio 01.10.01.50"));
        assert_eq!(facts.printer.as_deref(), Some("Bambu Lab X1 Carbon"), "the G-code's own printer first");
        assert_eq!(facts.print_time.as_deref(), Some("1h 2m 3s"));
        assert_eq!((facts.filament_g, facts.filament_m), (Some(8.96), Some(3.03404)));
        assert_eq!((facts.layers, facts.layer_height, facts.nozzle), (Some(2), Some(0.2), Some(0.4)));
        assert_eq!(facts.materials, ["PLA"], "only the filament that prints");
        assert_eq!(plate.gcode.used_colors(), [[255, 255, 255]]);
        // The purge line is no part of the print; four sides on two layers.
        assert_eq!(plate.gcode.paths.len(), 4);
        let heights: Vec<f32> = plate.gcode.layers.iter().map(|l| l.z).collect();
        assert_eq!(heights, [0.2, 0.4]);
        assert_eq!(plate.gcode.size_mm(), Some([20.0, 20.0, 0.2]));
    }

    #[test]
    fn plates_are_chosen_and_the_first_stands_in() {
        let one = bambu_plate("1h 0m 0s", 10.0, 0, None);
        let two = bambu_plate("30m 0s", 5.0, 2, None);
        let bytes = project(&[(2, &two), (1, &one)], SETTINGS);
        assert_eq!(plates(&bytes).unwrap(), [1, 2], "in plate order");
        let second = read_plate(&bytes, Some(2)).unwrap();
        assert_eq!((second.number, second.gcode.tools[0]), (2, 2));
        assert_eq!(second.gcode.facts.materials, ["TPU"]);
        assert_eq!(read_plate(&bytes, Some(7)).unwrap().number, 1, "an unknown plate: the first");
        assert_eq!(read_plate(&bytes, None).unwrap().number, 1);
        assert_eq!(
            read_plate(&bytes, None).unwrap().gcode.facts.printer.as_deref(),
            Some("Bambu Lab A1 mini"),
            "from the project's settings"
        );
    }

    #[test]
    fn the_project_adds_up_its_plates() {
        let one = bambu_plate("1h 2m 3s", 10.0, 0, None);
        let two = bambu_plate("30m 0s", 5.5, 2, None);
        let project = read(&project(&[(1, &one), (2, &two)], SETTINGS)).unwrap();
        let facts = &project.first.gcode.facts;
        assert_eq!(facts.print_time.as_deref(), Some("1h 32m 3s"));
        assert_eq!(facts.filament_g, Some(15.5));
        assert!((facts.filament_m.unwrap() - 6.06808).abs() < 1e-4);
        assert_eq!(facts.layers, None, "each plate has its own");
        assert_eq!(facts.printer.as_deref(), Some("Bambu Lab A1 mini"));
        assert_eq!(facts.materials, ["PLA", "TPU"], "what any plate prints with");
        assert_eq!(project.colors, [[255, 255, 255], [255, 0, 0]]);
        assert_eq!((project.first.number, project.first.plates.as_slice()), (1, &[1, 2][..]));
        assert_eq!(project.first.gcode.paths.len(), 4, "the first plate's paths");
    }

    #[test]
    fn the_slicer_and_printer_come_from_the_project_when_the_gcode_names_none() {
        let gcode = "M83\n;LAYER_CHANGE\nG1 X0 Y0 Z0.2\nG1 X5 Y0 E1\n";
        let settings = r#"{"printer_model": "", "printer_settings_id": "Werkstatt-Mini 0.4"}"#;
        let plate = read_plate(&project(&[(3, gcode)], settings), None).unwrap();
        assert_eq!(plate.number, 3);
        assert_eq!(plate.gcode.facts.slicer.as_deref(), Some("BambuStudio-01.10.01.50"));
        assert_eq!(plate.gcode.facts.printer.as_deref(), Some("Werkstatt-Mini 0.4"), "an empty model is none");
    }

    #[test]
    fn a_project_without_gcode_says_so() {
        let bytes = project(&[], SETTINGS);
        assert!(plates(&bytes).unwrap().is_empty());
        assert!(matches!(read(&bytes), Err(LoadError::Malformed(_))));
        assert!(matches!(read_plate(&bytes, None), Err(LoadError::Malformed(_))));
    }
}

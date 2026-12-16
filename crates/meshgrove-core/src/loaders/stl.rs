//! STL reader/writer. Binary vs. ASCII is decided by file size, not by the
//! `solid` prefix: plenty of binary exporters start their 80-byte header with "solid".
//!
//! [`parse`] makes a [`Mesh`] of a file's bytes. [`BinaryStl`] reads a binary file in parts,
//! from several threads at once and without ever holding all of it: for the viewer, which
//! only hands the triangles on to the graphics card.

use std::fs::File;
use std::io;
use std::ops::Range;
use std::path::Path;

use super::LoadError;
use crate::mesh::Mesh;

const HEADER_LEN: usize = 80;
const RECORD_LEN: usize = 50;
/// Where the triangles of a binary file begin: after the header and their number.
const RECORDS_AT: usize = HEADER_LEN + 4;

/// A triangle as a binary STL holds it: its normal, its three corners, an attribute.
pub type Record = [u8; RECORD_LEN];
/// The three corners of a triangle: nine little-endian `f32`.
pub type Corners = [u8; 36];

/// The corners of a triangle. The stored normal before them is left out: it is frequently
/// wrong, and the shader derives its own.
#[inline]
pub fn corners(record: &Record) -> &Corners {
    record[12..48].as_array().expect("36 bytes")
}

/// The numbers of a triangle's corners.
#[inline]
pub fn points(corners: &Corners) -> [[f32; 3]; 3] {
    let f = |at: usize| f32::from_le_bytes([corners[at], corners[at + 1], corners[at + 2], corners[at + 3]]);
    [[f(0), f(4), f(8)], [f(12), f(16), f(20)], [f(24), f(28), f(32)]]
}

/// A binary STL file that is read in parts. Parts can be read from several threads at once.
pub struct BinaryStl {
    file: File,
    triangles: usize,
}

impl BinaryStl {
    /// The file at `path`, if it is a binary STL that holds as many triangles as it says, at
    /// least one. `None` for anything else (text, a wrong number, a file inside an archive, one
    /// that cannot be read): [`parse`] knows what to make of those.
    pub fn open(path: &Path) -> Option<BinaryStl> {
        let file = File::open(path).ok()?;
        let len = usize::try_from(file.metadata().ok()?.len()).ok()?;
        let mut head = [0u8; RECORDS_AT];
        read_at(&file, &mut head, 0).ok()?;
        let triangles = declared_triangles(&head)?;
        (triangles > 0 && binary_len(triangles) == Some(len)).then_some(BinaryStl { file, triangles })
    }

    pub fn triangles(&self) -> usize {
        self.triangles
    }

    /// Reads the triangles `range`, handing them to `each` a few thousand at a time, in order.
    /// `buffer` is room to read into, for the caller to keep from one call to the next.
    pub fn read(&self, range: Range<usize>, buffer: &mut Vec<u8>, mut each: impl FnMut(&[Record])) -> io::Result<()> {
        // 250 kB: what is read is still in the processor's cache when `each` goes through it.
        const STEP: usize = 5000;
        buffer.resize(STEP * RECORD_LEN, 0);
        let mut at = range.start;
        while at < range.end {
            let n = (range.end - at).min(STEP);
            let bytes = &mut buffer[..n * RECORD_LEN];
            read_at(&self.file, bytes, (RECORDS_AT + at * RECORD_LEN) as u64)?;
            each(bytes.as_chunks::<RECORD_LEN>().0);
            at += n;
        }
        Ok(())
    }
}

/// Fills `buffer` from the file at `offset`, whatever else is being read from it meanwhile.
#[cfg(unix)]
fn read_at(file: &File, buffer: &mut [u8], offset: u64) -> io::Result<()> {
    std::os::unix::fs::FileExt::read_exact_at(file, buffer, offset)
}

#[cfg(windows)]
fn read_at(file: &File, mut buffer: &mut [u8], mut offset: u64) -> io::Result<()> {
    use std::os::windows::fs::FileExt;
    while !buffer.is_empty() {
        match file.seek_read(buffer, offset) {
            Ok(0) => return Err(io::ErrorKind::UnexpectedEof.into()),
            Ok(n) => {
                buffer = &mut buffer[n..];
                offset += n as u64;
            }
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(e) => return Err(e),
        }
    }
    Ok(())
}

pub fn parse(bytes: &[u8]) -> Result<Mesh, LoadError> {
    let mesh = if looks_binary(bytes) { parse_binary(bytes)? } else { parse_ascii(bytes)? };
    if mesh.is_empty() {
        return Err(LoadError::Empty);
    }
    Ok(mesh)
}

fn declared_triangles(bytes: &[u8]) -> Option<usize> {
    let count = bytes.get(HEADER_LEN..HEADER_LEN + 4)?;
    Some(u32::from_le_bytes(count.try_into().unwrap()) as usize)
}

/// How long a binary file of so many triangles is.
fn binary_len(triangles: usize) -> Option<usize> {
    triangles.checked_mul(RECORD_LEN)?.checked_add(RECORDS_AT)
}

fn looks_binary(bytes: &[u8]) -> bool {
    if declared_triangles(bytes).and_then(binary_len) == Some(bytes.len()) {
        return true;
    }
    // Size mismatch: trust ASCII only if it really reads like text.
    let head = &bytes[..bytes.len().min(512)];
    let is_text = head.iter().all(|&b| b.is_ascii_graphic() || b.is_ascii_whitespace());
    !(is_text && head.trim_ascii_start().starts_with(b"solid"))
}

fn parse_binary(bytes: &[u8]) -> Result<Mesh, LoadError> {
    let declared = declared_triangles(bytes).ok_or_else(|| LoadError::Malformed("shorter than STL header".into()))?;
    // Some exporters write a wrong count; never read past the data that is actually there.
    let records = bytes[RECORDS_AT..].as_chunks::<RECORD_LEN>().0;
    let triangles: Vec<[[f32; 3]; 3]> = records.iter().take(declared).map(|r| points(corners(r))).collect();
    Ok(Mesh { positions: triangles.into_flattened(), indices: None, colors: None, vertex_colors: None })
}

/// Text is read on several threads from this size on, each thread at least so much.
const ASCII_PART: usize = 2 << 20;

fn parse_ascii(bytes: &[u8]) -> Result<Mesh, LoadError> {
    let threads = std::thread::available_parallelism().map_or(1, |n| n.get()).min(8);
    parse_ascii_in(bytes, threads.min(bytes.len() / ASCII_PART).max(1))
}

/// Reads the text in so many parts at once. Each part but the first begins with a `vertex`, so
/// the vertices of all of them one after the other are those of the whole text.
fn parse_ascii_in(bytes: &[u8], parts: usize) -> Result<Mesh, LoadError> {
    let mut rest = bytes;
    let mut texts = Vec::with_capacity(parts);
    for left in (2..=parts).rev() {
        let (part, after) = rest.split_at(next_vertex(rest, rest.len() / left));
        texts.push(part);
        rest = after;
    }
    let (first, others) = match texts.split_first() {
        None => (ascii_vertices(rest), Vec::new()),
        Some((first, middle)) => std::thread::scope(|s| {
            let spawn = |part| s.spawn(move || ascii_vertices(part));
            let others: Vec<_> = middle.iter().copied().chain([rest]).map(spawn).collect();
            let join = |t: std::thread::ScopedJoinHandle<_>| t.join().unwrap_or_else(|p| std::panic::resume_unwind(p));
            (ascii_vertices(first), others.into_iter().map(join).collect())
        }),
    };
    let mut positions = first?;
    // The first error in the text is the one to tell.
    let others = others.into_iter().collect::<Result<Vec<_>, _>>()?;
    positions.reserve_exact(others.iter().map(Vec::len).sum());
    for part in others {
        positions.extend_from_slice(&part);
    }
    // Drop a dangling partial facet instead of rejecting the whole file.
    positions.truncate(positions.len() / 3 * 3);
    Ok(Mesh { positions, indices: None, colors: None, vertex_colors: None })
}

/// Where the first word `vertex` from `from` on begins; the end of the text if there is none.
fn next_vertex(text: &[u8], from: usize) -> usize {
    let word = b"vertex";
    let blank = |at: usize| text.get(at).is_none_or(u8::is_ascii_whitespace);
    (from.max(1)..text.len().saturating_sub(word.len()))
        .find(|&at| text[at..at + word.len()].eq_ignore_ascii_case(word) && blank(at - 1) && blank(at + word.len()))
        .unwrap_or(text.len())
}

/// The points of every `vertex` in the text.
fn ascii_vertices(text: &[u8]) -> Result<Vec<[f32; 3]>, LoadError> {
    let mut positions = Vec::new();
    let mut tokens = text.split(|b| b.is_ascii_whitespace()).filter(|t| !t.is_empty());
    while let Some(token) = tokens.next() {
        if !token.eq_ignore_ascii_case(b"vertex") {
            continue;
        }
        let mut coord = || -> Result<f32, LoadError> {
            let t = tokens.next().ok_or_else(|| LoadError::Malformed("vertex with fewer than 3 coordinates".into()))?;
            fast_float2::parse(t)
                .map_err(|_| LoadError::Malformed(format!("bad number {:?}", String::from_utf8_lossy(t))))
        };
        positions.push([coord()?, coord()?, coord()?]);
    }
    Ok(positions)
}

/// Binary STL bytes for any mesh (used for the STEP mesh cache and test fixtures).
pub fn write_binary(mesh: &Mesh, header: &str) -> Vec<u8> {
    let n = mesh.triangle_count();
    let mut out = Vec::with_capacity(RECORDS_AT + n * RECORD_LEN);
    let mut head = [0u8; HEADER_LEN];
    let h = header.as_bytes();
    head[..h.len().min(HEADER_LEN)].copy_from_slice(&h[..h.len().min(HEADER_LEN)]);
    out.extend_from_slice(&head);
    out.extend_from_slice(&(n as u32).to_le_bytes());
    for [a, b, c] in mesh.triangles() {
        let normal = (b - a).cross(c - a).normalize_or_zero();
        for v in [normal, a, b, c] {
            for f in v.to_array() {
                out.extend_from_slice(&f.to_le_bytes());
            }
        }
        out.extend_from_slice(&[0, 0]);
    }
    out
}

/// ASCII STL text for any mesh (test fixtures).
pub fn write_ascii(mesh: &Mesh, name: &str) -> String {
    let mut s = format!("solid {name}\n");
    for [a, b, c] in mesh.triangles() {
        let n = (b - a).cross(c - a).normalize_or_zero();
        s += &format!("  facet normal {} {} {}\n    outer loop\n", n.x, n.y, n.z);
        for v in [a, b, c] {
            s += &format!("      vertex {} {} {}\n", v.x, v.y, v.z);
        }
        s += "    endloop\n  endfacet\n";
    }
    s += &format!("endsolid {name}\n");
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cube_soup() -> Mesh {
        let cube = Mesh::cube(20.0);
        Mesh { positions: cube.to_soup(), indices: None, colors: None, vertex_colors: None }
    }

    #[test]
    fn binary_and_ascii_give_the_same_mesh() {
        let binary = parse(&write_binary(&cube_soup(), "test cube")).unwrap();
        let ascii = parse(write_ascii(&cube_soup(), "cube").as_bytes()).unwrap();
        assert_eq!(binary, cube_soup());
        assert_eq!(ascii, cube_soup());
    }

    #[test]
    fn binary_with_solid_header_is_not_mistaken_for_ascii() {
        let bytes = write_binary(&cube_soup(), "solid exported by SomeCAD");
        assert!(bytes.starts_with(b"solid"));
        assert_eq!(parse(&bytes).unwrap().triangle_count(), 12);
    }

    #[test]
    fn binary_with_wrong_triangle_count_reads_available_records() {
        let mut bytes = write_binary(&cube_soup(), "");
        bytes[80..84].copy_from_slice(&1000u32.to_le_bytes());
        assert_eq!(parse(&bytes).unwrap().triangle_count(), 12);
    }

    #[test]
    fn ascii_with_scientific_notation_and_crlf() {
        let text = "solid x\r\nfacet normal 0 0 1\r\nouter loop\r\nvertex 0 0 0\r\nvertex 1.5e1 0 0\r\nvertex 0 -2E0 0\r\nendloop\r\nendfacet\r\nendsolid x\r\n";
        let mesh = parse(text.as_bytes()).unwrap();
        assert_eq!(mesh.positions, vec![[0.0, 0.0, 0.0], [15.0, 0.0, 0.0], [0.0, -2.0, 0.0]]);
    }

    /// A mesh of `n` triangles, no two alike, with a few corners that are no numbers.
    fn scattered(n: usize) -> Mesh {
        let at = |i: usize| ((i * 7919) % 1000) as f32 * 0.25 - 100.0;
        let mut positions: Vec<[f32; 3]> = (0..n * 3).map(|i| [at(i), at(i + 1), at(i * 3 + 2)]).collect();
        for i in (0..positions.len()).step_by(97) {
            positions[i][i % 3] = [f32::NAN, f32::INFINITY, f32::NEG_INFINITY][i % 3];
        }
        Mesh { positions, indices: None, colors: None, vertex_colors: None }
    }

    fn bits(mesh: &Mesh) -> Vec<[u32; 3]> {
        mesh.positions.iter().map(|p| p.map(f32::to_bits)).collect()
    }

    /// Read in parts, a file has the triangles `parse` finds, wherever the parts meet.
    #[test]
    fn a_binary_file_read_in_parts_is_the_same_mesh() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("parts.stl");
        let bytes = write_binary(&scattered(12_345), "parts");
        std::fs::write(&path, &bytes).unwrap();
        let file = BinaryStl::open(&path).unwrap();
        assert_eq!(file.triangles(), 12_345);
        let whole = bits(&parse(&bytes).unwrap());
        for cuts in [vec![0, 12_345], vec![0, 1, 4_999, 5_000, 5_001, 12_344, 12_345]] {
            let (mut read, mut buffer) = (Vec::new(), Vec::new());
            for part in cuts.windows(2) {
                let each = |records: &[Record]| read.extend(records.iter().flat_map(|r| points(corners(r))));
                file.read(part[0]..part[1], &mut buffer, each).unwrap();
            }
            let read = Mesh { positions: read, ..Mesh::default() };
            assert_eq!(bits(&read), whole);
        }
    }

    /// Whatever is no binary STL of the size it says is left to `parse`; a file that gets
    /// shorter while it is read is an error.
    #[test]
    fn only_whole_binary_files_are_read_in_parts() {
        let dir = tempfile::tempdir().unwrap();
        let file = |name: &str, bytes: &[u8]| {
            let path = dir.path().join(name);
            std::fs::write(&path, bytes).unwrap();
            path
        };
        let good = write_binary(&cube_soup(), "solid by SomeCAD");
        assert!(BinaryStl::open(&file("good.stl", &good)).is_some());
        assert!(BinaryStl::open(&file("short.stl", &good[..good.len() - 1])).is_none());
        assert!(BinaryStl::open(&file("long.stl", &[&good[..], b"x"].concat())).is_none());
        assert!(BinaryStl::open(&file("text.stl", write_ascii(&cube_soup(), "x").as_bytes())).is_none());
        assert!(BinaryStl::open(&file("none.stl", &write_binary(&Mesh::default(), ""))).is_none());
        assert!(BinaryStl::open(&file("tiny.stl", b"solid")).is_none());
        assert!(BinaryStl::open(&dir.path().join("missing.stl")).is_none());

        let path = file("shrinks.stl", &good);
        let open = BinaryStl::open(&path).unwrap();
        std::fs::write(&path, &good[..200]).unwrap();
        assert!(open.read(0..12, &mut Vec::new(), |_| {}).is_err());
    }

    /// Text read in several parts at once is the same mesh, wherever the parts are cut.
    #[test]
    fn text_read_in_parts_is_the_same_mesh() {
        let mut mesh = scattered(200);
        for p in mesh.positions.iter_mut().flatten() {
            *p = if p.is_finite() { *p } else { 0.5 };
        }
        for text in [write_ascii(&mesh, "x"), write_ascii(&mesh, "x").replace("vertex", "VERTEX").replace('\n', "\r\n")]
        {
            for parts in 1..40 {
                assert_eq!(parse_ascii_in(text.as_bytes(), parts).unwrap(), mesh, "{parts} parts");
            }
        }
        // More parts than there is text for, and none of it a vertex.
        assert!(parse_ascii_in(b"solid x endsolid x", 9).unwrap().is_empty());
        let broken = write_ascii(&mesh, "x").replace("vertex 0.5", "vertex zero");
        let error = |parts| parse_ascii_in(broken.as_bytes(), parts).unwrap_err().to_string();
        assert!(error(1).contains("zero"), "{}", error(1));
        assert_eq!(error(1), error(7));
    }

    #[test]
    fn empty_and_garbage_are_errors() {
        assert!(matches!(parse(b"solid empty\nendsolid empty\n"), Err(LoadError::Empty)));
        assert!(parse(b"\x00\x01").is_err());
    }
}

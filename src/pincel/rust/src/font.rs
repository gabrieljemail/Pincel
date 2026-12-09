//! The built-in fonts, their glyph atlas, and text measurement.
//!
//! Glyphs are rasterized by fontdue the first time they are needed at a given family and size, and packed into a
//! single-channel (coverage) atlas. The rasterizer then blits from the atlas, so each glyph is only rasterized once.
//!
//! Text is positioned by [`Fonts::place`], which layout (to measure) and the rasterizer (to draw) both use,
//! so what is measured is exactly what is drawn.

use std::collections::HashMap;
use std::sync::{Arc, OnceLock, RwLock, RwLockReadGuard};

use fontdue::{Font, FontSettings};

use crate::style::{FontFamily, FontStyle};

/// The weight of a regular face, and of a bold one, on the CSS scale (100 thin to 900 black).
pub const WEIGHT_REGULAR: u16 = 400;
pub const WEIGHT_BOLD: u16 = 700;

/// A face to draw with: a family, a weight and whether it is italic. The face drawn is the family's closest to this
/// (see [`FamilyEntry::pick`]), so asking for 500 from a family with only regular and bold draws regular.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct FontKey {
    pub family: FontFamily,
    /// 1 to 1000, on the CSS scale.
    pub weight: u16,
    pub italic: bool,
}

impl FontKey {
    pub fn new(family: FontFamily, weight: u16, style: FontStyle) -> FontKey {
        FontKey { family, weight: weight.clamp(1, 1000), italic: style == FontStyle::Italic }
    }

    pub const fn regular(family: FontFamily) -> FontKey {
        FontKey { family, weight: WEIGHT_REGULAR, italic: false }
    }

    pub const fn bold(family: FontFamily) -> FontKey {
        FontKey { family, weight: WEIGHT_BOLD, italic: false }
    }
}

// ---- The library of font families ---------------------------------------------------------------------------------
//
// Families are registered once for the whole process, and every canvas can use them. That way a font loaded by one
// part of a program (or one mod) is there for the others, and ids mean the same thing everywhere. They are only ever
// added, never removed or changed, so an id stays valid.

#[derive(Clone)]
enum FaceData {
    Static(&'static [u8]),
    Owned(Arc<[u8]>),
}

impl FaceData {
    fn bytes(&self) -> &[u8] {
        match self {
            FaceData::Static(bytes) => bytes,
            FaceData::Owned(bytes) => bytes,
        }
    }
}

/// One face of a family: its data (and which font in it, for a collection), and where it sits on the weight scale.
#[derive(Clone)]
struct FaceEntry {
    data: FaceData,
    /// Which font of a TrueType Collection. 0 for a plain font file.
    index: u32,
    weight: u16,
    italic: bool,
}

struct FamilyEntry {
    name: String,
    /// Every face of the family, in the order registered. There is always at least one.
    faces: Vec<FaceEntry>,
    /// Another family to take glyphs from when this one doesn't have them.
    fallback: Option<FontFamily>,
    /// The pixel height this family was designed on if it is a pixel font, or 0 for an ordinary smooth one.
    /// See [`set_pixel_grid`].
    pixel_grid: u16,
}

impl FamilyEntry {
    /// Which face to draw for a request, as an index into `faces`. This is CSS's font matching:
    ///
    /// 1. Style first. An italic request takes the italic faces if there are any, and otherwise the upright ones
    ///    (never made up). An upright request takes upright faces, and italic ones only if there are no others.
    /// 2. Then weight among those. The exact weight if there is one. Otherwise, for 400 the nearest of 500, then
    ///    lighter ones (closest first), then heavier ones; for 500 the same with 400 tried first; for lighter than 400,
    ///    lighter ones first then heavier; and for heavier than 500, heavier ones first then lighter.
    fn pick(&self, weight: u16, italic: bool) -> usize {
        let styled = |want: bool| (0..self.faces.len()).filter(move |&i| self.faces[i].italic == want);
        let pool: Vec<usize> = {
            let wanted: Vec<usize> = styled(italic).collect();
            if wanted.is_empty() { styled(!italic).collect() } else { wanted }
        };
        let weight_of = |i: usize| self.faces[i].weight;
        let exact = |w: u16| pool.iter().copied().find(|&i| weight_of(i) == w);
        // The nearest face on one side of `from`: lighter ones are searched from heaviest down, heavier from lightest up.
        let lighter = |below: u16| pool.iter().copied().filter(|&i| weight_of(i) <= below).max_by_key(|&i| (weight_of(i), std::cmp::Reverse(i)));
        let heavier = |above: u16| pool.iter().copied().filter(|&i| weight_of(i) >= above).min_by_key(|&i| (weight_of(i), i));

        let found = if let Some(i) = exact(weight) {
            Some(i)
        } else if weight == 400 {
            exact(500).or_else(|| lighter(399)).or_else(|| heavier(501))
        } else if weight == 500 {
            exact(400).or_else(|| lighter(399)).or_else(|| heavier(501))
        } else if weight < 400 {
            lighter(weight).or_else(|| heavier(weight))
        } else {
            heavier(weight).or_else(|| lighter(weight))
        };
        found.unwrap_or(0)
    }
}

fn library() -> &'static RwLock<Vec<FamilyEntry>> {
    static LIBRARY: OnceLock<RwLock<Vec<FamilyEntry>>> = OnceLock::new();
    LIBRARY.get_or_init(|| {
        let built_in = |name: &str, faces: [&'static [u8]; 4]| FamilyEntry {
            name: name.to_string(),
            faces: four_faces(faces.map(|bytes| Some(FaceData::Static(bytes)))),
            fallback: None,
            pixel_grid: 0,
        };
        // The order has to match `FontFamily::Sans` and `FontFamily::Mono`.
        RwLock::new(vec![
            built_in(
                "Sans",
                [
                    include_bytes!("../assets/Lato-Regular.ttf"),
                    include_bytes!("../assets/Lato-Italic.ttf"),
                    include_bytes!("../assets/Lato-Bold.ttf"),
                    include_bytes!("../assets/Lato-BoldItalic.ttf"),
                ],
            ),
            built_in(
                "Mono",
                [
                    include_bytes!("../assets/JetBrainsMono-Regular.ttf"),
                    include_bytes!("../assets/JetBrainsMono-Italic.ttf"),
                    include_bytes!("../assets/JetBrainsMono-Bold.ttf"),
                    include_bytes!("../assets/JetBrainsMono-BoldItalic.ttf"),
                ],
            ),
        ])
    })
}

fn read_library() -> RwLockReadGuard<'static, Vec<FamilyEntry>> {
    library().read().unwrap_or_else(|e| e.into_inner())
}

/// Adds a font family and returns its id, to use as a `font_family`. `faces` are the font files' contents (TrueType
/// or OpenType) for regular, italic, bold and bold italic. Only regular is needed: a style the family has no face for is
/// drawn with the closest one it does have (so bold with no bold face is regular), rather than made up.
///
/// The name is how `find_family` looks it up, ignoring case, so it has to be new. The names `Sans` and `Mono` are the
/// built-in families. The files are checked, and the family isn't added if any can't be read. The check only looks at
/// the file's structure, so it is quick; the glyph data is read the first time the face is used. (A file that passes
/// the check but is broken further in is drawn with the built-in sans-serif face instead.)
/// Goes up whenever a family is registered or a fallback changes, which can change how existing text looks without
/// changing any draw command, so a canvas that only repaints what differs knows to repaint everything.
pub fn library_revision() -> u64 {
    LIBRARY_REVISION.load(std::sync::atomic::Ordering::Relaxed)
}

static LIBRARY_REVISION: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// The faces of the classic four-slot family (regular, italic, bold, bold italic) as entries on the weight scale.
fn four_faces(faces: [Option<FaceData>; 4]) -> Vec<FaceEntry> {
    let slots = [(WEIGHT_REGULAR, false), (WEIGHT_REGULAR, true), (WEIGHT_BOLD, false), (WEIGHT_BOLD, true)];
    faces.into_iter().zip(slots).filter_map(|(data, (weight, italic))| data.map(|data| FaceEntry { data, index: 0, weight, italic })).collect()
}

pub fn register_family(name: &str, faces: [Option<Vec<u8>>; 4]) -> Result<FontFamily, String> {
    if faces[0].is_none() {
        return Err(format!("{name}: a font family needs at least a regular face"));
    }
    let faces = faces.map(|face| face.map(|bytes| FaceData::Owned(bytes.into())));
    add_family(name, four_faces(faces))
}

/// A font file to put in a family, with where it sits on the weight scale if it isn't to be read from the file.
pub struct FaceInput {
    /// The file (or collection) contents.
    pub bytes: Arc<[u8]>,
    /// Which font of a TrueType Collection, 0 for a plain font.
    pub index: u32,
    /// 1 to 1000. `None` reads it from the font's OS/2 table, which is right for nearly every font.
    pub weight: Option<u16>,
    /// `None` reads it from the font.
    pub italic: Option<bool>,
}

/// Adds a family made of any number of faces at any weights, such as Thin through Black, regular and italic. The weight
/// and italic of each is read from the font unless given. What is asked for is matched to the closest face (see
/// [`FamilyEntry::pick`]'s rules: CSS's), so a family doesn't need every weight. Two faces at the same weight and
/// style: the first wins.
pub fn register_family_faces(name: &str, inputs: Vec<FaceInput>) -> Result<FontFamily, String> {
    if inputs.is_empty() {
        return Err(format!("{name}: a font family needs at least one face"));
    }
    let mut faces = Vec::with_capacity(inputs.len());
    for (i, input) in inputs.into_iter().enumerate() {
        let parsed = ttf_parser::Face::parse(&input.bytes, input.index).map_err(|e| format!("{name}: face {i} isn't a usable font: {e}"))?;
        let weight = input.weight.unwrap_or_else(|| parsed.weight().to_number()).clamp(1, 1000);
        let italic = input.italic.unwrap_or_else(|| parsed.is_italic());
        faces.push(FaceEntry { data: FaceData::Owned(input.bytes), index: input.index, weight, italic });
    }
    add_family(name, faces)
}

/// The name a font's family goes by in a collection: its typographic family if it has one (name ID 16, which is what
/// makes "Inter Black" part of "Inter"), else the plain family name (ID 1).
fn family_name_of(face: &ttf_parser::Face) -> Option<String> {
    let find = |id: u16| face.names().into_iter().find(|n| n.name_id == id && n.is_unicode()).and_then(|n| n.to_string());
    find(16).or_else(|| find(1))
}

/// The families inside a font file and how many faces each has: a collection often holds several (Inter's holds
/// "Inter" and "Inter Display", 18 faces each). A plain font file is a collection of one.
pub fn collection_families(bytes: &[u8]) -> Result<Vec<(String, usize)>, String> {
    let count = ttf_parser::fonts_in_collection(bytes).unwrap_or(1);
    let mut families: Vec<(String, usize)> = Vec::new();
    for index in 0..count {
        let face = ttf_parser::Face::parse(bytes, index).map_err(|e| format!("font {index} isn't usable: {e}"))?;
        let name = family_name_of(&face).unwrap_or_default();
        match families.iter_mut().find(|(n, _)| n.eq_ignore_ascii_case(&name)) {
            Some((_, n)) => *n += 1,
            None => families.push((name, 1)),
        }
    }
    Ok(families)
}

/// Adds a family from a TrueType Collection (`.ttc`), or a plain font, taking all its faces that belong to one
/// family. `source_family` says which (see [`collection_families`]); `None` takes the family of the first font. Every
/// face of the collection is shared in memory, so Thin to Black in regular and italic costs one copy of the file, and
/// each face is only parsed when first drawn.
pub fn register_family_collection(name: &str, bytes: Vec<u8>, source_family: Option<&str>) -> Result<FontFamily, String> {
    let bytes: Arc<[u8]> = bytes.into();
    let count = ttf_parser::fonts_in_collection(&bytes).unwrap_or(1);
    let wanted = match source_family {
        Some(family) => family.to_string(),
        None => {
            let first = ttf_parser::Face::parse(&bytes, 0).map_err(|e| format!("{name}: not a usable font: {e}"))?;
            family_name_of(&first).unwrap_or_default()
        }
    };
    let mut inputs = Vec::new();
    for index in 0..count {
        let Ok(face) = ttf_parser::Face::parse(&bytes, index) else { continue };
        if family_name_of(&face).is_some_and(|n| n.eq_ignore_ascii_case(&wanted)) {
            inputs.push(FaceInput { bytes: Arc::clone(&bytes), index, weight: None, italic: None });
        }
    }
    if inputs.is_empty() {
        let available = collection_families(&bytes).map(|f| f.into_iter().map(|(n, _)| n).collect::<Vec<_>>().join(", ")).unwrap_or_default();
        return Err(format!("{name}: no font family `{wanted}` in the file (it has: {available})"));
    }
    register_family_faces(name, inputs)
}

/// Like [`register_family_collection`], reading the file.
pub fn register_family_collection_file(name: &str, path: &str, source_family: Option<&str>) -> Result<FontFamily, String> {
    let bytes = std::fs::read(path).map_err(|e| format!("{path}: {e}"))?;
    register_family_collection(name, bytes, source_family)
}

fn add_family(name: &str, faces: Vec<FaceEntry>) -> Result<FontFamily, String> {
    if name.trim().is_empty() {
        return Err("a font family needs a name".to_string());
    }
    for (i, face) in faces.iter().enumerate() {
        ttf_parser::Face::parse(face.data.bytes(), face.index).map_err(|e| format!("{name}: face {i} isn't a usable font: {e}"))?;
    }
    let mut library = library().write().unwrap_or_else(|e| e.into_inner());
    if library.iter().any(|entry| entry.name.eq_ignore_ascii_case(name)) {
        return Err(format!("a font family named {name} already exists"));
    }
    let id = u16::try_from(library.len()).map_err(|_| "too many font families".to_string())?;
    library.push(FamilyEntry { name: name.to_string(), faces, fallback: None, pixel_grid: 0 });
    LIBRARY_REVISION.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    Ok(FontFamily(id))
}

/// Like [`register_family`], reading the faces from files.
pub fn register_family_files(name: &str, paths: [Option<&str>; 4]) -> Result<FontFamily, String> {
    let mut faces: [Option<Vec<u8>>; 4] = Default::default();
    for (face, path) in faces.iter_mut().zip(paths) {
        if let Some(path) = path {
            *face = Some(std::fs::read(path).map_err(|e| format!("{path}: {e}"))?);
        }
    }
    register_family(name, faces)
}

/// The family with this name, ignoring case. `Sans` and `Mono` are the built-in ones.
pub fn find_family(name: &str) -> Option<FontFamily> {
    read_library().iter().position(|entry| entry.name.eq_ignore_ascii_case(name)).map(|i| FontFamily(i as u16))
}

/// Says to draw a character from `fallback` when `family` has no glyph for it, such as symbols and emoji that a
/// pixel font lacks. `None` removes it. Fallbacks can chain, a few deep. Returns false if either family is unknown.
pub fn set_fallback(family: FontFamily, fallback: Option<FontFamily>) -> bool {
    let mut library = library().write().unwrap_or_else(|e| e.into_inner());
    let count = library.len();
    if usize::from(family.0) >= count || fallback.is_some_and(|f| usize::from(f.0) >= count) {
        return false;
    }
    library[usize::from(family.0)].fallback = fallback;
    LIBRARY_REVISION.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    true
}

/// Marks a family as a pixel font: one drawn on a grid of `native_size` pixels per line (8 for a typical 8x8 bitmap
/// font, say), which should look like hard-edged pixels at any size instead of like soft smooth text. This is the
/// counterpart of Dear ImGui's font oversampling settings, taken to its end: where ImGui's oversample of 1 stops
/// smoothing glyphs between pixels, this also stops the glyphs themselves being blurred when they are enlarged.
///
/// A glyph is rasterized once at `native_size`, with every pixel fully on or fully off, then enlarged by a whole
/// number of times (`size / native_size` rounded down, and at least 1) by copying pixels. Advances, kerning and line
/// metrics are whole native pixels times that number, so the text stays on the pixel grid. Text sizes that are a
/// multiple of `native_size` fill it exactly; others round down to the multiple below. Pair it with
/// [`crate::canvas::Canvas::snap_scale`] so the scale is a whole number too.
///
/// Pass 0 to go back to smooth rendering. Returns false if the family is unknown.
pub fn set_pixel_grid(family: FontFamily, native_size: u16) -> bool {
    let mut library = library().write().unwrap_or_else(|e| e.into_inner());
    match library.get_mut(usize::from(family.0)) {
        Some(entry) => {
            entry.pixel_grid = native_size;
            LIBRARY_REVISION.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            true
        }
        None => false,
    }
}

/// The pixel grid set with [`set_pixel_grid`], or 0 for a smooth family.
pub fn pixel_grid(family: FontFamily) -> u16 {
    read_library().get(usize::from(family.0)).map_or(0, |entry| entry.pixel_grid)
}

/// The most families a character is looked up through before giving up, which also stops a loop of fallbacks.
const FALLBACK_DEPTH: usize = 4;

/// Vertical metrics for a font at a size, rounded to whole pixels.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LineMetrics {
    /// Distance between baselines, which is the height of a line of text.
    pub height: i32,
    /// Distance from the top of the line to the baseline.
    pub ascent: i32,
}

/// Where a glyph is in the atlas, and how to place it relative to the pen.
#[derive(Clone, Copy, Debug)]
pub struct Glyph {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
    /// Offset of the bitmap's left edge from the pen.
    pub left: i32,
    /// Offset of the bitmap's bottom edge above the baseline.
    pub bottom: i32,
    /// How far the pen moves after this glyph, in fractional pixels.
    pub advance: f32,
    /// The face the glyph came from, which isn't the one asked for if that family borrows it from a fallback.
    pub face: FontKey,
    /// Kerning with the glyph before it is looked up at this size, then multiplied by `kern_scale` and, for a pixel
    /// font, rounded to a whole pixel first. For a smooth font the size is the one drawn and the scale is 1.
    kern_size: f32,
    kern_scale: f32,
    pixelated: bool,
}

/// Where a glyph's bitmap goes on screen: its top-left pixel, for a line whose pen starts at `x` and whose baseline is
/// `baseline`, with the glyph `pen` along the line.
///
/// This is the one place text is snapped to the pixel grid. Every glyph is rasterized for a whole-pixel origin, so
/// each is put at the nearest one, while `pen` itself keeps its fraction so spacing doesn't drift. Because the
/// atlas then holds exactly one bitmap per glyph, and every glyph sits on whole pixels, this is also the contract
/// subpixel (LCD) antialiasing needs: coverage per color channel can be added to the bitmap without changing where
/// anything lands. The software rasterizer and the command frame's glyph quads both use this, so they agree.
pub fn glyph_origin(x: i32, pen: f32, baseline: i32, glyph: &Glyph) -> (i32, i32) {
    glyph_box_origin(x, pen, baseline, glyph.left, glyph.bottom, glyph.height)
}

/// [`glyph_origin`] for any glyph box, given its offset from the pen, its bottom above the baseline and its height.
pub(crate) fn glyph_box_origin(x: i32, pen: f32, baseline: i32, left: i32, bottom: i32, height: u32) -> (i32, i32) {
    let left = (x as f32 + pen).round() as i32 + left;
    let top = baseline - bottom - height as i32;
    (left, top)
}

/// Horizontal subpixels per pixel, which is also how many rows are averaged into each pixel's row, so a glyph is
/// rasterized at this many times its size in each direction.
const SUBPIXELS: i32 = 3;

/// Filter weights across neighboring subpixels, which spreads each subpixel's coverage a little. Without it the
/// colors fringe too hard. Weights add up to 9.
const LCD_FILTER: [i32; 5] = [1, 2, 3, 2, 1];

/// A glyph drawn with subpixel coverage. Its bitmap is in [`Fonts::lcd_atlas`], three bytes per pixel (red, green,
/// blue coverage), and it is placed exactly like a [`Glyph`].
#[derive(Clone, Copy, Debug)]
pub struct LcdGlyph {
    /// The atlas column of the bitmap's first byte, and its row.
    pub x: u32,
    pub y: u32,
    /// The size in pixels, not bytes.
    pub width: u32,
    pub height: u32,
    pub left: i32,
    pub bottom: i32,
}

/// Rasterizes `c` at `px` with three times the resolution, then reduces it to one pixel per 3x1 block of
/// subpixels: each of the three bytes of a pixel is the coverage of one color channel, as the subpixel at that
/// position sees it. Returns the box in whole pixels (left and bottom offsets, size) and the bytes.
fn rasterize_lcd(font: &Font, c: char, px: f32) -> (i32, i32, usize, usize, Vec<u8>) {
    let (m, hi) = font.rasterize(c, px * SUBPIXELS as f32);
    let (w3, h3) = (m.width as i32, m.height as i32);
    // Grow the high-resolution box to whole pixels, so the glyph's pixels line up with the grid. The filter spreads
    // ink up to two subpixels sideways, so the box also gets a pixel of room on each side, or that ink would be lost.
    let left3 = (m.xmin - SUBPIXELS).div_euclid(SUBPIXELS) * SUBPIXELS;
    let right3 = (m.xmin + w3 + 2 * SUBPIXELS - 1).div_euclid(SUBPIXELS) * SUBPIXELS;
    let bottom3 = m.ymin.div_euclid(SUBPIXELS) * SUBPIXELS;
    let top3 = (m.ymin + h3 + SUBPIXELS - 1).div_euclid(SUBPIXELS) * SUBPIXELS;
    let (bw3, bh3) = ((right3 - left3) as usize, (top3 - bottom3) as usize);

    let mut boxed = vec![0u8; bw3 * bh3];
    let (off_x, off_y) = ((m.xmin - left3) as usize, (top3 - (m.ymin + h3)) as usize);
    for row in 0..h3 as usize {
        let start = (row + off_y) * bw3 + off_x;
        boxed[start..start + w3 as usize].copy_from_slice(&hi[row * w3 as usize..(row + 1) * w3 as usize]);
    }

    let (w, h) = (bw3 / 3, bh3 / 3);
    // Average each pixel's three rows, keeping every high-resolution column, so each column is one subpixel.
    let mut subpixels = vec![0u8; bw3 * h];
    for y in 0..h {
        for sx in 0..bw3 {
            let sum: u32 = (0..3).map(|r| u32::from(boxed[(3 * y + r) * bw3 + sx])).sum();
            subpixels[y * bw3 + sx] = ((sum + 1) / 3) as u8;
        }
    }

    let mut out = vec![0u8; w * h * 3];
    for y in 0..h {
        for x in 0..w {
            for ch in 0..3 {
                let centre = (3 * x + ch) as i64;
                let mut sum = 0i32;
                for (k, weight) in LCD_FILTER.iter().enumerate() {
                    let i = centre + k as i64 - 2;
                    if i >= 0 && (i as usize) < bw3 {
                        sum += weight * i32::from(subpixels[y * bw3 + i as usize]);
                    }
                }
                out[(y * w + x) * 3 + ch] = ((sum + 4) / 9).min(255) as u8;
            }
        }
    }
    (left3 / SUBPIXELS, bottom3 / SUBPIXELS, w, h, out)
}

/// Sizes are kept in sixteenths of a pixel, which is fine enough that no one can tell, and lets a fractional size
/// (a font size times a display scale) be a key.
fn quantize(px: f32) -> u32 {
    (px.max(1.0) * 16.0).round() as u32
}

/// A single-channel image that glyphs are packed into, row by row ("shelf" packing).
/// The width is fixed and the height grows, so glyphs already in the atlas never move.
pub struct Atlas {
    pub width: u32,
    pub height: u32,
    /// One coverage byte (0 to 255) per pixel, rows tightly packed.
    pub data: Vec<u8>,
    cursor_x: u32,
    cursor_y: u32,
    row_height: u32,
    /// Goes up whenever pixels are written, so a GPU copy knows when it has to be uploaded again.
    version: u64,
    /// The union of the glyph bitmaps written since the last `take_dirty`, for hosts that upload only what changed.
    dirty_x: u32,
    dirty_y: u32,
    dirty_width: u32,
    dirty_height: u32,
    has_dirty: bool,
}

impl Atlas {
    const WIDTH: u32 = 1024;
    const PADDING: u32 = 1; // Keeps neighbors from bleeding into each other if the atlas is ever sampled with filtering.

    fn new() -> Atlas {
        Atlas {
            width: Self::WIDTH,
            height: 256,
            data: vec![0; (Self::WIDTH * 256) as usize],
            cursor_x: 0,
            cursor_y: 0,
            row_height: 0,
            version: 0,
            dirty_x: 0,
            dirty_y: 0,
            dirty_width: 0,
            dirty_height: 0,
            has_dirty: false,
        }
    }

    /// The atlas's content version. It changes when glyph pixels are written or the atlas grows.
    pub fn version(&self) -> u64 {
        self.version
    }

    /// The pixels written since the last `take_dirty`, or `None` when nothing was.
    pub fn take_dirty(&mut self) -> Option<(u32, u32, u32, u32)> {
        if !self.has_dirty {
            return None;
        }
        self.has_dirty = false;
        Some((self.dirty_x, self.dirty_y, self.dirty_width, self.dirty_height))
    }

    /// Copies a `width` x `height` bitmap in and returns its top-left corner.
    fn insert(&mut self, width: u32, height: u32, bitmap: &[u8]) -> (u32, u32) {
        assert!(width + Self::PADDING <= self.width, "glyph wider than the atlas");

        if self.cursor_x + width + Self::PADDING > self.width {
            // Start a new row.
            self.cursor_y += self.row_height + Self::PADDING;
            self.cursor_x = 0;
            self.row_height = 0;
        }
        while self.cursor_y + height + Self::PADDING > self.height {
            self.height *= 2;
            self.data.resize((self.width * self.height) as usize, 0);
        }

        let (x, y) = (self.cursor_x, self.cursor_y);
        for row in 0..height {
            let src = (row * width) as usize;
            let dst = ((y + row) * self.width + x) as usize;
            self.data[dst..dst + width as usize].copy_from_slice(&bitmap[src..src + width as usize]);
        }
        self.version += 1;
        if width > 0 && height > 0 {
            let (x1, y1) = (x + width, y + height);
            if self.has_dirty {
                let (dx1, dy1) = (self.dirty_x + self.dirty_width, self.dirty_y + self.dirty_height);
                let (nx, ny) = (self.dirty_x.min(x), self.dirty_y.min(y));
                self.dirty_x = nx;
                self.dirty_y = ny;
                self.dirty_width = dx1.max(x1) - nx;
                self.dirty_height = dy1.max(y1) - ny;
            } else {
                self.has_dirty = true;
                self.dirty_x = x;
                self.dirty_y = y;
                self.dirty_width = width;
                self.dirty_height = height;
            }
        }
        self.cursor_x += width + Self::PADDING;
        self.row_height = self.row_height.max(height);
        (x, y)
    }
}

/// What identifies a measurement: the element, the width it was given, the sizes imposed on it from outside (`-1` for
/// none), and the font properties it inherited that decide how big text is.
pub(crate) type MeasureKey = (u32, i32, i32, i32, FontKey, u16);

/// A fast hasher for the small integer keys of the measurement cache. (The default one is built to resist attackers, which
/// these keys never face, and costs more than the measuring it saves for a small element.)
#[derive(Default)]
pub(crate) struct QuickHasher(u64);

impl QuickHasher {
    fn add(&mut self, word: u64) {
        self.0 = (self.0.rotate_left(5) ^ word).wrapping_mul(0x517c_c1b7_2722_0a95);
    }
}

impl std::hash::Hasher for QuickHasher {
    fn write(&mut self, bytes: &[u8]) {
        for &b in bytes {
            self.add(u64::from(b));
        }
    }
    fn write_u8(&mut self, i: u8) {
        self.add(u64::from(i));
    }
    fn write_u16(&mut self, i: u16) {
        self.add(u64::from(i));
    }
    fn write_u32(&mut self, i: u32) {
        self.add(u64::from(i));
    }
    fn write_i32(&mut self, i: i32) {
        self.add(i as u32 as u64);
    }
    fn write_u64(&mut self, i: u64) {
        self.add(i);
    }
    fn write_usize(&mut self, i: usize) {
        self.add(i as u64);
    }
    fn finish(&self) -> u64 {
        self.0
    }
}

pub struct Fonts {
    /// Sizes worked out during the current layout pass. Measuring an element measures everything inside it, and layout
    /// measures each element once for every level of nesting above it, so without this a deep tree is measured over and
    /// over. `begin_pass` empties it, because a changed tree has different sizes. `None` turns it off.
    measured: Option<HashMap<MeasureKey, (i32, i32), std::hash::BuildHasherDefault<QuickHasher>>>,
    /// Parsed on first use, since most programs only ever draw a few faces. Keyed by family and which of its four
    /// faces, after the choice of face has been made, so two requests that end up at the same file share one.
    faces: HashMap<(u16, usize), Font>,
    pub atlas: Atlas,
    glyphs: HashMap<(FontKey, char, u32), Glyph>,
    lines: HashMap<(FontKey, u32), LineMetrics>,
    /// Whether text drawn by the software rasterizer uses subpixel (LCD) coverage. Off by default: it only looks
    /// right on a panel whose pixels are red, green and blue stripes, and only over an opaque background.
    pub subpixel: bool,
    /// Per-channel coverage for subpixel text: three bytes per pixel, rows tightly packed. Its width is in bytes,
    /// so a glyph `w` pixels wide takes `3 * w` columns.
    pub lcd_atlas: Atlas,
    lcd_glyphs: HashMap<(FontKey, char, u32), Option<LcdGlyph>>,
}

impl Fonts {
    pub fn new() -> Fonts {
        Fonts {
            measured: Some(HashMap::default()),
            faces: HashMap::new(),
            atlas: Atlas::new(),
            glyphs: HashMap::new(),
            lines: HashMap::new(),
            subpixel: false,
            lcd_atlas: Atlas::new(),
            lcd_glyphs: HashMap::new(),
        }
    }

    /// Starts a new layout pass: sizes measured for an earlier tree are forgotten.
    pub fn begin_pass(&mut self) {
        if let Some(measured) = &mut self.measured {
            measured.clear();
        }
    }

    /// Turns the per-pass measurement cache on or off. It changes nothing but speed; turning it off is for checking that.
    pub fn set_measure_cache(&mut self, on: bool) {
        self.measured = on.then(HashMap::default);
    }

    pub(crate) fn measured(&self, key: &MeasureKey) -> Option<(i32, i32)> {
        self.measured.as_ref()?.get(key).copied()
    }

    pub(crate) fn remember(&mut self, key: MeasureKey, size: (i32, i32)) {
        if let Some(measured) = &mut self.measured {
            measured.insert(key, size);
        }
    }

    /// Makes sure the face for `key` is parsed, and says where it is. A family id nothing was registered for is the
    /// built-in sans family.
    fn load(&mut self, key: FontKey) -> (u16, usize) {
        let library = read_library();
        let id = if usize::from(key.family.0) < library.len() { key.family.0 } else { 0 };
        let entry = &library[usize::from(id)];
        let face = entry.pick(key.weight, key.italic);
        let slot = (id, face);
        if !self.faces.contains_key(&slot) {
            let entry_face = &entry.faces[face];
            let settings = FontSettings { collection_index: entry_face.index, ..FontSettings::default() };
            let font = match Font::from_bytes(entry_face.data.bytes(), settings) {
                Ok(font) => font,
                Err(_) => {
                    // Passed the quick check at registration but can't be read, so draw with the built-in face
                    // rather than fail. (Built-in fonts are known good.)
                    let built_in = read_library()[0].faces[0].data.bytes().to_vec();
                    Font::from_bytes(built_in, FontSettings::default()).expect("the built-in font is valid")
                }
            };
            self.faces.insert(slot, font);
        }
        slot
    }

    fn font(&self, slot: (u16, usize)) -> &Font {
        &self.faces[&slot]
    }

    /// Vertical metrics for a font size in pixels. They come from the family itself, whatever its glyphs are
    /// borrowed from, so a line is the same height whichever characters are on it.
    pub fn line_metrics(&mut self, key: FontKey, size: u16) -> LineMetrics {
        self.line_metrics_px(key, f32::from(size.max(1)))
    }

    /// [`Fonts::line_metrics`] for a size that isn't a whole number of pixels, which is what a size drawn at a display
    /// scale is. A pixel font's are its native ones times the whole-number enlargement.
    pub fn line_metrics_px(&mut self, key: FontKey, px: f32) -> LineMetrics {
        let q = quantize(px);
        if let Some(&metrics) = self.lines.get(&(key, q)) {
            return metrics;
        }
        let slot = self.load(key);
        let (render_px, mul) = self.render_size(key.family, q as f32 / 16.0);
        let line = self.font(slot).horizontal_line_metrics(render_px).expect("font has horizontal metrics");
        let metrics = LineMetrics {
            height: (line.new_line_size.round().max(1.0) * mul) as i32,
            ascent: (line.ascent.round() * mul) as i32,
        };
        self.lines.insert((key, q), metrics);
        metrics
    }

    /// The size to rasterize a family at and how much to enlarge the result by: the size itself and 1 for a smooth
    /// family, its grid and a whole number for a pixel one.
    fn render_size(&self, family: FontFamily, px: f32) -> (f32, f32) {
        match pixel_grid(family) {
            0 => (px, 1.0),
            grid => (f32::from(grid), (px / f32::from(grid) + 1e-3).floor().max(1.0)),
        }
    }

    /// The face to take the glyph for `c` from: `key`'s own, or the first of its family's fallbacks that has one.
    /// If none does, `key` itself, which then draws its "missing glyph" shape.
    fn face_for(&mut self, key: FontKey, c: char) -> FontKey {
        let mut current = key;
        for _ in 0..FALLBACK_DEPTH {
            let slot = self.load(current);
            if self.font(slot).lookup_glyph_index(c) != 0 {
                return current;
            }
            let fallback = read_library().get(usize::from(current.family.0)).and_then(|entry| entry.fallback);
            match fallback {
                Some(family) => current = FontKey { family, ..key },
                None => break,
            }
        }
        key
    }

    /// The atlas entry for a character, rasterizing it first if needed.
    pub fn glyph(&mut self, key: FontKey, c: char, size: u16) -> Glyph {
        self.glyph_px(key, c, f32::from(size.max(1)))
    }

    /// [`Fonts::glyph`] for a size that isn't a whole number of pixels, such as a font size drawn at a display scale.
    pub fn glyph_px(&mut self, key: FontKey, c: char, px: f32) -> Glyph {
        let q = quantize(px);
        if let Some(&glyph) = self.glyphs.get(&(key, c, q)) {
            return glyph;
        }

        let face = self.face_for(key, c);
        let slot = self.load(face);
        let px = q as f32 / 16.0;
        let (render_px, mul) = self.render_size(face.family, px);
        let pixelated = pixel_grid(face.family) != 0;
        let (metrics, mut bitmap) = self.font(slot).rasterize(c, render_px);
        let (mut width, mut height) = (metrics.width, metrics.height);
        let (mut left, mut bottom, mut advance) = (metrics.xmin, metrics.ymin, metrics.advance_width);
        if pixelated {
            // Hard edges first, then enlarged by copying, so every drawn pixel is a whole block of the grid.
            let k = mul as usize;
            for coverage in &mut bitmap {
                *coverage = if *coverage >= 128 { 255 } else { 0 };
            }
            if k > 1 {
                let mut big = vec![0u8; width * k * height * k];
                for row in 0..height * k {
                    for col in 0..width * k {
                        big[row * width * k + col] = bitmap[(row / k) * width + col / k];
                    }
                }
                bitmap = big;
                (width, height) = (width * k, height * k);
            }
            (left, bottom, advance) = (left * k as i32, bottom * k as i32, advance.round() * mul);
        }
        let (x, y) = self.atlas.insert(width as u32, height as u32, &bitmap);
        let glyph = Glyph {
            x,
            y,
            width: width as u32,
            height: height as u32,
            left,
            bottom,
            advance,
            face,
            kern_size: render_px,
            kern_scale: mul,
            pixelated,
        };
        self.glyphs.insert((key, c, q), glyph);
        glyph
    }

    /// The subpixel (LCD) bitmap for a character at `px`, rasterized and cached like [`Fonts::glyph_px`]. Returns
    /// `None` for a pixel font, whose hard-edged glyphs have no subpixel detail to show, so it is drawn the usual way.
    pub fn lcd_glyph_px(&mut self, key: FontKey, c: char, px: f32) -> Option<LcdGlyph> {
        let q = quantize(px);
        if let Some(&cached) = self.lcd_glyphs.get(&(key, c, q)) {
            return cached;
        }

        let face = self.face_for(key, c);
        let glyph = if pixel_grid(face.family) != 0 {
            None
        } else {
            let slot = self.load(face);
            let (left, bottom, width, height, bytes) = rasterize_lcd(self.font(slot), c, q as f32 / 16.0);
            let (x, y) = if width * height == 0 {
                (0, 0)
            } else {
                self.lcd_atlas.insert((width * 3) as u32, height as u32, &bytes)
            };
            Some(LcdGlyph { x, y, width: width as u32, height: height as u32, left, bottom })
        };
        self.lcd_glyphs.insert((key, c, q), glyph);
        glyph
    }

    /// How far to move the pen for kerning between `prev` (from `prev_face`) and `next`, a glyph from the same face.
    fn kern(&mut self, prev: char, next: char, glyph: &Glyph) -> f32 {
        let slot = self.load(glyph.face);
        let kern = self.font(slot).horizontal_kern(prev, next, glyph.kern_size).unwrap_or(0.0);
        if glyph.pixelated { kern.round() * glyph.kern_scale } else { kern }
    }

    /// Positions each drawable character of a line, as the distance of its pen from the start of the line,
    /// and returns that with the line's total width. Spaces advance the pen but aren't returned.
    /// Control characters are skipped.
    ///
    /// Kerning is applied between adjacent non-space characters when the font has a kern table.
    /// It is never applied across a space, so the width of `a b` is exactly width(`a`) + width(` `) + width(`b`),
    /// which is what lets word wrapping add word widths up.
    pub fn place(&mut self, key: FontKey, size: u16, text: &str) -> (Vec<(char, f32)>, f32) {
        self.place_px(key, f32::from(size.max(1)), text)
    }

    /// [`Fonts::place`] for a size that isn't a whole number of pixels.
    pub fn place_px(&mut self, key: FontKey, px: f32, text: &str) -> (Vec<(char, f32)>, f32) {
        let mut placed = Vec::with_capacity(text.len());
        let mut pen = 0.0;
        let mut prev: Option<(char, FontKey)> = None;

        for c in text.chars().filter(|c| !c.is_control()) {
            let glyph = self.glyph_px(key, c, px);
            if c == ' ' {
                pen += glyph.advance;
                prev = None;
                continue;
            }
            // Kerning is a property of one font's glyph pairs, so it only applies between two from the same face.
            if let Some((p, face)) = prev {
                if face == glyph.face {
                    pen += self.kern(p, c, &glyph);
                }
            }
            placed.push((c, pen));
            pen += glyph.advance;
            prev = Some((c, glyph.face));
        }
        (placed, pen)
    }

    /// Where each character of a line starts, as the distance from the start of the line, followed by where the line
    /// ends: one more number than the line has characters. These are the same positions `place` draws the characters at
    /// (a space starts where the pen is when it is reached), which is what turns a caret position into a place on the
    /// line and back. Control characters don't take any room, so they start where the next character does.
    pub fn boundaries(&mut self, key: FontKey, size: u16, text: &str) -> Vec<f32> {
        let px = f32::from(size.max(1));
        let mut starts = Vec::with_capacity(text.len() + 1);
        let mut pen = 0.0;
        let mut prev: Option<(char, FontKey)> = None;

        for c in text.chars() {
            if c.is_control() {
                starts.push(pen);
                continue;
            }
            let glyph = self.glyph_px(key, c, px);
            if c == ' ' {
                starts.push(pen);
                pen += glyph.advance;
                prev = None;
                continue;
            }
            if let Some((p, face)) = prev {
                if face == glyph.face {
                    pen += self.kern(p, c, &glyph);
                }
            }
            starts.push(pen);
            pen += glyph.advance;
            prev = Some((c, glyph.face));
        }
        starts.push(pen);
        starts
    }

    /// The width in pixels of a line of text, as drawn.
    pub fn text_width(&mut self, key: FontKey, size: u16, text: &str) -> f32 {
        self.place(key, size, text).1
    }

    /// [`Fonts::text_width`] for a size that isn't a whole number of pixels.
    pub fn text_width_px(&mut self, key: FontKey, px: f32, text: &str) -> f32 {
        self.place_px(key, px, text).1
    }
}

impl Default for Fonts {
    fn default() -> Fonts {
        Fonts::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SANS: FontKey = FontKey::regular(FontFamily::Sans);
    const MONO: FontKey = FontKey::regular(FontFamily::Mono);

    #[test]
    fn weight_and_style_make_distinct_keys() {
        let key = |weight, style| FontKey::new(FontFamily::Sans, weight, style);
        assert_eq!(key(400, FontStyle::Normal), SANS);
        assert_eq!(key(700, FontStyle::Normal), FontKey::bold(FontFamily::Sans));
        assert_eq!(key(0, FontStyle::Normal).weight, 1, "clamped");
        assert_eq!(key(5000, FontStyle::Normal).weight, 1000);
        assert!(key(400, FontStyle::Italic).italic);
        assert_ne!(key(500, FontStyle::Normal), key(400, FontStyle::Normal), "every weight is its own key");
    }

    /// A family entry with faces at these `(weight, italic)`s, for testing which one a request picks.
    fn entry(faces: &[(u16, bool)]) -> FamilyEntry {
        FamilyEntry {
            name: String::new(),
            faces: faces.iter().map(|&(weight, italic)| FaceEntry { data: FaceData::Static(&[]), index: 0, weight, italic }).collect(),
            fallback: None,
            pixel_grid: 0,
        }
    }

    #[test]
    fn requests_pick_the_closest_face_the_way_css_does() {
        // Index = position in the list, so each answer says which face.
        let e = entry(&[(300, false), (400, false), (500, false), (600, false), (700, false), (900, false)]);
        assert_eq!(e.pick(500, false), 2, "exact");
        assert_eq!(e.pick(900, false), 5, "exact");
        assert_eq!(e.pick(800, false), 5, "over: the next heavier");
        assert_eq!(e.pick(650, false), 4, "over: the next heavier is 700");
        assert_eq!(e.pick(100, false), 0, "under 400: nothing lighter than 300 so the next heavier");
        assert_eq!(e.pick(350, false), 0, "under 400: lighter first");

        // 400 prefers 500 before going lighter, and 500 prefers 400 before going heavier.
        let no_400 = entry(&[(300, false), (500, false), (700, false)]);
        assert_eq!(no_400.pick(400, false), 1);
        let no_500 = entry(&[(300, false), (400, false), (700, false)]);
        assert_eq!(no_500.pick(500, false), 1);
        // And without either, lighter beats heavier for both.
        let neither = entry(&[(300, false), (700, false)]);
        assert_eq!(neither.pick(400, false), 0);
        assert_eq!(neither.pick(500, false), 0);
        assert_eq!(entry(&[(700, false), (900, false)]).pick(400, false), 0, "only heavier ones: the lightest of them");
        // Heavy requests go heavier first, then lighter.
        assert_eq!(entry(&[(300, false), (400, false)]).pick(800, false), 1);
    }

    #[test]
    fn style_is_chosen_before_weight() {
        let e = entry(&[(400, false), (400, true), (700, false), (700, true)]);
        assert_eq!(e.pick(700, true), 3);
        assert_eq!(e.pick(600, true), 3, "italic pool first, then weight");
        assert_eq!(e.pick(400, false), 0);
        // No italic faces at all: upright is used, never made up.
        let upright = entry(&[(400, false), (700, false)]);
        assert_eq!(upright.pick(700, true), 1);
        // No upright ones: an upright request takes what there is.
        assert_eq!(entry(&[(400, true)]).pick(400, false), 0);
        // Only italic at some weights: italic at the weight it has, even if upright has a closer weight.
        let mixed = entry(&[(400, false), (500, false), (400, true)]);
        assert_eq!(mixed.pick(500, true), 2);
    }

    #[test]
    fn four_face_families_pick_regular_up_to_500_and_bold_above() {
        let four = entry(&[(400, false), (400, true), (700, false), (700, true)]);
        for (weight, italic, expected) in [(100, false, 0), (400, false, 0), (500, false, 0), (501, false, 2), (600, false, 2), (700, false, 2), (900, false, 2), (400, true, 1), (500, true, 1), (600, true, 3), (900, true, 3)] {
            assert_eq!(four.pick(weight, italic), expected, "{weight} {italic}");
        }
    }

    /// Builds a TrueType Collection out of plain font files, so collections can be tested without a big one on disk.
    /// A collection is a small header of offsets to ordinary fonts whose table records point at absolute file offsets,
    /// so each font is copied in with those offsets moved to where it ended up.
    fn make_ttc(fonts: &[&[u8]]) -> Vec<u8> {
        let header = 12 + 4 * fonts.len();
        let mut out = vec![0u8; header];
        out[..4].copy_from_slice(b"ttcf");
        out[4..8].copy_from_slice(&0x0001_0000u32.to_be_bytes());
        out[8..12].copy_from_slice(&(fonts.len() as u32).to_be_bytes());
        for (i, font) in fonts.iter().enumerate() {
            while out.len() % 4 != 0 {
                out.push(0);
            }
            let base = out.len() as u32;
            out[12 + 4 * i..16 + 4 * i].copy_from_slice(&base.to_be_bytes());
            let mut copy = font.to_vec();
            let tables = u16::from_be_bytes([copy[4], copy[5]]) as usize;
            for t in 0..tables {
                let at = 12 + 16 * t + 8; // The record's offset field.
                let offset = u32::from_be_bytes(copy[at..at + 4].try_into().unwrap()) + base;
                copy[at..at + 4].copy_from_slice(&offset.to_be_bytes());
            }
            out.extend_from_slice(&copy);
        }
        out
    }

    const LATO_BOLD: &[u8] = include_bytes!("../assets/Lato-Bold.ttf");
    const LATO_ITALIC: &[u8] = include_bytes!("../assets/Lato-Italic.ttf");

    #[test]
    fn a_collection_becomes_one_family_with_weights_read_from_the_fonts() {
        let ttc = make_ttc(&[LATO, LATO_BOLD, LATO_ITALIC, JETBRAINS]);
        assert_eq!(ttf_parser::fonts_in_collection(&ttc), Some(4), "a real collection");
        let families = collection_families(&ttc).unwrap();
        assert_eq!(families.iter().map(|(n, c)| (n.as_str(), *c)).collect::<Vec<_>>(), vec![("Lato", 3), ("JetBrains Mono", 1)]);

        let lato = register_family_collection("Test Collection Lato", ttc.clone(), None).unwrap();
        let (regular, bold, italic) = (FontKey::regular(lato), FontKey::bold(lato), FontKey::new(lato, 400, FontStyle::Italic));
        let mut fonts = Fonts::new();
        // Each face is the right font from the collection, not just the first: they measure like the standalone files.
        let alone = family("Test Lato Alone", [Some(LATO), Some(LATO_ITALIC), Some(LATO_BOLD), None]);
        let alone_bold = FontKey::bold(alone);
        for text in ["Hamburgefonstiv", "Quick brown fox"] {
            assert_eq!(fonts.text_width(regular, 20, text), fonts.text_width(FontKey::regular(alone), 20, text));
            assert_eq!(fonts.text_width(bold, 20, text), fonts.text_width(alone_bold, 20, text));
            assert_eq!(fonts.text_width(italic, 20, text), fonts.text_width(FontKey::new(alone, 400, FontStyle::Italic), 20, text));
        }
        assert!(fonts.text_width(bold, 20, "Hamburgefonstiv") > fonts.text_width(regular, 20, "Hamburgefonstiv"));
        // 600 has no face of its own, so goes to the next heavier one.
        assert_eq!(fonts.text_width(FontKey::new(lato, 600, FontStyle::Normal), 20, "Hamburg"), fonts.text_width(bold, 20, "Hamburg"));
    }

    #[test]
    fn a_collection_can_be_asked_for_one_of_its_families() {
        let ttc = make_ttc(&[LATO, JETBRAINS, LATO_BOLD]);
        let mono = register_family_collection("Test Collection Mono", ttc.clone(), Some("jetbrains mono")).unwrap();
        let mut fonts = Fonts::new();
        assert_eq!(fonts.text_width(FontKey::regular(mono), 16, "iiMM"), fonts.text_width(MONO, 16, "iiMM"), "ignoring case, and the font at index 1");
        let error = register_family_collection("Test Collection Missing", ttc, Some("Nope")).err().unwrap();
        assert!(error.contains("Nope") && error.contains("Lato"), "says what it has: {error}");
        assert!(register_family_collection("Test Collection Junk", b"not a font".to_vec(), None).is_err());
    }

    #[test]
    fn explicit_weights_override_the_fonts_and_every_face_is_reachable() {
        // Thin to Black from two files, by saying where each goes.
        let face = |bytes: &'static [u8], weight| FaceInput { bytes: Arc::from(bytes), index: 0, weight: Some(weight), italic: Some(false) };
        let faces = register_family_faces("Test Weights", vec![face(LATO, 300), face(LATO_BOLD, 800)]).unwrap();
        let mut fonts = Fonts::new();
        let width = |fonts: &mut Fonts, weight| fonts.text_width(FontKey::new(faces, weight, FontStyle::Normal), 20, "Hamburgefonstiv");
        assert_eq!(width(&mut fonts, 300), width(&mut fonts, 100), "lighter than anything: the lightest");
        assert_eq!(width(&mut fonts, 400), width(&mut fonts, 300), "400 goes to the nearest lighter, 300");
        assert_eq!(width(&mut fonts, 700), width(&mut fonts, 800));
        assert!(width(&mut fonts, 800) > width(&mut fonts, 300));
        assert!(register_family_faces("Test No Faces", vec![]).is_err());
    }

    /// Not a test of the repository: checks a real collection. Run with the path in `PINCEL_TTC`:
    /// `PINCEL_TTC=C:/Users/me/Downloads/Inter.ttc cargo test real_collection -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn real_collection_has_every_weight() {
        let path = std::env::var("PINCEL_TTC").expect("set PINCEL_TTC to a .ttc file");
        let bytes = std::fs::read(&path).unwrap();
        println!("{:?}", collection_families(&bytes).unwrap());
        let inter = register_family_collection("Real Collection", bytes, None).unwrap();
        let mut fonts = Fonts::new();
        let mut widths = Vec::new();
        for weight in [100, 200, 300, 400, 500, 600, 700, 800, 900] {
            let w = fonts.text_width(FontKey::new(inter, weight, FontStyle::Normal), 24, "Hamburgefonstiv");
            println!("{weight}: {w:.2}");
            widths.push(w);
        }
        assert!(widths.windows(2).all(|p| p[1] > p[0]), "heavier is wider in Inter, and every weight is its own face: {widths:?}");
        let italic = fonts.text_width(FontKey::new(inter, 500, FontStyle::Italic), 24, "Hamburgefonstiv");
        println!("500 italic: {italic:.2}");
    }

    #[test]
    fn bold_text_is_wider_and_italic_glyphs_differ() {
        let mut fonts = Fonts::new();
        let bold = FontKey::new(FontFamily::Sans, 700, FontStyle::Normal);
        let italic = FontKey::new(FontFamily::Sans, 400, FontStyle::Italic);
        assert!(fonts.text_width(bold, 20, "Bold text here") > fonts.text_width(SANS, 20, "Bold text here"));

        let (a, b) = (fonts.glyph(SANS, 'f', 40), fonts.glyph(italic, 'f', 40));
        let ink = |fonts: &Fonts, g: Glyph| -> Vec<u8> {
            (0..g.height).flat_map(|row| (0..g.width).map(move |col| (col, row))).map(|(c, r)| fonts.atlas.data[((g.y + r) * fonts.atlas.width + g.x + c) as usize]).collect()
        };
        assert_ne!(ink(&fonts, a), ink(&fonts, b), "the italic face draws different shapes");
    }

    const JETBRAINS: &[u8] = include_bytes!("../assets/JetBrainsMono-Regular.ttf");
    const JETBRAINS_BOLD: &[u8] = include_bytes!("../assets/JetBrainsMono-Bold.ttf");
    const LATO: &[u8] = include_bytes!("../assets/Lato-Regular.ttf");

    /// Registers a family under a name no other test uses, since families are shared by the whole process.
    fn family(name: &str, faces: [Option<&[u8]>; 4]) -> FontFamily {
        register_family(name, faces.map(|f| f.map(<[u8]>::to_vec))).expect("a valid family")
    }

    /// Not a test: prints how long registering a real system font takes.
    /// Run with `cargo test bench_register -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn bench_register_a_system_font() {
        let paths = ["C:/Windows/Fonts/segoeui.ttf", "C:/Windows/Fonts/segoeuii.ttf", "C:/Windows/Fonts/segoeuib.ttf", "C:/Windows/Fonts/segoeuiz.ttf"];
        let start = std::time::Instant::now();
        let id = register_family_files("Bench Segoe", paths.map(Some)).expect("Segoe UI is installed");
        println!("register (4 faces): {:?}", start.elapsed());
        let start = std::time::Instant::now();
        let mut fonts = Fonts::new();
        fonts.text_width(FontKey::regular(id), 16, "Hello");
        println!("first use (parse 1 face): {:?}", start.elapsed());
        let start = std::time::Instant::now();
        let mut fonts = Fonts::new();
        fonts.text_width(SANS, 16, "Hello");
        println!("first use of built-in Lato: {:?}", start.elapsed());
    }

    #[test]
    fn built_in_families_are_found_by_name() {
        assert_eq!(find_family("Sans"), Some(FontFamily::Sans));
        assert_eq!(find_family("mono"), Some(FontFamily::Mono), "ignoring case");
        assert_eq!(find_family("no such family"), None);
    }

    #[test]
    fn a_registered_family_has_its_own_id_and_its_own_look() {
        let custom = family("Test Custom Look", [Some(JETBRAINS), None, None, None]);
        assert!(custom.0 > FontFamily::Mono.0, "after the built-in ones");
        assert_eq!(find_family("TEST CUSTOM LOOK"), Some(custom));

        let mut fonts = Fonts::new();
        let mine = FontKey::regular(custom);
        // It is JetBrains Mono underneath, so it matches the built-in mono family and not the sans one.
        assert_eq!(fonts.text_width(mine, 16, "iiMM"), fonts.text_width(MONO, 16, "iiMM"));
        assert_ne!(fonts.text_width(mine, 16, "iiMM"), fonts.text_width(SANS, 16, "iiMM"));
    }

    #[test]
    fn a_style_a_family_has_no_face_for_uses_the_closest_it_has() {
        let regular_only = family("Test Regular Only", [Some(JETBRAINS), None, None, None]);
        let with_bold = family("Test With Bold", [Some(JETBRAINS), None, Some(JETBRAINS_BOLD), None]);
        let mut fonts = Fonts::new();

        let bold = |family| FontKey::bold(family);
        let regular = |family| FontKey::regular(family);
        assert_eq!(fonts.glyph(bold(regular_only), 'M', 16).face, bold(regular_only), "asked for, so named, but");
        let width = |fonts: &mut Fonts, key| fonts.glyph(key, 'M', 24).height * 1000 + fonts.glyph(key, 'M', 24).width;
        assert_eq!(width(&mut fonts, bold(regular_only)), width(&mut fonts, regular(regular_only)), "drawn with the regular face");
        assert_ne!(width(&mut fonts, bold(with_bold)), width(&mut fonts, regular(with_bold)), "while this one has a real bold");
        let italic_bold = FontKey { family: with_bold, weight: 700, italic: true };
        assert_eq!(width(&mut fonts, italic_bold), width(&mut fonts, bold(with_bold)), "bold italic falls back to bold");
    }

    #[test]
    fn registering_bad_families_is_refused_and_leaves_the_library_alone() {
        assert!(register_family("Test Empty", [None, None, None, None]).is_err(), "no regular face");
        assert!(register_family("Test Garbage", [Some(b"not a font".to_vec()), None, None, None]).is_err());
        assert!(register_family("  ", [Some(JETBRAINS.to_vec()), None, None, None]).is_err(), "no name");
        assert_eq!(find_family("Test Garbage"), None);

        family("Test Duplicate", [Some(JETBRAINS), None, None, None]);
        assert!(register_family("test duplicate", [Some(JETBRAINS.to_vec()), None, None, None]).is_err(), "names are unique, ignoring case");
        assert!(register_family("Sans", [Some(JETBRAINS.to_vec()), None, None, None]).is_err(), "and the built-in names are taken");
    }

    #[test]
    fn an_unknown_family_id_draws_as_sans() {
        let mut fonts = Fonts::new();
        let nowhere = FontKey::regular(FontFamily(60_000));
        assert_eq!(fonts.text_width(nowhere, 16, "Hello"), fonts.text_width(SANS, 16, "Hello"));
    }

    #[test]
    fn files_can_be_registered_by_path() {
        let path = format!("{}/assets/JetBrainsMono-Regular.ttf", env!("CARGO_MANIFEST_DIR"));
        let from_file = register_family_files("Test From File", [Some(&path), None, None, None]).unwrap();
        let mut fonts = Fonts::new();
        assert_eq!(fonts.text_width(FontKey::regular(from_file), 16, "abc"), fonts.text_width(MONO, 16, "abc"));
        assert!(register_family_files("Test Missing File", [Some("definitely/not/here.ttf"), None, None, None]).is_err());
    }

    #[test]
    fn a_missing_glyph_comes_from_the_fallback_family() {
        // A character the primary face lacks and the fallback has, found rather than assumed.
        let lato = Font::from_bytes(LATO, FontSettings::default()).unwrap();
        let jetbrains = Font::from_bytes(JETBRAINS, FontSettings::default()).unwrap();
        let symbol = ['█', '▀', '─', '│', '→', '✓', '≈', '∑']
            .into_iter()
            .find(|&c| lato.lookup_glyph_index(c) == 0 && jetbrains.lookup_glyph_index(c) != 0)
            .expect("some symbol that JetBrains Mono has and Lato doesn't");

        let primary = family("Test Fallback Primary", [Some(LATO), None, None, None]);
        let mut fonts = Fonts::new();
        let without = fonts.glyph(FontKey::regular(primary), symbol, 20);
        assert_eq!(without.face, FontKey::regular(primary), "no fallback yet: its own missing-glyph shape");

        let borrowing = family("Test Fallback Borrowing", [Some(LATO), None, None, None]);
        assert!(set_fallback(borrowing, Some(FontFamily::Mono)));
        let with = fonts.glyph(FontKey::regular(borrowing), symbol, 20);
        assert_eq!(with.face, FontKey::regular(FontFamily::Mono), "taken from the mono family");
        assert_eq!(with.advance, fonts.glyph(MONO, symbol, 20).advance, "and as wide as it is there");

        // Characters the primary has are still its own, and fallbacks only matter for missing ones.
        assert_eq!(fonts.glyph(FontKey::regular(borrowing), 'A', 20).face, FontKey::regular(borrowing));
        // A line mixing both still measures and places every character.
        let text = format!("A{symbol}B");
        assert_eq!(fonts.place(FontKey::regular(borrowing), 20, &text).0.len(), 3);
    }

    #[test]
    fn a_loop_of_fallbacks_ends() {
        let a = family("Test Loop A", [Some(LATO), None, None, None]);
        let b = family("Test Loop B", [Some(LATO), None, None, None]);
        assert!(set_fallback(a, Some(b)) && set_fallback(b, Some(a)));
        let mut fonts = Fonts::new();
        // Neither has it, and it must give up instead of going round forever.
        let glyph = fonts.glyph(FontKey::regular(a), '\u{10FFFD}', 16);
        assert_eq!(glyph.face, FontKey::regular(a));
        assert!(!set_fallback(a, Some(FontFamily(60_000))), "an unknown family can't be a fallback");
    }

    #[test]
    fn fractional_sizes_are_their_own_glyphs_and_whole_ones_match_the_integer_api() {
        let mut fonts = Fonts::new();
        let whole = fonts.glyph(SANS, 'M', 20);
        let same = fonts.glyph_px(SANS, 'M', 20.0);
        assert_eq!((whole.x, whole.y, whole.width), (same.x, same.y, same.width), "one glyph, not two");
        let between = fonts.glyph_px(SANS, 'M', 22.5);
        assert!(between.width > whole.width && between.advance > whole.advance);
        assert!((fonts.text_width_px(SANS, 22.5, "Mmm") / fonts.text_width(SANS, 20, "Mmm") - 1.125).abs() < 0.02, "linear in the size");
        let metrics = fonts.line_metrics_px(SANS, 22.5);
        assert!(metrics.height > fonts.line_metrics(SANS, 20).height);
    }

    #[test]
    fn glyphs_snap_to_whole_pixels_and_the_pen_keeps_its_fraction() {
        let mut fonts = Fonts::new();
        let glyph = fonts.glyph(SANS, 'x', 20);
        let at = |pen: f32| glyph_origin(10, pen, 30, &glyph);
        assert_eq!(at(0.0).0, 10 + glyph.left);
        assert_eq!(at(0.4).0, 10 + glyph.left, "rounds down");
        assert_eq!(at(0.6).0, 11 + glyph.left, "rounds up");
        assert_eq!(at(0.0).1, 30 - glyph.bottom - glyph.height as i32);
        // So spacing doesn't drift: each glyph is placed from the true pen, not from the one before it.
        let (placed, width) = fonts.place(SANS, 20, "xxxxxxxxxx");
        let origins: Vec<i32> = placed.iter().map(|&(_, pen)| glyph_origin(0, pen, 0, &glyph).0).collect();
        let last = origins.last().unwrap() - origins[0];
        assert!((last as f32 - placed.last().unwrap().1).abs() <= 1.0, "{last} vs {width}");
    }

    #[test]
    fn a_pixel_font_has_hard_edges_and_scales_by_whole_numbers() {
        let pixel = family("Test Pixel Font", [Some(JETBRAINS), None, None, None]);
        assert!(!set_pixel_grid(FontFamily(60_000), 8), "an unknown family");
        assert_eq!(pixel_grid(pixel), 0);
        assert!(set_pixel_grid(pixel, 8));
        assert_eq!(pixel_grid(pixel), 8);

        let mut fonts = Fonts::new();
        let key = FontKey::regular(pixel);
        let (small, double, triple) = (fonts.glyph(key, 'M', 8), fonts.glyph(key, 'M', 16), fonts.glyph(key, 'M', 24));
        for glyph in [small, double, triple] {
            for row in 0..glyph.height {
                for col in 0..glyph.width {
                    let coverage = fonts.atlas.data[((glyph.y + row) * fonts.atlas.width + glyph.x + col) as usize];
                    assert!(coverage == 0 || coverage == 255, "no antialiasing: {coverage}");
                }
            }
        }
        assert_eq!((double.width, double.height), (small.width * 2, small.height * 2));
        assert_eq!((triple.width, triple.height), (small.width * 3, small.height * 3));
        assert_eq!((double.left, double.bottom), (small.left * 2, small.bottom * 2));
        assert_eq!(small.advance, small.advance.round(), "whole native pixels");
        assert_eq!(triple.advance, small.advance * 3.0);

        // Sizes between multiples round down, so 20 draws like 16, and nothing smaller than the grid goes below 1x.
        assert_eq!(fonts.glyph(key, 'M', 20).width, double.width);
        assert_eq!(fonts.glyph(key, 'M', 4).width, small.width);
        // Enlarged by a scale the same way: 8 at 3x is 24.
        assert_eq!(fonts.glyph_px(key, 'M', 8.0 * 3.0).width, triple.width);
        // Lines are whole native lines times the enlargement.
        let line = fonts.line_metrics(key, 8);
        assert_eq!(fonts.line_metrics(key, 24).height, line.height * 3);
        // And a smooth family is untouched by any of it.
        let smooth = fonts.glyph(SANS, 'M', 16);
        let soft = (0..smooth.height).flat_map(|row| (0..smooth.width).map(move |col| (col, row)))
            .any(|(col, row)| !matches!(fonts.atlas.data[((smooth.y + row) * fonts.atlas.width + smooth.x + col) as usize], 0 | 255));
        assert!(soft, "a smooth family is antialiased");
    }

    #[test]
    fn pixel_font_text_stays_on_the_grid() {
        let pixel = family("Test Pixel Grid Text", [Some(JETBRAINS), None, None, None]);
        set_pixel_grid(pixel, 8);
        let mut fonts = Fonts::new();
        let key = FontKey::regular(pixel);
        let (placed, width) = fonts.place(key, 16, "Pixels, pixels");
        assert_eq!(width, width.round());
        assert!(placed.iter().all(|&(_, pen)| pen == pen.round() && pen % 2.0 == 0.0), "whole pixels, in steps of the 2x block");
    }

    #[test]
    fn metrics_scale_with_size() {
        let mut fonts = Fonts::new();
        let small = fonts.line_metrics(SANS, 12);
        let big = fonts.line_metrics(SANS, 24);
        assert!(small.height > 0 && small.ascent > 0);
        assert!(big.height > small.height && big.ascent > small.ascent);
    }

    #[test]
    fn sans_is_proportional_and_mono_is_not() {
        let mut fonts = Fonts::new();
        assert!(fonts.text_width(SANS, 16, "iiii") < fonts.text_width(SANS, 16, "MMMM"));
        assert_eq!(fonts.text_width(MONO, 16, "iiii"), fonts.text_width(MONO, 16, "MMMM"));
    }

    #[test]
    fn width_is_additive_across_spaces() {
        let mut fonts = Fonts::new();
        let whole = fonts.text_width(SANS, 18, "AV To");
        let parts = fonts.text_width(SANS, 18, "AV") + fonts.text_width(SANS, 18, " ") + fonts.text_width(SANS, 18, "To");
        assert!((whole - parts).abs() < 1e-3, "{whole} vs {parts}");
    }

    #[test]
    fn place_skips_spaces_and_controls_but_keeps_their_width() {
        let mut fonts = Fonts::new();
        let (placed, width) = fonts.place(MONO, 16, "a\tb c");
        assert_eq!(placed.iter().map(|p| p.0).collect::<String>(), "abc");
        let advance = fonts.glyph(MONO, 'a', 16).advance;
        assert!((width - 4.0 * advance).abs() < 1e-3, "a, b, space, c");
        assert!((placed[2].1 - 3.0 * advance).abs() < 1e-3);
    }

    #[test]
    fn glyph_is_rasterized_once_and_has_coverage() {
        let mut fonts = Fonts::new();
        let a = fonts.glyph(SANS, 'M', 24);
        let b = fonts.glyph(SANS, 'M', 24);
        assert_eq!((a.x, a.y), (b.x, b.y));

        let covered = (0..a.height)
            .flat_map(|row| (0..a.width).map(move |col| (col, row)))
            .any(|(col, row)| fonts.atlas.data[((a.y + row) * fonts.atlas.width + a.x + col) as usize] > 200);
        assert!(covered, "an 'M' should have fully covered pixels");
    }

    #[test]
    fn subpixel_glyphs_carry_the_same_ink_as_grayscale() {
        let mut fonts = Fonts::new();
        for c in ['l', 'M', 'o', 'g'] {
            let gray = fonts.glyph(SANS, c, 24);
            let gray_ink: u64 = (0..gray.height)
                .flat_map(|row| (0..gray.width).map(move |col| (col, row)))
                .map(|(col, row)| u64::from(fonts.atlas.data[((gray.y + row) * fonts.atlas.width + gray.x + col) as usize]))
                .sum();

            let lcd = fonts.lcd_glyph_px(SANS, c, 24.0).expect("a smooth font has subpixel glyphs");
            let lcd_ink: u64 = (0..lcd.height)
                .flat_map(|row| (0..lcd.width * 3).map(move |col| (col, row)))
                .map(|(col, row)| u64::from(fonts.lcd_atlas.data[((lcd.y + row) * fonts.lcd_atlas.width + lcd.x + col) as usize]))
                .sum::<u64>()
                / 3;

            let (a, b) = (gray_ink as f64, lcd_ink as f64);
            assert!((a - b).abs() <= 0.05 * a.max(1.0), "{c}: grayscale {a} vs subpixel {b}");
        }
    }

    #[test]
    fn atlas_grows_without_moving_glyphs() {
        let mut fonts = Fonts::new();
        let first = fonts.glyph(SANS, 'A', 32);
        let start_height = fonts.atlas.height;
        for c in '!'..='~' {
            for size in [20, 28, 36, 48, 64] {
                fonts.glyph(SANS, c, size);
            }
        }
        assert!(fonts.atlas.height > start_height, "test should have forced growth");
        let again = fonts.glyph(SANS, 'A', 32);
        assert_eq!((first.x, first.y), (again.x, again.y));
    }
}

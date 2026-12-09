# Fonts

Pincel has two built-in families, `FontFamily::Sans` (Lato) and `FontFamily::Mono` (JetBrains Mono). You can load more,
at any number of weights, including whole TrueType Collections such as `Inter.ttc` in one call.

## Loading a TrueType Collection

```cpp
auto inter = LoadFontFamilyCollectionFile("Inter", "C:/Fonts/Inter.ttc", "Inter");
if (!inter) std::cerr << Pincel::LastError() << "\n";

text.SetFontFamily(*inter).SetFontWeight(600);                      // SemiBold
label.SetFontFamily(*inter).SetFontWeight(500).SetFontStyle(FontStyle::Italic);
```

A collection holds many fonts in one file. Pincel reads each font's **weight** and **italic flag** from the font itself
(its OS/2 table) and groups the faces of one family into a single `FontFamily`:

- `sourceFamily` picks which family inside the collection, ignoring case. `Inter.ttc` contains **"Inter"** and
  **"Inter Display"**, 18 faces each. Leave it empty to take the first font's family.
- The file is copied once and shared by all faces, and a face is only parsed when it is first drawn.
- A plain `.ttf` / `.otf` file also works, as a collection of one.
- Static faces only. Variable fonts (`InterVariable.ttf`) are not supported; see [Limits](#limits).

From memory instead of a file: `LoadFontFamilyCollection(name, bytes, sourceFamily)`.

### Other ways to build a family

```cpp
// Separate files at weights you give (or 0 to read the weight from the font).
std::vector<FontFace> faces = {
    {.data = thin,    .weight = 100},
    {.data = regular, .weight = 400},
    {.data = bold,    .weight = 700},
    {.data = boldIt,  .weight = 700, .italic = true},
};
auto family = LoadFontFamilyFaces("Brand", faces);

// The classic four slots, still supported:
LoadFontFamily("Legacy", {.regular = r, .italic = i, .bold = b, .boldItalic = bi});
LoadFontFamilyFiles("Legacy", "r.ttf", "i.ttf", "b.ttf", "bi.ttf");
```

Family names are unique, ignoring case (`Sans` and `Mono` are taken). Families are shared by every canvas in the
process and are never removed. `FindFontFamily(name)` looks one up. A loader returns nothing, with the reason in
`Pincel::LastError()`, if a file is not a usable font, the name is taken, or no face of the requested collection
family exists (the message lists the families the file does have).

## Choosing a face

`SetFontWeight` takes 1-1000 on the CSS scale (100 thin, 400 regular, 500 medium, 600 semibold, 700 bold, 900 black).
`SetFontStyle(FontStyle::Italic)` asks for italic. The family draws its **closest** face, the way CSS matches:

1. **Style first.** An italic request takes the family's italic faces if it has any, and otherwise its upright ones
   (nothing is slanted artificially). An upright request takes upright faces, and italic ones only if there are no others.
2. **Then weight**, among those faces:
   - the exact weight if there is one;
   - for **400**: 500, then lighter weights (closest first), then heavier;
   - for **500**: 400, then lighter, then heavier;
   - below 400: lighter first, then heavier;
   - above 500: heavier first, then lighter.

So a family with only regular and bold draws 500 as regular and 600 as bold; one with Medium and SemiBold draws those.
Because every weight is its own request, weight transitions on hover switch faces rather than fading between them.

## Fallback families

```cpp
SetFontFallback(pixelFamily, symbolsFamily);   // draw characters pixelFamily lacks from symbolsFamily
SetFontFallback(pixelFamily, std::nullopt);    // remove it
```

Fallbacks can chain a few deep.

## Pixel fonts

```cpp
SetFontPixelGrid(family, 8);     // designed on an 8px grid
canvas->SetSnapScale(true);
```

Glyphs are drawn as hard-edged pixels enlarged by whole numbers. See [Display scale](scale.md#pixel-fonts).

## Pixel snapping of text

Every glyph is placed on a whole physical pixel. The pen position keeps its fraction, so the spacing of a line does not
drift, but each glyph's bitmap is put at the nearest pixel. This happens in one function, `font::glyph_origin`, used by
both the software rasterizer and the glyph quads in the draw commands, so a custom renderer's text lands exactly where
the software one's does.

## Subpixel (LCD) antialiasing

Set `Canvas::subpixel_text` to draw smooth text with coloured edges, which is sharper on LCD panels with red, green and
blue stripes. It is off by default. The software rasterizer does this:

- Each glyph is rasterized at three times its size, and every three subpixels across are one pixel. Each colour channel
  gets the coverage of its own subpixel, then a 5-tap filter (1 2 3 2 1 / 9) spreads it to reduce colour fringing.
  The coverage bitmaps are in `Fonts::lcd_atlas`, three bytes per pixel.
- Where the background behind a pixel is opaque, each channel is blended with its own coverage. Over a transparent
  pixel the three are averaged, which is the ordinary grayscale result, so text drawn over transparency still composites
  cleanly.
- Glyph placement is unchanged, so the same text lands on the same pixels with or without it. Pixel fonts keep their
  hard edges and are not affected.

It is also in the managed OpenGL renderer (`Window::SetSubpixelText`), which blends each channel with its own coverage
through a dual-source blend. The window's framebuffer is opaque, so that is always correct there.

For hosts with their own renderer, the command frame says which quads are subpixel. `PincelGlyphQuad::flags` has
`PINCEL_GLYPH_SUBPIXEL` on those quads only, and their atlas rect is three bytes per pixel, so `3 * atlas_width` columns
(red, green, blue). Only quads that have the flag are subpixel, so a host that ignores it keeps grayscale text. A host
that wants subpixel text implements the blend itself, and it's only correct over a background it knows is opaque.

## Sizes and scale

Font sizes are logical pixels. At a display scale the glyphs are rasterized at the real fractional size
(`size x scale`, kept in sixteenths of a pixel), and glyph advances scale linearly, so text measured by layout in
logical pixels matches what is drawn.

## Rust

```rust
use pincel_core::font;

let inter = font::register_family_collection_file("Inter", "Inter.ttc", Some("Inter"))?;
let families = font::collection_families(&std::fs::read("Inter.ttc")?)?;   // [("Inter", 18), ("Inter Display", 18)]

let key = font::FontKey::new(inter, 600, FontStyle::Normal);
```

`FaceInput { bytes, index, weight, italic }` and `register_family_faces` build a family from arbitrary faces.
`FontKey` carries `family`, `weight` and `italic`.

## Limits

- **Static faces only.** Variable fonts need either static instances or a different rasterizer; the face-lookup seam
  is ready for it.
- Only `family`, `weight` and `italic` select a face: no stretch/width axis.
- Text shaping (ligatures, complex scripts, bidirectional text) is not implemented; text is laid out one code point
  at a time with kerning.

## In XML

`fontFamily` takes `sans`, `mono`, or the name of any family you loaded (ignoring case), and `fontWeight` a number from 1 to
1000 or a word (thin 100, light 300, normal 400, medium 500, semibold 600, bold 700, black 900). The closest weight the
family has is drawn.

```xml
<Text fontFamily="Inter" fontWeight="semibold">Load the family first, then the layout</Text>
<RichText>Plain and <Span fontWeight="700" fontStyle="italic">bold italic</Span></RichText>
```

Families must be registered before the layout that names them is loaded, or the load reports `there is no font family
named ...`. See [XML layouts](XML.md).

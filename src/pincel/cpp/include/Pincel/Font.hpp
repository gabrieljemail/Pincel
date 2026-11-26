#pragma once
#ifndef PINCEL_FONT
#define PINCEL_FONT

#include <cstdint>
#include <optional>
#include <span>
#include <string>
#include <Pincel/Export.hpp>
#include <Pincel/Style.hpp>

namespace Pincel {

/// Font files in memory (TrueType or OpenType): regular, italic, bold and bold italic. Only regular is needed.
/// A style the family has no face for is drawn with the closest one it does have, so a family with no bold face
/// draws bold text in regular, rather than a made-up bold.
struct FontFaces {
	std::span<const std::uint8_t> regular;
	std::span<const std::uint8_t> italic;
	std::span<const std::uint8_t> bold;
	std::span<const std::uint8_t> boldItalic;
};

/// Adds a font family and returns it, to give to Element::SetFontFamily(). The data is copied. Families are shared by
/// every canvas, and are never removed. The name has to be new (ignoring case): the built-in families are "Sans" and
/// "Mono". Returns nothing if a face isn't a usable font or the name is taken; see Pincel::LastError().
PINCEL_API std::optional<FontFamily> LoadFontFamily(const std::string& name, const FontFaces& faces);

/// The same, reading the faces from files. An empty path means the family has no such face.
PINCEL_API std::optional<FontFamily> LoadFontFamilyFiles(const std::string& name, const std::string& regularPath,
	const std::string& italicPath = "", const std::string& boldPath = "", const std::string& boldItalicPath = "");

/// One font file for LoadFontFamilyFaces(), and where it sits on the weight scale.
struct FontFace {
	std::span<const std::uint8_t> data;
	/// Which font of a TrueType Collection; 0 for an ordinary font file.
	std::uint32_t index = 0;
	/// 1 to 1000 (400 regular, 500 medium, 600 semibold, 700 bold), or 0 to read it from the font.
	std::uint16_t weight = 0;
	/// Nothing reads it from the font.
	std::optional<bool> italic;
};

/// Adds a family of any number of faces at any weights, such as Thin through Black in regular and italic. A request
/// (Element::SetFontWeight(), SetFontStyle()) draws the closest face the way CSS picks: the exact weight if there is one,
/// else for 400 the nearest of 500 then lighter then heavier, for 500 the same with 400 first, below 400 lighter then
/// heavier, and above 500 heavier then lighter. Italic faces are preferred for an italic request, and upright ones used
/// if the family has none (nothing is slanted artificially). The data is copied.
PINCEL_API std::optional<FontFamily> LoadFontFamilyFaces(const std::string& name, std::span<const FontFace> faces);

/// Adds a family from a TrueType Collection (.ttc), such as Inter.ttc, which holds many faces in one file: every face of one
/// family in it, each at the weight and style the font says. `sourceFamily` names the family inside, ignoring case (Inter.ttc
/// has "Inter" and "Inter Display"), or leave it empty for the first font's. The data is copied once and shared by all the
/// faces, and each face is only parsed when first drawn. A plain font file works too, as a collection of one.
/// Returns nothing, with the reason in Pincel::LastError(), if the name is taken or no face matches.
PINCEL_API std::optional<FontFamily> LoadFontFamilyCollection(const std::string& name, std::span<const std::uint8_t> data,
	const std::string& sourceFamily = "");
PINCEL_API std::optional<FontFamily> LoadFontFamilyCollectionFile(const std::string& name, const std::string& path,
	const std::string& sourceFamily = "");

/// The family with this name, ignoring case.
PINCEL_API std::optional<FontFamily> FindFontFamily(const std::string& name);

/// Says to draw characters `family` has no glyph for from `fallback` instead, such as symbols and emoji that a pixel
/// font lacks. Pass nothing to remove it. Fallbacks can chain a few deep. Returns false if either family is unknown.
PINCEL_API bool SetFontFallback(FontFamily family, std::optional<FontFamily> fallback);

/// Marks `family` as a pixel font that was drawn on a grid of `nativeSize` pixels per line (8 for a typical 8x8 bitmap
/// font), so it draws as hard-edged pixels at any size instead of soft smooth text. Glyphs are rasterized once at
/// `nativeSize` with every pixel fully on or off, then enlarged by a whole number (font size / nativeSize, rounded down,
/// at least 1) by copying pixels. Advances and line height are whole native pixels times that number. Font sizes that
/// are multiples of `nativeSize` fill the grid exactly. Use it with Canvas::SetSnapScale(true), so the display scale
/// is a whole number too. Pass 0 to go back to smooth rendering. Returns false if the family is unknown.
PINCEL_API bool SetFontPixelGrid(FontFamily family, std::uint16_t nativeSize);

} // namespace Pincel

#endif

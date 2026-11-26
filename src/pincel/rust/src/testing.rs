//! Helpers for testing UIs without a window: render a canvas to a PNG, compare it to a saved "golden" image, and
//! drive the mouse the way a host would. Pincel's own tests use these, and so can a program built on it.
//!
//! ```no_run
//! use pincel_core::canvas::Canvas;
//! use pincel_core::testing::Golden;
//!
//! let mut canvas = Canvas::new();
//! canvas.width = 200;
//! canvas.height = 100;
//! canvas.scale = 2.0;
//! // ... build the tree ...
//! let golden = Golden::new(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/golden"));
//! golden.check("settings_at_2x", canvas.draw());
//! ```
//!
//! A golden image is `<dir>/<name>.png`. Run with the environment variable `PINCEL_BLESS=1` to write or replace the
//! images instead of checking them (then look at the changes in version control, which is the point). A check that
//! fails writes `<dir>/_failed/<name>.actual.png` and `<name>.diff.png` (the differing pixels in red over a faded
//! copy) so the difference can be looked at.

use std::io::Cursor;
use std::path::{Path, PathBuf};

use crate::canvas::Canvas;
use crate::input::{BUTTON_LEFT, BUTTON_MIDDLE, BUTTON_RIGHT};
use crate::raster::Texture;

/// A texture as the pixels of a PNG: straight (not premultiplied) RGBA8, which is what image viewers expect.
pub fn straight_rgba(texture: &Texture) -> Vec<u8> {
    let mut out = texture.data.clone();
    for px in out.chunks_exact_mut(4) {
        let a = u32::from(px[3]);
        if a != 0 && a != 255 {
            for c in &mut px[..3] {
                *c = ((u32::from(*c) * 255 + a / 2) / a).min(255) as u8;
            }
        }
    }
    out
}

/// The texture as a PNG file's bytes.
pub fn to_png(texture: &Texture) -> Vec<u8> {
    encode_png(texture.width, texture.height, straight_rgba(texture))
}

fn encode_png(width: u32, height: u32, rgba: Vec<u8>) -> Vec<u8> {
    let image = image::RgbaImage::from_raw(width, height, rgba).expect("the pixels are as big as the size says");
    let mut bytes = Vec::new();
    image.write_to(&mut Cursor::new(&mut bytes), image::ImageFormat::Png).expect("encoding a PNG in memory");
    bytes
}

/// How two images differ.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Difference {
    /// Pixels where some channel differs by more than the tolerance.
    pub differing: usize,
    pub total: usize,
    /// The biggest difference in any channel of any pixel.
    pub largest: u8,
}

/// Compares two images of straight RGBA8 pixels of the same size. A fully transparent pixel is the same as any other
/// fully transparent pixel, whatever its color.
pub fn compare(a: &[u8], b: &[u8], tolerance: u8) -> Difference {
    assert_eq!(a.len(), b.len(), "images of different sizes");
    let mut difference = Difference { differing: 0, total: a.len() / 4, largest: 0 };
    for (pa, pb) in a.chunks_exact(4).zip(b.chunks_exact(4)) {
        if pa[3] == 0 && pb[3] == 0 {
            continue;
        }
        let largest = pa.iter().zip(pb).map(|(x, y)| x.abs_diff(*y)).max().unwrap_or(0);
        difference.largest = difference.largest.max(largest);
        if largest > tolerance {
            difference.differing += 1;
        }
    }
    difference
}

/// A folder of golden images, and how close to them a render has to be.
pub struct Golden {
    dir: PathBuf,
    /// How far a channel can be from the golden's (0 to 255) before the pixel counts as different. Allows for
    /// rounding that differs between machines without letting a real change through. 2 by default.
    pub tolerance: u8,
    /// The fraction of pixels that may differ, 0.0 to 1.0. 0.0005 by default, which is enough to forgive an edge pixel
    /// or two of an antialiased curve but not a moved element.
    pub allowed: f32,
}

impl Golden {
    pub fn new(dir: impl AsRef<Path>) -> Golden {
        Golden { dir: dir.as_ref().to_path_buf(), tolerance: 2, allowed: 0.0005 }
    }

    fn path(&self, name: &str) -> PathBuf {
        self.dir.join(format!("{name}.png"))
    }

    /// Checks the texture against `<name>.png`, panicking with what differs if it doesn't match (or there is no
    /// golden yet, which is not treated as a pass). With `PINCEL_BLESS` set, writes the golden instead.
    pub fn check(&self, name: &str, texture: &Texture) {
        let path = self.path(name);
        let actual = straight_rgba(texture);

        if std::env::var_os("PINCEL_BLESS").is_some() {
            std::fs::create_dir_all(&self.dir).expect("creating the golden folder");
            std::fs::write(&path, encode_png(texture.width, texture.height, actual)).expect("writing a golden image");
            return;
        }

        let expected = match image::open(&path) {
            Ok(image) => image.to_rgba8(),
            Err(e) => panic!("no golden image for `{name}` ({}): {e}. Run with PINCEL_BLESS=1 to create it, and look at it.", path.display()),
        };
        if (expected.width(), expected.height()) != (texture.width, texture.height) {
            self.save_failure(name, texture, None);
            panic!("`{name}` is {}x{}, but its golden is {}x{}", texture.width, texture.height, expected.width(), expected.height());
        }

        let difference = compare(&actual, expected.as_raw(), self.tolerance);
        let allowed = (difference.total as f32 * self.allowed).ceil() as usize;
        if difference.differing > allowed {
            self.save_failure(name, texture, Some(expected.as_raw()));
            panic!(
                "`{name}` differs from its golden in {} of {} pixels (up to {} off in a channel; {} allowed). See {}/_failed/.",
                difference.differing,
                difference.total,
                difference.largest,
                allowed,
                self.dir.display(),
            );
        }
    }

    fn save_failure(&self, name: &str, texture: &Texture, expected: Option<&[u8]>) {
        let dir = self.dir.join("_failed");
        let _ = std::fs::create_dir_all(&dir);
        let actual = straight_rgba(texture);
        let _ = std::fs::write(dir.join(format!("{name}.actual.png")), encode_png(texture.width, texture.height, actual.clone()));
        if let Some(expected) = expected {
            let mut diff = actual.clone();
            for (d, e) in diff.chunks_exact_mut(4).zip(expected.chunks_exact(4)) {
                if d.iter().zip(e).any(|(x, y)| x.abs_diff(*y) > self.tolerance) {
                    d.copy_from_slice(&[255, 0, 0, 255]);
                } else {
                    d[3] /= 3;
                }
            }
            let _ = std::fs::write(dir.join(format!("{name}.diff.png")), encode_png(texture.width, texture.height, diff));
        }
    }
}

// ---- Driving input ----------------------------------------------------------------------------------------------
//
// These do what a host does each frame: set the mouse, then draw. Positions are physical pixels, as the host's are.

/// Puts the cursor at `(x, y)` in physical pixels, and draws a frame so hover is up to date.
pub fn move_mouse(canvas: &mut Canvas, x: f32, y: f32) {
    canvas.input.mouse.x = x;
    canvas.input.mouse.y = y;
    canvas.draw();
}

/// Presses a mouse button (`BUTTON_LEFT`, ...) where the cursor is, and draws a frame.
pub fn press(canvas: &mut Canvas, button: u8) {
    canvas.input.mouse.buttons |= button;
    canvas.input.mouse.pressed |= button;
    canvas.draw();
}

/// Releases a mouse button, and draws a frame (in which an element that was pressed and released on is clicked).
pub fn release(canvas: &mut Canvas, button: u8) {
    canvas.input.mouse.buttons &= !button;
    canvas.input.mouse.released |= button;
    canvas.draw();
}

/// Moves to `(x, y)` and clicks the left button there. The click is visible in `interaction.clicked` of the frame
/// this returns after, so check it right away: it only lasts one frame.
pub fn click(canvas: &mut Canvas, x: f32, y: f32) {
    move_mouse(canvas, x, y);
    press(canvas, BUTTON_LEFT);
    release(canvas, BUTTON_LEFT);
}

pub fn right_click(canvas: &mut Canvas, x: f32, y: f32) {
    move_mouse(canvas, x, y);
    press(canvas, BUTTON_RIGHT);
    release(canvas, BUTTON_RIGHT);
}

pub fn middle_click(canvas: &mut Canvas, x: f32, y: f32) {
    move_mouse(canvas, x, y);
    press(canvas, BUTTON_MIDDLE);
    release(canvas, BUTTON_MIDDLE);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::style::Color;

    fn texture(color: Color) -> Texture {
        let mut texture = Texture::default();
        texture.reset(4, 4, color);
        texture
    }

    #[test]
    fn straight_rgba_undoes_premultiplication() {
        let half = texture(Color { r: 200, g: 100, b: 50, a: 0.5 });
        let straight = straight_rgba(&half);
        assert!((i32::from(straight[0]) - 200).abs() <= 2, "{straight:?}");
        assert!((i32::from(straight[3]) - 128).abs() <= 1);
    }

    #[test]
    fn compare_counts_pixels_beyond_the_tolerance() {
        let a = [10, 10, 10, 255, 0, 0, 0, 255];
        let b = [12, 10, 10, 255, 0, 0, 40, 255];
        assert_eq!(compare(&a, &b, 2), Difference { differing: 1, total: 2, largest: 40 });
        assert_eq!(compare(&a, &b, 50).differing, 0);
        // Transparent pixels match whatever their color is.
        assert_eq!(compare(&[255, 0, 0, 0], &[0, 255, 0, 0], 0).differing, 0);
    }

    #[test]
    fn a_golden_must_exist_and_match() {
        let dir = std::env::temp_dir().join(format!("pincel-golden-{}", std::process::id()));
        let golden = Golden::new(&dir);
        let red = texture(Color { r: 255, g: 0, b: 0, a: 1.0 });

        let missing = std::panic::catch_unwind(|| Golden::new(std::env::temp_dir().join("pincel-no-such-golden-dir")).check("x", &texture(Color::WHITE)));
        assert!(missing.is_err(), "a missing golden is a failure, not a pass");

        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(golden.path("red"), to_png(&red)).unwrap();
        golden.check("red", &red);
        let blue = texture(Color { r: 0, g: 0, b: 255, a: 1.0 });
        let wrong = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| golden.check("red", &blue)));
        assert!(wrong.is_err());
        assert!(dir.join("_failed/red.diff.png").exists(), "a failure leaves its pictures behind");
        let _ = std::fs::remove_dir_all(&dir);
    }
}

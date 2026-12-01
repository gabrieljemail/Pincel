//! Pincel core. The C++ API in `src/pincel/cpp` wraps the C ABI exposed by [`ffi`].
//!
//! Each frame: the element tree is turned into draw commands by [`layout`], and [`raster`] draws them into a texture.
//!
//! # Using it from Rust
//!
//! Depend on the crate with the C ABI turned off (see `ffi` below), build a tree on a [`canvas::Canvas`], give it the
//! frame's input, and draw. Nothing here needs a window or a GPU: the result is RGBA8 pixels for you to upload.
//!
//! ```
//! use pincel_core::canvas::Canvas;
//! use pincel_core::element::{Element, Orientation};
//! use pincel_core::style::Color;
//!
//! let mut canvas = Canvas::new();
//! canvas.width = 320;
//! canvas.height = 120;
//!
//! let button = canvas.root.add_child(Element::button(Orientation::Vertical));
//! button.style.padding.base = 8;
//! button.style.background = Color { r: 0x00, g: 0x60, b: 0xcb, a: 1.0 };
//! button.add_child(Element::text("Click me"));
//!
//! let pixels = canvas.draw();
//! assert_eq!((pixels.width, pixels.height), (320, 120));
//! assert_eq!(pixels.data.len(), 320 * 120 * 4);
//! ```
//!
//! After `draw`, an element's `interaction.clicked` says whether it was clicked this frame; that is how Rust code
//! reacts to a button. Feed the mouse and keyboard through `canvas.input` before each draw.
//!
//! # Cargo
//!
//! ```toml
//! [dependencies]
//! pincel_core = { path = "../Pincel/src/pincel/rust", default-features = false }
//!
//! # Pincel rasterizes every pixel on the CPU, which is unusably slow unoptimized. The profile settings in this
//! # crate's own Cargo.toml don't apply when it is a dependency, so ask for them here.
//! [profile.dev.package.pincel_core]
//! opt-level = 3
//! ```
//!
//! # Features
//!
//! - `ffi` (default): the [`ffi`] module, the C ABI that `pincel.dll` and the C++ API are built on.
//!
//! A Rust program must not hand its own `Canvas` to a `pincel.dll` through that ABI, or the other way around: each
//! copy of the engine has its own element registry, fonts and flags, so pointers and ids from one mean nothing to
//! the other. Pass pixels or draw commands across instead.

pub mod anchor;
pub mod anim;
pub mod canvas;
pub mod clipboard;
pub mod dirty;
pub mod draw_cmd;
pub mod element;
#[cfg(feature = "ffi")]
pub mod ffi;
pub mod font;
pub mod input;
pub mod layout;
pub mod markup;
pub mod raster;
pub mod rich;
pub(crate) mod registry;
pub mod tree;
pub mod trigger;
#[cfg(feature = "web")]
pub mod web;
#[cfg(feature = "server")]
pub mod server;
pub mod state_style;
pub mod style;
pub mod testing;
pub mod text_input;
pub mod text;

/// Version of the Pincel core, taken from Cargo.toml.
pub const VERSION: &str = concat!(env!("CARGO_PKG_VERSION"), "\0");

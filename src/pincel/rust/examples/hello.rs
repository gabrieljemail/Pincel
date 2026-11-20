//! Builds a small UI in plain Rust and writes what Pincel rasterized to a PNG, with no window or GPU.
//!
//!     cargo run --example hello --no-default-features -- hello.png

use pincel_core::canvas::Canvas;
use pincel_core::element::{Element, Orientation};
use pincel_core::style::Color;

fn rgb(r: u8, g: u8, b: u8) -> Color {
    Color { r, g, b, a: 1.0 }
}

fn main() {
    let path = std::env::args().nth(1).unwrap_or_else(|| "hello.png".to_string());

    let mut canvas = Canvas::new();
    canvas.width = 360;
    canvas.height = 160;
    canvas.background = rgb(0x26, 0x26, 0x26);
    canvas.text.foreground = rgb(0xf7, 0xf7, 0xf7);

    let column = canvas.root.add_child(Element::stack(Orientation::Vertical));
    column.style.padding.base = 16;
    column.style.gap = 8;

    let title = column.add_child(Element::text("Hello from Rust"));
    title.style.font_size = Some(24);
    title.style.font_weight = Some(700);

    column.add_child(Element::text("Built with Pincel as a crate dependency."));

    let button = column.add_child(Element::button(Orientation::Vertical));
    button.style.background = rgb(0x00, 0x60, 0xcb);
    button.style.hover_background = Some(rgb(0x22, 0x82, 0xed));
    button.style.padding.x = Some(12);
    button.style.padding.y = Some(8);
    button.style.corner_radius = 8;
    button.add_child(Element::text("Surprise Button"));

    let texture = canvas.draw();
    image::save_buffer(&path, &texture.data, texture.width, texture.height, image::ColorType::Rgba8)
        .expect("write png");
    println!("wrote {path} ({}x{})", texture.width, texture.height);
}

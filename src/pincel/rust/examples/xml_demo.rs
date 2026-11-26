//! Loads an XML layout and writes what Pincel rasterized to a PNG, with no window or GPU.
//!
//!     cargo run --example xml_demo --no-default-features -- layouts/showcase.xml out.png 640 480 0.4
//!
//! The arguments are the layout, the PNG to write, the canvas size, and (optionally) the time in seconds to draw
//! animations at, so a frame of one can be looked at.

use std::path::Path;

use pincel_core::canvas::Canvas;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let layout = args.first().map(String::as_str).unwrap_or("layouts/showcase.xml");
    let out = args.get(1).map(String::as_str).unwrap_or("xml_demo.png");
    let number = |i: usize, default: f64| args.get(i).and_then(|a| a.parse().ok()).unwrap_or(default);

    let mut canvas = Canvas::new();
    canvas.width = number(2, 640.0) as u32;
    canvas.height = number(3, 480.0) as u32;
    if let Err(error) = canvas.load_xml_file(Path::new(layout)) {
        eprintln!("{error}");
        std::process::exit(1);
    }

    // The first draw is when animations start, so draw once at 0 and then at the time asked for.
    canvas.set_time(0.0);
    canvas.draw();
    let time = number(4, 0.0);
    canvas.set_time(time);
    let (width, height) = {
        let texture = canvas.draw();
        image::save_buffer(out, &texture.data, texture.width, texture.height, image::ColorType::Rgba8).expect("write png");
        (texture.width, texture.height)
    };
    println!("wrote {out} ({width}x{height}) at t = {time}s, animating: {}", canvas.is_animating());
}

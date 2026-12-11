//! The same scene as gpui-scene: a 50x50 grid of labels, one of which changes every frame. Built once and kept, as Pincel
//! keeps its elements. Times the CPU rasterizer per frame; presenting the frame to a window is not included.

use std::time::Instant;

use pincel_core::canvas::Canvas;
use pincel_core::element::{Element, ElementKind, Orientation};
use pincel_core::style::Color;

const COLS: usize = 50;
const ROWS: usize = 50;
const FRAMES: usize = 600;

fn main() {
    let mut canvas = Canvas::new();
    canvas.width = 1280;
    canvas.height = 720;
    canvas.background = Color { r: 0x1e, g: 0x1e, b: 0x1e, a: 1.0 };
    canvas.text.foreground = Color { r: 0xf7, g: 0xf7, b: 0xf7, a: 1.0 };

    let grid = canvas.root.add_child(Element::stack(Orientation::Vertical));
    grid.style.gap = 0;
    let mut labels: Vec<*mut Element> = Vec::new();
    for _row in 0..ROWS {
        let row = grid.add_child(Element::stack(Orientation::Horizontal));
        for _col in 0..COLS {
            let label = row.add_child(Element::text("label"));
            label.style.font_size = Some(12);
            labels.push(label as *mut Element);
        }
    }

    // Warm up: the first frames lay out and build everything.
    for _ in 0..10 {
        canvas.draw();
    }

    let mut frame_ms = Vec::with_capacity(FRAMES);
    for frame in 0..FRAMES {
        // One label changes each frame.
        let index = frame % labels.len();
        let label = unsafe { &mut *labels[index] };
        if let ElementKind::Text(text) = &mut label.kind {
            *text = format!("label {frame}");
        }
        let start = Instant::now();
        let texture = canvas.draw();
        std::hint::black_box(&texture.data);
        frame_ms.push(start.elapsed().as_secs_f64() * 1000.0);
    }

    frame_ms.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let pct = |p: f64| frame_ms[((frame_ms.len() - 1) as f64 * p) as usize];
    println!("pincel grid ({} labels, 1 changing per frame), {} frames at {}x{}", COLS * ROWS, FRAMES, canvas.width, canvas.height);
    println!("  p50 {:.2} ms   p99 {:.2} ms   max {:.2} ms", pct(0.5), pct(0.99), frame_ms.last().unwrap());
}

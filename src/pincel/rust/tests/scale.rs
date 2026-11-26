//! Display scale: layout in logical pixels, drawing and input in physical ones.

use pincel_core::canvas::Canvas;
use pincel_core::draw_cmd::DrawCmd;
use pincel_core::element::{Element, Orientation};
use pincel_core::raster::Texture;
use pincel_core::style::Color;
use pincel_core::testing::{click, move_mouse};

const WHITE: Color = Color::WHITE;
const RED: Color = Color { r: 255, g: 0, b: 0, a: 1.0 };
const BLUE: Color = Color { r: 0, g: 0, b: 255, a: 1.0 };

fn canvas(width: u32, height: u32, scale: f32) -> Canvas {
    let mut canvas = Canvas::new();
    canvas.width = width;
    canvas.height = height;
    canvas.scale = scale;
    canvas.background = WHITE;
    canvas
}

fn add_box(canvas: &mut Canvas, width: u16, height: u16, color: Color) {
    let el = canvas.root.add_child(Element::stack(Orientation::Vertical));
    el.style.size.x = Some(width);
    el.style.size.y = Some(height);
    el.style.background = color;
}

fn pixel(texture: &Texture, x: u32, y: u32) -> [u8; 4] {
    let i = ((y * texture.width + x) * 4) as usize;
    texture.data[i..i + 4].try_into().unwrap()
}

fn is_color(px: [u8; 4], color: Color) -> bool {
    px == [color.r, color.g, color.b, 255]
}

#[test]
fn logical_size_is_physical_size_over_scale() {
    assert_eq!((canvas(1920, 1080, 1.0).logical_width(), canvas(1920, 1080, 1.0).logical_height()), (1920, 1080));
    let c = canvas(1920, 1080, 1.25);
    assert_eq!((c.logical_width(), c.logical_height()), (1536, 864));
    let c = canvas(1920, 1080, 2.0);
    assert_eq!((c.logical_width(), c.logical_height()), (960, 540));
    // Rounded up so the canvas is covered.
    assert_eq!(canvas(1366, 768, 1.5).logical_width(), 911);
    // Float noise doesn't add a pixel: 1100 / 1.1 is 1000.
    assert_eq!(canvas(1100, 100, 1.1).logical_width(), 1000);
}

#[test]
fn a_scale_that_is_not_a_positive_number_counts_as_one() {
    for bad in [0.0, -2.0, f32::NAN, f32::INFINITY] {
        assert_eq!(canvas(100, 100, bad).effective_scale(), 1.0, "{bad}");
    }
}

#[test]
fn snapping_rounds_the_scale_down_to_a_whole_number() {
    for (scale, expected) in [(1.0, 1.0), (1.25, 1.0), (1.5, 1.0), (1.99, 1.0), (2.0, 2.0), (2.75, 2.0), (0.75, 1.0)] {
        let mut c = canvas(1000, 1000, scale);
        c.snap_scale = true;
        assert_eq!(c.effective_scale(), expected, "scale {scale}");
    }
    // The canvas takes the whole texture, so the logical size grows rather than leaving a margin.
    let mut c = canvas(1500, 900, 1.5);
    c.snap_scale = true;
    assert_eq!((c.logical_width(), c.logical_height()), (1500, 900));
}

#[test]
fn elements_are_laid_out_in_logical_pixels_and_drawn_in_physical_ones() {
    let mut c = canvas(400, 200, 2.0);
    add_box(&mut c, 100, 50, RED);
    let texture = c.draw();

    // 100x50 logical is 200x100 physical.
    assert!(is_color(pixel(texture, 0, 0), RED));
    assert!(is_color(pixel(texture, 199, 99), RED));
    assert!(is_color(pixel(texture, 200, 50), WHITE), "past the right edge");
    assert!(is_color(pixel(texture, 50, 100), WHITE), "past the bottom edge");

    // The element still reports its logical rect.
    let rect = c.root.children[0].rect;
    assert_eq!((rect.x, rect.y, rect.w, rect.h), (0, 0, 100, 50));
}

#[test]
fn fractional_scales_round_each_edge_so_neighbors_touch() {
    // 33 logical pixels at 1.5 is 49.5 physical: the edge between the boxes lands on a pixel, with no gap.
    let mut c = canvas(300, 300, 1.5);
    add_box(&mut c, 100, 33, RED);
    add_box(&mut c, 100, 33, BLUE);
    let texture = c.draw();
    for y in 0..99 {
        let px = pixel(texture, 5, y);
        assert!(is_color(px, RED) || is_color(px, BLUE), "row {y} is a gap: {px:?}");
    }
    assert!(is_color(pixel(texture, 5, 99), WHITE));
}

#[test]
fn a_border_never_scales_down_to_nothing() {
    let mut c = canvas(100, 100, 0.5);
    let el = c.root.add_child(Element::stack(Orientation::Vertical));
    el.style.size.x = Some(60);
    el.style.size.y = Some(60);
    el.style.border_size.base = 1;
    el.style.border_color = RED;
    let texture = c.draw();
    assert!(is_color(pixel(texture, 0, 0), RED), "the border is a pixel wide");
}

#[test]
fn command_scaling_rounds_edges_and_keeps_strokes() {
    let cmd = DrawCmd::Box {
        rect: pincel_core::draw_cmd::Rect { x: 3, y: 3, w: 33, h: 33 },
        background: RED,
        border: [1, 0, 2, 0],
        border_color: BLUE,
        radii: [4, 4, 4, 4],
        gradient: None,
        clip: None,
    };
    let DrawCmd::Box { rect, border, radii, .. } = cmd.scaled(1.5) else { unreachable!() };
    // 3 * 1.5 = 4.5 -> 5, 36 * 1.5 = 54, so the width is 49.
    assert_eq!((rect.x, rect.y, rect.w, rect.h), (5, 5, 49, 49));
    assert_eq!(border, [2, 0, 3, 0]);
    assert_eq!(radii, [6, 6, 6, 6]);
    let DrawCmd::Box { border, .. } = cmd.scaled(0.25) else { unreachable!() };
    assert_eq!(border, [1, 0, 1, 0], "a border that exists stays a pixel");
}

#[test]
fn the_mouse_is_physical_and_hit_testing_is_logical() {
    let mut c = canvas(400, 200, 2.0);
    let button = c.root.add_child(Element::button(Orientation::Vertical));
    button.style.size.x = Some(100);
    button.style.size.y = Some(50);
    button.style.background = RED;

    move_mouse(&mut c, 150.0, 80.0); // Logical (75, 40): inside.
    assert!(c.root.children[0].interaction.hovered);
    move_mouse(&mut c, 210.0, 80.0); // Logical (105, 40): outside, though inside 210 physical pixels' worth of 100.
    assert!(!c.root.children[0].interaction.hovered);
    assert!(c.wants_mouse() == false);

    // The host's mouse position is left as it was given.
    assert_eq!((c.input.mouse.x, c.input.mouse.y), (210.0, 80.0));
}

#[test]
fn clicking_works_at_a_fractional_scale() {
    let mut c = canvas(300, 300, 1.25);
    let button = c.root.add_child(Element::button(Orientation::Vertical));
    button.style.size.x = Some(100);
    button.style.size.y = Some(40);
    button.style.background = RED;

    // The button is 125x50 physical.
    click(&mut c, 120.0, 45.0);
    assert!(c.root.children[0].interaction.clicked);
    click(&mut c, 130.0, 45.0);
    assert!(!c.root.children[0].interaction.clicked, "130 physical is past the 125 the button covers");
}

#[test]
fn content_height_and_scrolling_are_logical() {
    let build = |scale| {
        let mut c = canvas((200.0 * scale) as u32, (100.0 * scale) as u32, scale);
        for _ in 0..5 {
            add_box(&mut c, 50, 60, RED);
        }
        c.draw();
        c
    };
    let (one, two) = (build(1.0), build(2.0));
    assert_eq!(one.content_height, 300);
    assert_eq!(two.content_height, 300, "the same content is the same height, at any scale");
    assert_eq!(one.max_scroll(), 200.0);
    assert_eq!(two.max_scroll(), 200.0);
}

#[test]
fn text_is_drawn_at_the_scaled_size() {
    fn ink_height(scale: f32) -> i32 {
        let mut c = canvas((200.0 * scale) as u32, (100.0 * scale) as u32, scale);
        c.root.add_child(Element::text("M"));
        let texture = c.draw();
        let (mut top, mut bottom) = (i32::MAX, i32::MIN);
        for y in 0..texture.height {
            for x in 0..texture.width {
                if pixel(texture, x, y)[0] < 128 {
                    top = top.min(y as i32);
                    bottom = bottom.max(y as i32);
                }
            }
        }
        bottom - top + 1
    }
    let (one, two, one_and_a_half) = (ink_height(1.0), ink_height(2.0), ink_height(1.5));
    assert!((two - 2 * one).abs() <= 1, "{one} -> {two}");
    assert!((one_and_a_half * 2 - 3 * one).abs() <= 2, "{one} -> {one_and_a_half}");
}

#[test]
fn glyph_quads_land_on_the_ink_the_rasterizer_draws() {
    let build = || {
        let mut c = canvas(300, 120, 1.5);
        c.root.add_child(Element::text("Hamburgefonts"));
        c
    };
    let texture_ink = {
        let mut c = build();
        let texture = c.draw();
        let (mut x0, mut y0, mut x1, mut y1) = (i32::MAX, i32::MAX, i32::MIN, i32::MIN);
        for y in 0..texture.height {
            for x in 0..texture.width {
                if pixel(texture, x, y)[0] < 250 {
                    (x0, y0, x1, y1) = (x0.min(x as i32), y0.min(y as i32), x1.max(x as i32 + 1), y1.max(y as i32 + 1));
                }
            }
        }
        (x0, y0, x1, y1)
    };
    let mut c = build();
    let (_, glyphs, _) = c.draw_command_frame();
    assert!(!glyphs.is_empty());
    let quads = glyphs.iter().fold((i32::MAX, i32::MAX, i32::MIN, i32::MIN), |(x0, y0, x1, y1), q| (x0.min(q.x), y0.min(q.y), x1.max(q.x + q.w), y1.max(q.y + q.h)));
    let close = |a: i32, b: i32| (a - b).abs() <= 1;
    assert!(close(quads.0, texture_ink.0) && close(quads.1, texture_ink.1) && close(quads.2, texture_ink.2) && close(quads.3, texture_ink.3), "quads {quads:?} vs ink {texture_ink:?}");
}

#[test]
fn the_command_frame_is_in_physical_pixels() {
    let mut c = canvas(400, 200, 2.0);
    add_box(&mut c, 100, 50, RED);
    let frame = c.draw_commands();
    assert_eq!(frame.len(), 1);
    let rect = unsafe { frame[0].payload.box_cmd.rect };
    assert_eq!((rect.w, rect.h), (200, 100));
}

#[test]
fn changing_the_scale_redraws_everything() {
    let mut c = canvas(400, 200, 1.0);
    add_box(&mut c, 100, 50, RED);
    c.draw();
    let version = c.version;
    c.scale = 2.0;
    let texture = c.draw();
    assert!(is_color(pixel(texture, 199, 99), RED));
    assert!(c.version > version);
    assert_eq!(c.dirty.w, 400, "all of it, not just a corner");
}

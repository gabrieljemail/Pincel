//! Golden-image tests: render scenes headlessly and compare them to the PNGs in `tests/golden`.
//!
//! These are where a change to scale, styling or text shows up as pixels. When one fails, look at
//! `tests/golden/_failed/<name>.diff.png`; if the new picture is what you meant, run
//! `PINCEL_BLESS=1 cargo test --test golden` and commit the changed PNGs.

use pincel_core::canvas::Canvas;
use pincel_core::element::{Element, Image, Orientation};
use pincel_core::font;
use pincel_core::style::{Color, FontFamily, ImageFilter, Overflow};
use pincel_core::testing::Golden;

fn golden() -> Golden {
    Golden::new(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/golden"))
}

fn hex(r: u8, g: u8, b: u8) -> Color {
    Color { r, g, b, a: 1.0 }
}

const LOGICAL: (u32, u32) = (320, 200);

fn canvas_at(scale: f32) -> Canvas {
    let mut canvas = Canvas::new();
    canvas.width = (LOGICAL.0 as f32 * scale).round() as u32;
    canvas.height = (LOGICAL.1 as f32 * scale).round() as u32;
    canvas.scale = scale;
    canvas.background = hex(0x26, 0x26, 0x26);
    canvas.text.foreground = hex(0xf7, 0xf7, 0xf7);
    canvas
}

/// A page with text, a rounded button with a border, translucent overlap, and a row of tiles, in logical units.
fn page(canvas: &mut Canvas) {
    let root = &mut canvas.root;
    root.style.padding.base = 12;
    root.style.gap = 8;

    let title = root.add_child(Element::text("Hello, Pincel"));
    title.style.font_size = Some(24);
    title.style.font_weight = Some(700);

    let button = root.add_child(Element::button(Orientation::Vertical));
    button.style.padding.x = Some(14);
    button.style.padding.y = Some(8);
    button.style.background = hex(0x00, 0x60, 0xcb);
    button.style.border_size.base = 2;
    button.style.border_color = hex(0x9a, 0xc8, 0xff);
    button.style.corner_radius = 8;
    button.add_child(Element::text("Click me"));

    let row = root.add_child(Element::stack(Orientation::Horizontal));
    row.style.gap = 6;
    for (i, color) in [hex(0xd9, 0x4f, 0x4f), hex(0x4f, 0xb0, 0x6a), hex(0xe0, 0xb0, 0x3a)].into_iter().enumerate() {
        let tile = row.add_child(Element::stack(Orientation::Vertical));
        tile.style.size.x = Some(40);
        tile.style.size.y = Some(33);
        tile.style.background = color;
        tile.style.corner_radius = (i as u16 + 1) * 3;
        tile.style.border_size.base = 1;
        tile.style.border_color = hex(0xff, 0xff, 0xff);
    }

    let mono = root.add_child(Element::text("let scale = 1.25;"));
    mono.style.font_family = Some(FontFamily::Mono);
    mono.style.font_size = Some(14);
}

fn scene(scale: f32, snap: bool) -> Canvas {
    let mut canvas = canvas_at(scale);
    canvas.snap_scale = snap;
    page(&mut canvas);
    canvas
}

#[test]
fn page_at_1x() {
    golden().check("page_1x", scene(1.0, false).draw());
}

#[test]
fn page_at_1_25x() {
    golden().check("page_1_25x", scene(1.25, false).draw());
}

#[test]
fn page_at_1_5x() {
    golden().check("page_1_5x", scene(1.5, false).draw());
}

#[test]
fn page_at_2x() {
    golden().check("page_2x", scene(2.0, false).draw());
}

#[test]
fn page_at_1_5x_snapped_to_1x() {
    // Drawn at 1x on a 480x300 texture: more room, not a bigger page.
    golden().check("page_1_5x_snapped", scene(1.5, true).draw());
}

#[test]
fn pixel_font_at_whole_scales() {
    let family = font::register_family_files(
        "Golden Pixel Font",
        [Some(concat!(env!("CARGO_MANIFEST_DIR"), "/assets/JetBrainsMono-Bold.ttf")), None, None, None],
    )
    .expect("a font from the repository");
    font::set_pixel_grid(family, 10);

    for scale in [1.0f32, 2.0] {
        let mut canvas = canvas_at(scale);
        canvas.snap_scale = true;
        let root = &mut canvas.root;
        root.style.padding.base = 10;
        root.style.gap = 6;
        for (text, size) in [("PIXELS 10px", 10), ("Pixels 20px", 20), ("pix 30px", 30)] {
            let line = root.add_child(Element::text(text));
            line.style.font_family = Some(family);
            line.style.font_size = Some(size);
        }
        golden().check(&format!("pixel_font_{scale}x"), canvas.draw());
    }
}

#[test]
fn hovered_and_pressed_state_styles_at_2x() {
    use pincel_core::input::BUTTON_LEFT;
    use pincel_core::testing::{move_mouse, press};

    let build = || {
        let mut canvas = canvas_at(2.0);
        canvas.set_time(0.0);
        canvas.root.style.padding.base = 12;
        canvas.root.style.gap = 8;
        for label in ["Normal", "Hovered", "Pressed"] {
            let button = canvas.root.add_child(Element::button(Orientation::Vertical));
            button.style.transition.duration = 0.0;
            button.style.padding.base = 10;
            button.style.background = hex(0x00, 0x60, 0xcb);
            button.style.border_size.base = 1;
            button.style.border_color = hex(0x9a, 0xc8, 0xff);
            button.style.corner_radius = 8;
            button.style.hover_background = None;
            button.style.pressed_background = None;
            for (key, value) in [("hover:border_width", "3"), ("hover:background", "#2282ed"), ("active:background", "#00498f"), ("hover:corner_radius", "14")] {
                button.set_style(key, value).unwrap();
            }
            button.add_child(Element::text(label));
        }
        canvas.draw();
        canvas
    };
    // Each state is its own render, with the cursor over the button that should show it.
    let mut hovered = build();
    let target = hovered.root.children[1].rect;
    move_mouse(&mut hovered, (target.x + 10) as f32 * 2.0, (target.y + 10) as f32 * 2.0);
    golden().check("states_hovered_2x", hovered.draw());

    let mut pressed = build();
    let target = pressed.root.children[2].rect;
    move_mouse(&mut pressed, (target.x + 10) as f32 * 2.0, (target.y + 10) as f32 * 2.0);
    press(&mut pressed, BUTTON_LEFT);
    golden().check("states_pressed_2x", pressed.draw());
}

/// The phone's density (2.625×) with the things the WebGPU port must reproduce: a box shadow with a blur and rounded
/// corners, a translucent scrim over the page, and text with subpixel antialiasing on. Each piece is a parity reference
/// for the GPU rasterizer.
#[test]
fn shadow_scrim_and_subpixel_text_at_phone_density() {
    let mut canvas = canvas_at(2.625);
    canvas.text.foreground = hex(0xf7, 0xf7, 0xf7);
    canvas.subpixel_text = true;
    canvas.root.style.padding.base = 12;
    canvas.root.style.gap = 10;

    let title = canvas.root.add_child(Element::text("Subpixel text"));
    title.style.font_size = Some(16);

    let card = canvas.root.add_child(Element::stack(Orientation::Vertical));
    card.style.size.x = Some(200);
    card.style.size.y = Some(80);
    card.style.background = hex(0xff, 0xff, 0xff);
    card.style.corner_radius = 12;
    card.style.box_shadow = Some(pincel_core::style::BoxShadow {
        offset_x: 0,
        offset_y: 4,
        blur: 12,
        spread: 0,
        color: Color { r: 0, g: 0, b: 0, a: 0.5 },
    });

    let scrim = canvas.root.add_child(Element::stack(Orientation::Vertical));
    scrim.style.size.x = Some(60);
    scrim.style.size.y = Some(30);
    scrim.style.background = Color { r: 0, g: 0, b: 0, a: 0.6 };
    scrim.style.corner_radius = 6;

    golden().check("shadow_scrim_subpixel_2625x", canvas.draw());
}

/// A `w`×`h` image whose pixels are `f(x, y)`, with an id that makes it a new image to a texture cache.
fn pattern(w: u32, h: u32, id: u64, f: impl Fn(u32, u32) -> [u8; 4]) -> Image {
    let mut data = Vec::with_capacity((w * h * 4) as usize);
    for y in 0..h {
        for x in 0..w {
            data.extend_from_slice(&f(x, y));
        }
    }
    Image { width: w, height: h, data, id }
}

/// Two colors in squares of `cell` pixels, the second one a half-transparent blue, so a filter's effect shows.
fn checker(cell: u32) -> impl Fn(u32, u32) -> [u8; 4] {
    move |x, y| if (x / cell + y / cell) % 2 == 0 { [0xf0, 0x5a, 0x28, 0xff] } else { [0x28, 0x7a, 0xf0, 0x80] }
}

/// A small image at a given size and filter, in an otherwise empty page. Each scene uses its own image id.
fn image_scene(scale: f32, image: Image, width: u16, height: u16, filter: ImageFilter) -> Canvas {
    let mut canvas = canvas_at(scale);
    let mut el = Element::image(image);
    el.style.size.x = Some(width);
    el.style.size.y = Some(height);
    el.style.image_filter = filter;
    canvas.root.add_child(el);
    canvas
}

#[test]
fn image_smooth_enlarged() {
    // A 4×4 checker drawn at 160×160: the smooth filter blends the cell edges.
    let image = pattern(4, 4, 9001, checker(2));
    golden().check("image_smooth_enlarged", image_scene(1.0, image, 160, 160, ImageFilter::Smooth).draw());
}

#[test]
fn image_smooth_shrunk() {
    // A 64×64 checker of single pixels drawn at 24×24: the smooth filter averages it.
    let image = pattern(64, 64, 9002, checker(1));
    golden().check("image_smooth_shrunk", image_scene(1.0, image, 24, 24, ImageFilter::Smooth).draw());
}

#[test]
fn image_pixel_enlarged_at_phone_density() {
    // Pixel art enlarged with the nearest filter: the cells stay hard-edged at 2.625×.
    let image = pattern(4, 4, 9003, checker(2));
    golden().check("image_pixel_enlarged_2625x", image_scene(2.625, image, 40, 40, ImageFilter::Nearest).draw());
}

#[test]
fn image_rounded_with_opacity() {
    // Corner radius and half opacity together, over the page background.
    let image = pattern(4, 4, 9004, checker(2));
    let mut canvas = image_scene(1.0, image, 120, 80, ImageFilter::Smooth);
    let el = canvas.root.children.last_mut().expect("the image");
    el.style.corner_radius = 16;
    el.style.opacity = 0.5;
    golden().check("image_rounded_opacity", canvas.draw());
}

#[test]
fn image_inside_a_clip() {
    // A 160×160 image in a 60×60 parent: only the parent's square is drawn.
    let image = pattern(4, 4, 9005, checker(2));
    let mut canvas = canvas_at(1.0);
    let parent = canvas.root.add_child(Element::stack(Orientation::Vertical));
    parent.style.size.x = Some(60);
    parent.style.size.y = Some(60);
    parent.style.background = hex(0x3a, 0x3a, 0x3a);
    parent.style.overflow = Overflow::Hidden;
    let mut el = Element::image(image);
    el.style.size.x = Some(160);
    el.style.size.y = Some(160);
    parent.add_child(el);
    golden().check("image_inside_clip", canvas.draw());
}


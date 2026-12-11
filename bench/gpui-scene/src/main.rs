//! The same scene as pincel-scene: a 50x50 grid of labels, one of which changes every frame. The labels are kept in the view, as
//! Pincel keeps its elements. Each frame asks for the next one. Records the time spent in `render` and the interval between frames.

use std::time::Instant;

use gpui::{App, Bounds, Context, Window, WindowBounds, WindowOptions, div, prelude::*, px, rgb, size};

const COLS: usize = 50;
const ROWS: usize = 50;
const FRAMES: usize = 600;

struct Grid {
    labels: Vec<String>,
    frame: usize,
    last_render: Option<Instant>,
    render_ms: Vec<f64>,
    interval_ms: Vec<f64>,
}

impl Render for Grid {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let started = Instant::now();
        if self.frame < 5 { eprintln!("render at frame {}", self.frame); }
        if let Some(last) = self.last_render {
            self.interval_ms.push(started.duration_since(last).as_secs_f64() * 1000.0);
        }
        self.last_render = Some(started);

        // One label changes each frame.
        let index = self.frame % self.labels.len();
        self.labels[index] = format!("label {}", self.frame);
        self.frame += 1;

        let mut grid = div().flex().flex_col().size_full().bg(rgb(0x1e1e1e)).text_size(px(12.)).text_color(rgb(0xf7f7f7));
        for row in 0..ROWS {
            let mut line = div().flex();
            for col in 0..COLS {
                line = line.child(div().child(self.labels[row * COLS + col].clone()));
            }
            grid = grid.child(line);
        }

        // Ask for the next frame, and stop after enough of them.
        if self.frame < FRAMES {
            cx.on_next_frame(window, |_, _, cx| cx.notify());
        } else {
            let mut render = std::mem::take(&mut self.render_ms);
            let mut interval = std::mem::take(&mut self.interval_ms);
            render.sort_by(|a, b| a.partial_cmp(b).unwrap());
            interval.sort_by(|a, b| a.partial_cmp(b).unwrap());
            let pct = |v: &Vec<f64>, p: f64| v[((v.len() - 1) as f64 * p) as usize];
            println!("gpui grid ({} labels, 1 changing per frame), {} frames", COLS * ROWS, FRAMES);
            println!("  render (CPU in render()): p50 {:.2} ms   p99 {:.2} ms", pct(&render, 0.5), pct(&render, 0.99));
            println!("  frame interval:          p50 {:.2} ms   p99 {:.2} ms", pct(&interval, 0.5), pct(&interval, 0.99));
            cx.quit();
        }
        self.render_ms.push(started.elapsed().as_secs_f64() * 1000.0);
        grid
    }
}

fn main() {
    env_logger::init();
    gpui_platform::headless().run(|cx: &mut App| {
        let bounds = Bounds::centered(None, size(px(1280.), px(720.)), cx);
        cx.open_window(
            WindowOptions { window_bounds: Some(WindowBounds::Windowed(bounds)), ..Default::default() },
            |_, cx| {
                cx.new(|cx| {
                    // A driver: asks for a frame as often as the platform will give one (no vsync), until the scene is done.
                    cx.spawn(async move |this, cx| {
                        loop {
                            cx.background_executor().timer(std::time::Duration::from_millis(1)).await;
                            if this.update(cx, |grid: &mut Grid, cx: &mut Context<Grid>| {
                                if grid.frame < FRAMES {
                                    cx.notify();
                                }
                            }).is_err() {
                                break;
                            }
                        }
                    })
                    .detach();
                    Grid {
                        labels: vec!["label".to_string(); COLS * ROWS],
                        frame: 0,
                        last_render: None,
                        render_ms: Vec::with_capacity(FRAMES),
                        interval_ms: Vec::with_capacity(FRAMES),
                    }
                })
            },
        )
        .detach_and_log_err(cx);
        cx.activate(true);
    });
}

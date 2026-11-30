//! CPU time to draw one preview into a fresh frame buffer.
//! Compare edits per protocol: each edit pays the encoder cost that redraws and moves avoid.

use divan::Bencher;
use image::{Rgba, RgbaImage};
use ratatui::{buffer::Buffer, layout::Rect};
use rthid_graphics::Graphics;

const PROTOCOLS: [&str; 3] = ["kitty", "iTerm2", "sixel"];

#[derive(Clone, Copy, Debug)]
enum Frame {
    Redraw,
    Move,
    Edit,
}

#[divan::bench(args = PROTOCOLS)]
fn redraw(bencher: Bencher, protocol: &str) {
    show(bencher, protocol, Frame::Redraw);
}

#[divan::bench(args = PROTOCOLS)]
fn move_preview(bencher: Bencher, protocol: &str) {
    show(bencher, protocol, Frame::Move);
}

#[divan::bench(args = PROTOCOLS)]
fn edit(bencher: Bencher, protocol: &str) {
    show(bencher, protocol, Frame::Edit);
}

fn show(bencher: Bencher, protocol: &str, frame: Frame) {
    let mut graphics = Graphics::fakes()
        .into_iter()
        .find(|g| g.name() == protocol)
        .unwrap();
    let mut image = RgbaImage::from_fn(256, 160, |x, y| {
        Rgba([x as u8, y as u8, (x ^ y) as u8, 255])
    });
    let area = Rect::new(0, 0, 120, 40);
    let mut target = Rect::new(0, 0, 96, 30);
    let mut key = 0;
    assert!(graphics.show(&mut Buffer::empty(area), key, target, &image));
    bencher
        .with_inputs(|| Buffer::empty(area))
        .bench_local_refs(|buf| {
            match frame {
                Frame::Redraw => {}
                Frame::Move => target.x ^= 1,
                Frame::Edit => {
                    key += 1;
                    image.get_pixel_mut(0, 0)[0] ^= 255;
                }
            }
            assert!(graphics.show(buf, key, target, &image));
        });
}

fn main() {
    divan::main();
}

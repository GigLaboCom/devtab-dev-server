//! Draws the menu bar's template image from `packaging/icons/companion-macos-template.svg` into the build's output
//! folder, as raw RGBA pixels the program includes: 44 by 44 pixels, which the status item shows as 22 points at
//! twice the resolution (the height of the menu bar). The 24-unit drawing takes 36 of them, centred, so that its
//! plate (21 units) is about 16 points, the weight Apple's guidelines give a menu bar icon. As a template, only the
//! alpha counts: macOS paints it for the light and the dark menu bar.

#![forbid(unsafe_code)]

use std::path::Path;

/// The image's side in pixels, and the drawing's inside it.
const SIZE: u32 = 44;
const SIDE: f32 = 36.0;

fn main() {
    let manifest = std::env::var("CARGO_MANIFEST_DIR").unwrap_or_default();
    let source = Path::new(&manifest).join("../../packaging/icons/companion-macos-template.svg");
    println!("cargo::rerun-if-changed={}", source.display());
    let svg = std::fs::read_to_string(&source).unwrap_or_else(|e| {
        panic!("{}: {e}", source.display());
    });
    let tree = resvg::usvg::Tree::from_str(&svg, &resvg::usvg::Options::default())
        .unwrap_or_else(|e| panic!("{}: {e}", source.display()));
    let mut pixmap = resvg::tiny_skia::Pixmap::new(SIZE, SIZE).unwrap_or_else(|| panic!("empty"));
    #[allow(clippy::cast_precision_loss)] // 44
    let offset = (SIZE as f32 - SIDE) / 2.0;
    let scale = SIDE / tree.size().width().max(tree.size().height());
    let transform =
        resvg::tiny_skia::Transform::from_scale(scale, scale).post_translate(offset, offset);
    resvg::render(&tree, transform, &mut pixmap.as_mut());
    // tiny-skia keeps premultiplied alpha; the icon wants it straight.
    let rgba: Vec<u8> = pixmap
        .pixels()
        .iter()
        .flat_map(|p| {
            let c = p.demultiply();
            [c.red(), c.green(), c.blue(), c.alpha()]
        })
        .collect();
    let out = Path::new(&std::env::var("OUT_DIR").unwrap_or_default()).join("template-44.rgba");
    std::fs::write(&out, rgba).unwrap_or_else(|e| panic!("{}: {e}", out.display()));
}

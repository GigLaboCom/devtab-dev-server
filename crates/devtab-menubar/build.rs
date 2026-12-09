//! Draws the status item's images from `packaging/icons/` into the build's output folder, as raw RGBA pixels the
//! program includes; which ones depends on the system the program is built for. Each look (`src/tray_look.rs`) has a
//! lit image (the companion answers) and a dimmed one (it does not):
//!
//! * **macOS** — the template image `companion-macos-template.svg`, 44 by 44 pixels, which the status item shows as
//!   22 points at twice the resolution (the height of the menu bar). The 24-unit drawing takes 36 of them, centred,
//!   so that its plate (21 units) is about 16 points, the weight Apple's guidelines give a menu bar icon. As a
//!   template, only the alpha counts: macOS paints it for the light and the dark menu bar, and dims it itself. For
//!   the Colour setting, the colour icons `companion-tray.svg` and `companion-tray-offline.svg` at the same size.
//! * **Linux** — 32 by 32 pixels: the `StatusNotifierItem` hands the pixels to the desktop's tray, which scales them
//!   to its panel (16 pixels at 1x, 32 at 2x). The colour icons, and the template's silhouette in white and in black
//!   (Automatic, White, Black); a silhouette is dimmed by its alpha ([`DIM_ALPHA`]).
//! * **Windows** — the same images at each size the notification area asks for at a common scale (16 pixels at
//!   100 %, 20, 24, 32 and 40 at 250 %): the program picks the one the system's small-icon size names.
//!
//! The colour drawings fill their 24 units edge to edge; their plate already leaves a margin of 1.5 units.

#![forbid(unsafe_code)]

use std::path::Path;

/// The macOS template's side in pixels, and the drawing's inside it.
const TEMPLATE_SIZE: u32 = 44;
const TEMPLATE_SIDE: f32 = 36.0;
/// The sides of the colour icons for Linux and for Windows.
const LINUX_SIDES: &[u32] = &[32];
const WINDOWS_SIDES: &[u32] = &[16, 20, 24, 32, 40];
/// A dimmed silhouette keeps this share of its alpha, about what macOS does to a disabled template.
const DIM_ALPHA: f32 = 0.4;

fn main() {
    let manifest = std::env::var("CARGO_MANIFEST_DIR").unwrap_or_default();
    let icons = Path::new(&manifest).join("../../packaging/icons");
    let out = std::env::var("OUT_DIR").unwrap_or_default();
    let out = Path::new(&out);
    let system = std::env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    if system == "macos" {
        let tree = read(&icons.join("companion-macos-template.svg"));
        write(
            &out.join("template-44.rgba"),
            &draw(&tree, TEMPLATE_SIZE, TEMPLATE_SIDE),
        );
        for (name, file) in [
            ("lit", "companion-tray.svg"),
            ("dim", "companion-tray-offline.svg"),
        ] {
            let tree = read(&icons.join(file));
            write(
                &out.join(format!("colour-{name}-44.rgba")),
                &draw(&tree, TEMPLATE_SIZE, TEMPLATE_SIDE),
            );
        }
        return;
    }
    let sides = if system == "windows" {
        WINDOWS_SIDES
    } else {
        LINUX_SIDES
    };
    for (name, file) in [
        ("lit", "companion-tray.svg"),
        ("dim", "companion-tray-offline.svg"),
    ] {
        let tree = read(&icons.join(file));
        for &side in sides {
            #[allow(clippy::cast_precision_loss)] // at most 40
            let pixels = draw(&tree, side, side as f32);
            write(&out.join(format!("tray-{name}-{side}.rgba")), &pixels);
        }
    }
    let template = read(&icons.join("companion-macos-template.svg"));
    for &side in sides {
        #[allow(clippy::cast_precision_loss)] // at most 40
        let silhouette = draw(&template, side, side as f32);
        for (colour, value) in [("white", 255), ("black", 0)] {
            for (state, share) in [("lit", 1.0), ("dim", DIM_ALPHA)] {
                write(
                    &out.join(format!("tray-{colour}-{state}-{side}.rgba")),
                    &painted(&silhouette, value, share),
                );
            }
        }
    }
}

/// A silhouette painted one grey `value` (0 black, 255 white), its alpha kept at `share`.
fn painted(pixels: &[u8], value: u8, share: f32) -> Vec<u8> {
    pixels
        .as_chunks::<4>()
        .0
        .iter()
        .flat_map(|p| {
            #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)] // 0..=255
            let alpha = (f32::from(p[3]) * share).round() as u8;
            [value, value, value, alpha]
        })
        .collect()
}

fn read(source: &Path) -> resvg::usvg::Tree {
    println!("cargo::rerun-if-changed={}", source.display());
    let svg = std::fs::read_to_string(source).unwrap_or_else(|e| {
        panic!("{}: {e}", source.display());
    });
    resvg::usvg::Tree::from_str(&svg, &resvg::usvg::Options::default())
        .unwrap_or_else(|e| panic!("{}: {e}", source.display()))
}

/// The drawing scaled to `side` pixels, centred in a square of `square` pixels, as straight (not premultiplied)
/// RGBA.
fn draw(tree: &resvg::usvg::Tree, square: u32, side: f32) -> Vec<u8> {
    let mut pixmap =
        resvg::tiny_skia::Pixmap::new(square, square).unwrap_or_else(|| panic!("empty"));
    #[allow(clippy::cast_precision_loss)] // at most 44
    let offset = (square as f32 - side) / 2.0;
    let scale = side / tree.size().width().max(tree.size().height());
    let transform =
        resvg::tiny_skia::Transform::from_scale(scale, scale).post_translate(offset, offset);
    resvg::render(tree, transform, &mut pixmap.as_mut());
    // tiny-skia keeps premultiplied alpha; the icon wants it straight.
    pixmap
        .pixels()
        .iter()
        .flat_map(|p| {
            let c = p.demultiply();
            [c.red(), c.green(), c.blue(), c.alpha()]
        })
        .collect()
}

fn write(path: &Path, pixels: &[u8]) {
    std::fs::write(path, pixels).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
}

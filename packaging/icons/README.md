# Icons

Sources of the companion's icons. Render the sizes a platform needs from these files; never hand-edit a rendered file
and never commit one: `xtask assemble-apps` and `crates/devtab-menubar/build.rs` draw them at build time.

## The product's mark: the application icon

`DevTab.Dev Open.app`, `DevTab.Dev Link.app` and `DevTab.Dev Companion.app` show the product's mark itself (no document
sheet: the helper never owns a file type, it is only an Alternate in Open With). `cargo run -p xtask -- assemble-apps`
renders it with resvg into an `.iconset` (16 to 512 points, at 1x and 2x) and packs `Contents/Resources/AppIcon.icns`
with `iconutil`; the sizes, the drawing each comes from and the margin are `APP_ICON` in `xtask/src/main.rs`. From 128
pixels up the mark keeps Apple's grid for macOS icons (the plate 824 of 1024 pixels); below, the drawings made for
small sizes are used whole.

| File | Used for | Copied from |
|---|---|---|
| `mark-128.svg` | 128 pixels and up: the master (the plate, the gradient border, the arrow, the slash, the bar with a glow, the small accents) | the extension, `extension/icons-src/icon-128.svg` at its commit `d308a32` — the same drawing as the site's `icon-128.svg` (commit `471221e`), without its comments |
| `mark-48.svg` | 64 pixels (32 points at 2x): the master without its accents and its glow | the extension, `extension/icons-src/icon-48.svg` at `d308a32` |
| `mark-16.svg` | 16 and 32 pixels: the toolbar mark, a larger sign with its edges on the 16-pixel grid | the extension, `extension/icons-src/icon-16.svg` at `d308a32` (the site's `icon-16.svg` at `471221e` is its earlier, off-grid drawing) |

The mark lives in the extension and the site too; when it changes there, copy the files here again and name the
commit in this table.

## Tray icons

Which one shows is the menu bar program's tray icon setting (`[tray] icon` in `menubar.toml`: auto, white, black,
colour; `crates/devtab-menubar/src/tray_look.rs`). Automatic: the template on macOS; on Linux and Windows the
template's silhouette painted white or black for the panel (Windows: the taskbar's theme; Linux: white on GNOME,
else the colour scheme), faded to 40 % alpha while the companion does not answer. Colour: the two colour drawings
below, on every system.

The companion's tray (menu bar) icon, 24×24, drawn in the look of the mark: the dark plate, the cyan → lime border,
the arrow, the slash and the bar.

| File | State | Notes |
|---|---|---|
| `companion-macos-template.svg` | macOS template image | One `currentColor` shape with `fill-rule="evenodd"`: a solid plate with the arrow, the slash, the bar and the status light cut through. For `NSImage.isTemplate`, where macOS uses only the alpha channel. Used by the menu bar program (`crates/devtab-menubar/build.rs`): 44×44 pixels, the drawing 36 of them (22 points at 2x, the plate about 16 points); dimmed by the system (`appearsDisabled`) while the companion does not answer. |
| `companion-tray.svg` | connected | Gradient border and a lit status light (`<g id="status-dot">`) inside the plate, in the free top-left corner above the arrow's tail. Reads on light and dark task bars and menu bars when the icon is not loaded as a template. The tray icon of Linux and Windows (`crates/devtab-menubar/build.rs`: 32×32 pixels for Linux's StatusNotifierItem; 16, 20, 24, 32 and 40 for Windows' notification area, picked by the system's small-icon size). |
| `companion-tray-offline.svg` | waiting / no connection | Same plate and proportions, slate border, grey mark, the status light off. Shown on Linux and Windows while the companion does not answer (stopped or starting), at the same sizes. |

The status light stays about 2 px from the border's inner edge and from the arrow; nothing reaches outside the plate.

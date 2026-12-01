# Tray icons

Sources of the companion's tray (menu bar) icon, 24×24, drawn in the look of the extension's and the site's mark: the
dark plate, the cyan → lime border, the arrow, the slash and the bar. Nothing uses them yet: the companion has no tray
icon. Render the sizes a platform needs from these files; never hand-edit a rendered file.

| File | State | Notes |
|---|---|---|
| `companion-tray.svg` | connected | Gradient border and a lit status light (`<g id="status-dot">`) inside the plate, in the free top-left corner above the arrow's tail. Reads on light and dark task bars and menu bars when the icon is not loaded as a template. |
| `companion-tray-offline.svg` | waiting / no connection | Same plate and proportions, slate border, grey mark, the status light off. Swap it in while the daemon starts or when the page's connection is lost. |
| `companion-macos-template.svg` | macOS template image | One `currentColor` shape with `fill-rule="evenodd"`: a solid plate with the arrow, the slash, the bar and the status light cut through. For `NSImage.isTemplate`, where macOS uses only the alpha channel. |

The status light stays about 2 px from the border's inner edge and from the arrow; nothing reaches outside the plate.

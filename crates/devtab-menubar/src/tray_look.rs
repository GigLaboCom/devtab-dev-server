//! Which image the status item shows: the setting ([`TrayIconStyle`]) and what the system reports, the way the owner's
//! earlier tray application chooses it. Pure, so the choice is tested on every system; `app::system` reads the
//! system and swaps the image, and the companion's state (lit while the supervisor answers, dimmed when not) is kept
//! in every look.
//!
//! * **macOS** — Automatic is the template image: the system paints it black or white for the menu bar (which also
//!   depends on the wallpaper) and inverts it while highlighted, so the program never swaps it. Colour is the colour
//!   icon. White and Black are not offered.
//! * **Windows** — Automatic is a white silhouette on a dark taskbar and a black one on a light taskbar. The taskbar
//!   follows the "Windows mode" (`SystemUsesLightTheme` under `HKCU\Software\Microsoft\Windows\CurrentVersion\Themes\
//!   Personalize`), not the apps' theme (`AppsUseLightTheme`), and the two differ on many machines (Windows 10 with
//!   a dark taskbar and light apps); a missing value is a dark taskbar, as for Windows before 1903.
//! * **Linux** — nothing reports the panel's colour, and the colour scheme describes windows: on GNOME (Ubuntu
//!   included) the top bar is dark in the light theme too, so white; elsewhere (KDE, Xfce, …) the panel follows the
//!   colour scheme, so white when it is dark, black when it is light. The `StatusNotifierItem` hands pixels, not a
//!   themed `-symbolic` name, so the desktop does not recolour the icon for the program.

use devtab_companion_api::menubar::{System, TrayIconStyle};

/// The image the status item shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Look {
    /// macOS: the template image, painted by the system.
    Template,
    /// A white silhouette (for a dark panel).
    White,
    /// A black silhouette (for a light panel).
    Black,
    /// The companion's colour icon.
    Colour,
}

impl Look {
    /// In words, for the log.
    pub fn name(self) -> &'static str {
        match self {
            Look::Template => "template",
            Look::White => "white",
            Look::Black => "black",
            Look::Colour => "colour",
        }
    }
}

/// What the system reports, read only for Automatic.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Surroundings<'a> {
    /// Linux: `XDG_CURRENT_DESKTOP` (a colon-separated list, `ubuntu:GNOME`).
    pub desktop: Option<&'a str>,
    /// Linux: the desktop's colour scheme is dark (xdg-desktop-portal's `color-scheme`, as GPUI reads it).
    pub dark_scheme: bool,
    /// Windows: the taskbar is light (`SystemUsesLightTheme` = 1).
    pub taskbar_light: bool,
}

/// Linux, Automatic: whether the icon is white — on GNOME always, elsewhere when the colour scheme is dark.
pub fn linux_white(desktop: Option<&str>, dark_scheme: bool) -> bool {
    desktop
        .unwrap_or_default()
        .split(':')
        .any(|d| d.trim().eq_ignore_ascii_case("GNOME"))
        || dark_scheme
}

/// The image for `style` on `system`. Only Automatic reads `around`, so following the theme live never overrides a
/// fixed choice.
pub fn look(system: System, style: TrayIconStyle, around: Surroundings<'_>) -> Look {
    match style.on(system) {
        TrayIconStyle::White => Look::White,
        TrayIconStyle::Black => Look::Black,
        TrayIconStyle::Colour => Look::Colour,
        TrayIconStyle::Auto => match system {
            System::MacOs => Look::Template,
            System::Windows if around.taskbar_light => Look::Black,
            System::Windows => Look::White,
            System::Linux if linux_white(around.desktop, around.dark_scheme) => Look::White,
            System::Linux => Look::Black,
        },
    }
}

/// `reg`'s value of `SystemUsesLightTheme` as a light taskbar: anything but a non-zero number (missing, unreadable)
/// is dark.
pub fn taskbar_light_from(value: Option<u32>) -> bool {
    value.is_some_and(|v| v != 0)
}

#[cfg(test)]
mod tests {
    use super::*;

    const LINUX: System = System::Linux;
    const MAC: System = System::MacOs;
    const WINDOWS: System = System::Windows;

    fn around(desktop: Option<&str>, dark_scheme: bool, taskbar_light: bool) -> Surroundings<'_> {
        Surroundings {
            desktop,
            dark_scheme,
            taskbar_light,
        }
    }

    #[test]
    fn macos_automatic_is_the_template_whatever_the_theme() {
        for dark in [false, true] {
            for light in [false, true] {
                let a = around(Some("GNOME"), dark, light);
                assert_eq!(look(MAC, TrayIconStyle::Auto, a), Look::Template);
            }
        }
    }

    #[test]
    fn macos_offers_colour_and_takes_white_or_black_as_automatic() {
        let a = Surroundings::default();
        assert_eq!(look(MAC, TrayIconStyle::Colour, a), Look::Colour);
        assert_eq!(look(MAC, TrayIconStyle::White, a), Look::Template);
        assert_eq!(look(MAC, TrayIconStyle::Black, a), Look::Template);
    }

    #[test]
    fn windows_automatic_follows_the_taskbar_not_the_apps() {
        // the Linux inputs mean nothing here
        assert_eq!(
            look(
                WINDOWS,
                TrayIconStyle::Auto,
                around(Some("GNOME"), true, true)
            ),
            Look::Black
        );
        assert_eq!(
            look(WINDOWS, TrayIconStyle::Auto, around(None, false, false)),
            Look::White
        );
    }

    #[test]
    fn linux_automatic_is_white_on_gnome_else_by_the_colour_scheme() {
        for desktop in ["GNOME", "ubuntu:GNOME", "ubuntu: gnome", "Pop:GNOME"] {
            assert_eq!(
                look(
                    LINUX,
                    TrayIconStyle::Auto,
                    around(Some(desktop), false, true)
                ),
                Look::White
            );
        }
        for desktop in [
            Some("KDE"),
            Some("XFCE"),
            Some("X-Cinnamon"),
            Some("GNOME-Flashback-ish"),
            None,
        ] {
            assert_eq!(
                look(LINUX, TrayIconStyle::Auto, around(desktop, false, false)),
                Look::Black,
                "{desktop:?}"
            );
            assert_eq!(
                look(LINUX, TrayIconStyle::Auto, around(desktop, true, false)),
                Look::White,
                "{desktop:?}"
            );
        }
    }

    #[test]
    fn a_fixed_style_ignores_the_theme_on_linux_and_windows() {
        for system in [LINUX, WINDOWS] {
            for (style, want) in [
                (TrayIconStyle::White, Look::White),
                (TrayIconStyle::Black, Look::Black),
                (TrayIconStyle::Colour, Look::Colour),
            ] {
                for dark in [false, true] {
                    for light in [false, true] {
                        let a = around(Some("GNOME"), dark, light);
                        assert_eq!(look(system, style, a), want);
                    }
                }
            }
        }
    }

    #[test]
    fn a_missing_or_zero_value_is_a_dark_taskbar() {
        assert!(!taskbar_light_from(None));
        assert!(!taskbar_light_from(Some(0)));
        assert!(taskbar_light_from(Some(1)));
    }
}

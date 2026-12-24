//! The about window on Linux and Windows, which have no standard one: the product's mark, the program's name and
//! version, and the licences in the words of the macOS bundle's `NSHumanReadableCopyright`
//! (`packaging/app/menubar/Info.plist.in`). One window; "About" again brings it in front.

use devtab_companion_api::COMPANION_VERSION;
use gpui::prelude::*;
use gpui::{
    App, Bounds, Context, Global, Image, ImageFormat, SharedString, TitlebarOptions, Window,
    WindowBounds, WindowHandle, WindowOptions, div, img, px, size,
};
use gpui_component::button::{Button, ButtonVariants as _};
use gpui_component::{ActiveTheme as _, Root, Theme, v_flex};
use std::sync::Arc;

/// The product's mark (`packaging/icons/mark-128.svg`), drawn by GPUI.
static MARK: &[u8] = include_bytes!("../../../../packaging/icons/mark-128.svg");

/// The program's name, and the licences: the same words as the about panel of macOS.
const NAME: &str = "DevTab.Dev Companion";
const LICENCES: &str = "Fair Core License, Version 1.0, ALv2 Future License (FCL-1.0-ALv2). The OpenIDEA server \
                        inside devtabd: Apache License 2.0. `devtab about --licence` prints both.";

/// The about window, if one is open.
#[derive(Default)]
struct Open {
    window: Option<WindowHandle<Root>>,
    /// Asked for and not there yet: GPUI opens a window a moment later.
    coming: bool,
}

impl Global for Open {}

/// Opens the about window, or brings the open one in front.
pub fn open(cx: &mut App) {
    cx.activate(true);
    let open = cx.default_global::<Open>();
    if open.coming {
        return;
    }
    if let Some(handle) = open.window
        && handle
            .update(cx, |_, window, _| window.activate_window())
            .is_ok()
    {
        return;
    }
    let bounds = Bounds::centered(None, size(px(420.), px(360.)), cx);
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(bounds)),
        titlebar: Some(TitlebarOptions {
            title: Some(format!("About {NAME}").into()),
            ..TitlebarOptions::default()
        }),
        focus: true,
        show: true,
        is_resizable: false,
        is_minimizable: false,
        ..WindowOptions::default()
    };
    let opens = cx.open_window(options, |window, cx| {
        Theme::sync_system_appearance(Some(window), cx);
        let view = cx.new(|cx| AboutView::new(window, cx));
        cx.new(|cx| Root::new(view, window, cx))
    });
    cx.default_global::<Open>().coming = true;
    cx.spawn(async move |cx| {
        let opened = opens.await;
        cx.update(|cx| {
            let window = opened
                .inspect_err(|e| {
                    crate::say!("devtab-menubar: the about window could not be opened: {e}");
                })
                .ok();
            cx.set_global(Open {
                window,
                coming: false,
            });
            if let Some(handle) = window {
                let _ = handle.update(cx, |_, window, _| window.activate_window());
            }
        });
    })
    .detach();
}

/// What the window shows.
pub struct AboutView {
    mark: Arc<Image>,
    _subscriptions: Vec<gpui::Subscription>,
}

impl AboutView {
    // GPUI's `observe_window_appearance` takes the window as `&mut`; clippy does not see that use.
    #[allow(clippy::needless_pass_by_ref_mut)]
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        // Light or dark as the system is, and when it changes; forgotten when the window closes.
        let appearance = cx.observe_window_appearance(window, |_, window, cx| {
            Theme::sync_system_appearance(Some(window), cx);
        });
        let release = cx.on_release(|_, cx| cx.default_global::<Open>().window = None);
        Self {
            mark: Arc::new(Image::from_bytes(ImageFormat::Svg, MARK.to_vec())),
            _subscriptions: vec![appearance, release],
        }
    }
}

impl Render for AboutView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let (foreground, muted, background) =
            (theme.foreground, theme.muted_foreground, theme.background);
        v_flex()
            .size_full()
            .bg(background)
            .text_color(foreground)
            .p_6()
            .gap_3()
            .items_center()
            .child(img(self.mark.clone()).size(px(96.)))
            .child(div().text_xl().child(NAME))
            .child(
                div()
                    .text_sm()
                    .text_color(muted)
                    .child(SharedString::from(format!("Version {COMPANION_VERSION}"))),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(muted)
                    .text_center()
                    .child(LICENCES),
            )
            .child(div().flex_1())
            .child(
                Button::new("about-close")
                    .primary()
                    .label("Close")
                    .on_click(|_, window, _| window.remove_window()),
            )
    }
}

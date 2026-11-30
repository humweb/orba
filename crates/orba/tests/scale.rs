//! The interface size: text, icons and rows together.

// The test macro expands to paths rooted at `gpui`.
extern crate gpui_kit as gpui;

use gpui_kit::component::Theme;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{AnyWindowHandle, AppContext as _, Context, IntoElement, Render, TestAppContext, Window, WindowOptions, div, px};
use orba::data::Settings;
use orba::models::AppSettings;
use orba::scale::{self, INTERFACE_SIZE_SETTING};

struct Blank {
    focus: gpui_kit::FocusHandle,
}

impl Render for Blank {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        use gpui_kit::InteractiveElement as _;
        div().track_focus(&self.focus)
    }
}

#[gpui_kit::test]
fn the_interface_size_scales_text_rows_and_measurements_and_is_kept(cx: &mut TestAppContext) {
    let settings = Settings::in_memory();
    let window = cx.update(|cx| {
        gpui_kit::init(cx);
        orba::app::init(cx);
        cx.set_global(AppSettings(settings.clone()));
        let (window, _) = gpui_kit::open_window(WindowOptions::default(), cx, |window, cx| {
            cx.new(|cx| {
                let focus = cx.focus_handle();
                focus.focus(window, cx);
                Blank { focus }
            })
        })
        .unwrap();
        AnyWindowHandle::from(window)
    });
    let base = cx.read(|cx| Theme::global(cx).font_size);
    cx.update(scale::apply);
    // With the system at 100%, the interface is a little larger than the kit's own.
    let at_100 = cx.read(|cx| Theme::global(cx).font_size);
    assert_eq!(cx.read(scale::percent), 100);
    assert!((f32::from(at_100) - f32::from(base) * 1.1).abs() < 0.01, "{base:?} became {at_100:?}");
    let row = cx.read(|cx| orba::density::spacing(cx).row);

    cx.update(|cx| scale::set(Some(125), cx));
    let at_125 = cx.read(|cx| Theme::global(cx).font_size);
    assert!(at_125 > at_100);
    assert!(cx.read(|cx| orba::density::spacing(cx).row) > row);
    assert!(cx.read(|cx| orba::look::look(cx).sidebar_width) > px(210.));
    assert_eq!(settings.get::<u16>(INTERFACE_SIZE_SETTING).unwrap(), Some(125));

    // A change of light or dark keeps the size rather than going back to the theme's own.
    cx.update(|cx| orba::theme::set_appearance(orba::theme::Appearance::Dark, None, cx));
    cx.run_until_parked();
    assert_eq!(cx.read(|cx| Theme::global(cx).font_size), at_125);

    // Cmd-plus and Cmd-minus step through the sizes; Cmd-0 goes back to the system's.
    let press = |cx: &mut TestAppContext, keys: &str| {
        let keys = keys.to_string();
        cx.update_window(window, |_, window, cx| window.press(&keys, cx)).unwrap();
        cx.run_until_parked();
    };
    let main = if cfg!(target_os = "macos") { "cmd" } else { "ctrl" };
    press(cx, &format!("{main}-="));
    assert_eq!(cx.read(scale::percent), 140);
    press(cx, &format!("{main}--"));
    press(cx, &format!("{main}--"));
    assert_eq!(cx.read(scale::percent), 110);
    press(cx, &format!("{main}-0"));
    assert_eq!(cx.read(scale::chosen), None);
    assert_eq!(settings.get::<u16>(INTERFACE_SIZE_SETTING).unwrap(), None);
    assert_eq!(cx.read(|cx| Theme::global(cx).font_size), at_100);
}

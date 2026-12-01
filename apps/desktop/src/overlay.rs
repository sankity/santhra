use rune::{Cx, El, ScrollSpec, col, el, text};

use crate::app::Shared;
use crate::settings::{CaptionMode, Settings};

pub fn view_overlay(_: &crate::app::State, _: &mut Cx<crate::app::State>) -> El {
    let shared = Shared::get();
    let settings = shared.settings();
    let snapshot = shared.snapshot.lock().unwrap().clone();
    let translated_mode =
        settings.translation_enabled && settings.caption_mode != CaptionMode::Original;

    let mut body = col().w_full().min_w(0.0).padding(12.0).gap(6.0);
    if snapshot.finals.is_empty() && snapshot.partial.is_empty() {
        body = body.child(
            text("No captions yet.")
                .wrap_anywhere()
                .shrink()
                .grow(1.0)
                .min_w(0.0)
                .font(shared.caption_style(false))
                .color(settings.text_color_value()),
        );
    } else {
        for line in &snapshot.finals {
            let content = if translated_mode {
                line.translated_text.as_deref().unwrap_or(&line.text)
            } else {
                &line.text
            };
            body = body.child(caption(content, shared, &settings, false));
        }
        if settings.show_partial && !snapshot.partial.is_empty() {
            let content = if translated_mode {
                snapshot
                    .partial_translation
                    .as_deref()
                    .unwrap_or(&snapshot.partial)
            } else {
                &snapshot.partial
            };
            body = body.child(caption(content, shared, &settings, true));
        }
    }

    let scroll = col()
        .key("overlay-scroll")
        .w_full()
        .h_full()
        .min_h(0.0)
        .min_w(0.0)
        .scroll(ScrollSpec::stick_bottom())
        .clip_rounded(0.0)
        .child(body);

    col()
        .key("overlay")
        .w_full()
        .h_full()
        .fill(settings.background_color_value())
        .child(el().w_full().h_full().window_drag().child(scroll))
}

fn caption(content: &str, shared: &Shared, settings: &Settings, italic: bool) -> El {
    text(content.to_owned())
        .wrap_anywhere()
        .shrink()
        .grow(1.0)
        .min_w(0.0)
        .font(shared.caption_style(italic))
        .color(settings.text_color_value())
}

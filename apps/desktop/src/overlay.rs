use rune::{
    Align, Availability, Cx, DisplayTarget, Drag, El, KeyPolicy, OverlayCapabilities, OverlayInput,
    OverlayOptions, OverlayPlacement, OverlaySpec, OverlaySupport, Phase, ScreenEdge, ScrollSpec,
    TextHighlight, Tx, col, el, text,
};

use crate::app::{Shared, State};
use crate::settings::{
    CaptionMode, OverlayAnchor, OverlayLayout, OverlayShadow, OverlayStyle, Settings,
};

/// Caption block size limits, shared by the drag, the grip and the Settings sliders.
pub const MIN_SIZE: (f32, f32) = (240.0, 80.0);
pub const MAX_SIZE: (f32, f32) = (1600.0, 600.0);
const MARGIN: f32 = 24.0;
const GRIP: f32 = 16.0;

/// What the Rune overlay backend supports on this display, filled after the first show.
#[derive(Default)]
pub struct Status {
    pub availability: Option<Availability>,
    pub capabilities: Option<OverlayCapabilities>,
    pub failure: Option<String>,
}

pub fn configured(settings: &Settings) -> rune::OverlaySpec<State> {
    OverlaySpec::new(
        "santhra-captions",
        (settings.overlay_width, settings.overlay_height),
        view_overlay,
    )
    .options(OverlayOptions {
        placement: Some(OverlayPlacement::FullScreen),
        display: DisplayTarget::Primary,
        keys: KeyPolicy::None,
        input: input_for(settings.overlay_click_through),
        ..Default::default()
    })
    .setup(crate::app::setup)
    .poll(crate::app::poll_readonly)
    .on_created(note_created)
    .on_availability(note_availability)
}

pub fn anchor_placement(anchor: OverlayAnchor) -> OverlayPlacement {
    let (edge, align) = match anchor {
        OverlayAnchor::TopLeft => (ScreenEdge::Top, Align::Start),
        OverlayAnchor::TopCenter => (ScreenEdge::Top, Align::Center),
        OverlayAnchor::TopRight => (ScreenEdge::Top, Align::End),
        OverlayAnchor::BottomLeft => (ScreenEdge::Bottom, Align::Start),
        OverlayAnchor::BottomCenter => (ScreenEdge::Bottom, Align::Center),
        OverlayAnchor::BottomRight => (ScreenEdge::Bottom, Align::End),
    };
    OverlayPlacement::Edge {
        edge,
        margin: MARGIN,
        align,
        inset: MARGIN,
    }
}

/// The overlay's top-left in display points, mirroring Rune's edge geometry.
pub fn origin_of(placement: OverlayPlacement, size: (f32, f32), area: (f32, f32)) -> (f32, f32) {
    let (w, h) = size;
    match placement {
        OverlayPlacement::Edge {
            edge,
            margin,
            align,
            inset,
        } => match edge {
            ScreenEdge::Top | ScreenEdge::Bottom => (
                match align {
                    Align::Start => inset,
                    Align::Center => (area.0 - w) / 2.0,
                    Align::End => area.0 - w - inset,
                },
                if edge == ScreenEdge::Top {
                    margin
                } else {
                    area.1 - h - margin
                },
            ),
            ScreenEdge::Left | ScreenEdge::Right => (
                if edge == ScreenEdge::Left {
                    margin
                } else {
                    area.0 - w - margin
                },
                match align {
                    Align::Start => inset,
                    Align::Center => (area.1 - h) / 2.0,
                    Align::End => area.1 - h - inset,
                },
            ),
        },
        _ => (0.0, 0.0),
    }
}

/// The caption block's top-left: the dragged position, else the anchor preset, clamped.
pub fn block_origin(settings: &Settings, size: (f32, f32), area: (f32, f32)) -> (f32, f32) {
    let origin = match settings.overlay_pos {
        Some([x, y]) => (x, y),
        None => origin_of(anchor_placement(settings.overlay_anchor), size, area),
    };
    clamp_origin(origin, size, area)
}

pub fn clamp_origin(origin: (f32, f32), size: (f32, f32), area: (f32, f32)) -> (f32, f32) {
    (
        origin.0.clamp(0.0, (area.0 - size.0).max(0.0)),
        origin.1.clamp(0.0, (area.1 - size.1).max(0.0)),
    )
}

/// The origin after dragging by `delta` from `start`.
pub fn moved_origin(
    start: (f32, f32),
    delta: (f32, f32),
    size: (f32, f32),
    area: (f32, f32),
) -> (f32, f32) {
    clamp_origin((start.0 + delta.0, start.1 + delta.1), size, area)
}

/// The block size after a grip drag: grows right/down from `origin`, within the display.
pub fn resized_size(
    start: (f32, f32),
    delta: (f32, f32),
    origin: (f32, f32),
    area: (f32, f32),
) -> (f32, f32) {
    let width = (start.0 + delta.0)
        .clamp(MIN_SIZE.0, MAX_SIZE.0)
        .min((area.0 - origin.0).max(MIN_SIZE.0));
    let height = (start.1 + delta.1)
        .clamp(MIN_SIZE.1, MAX_SIZE.1)
        .min((area.1 - origin.1).max(MIN_SIZE.1));
    (width, height)
}

/// Logical size of the primary display, for positioning and clamping.
pub fn display_area() -> Option<(f32, f32)> {
    let displays = rune::displays();
    let display = displays
        .iter()
        .find(|display| display.primary)
        .or_else(|| displays.first())?;
    let scale = if display.scale > 0.0 {
        display.scale as f32
    } else {
        1.0
    };
    Some((display.size.0 as f32 / scale, display.size.1 as f32 / scale))
}

fn on_move_drag(_: &mut State, d: &mut Drag, _: &mut Tx) {
    let shared = Shared::get();
    let settings = shared.settings();
    let size = (settings.overlay_width, settings.overlay_height);
    let Some(area) = display_area() else {
        return;
    };
    match d.phase {
        Phase::Down => {
            let origin = block_origin(&settings, size, area);
            let had = settings.overlay_pos.is_some() as u8 as f32;
            d.set_data_rect([origin.0, origin.1, had, 0.0]);
        }
        Phase::Move => {
            let [start_x, start_y, ..] = d.data_rect();
            let (x, y) = moved_origin((start_x, start_y), (d.dx, d.dy), size, area);
            shared.settings.lock().unwrap().overlay_pos = Some([x, y]);
            shared.publish();
        }
        Phase::Up => {
            if d.cancelled() {
                let [start_x, start_y, had, _] = d.data_rect();
                shared.settings.lock().unwrap().overlay_pos =
                    (had > 0.5).then_some([start_x, start_y]);
                shared.publish();
                return;
            }
            shared.save_settings();
        }
    }
}

fn on_resize_drag(_: &mut State, d: &mut Drag, _: &mut Tx) {
    let shared = Shared::get();
    let settings = shared.settings();
    let size = (settings.overlay_width, settings.overlay_height);
    let Some(area) = display_area() else {
        return;
    };
    match d.phase {
        Phase::Down => {
            let origin = block_origin(&settings, size, area);
            d.data = settings.overlay_pos.is_some() as u8 as f32;
            d.set_data_rect([size.0, size.1, origin.0, origin.1]);
        }
        Phase::Move => {
            let [start_w, start_h, x, y] = d.data_rect();
            let (width, height) = resized_size((start_w, start_h), (d.dx, d.dy), (x, y), area);
            {
                let mut settings = shared.settings.lock().unwrap();
                settings.overlay_width = width;
                settings.overlay_height = height;
                settings.overlay_pos = Some([x, y]);
            }
            shared.publish();
        }
        Phase::Up => {
            if d.cancelled() {
                let [start_w, start_h, x, y] = d.data_rect();
                let had = d.data > 0.5;
                let mut settings = shared.settings.lock().unwrap();
                settings.overlay_width = start_w;
                settings.overlay_height = start_h;
                settings.overlay_pos = had.then_some([x, y]);
                drop(settings);
                shared.publish();
                return;
            }
            shared.save_settings();
        }
    }
}

pub fn input_for(click_through: bool) -> OverlayInput {
    if click_through {
        OverlayInput::None
    } else {
        OverlayInput::Regions
    }
}

/// One line for the Settings card, driven by what the backend reports.
pub fn status_text(status: &Status) -> String {
    if status.availability == Some(Availability::Unavailable) {
        return match &status.failure {
            Some(failure) => crate::i18n::tf!("overlay_unavailable_error", &[("error", failure)]),
            None => crate::i18n::t!("overlay_unavailable").into(),
        };
    }
    let Some(caps) = status.capabilities else {
        return crate::i18n::t!("overlay_backend_unknown").into();
    };
    let mut missing = Vec::new();
    for (label, support) in [
        (crate::i18n::t!("cap_placement"), caps.placement),
        (crate::i18n::t!("cap_always_on_top"), caps.always_on_top),
        (crate::i18n::t!("cap_click_through"), caps.click_through),
    ] {
        if support == OverlaySupport::Unsupported {
            missing.push(crate::i18n::tf!(
                "overlay_unsupported_item",
                &[("item", &label)]
            ));
        }
    }
    if missing.is_empty() {
        crate::i18n::t!("overlay_backend_supported").into()
    } else {
        crate::i18n::tf!("overlay_backend_missing", &[("items", &missing.join(", "))])
    }
}

fn note_created(created: rune::OverlayCreated) {
    let shared = Shared::get();
    shared.overlay_status.lock().unwrap().capabilities = Some(created.capabilities);
    shared.publish();
}

fn note_availability(_: &mut State, availability: Availability, _: &mut Tx) {
    let shared = Shared::get();
    let handle = shared.overlay.lock().unwrap().clone();
    let failure = handle.as_ref().and_then(|handle| handle.failure());
    {
        let mut status = shared.overlay_status.lock().unwrap();
        status.availability = Some(availability);
        status.failure = failure;
    }
    shared.publish();
}

pub fn view_overlay(_: &State, _: &mut Cx<State>) -> El {
    let shared = Shared::get();
    let settings = shared.settings();
    let snapshot = shared.snapshot.lock().unwrap().clone();
    let translated_mode =
        settings.translation_enabled && settings.caption_mode != CaptionMode::Original;

    let mut body = col().w_full().min_w(0.0).px(18.0).py(14.0).gap(6.0);
    let partial_shown = settings.show_partial && !snapshot.partial.is_empty();
    let finals = &snapshot.finals[final_range(
        settings.overlay_layout,
        snapshot.finals.len(),
        partial_shown,
        settings.max_lines,
    )];
    if finals.is_empty() && !partial_shown {
        let placeholder = crate::i18n::t!("no_captions_yet");
        let font = caption_text_style(shared.caption_style(false), settings.overlay_style);
        let placeholder_el = text(placeholder)
            .wrap_anywhere()
            .shrink()
            .grow(1.0)
            .min_w(0.0)
            .font(font)
            .color(settings.text_color_value().alpha(0.72));
        body = body.child(apply_text_highlight(
            placeholder_el,
            placeholder,
            font.size,
            &settings,
            true,
        ));
    } else {
        for line in finals {
            let content = if translated_mode {
                line.translated_text.as_deref().unwrap_or(&line.text)
            } else {
                &line.text
            };
            body = body.child(caption(content, shared, &settings, false));
        }
        if partial_shown {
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

    let size = (settings.overlay_width, settings.overlay_height);
    let origin = display_area()
        .map(|area| block_origin(&settings, size, area))
        .or_else(|| settings.overlay_pos.map(|[x, y]| (x, y)))
        .unwrap_or((0.0, 0.0));

    let highlight_mode = settings.overlay_style == OverlayStyle::TextHighlight;
    let grip = if settings.overlay_click_through {
        el()
    } else {
        let mut grip_el = rune::row()
            .key("overlay-grip")
            .size(GRIP, GRIP)
            .pin(None, None, Some(4.0), Some(4.0))
            .center()
            .radius(4.0)
            .hit()
            .on_drag(on_resize_drag)
            .child(
                rune::icon(&rune_kit::glyphs::RESIZE_GRIP, 12.0)
                    .color(settings.text_color_value().alpha(0.32)),
            );
        if highlight_mode {
            grip_el = grip_el.group_opacity(0.0, 1.0);
        }
        grip_el
    };

    let scroll_viewport = col()
        .key("overlay-scroll")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .min_w(0.0)
        .scroll(ScrollSpec::stick_bottom())
        .clip_rounded(14.0)
        // The focusable scroll viewport can be the press target instead of the block.
        .on_drag(on_move_drag)
        .child(body);

    let mut block = col()
        .key("overlay-caption")
        .absolute(origin.0, origin.1)
        .w(size.0)
        .h(size.1)
        .radius(14.0);

    match settings.overlay_style {
        OverlayStyle::Card => {
            block = block
                .fill(settings.background_color_value())
                .border(1.0, settings.text_color_value().alpha(0.14));
            if settings.overlay_frosted && settings.overlay_opacity < 0.99 {
                block = block.backdrop_blur(12.0);
            }
        }
        OverlayStyle::TextHighlight => {
            if !settings.overlay_click_through {
                block = block
                    .hover_group_pointer()
                    .border(1.0, rune::Color::TRANSPARENT)
                    .hover_border(settings.text_color_value().alpha(0.24))
                    .press_border(settings.text_color_value().alpha(0.35));
            }
        }
    }

    let block = block
        .hit()
        .on_drag(on_move_drag)
        .child(scroll_viewport)
        .child(grip);

    col().key("overlay").w_full().h_full().child(block)
}

pub(crate) fn highlight_metrics(font_size: f32) -> (f32, f32, f32) {
    let pad = (font_size * 0.18).clamp(3.5, 5.0);
    let vpad = (font_size * 0.16).clamp(2.5, 5.0);
    let radius = (font_size * 0.22).clamp(4.0, 8.0);
    (pad, vpad, radius)
}

pub(crate) fn caption_text_style(base: rune::TextStyle, style: OverlayStyle) -> rune::TextStyle {
    match style {
        OverlayStyle::Card => base,
        OverlayStyle::TextHighlight => {
            let (_, vpad, _) = highlight_metrics(base.size);
            let lh = (base.size * 1.56).max(base.size + 2.0 * vpad + 4.0).round();
            base.lh(lh)
        }
    }
}

pub(crate) fn apply_text_highlight(
    el: El,
    content: &str,
    font_size: f32,
    settings: &Settings,
    italic: bool,
) -> El {
    if settings.overlay_style != OverlayStyle::TextHighlight || content.trim().is_empty() {
        return el;
    }
    let mut bg = settings.highlight_color_value();
    if italic {
        bg = bg.alpha(bg.a * 0.90);
    }
    let (pad, vpad, radius) = highlight_metrics(font_size);
    el.text_highlight(
        TextHighlight::new(0..content.len(), bg)
            .pad(pad)
            .vpad(vpad)
            .radius(radius),
    )
}

fn caption(content: &str, shared: &Shared, settings: &Settings, italic: bool) -> El {
    let ink = if italic {
        settings.text_color_value().alpha(0.82)
    } else {
        settings.text_color_value()
    };
    let font = caption_text_style(shared.caption_style(italic), settings.overlay_style);
    let el = text(content.to_owned())
        .wrap_anywhere()
        .max_lines(settings.max_lines.max(1))
        .elide_head()
        .shrink()
        .grow(1.0)
        .min_w(0.0)
        .font(font)
        .color(ink);
    let el = match shadow_spec(settings.overlay_shadow) {
        Some((dx, dy, blur)) => el.text_shadow(dx, dy, blur, shadow_color()),
        None => el,
    };
    apply_text_highlight(el, content, font.size, settings, italic)
}

pub(crate) fn shadow_spec(shadow: OverlayShadow) -> Option<(f32, f32, f32)> {
    match shadow {
        OverlayShadow::Off => None,
        OverlayShadow::Soft => Some((0.0, 1.0, 3.0)),
        OverlayShadow::Strong => Some((0.0, 2.0, 6.0)),
    }
}

pub(crate) fn shadow_color() -> rune::Color {
    rune::color::hex("#000000B3").unwrap_or(rune::Color::BLACK)
}

/// Which finals the layout shows: up to `max_lines` in Full mode, the newest one in Compact,
/// or none while a partial is visible in LastLine.
fn final_range(
    layout: OverlayLayout,
    len: usize,
    partial_shown: bool,
    max_lines: usize,
) -> std::ops::Range<usize> {
    match layout {
        OverlayLayout::Full => {
            if max_lines == 0 {
                0..len
            } else {
                let keep = max_lines.saturating_sub(usize::from(partial_shown));
                len.saturating_sub(keep)..len
            }
        }
        OverlayLayout::Compact => len.saturating_sub(1)..len,
        OverlayLayout::LastLine if partial_shown => 0..0,
        OverlayLayout::LastLine => len.saturating_sub(1)..len,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn edge(anchor: OverlayAnchor) -> (ScreenEdge, Align) {
        match anchor_placement(anchor) {
            OverlayPlacement::Edge { edge, align, .. } => (edge, align),
            other => panic!("expected edge placement, got {other:?}"),
        }
    }

    #[test]
    fn anchors_map_to_edges_and_alignment() {
        assert_eq!(
            edge(OverlayAnchor::TopLeft),
            (ScreenEdge::Top, Align::Start)
        );
        assert_eq!(
            edge(OverlayAnchor::TopCenter),
            (ScreenEdge::Top, Align::Center)
        );
        assert_eq!(edge(OverlayAnchor::TopRight), (ScreenEdge::Top, Align::End));
        assert_eq!(
            edge(OverlayAnchor::BottomLeft),
            (ScreenEdge::Bottom, Align::Start)
        );
        assert_eq!(
            edge(OverlayAnchor::BottomCenter),
            (ScreenEdge::Bottom, Align::Center)
        );
        assert_eq!(
            edge(OverlayAnchor::BottomRight),
            (ScreenEdge::Bottom, Align::End)
        );
    }

    #[test]
    fn click_through_selects_passthrough_input() {
        assert_eq!(input_for(true), OverlayInput::None);
        assert_eq!(input_for(false), OverlayInput::Regions);
    }

    #[test]
    fn anchors_map_to_origins() {
        let size = (480.0, 180.0);
        let area = (1366.0, 768.0);
        let cases = [
            (OverlayAnchor::TopLeft, (24.0, 24.0)),
            (OverlayAnchor::TopCenter, (443.0, 24.0)),
            (OverlayAnchor::TopRight, (862.0, 24.0)),
            (OverlayAnchor::BottomLeft, (24.0, 564.0)),
            (OverlayAnchor::BottomCenter, (443.0, 564.0)),
            (OverlayAnchor::BottomRight, (862.0, 564.0)),
        ];
        for (anchor, origin) in cases {
            assert_eq!(origin_of(anchor_placement(anchor), size, area), origin);
        }
    }

    fn settings_with_pos(pos: [f32; 2]) -> Settings {
        Settings {
            overlay_anchor: OverlayAnchor::BottomCenter,
            overlay_pos: Some(pos),
            ..Default::default()
        }
    }

    #[test]
    fn custom_position_overrides_the_anchor() {
        let size = (480.0, 180.0);
        let area = (1366.0, 768.0);
        assert_eq!(
            block_origin(&settings_with_pos([100.0, 300.0]), size, area),
            (100.0, 300.0)
        );
        assert_eq!(
            block_origin(&settings_with_pos([5000.0, 5000.0]), size, area),
            (886.0, 588.0)
        );
        let preset = Settings {
            overlay_pos: None,
            ..settings_with_pos([100.0, 300.0])
        };
        assert_eq!(block_origin(&preset, size, area), (443.0, 564.0));
    }

    #[test]
    fn move_keeps_the_block_on_screen() {
        let size = (480.0, 180.0);
        let area = (1366.0, 768.0);
        assert_eq!(
            moved_origin((443.0, 564.0), (10.0, -20.0), size, area),
            (453.0, 544.0)
        );
        assert_eq!(
            moved_origin((443.0, 564.0), (5000.0, 5000.0), size, area),
            (886.0, 588.0)
        );
        assert_eq!(
            moved_origin((443.0, 564.0), (-5000.0, -5000.0), size, area),
            (0.0, 0.0)
        );
    }

    #[test]
    fn resize_grows_within_limits_and_display() {
        let area = (1366.0, 768.0);
        assert_eq!(
            resized_size((480.0, 180.0), (100.0, 50.0), (24.0, 24.0), area),
            (580.0, 230.0)
        );
        assert_eq!(
            resized_size((480.0, 180.0), (5000.0, 0.0), (443.0, 564.0), area),
            (923.0, 180.0)
        );
        assert_eq!(
            resized_size((480.0, 180.0), (0.0, 5000.0), (443.0, 564.0), area),
            (480.0, 204.0)
        );
        assert_eq!(
            resized_size((480.0, 180.0), (-5000.0, -5000.0), (24.0, 24.0), area),
            (240.0, 80.0)
        );
        assert_eq!(
            resized_size((480.0, 180.0), (5000.0, 5000.0), (0.0, 0.0), area),
            (1366.0, 600.0)
        );
    }

    #[test]
    fn layouts_select_final_lines() {
        assert_eq!(final_range(OverlayLayout::Full, 3, true, 5), 0..3);
        assert_eq!(final_range(OverlayLayout::Full, 5, true, 3), 3..5);
        assert_eq!(final_range(OverlayLayout::Full, 5, false, 3), 2..5);
        assert_eq!(final_range(OverlayLayout::Full, 3, true, 1), 3..3);
        assert_eq!(final_range(OverlayLayout::Compact, 3, false, 2), 2..3);
        assert_eq!(final_range(OverlayLayout::Compact, 0, true, 2), 0..0);
        assert_eq!(final_range(OverlayLayout::LastLine, 3, true, 2), 0..0);
        assert_eq!(final_range(OverlayLayout::LastLine, 3, false, 2), 2..3);
        assert_eq!(final_range(OverlayLayout::LastLine, 0, false, 2), 0..0);
    }

    #[test]
    fn shadow_presets_scale() {
        assert_eq!(shadow_spec(OverlayShadow::Off), None);
        assert_eq!(shadow_spec(OverlayShadow::Soft), Some((0.0, 1.0, 3.0)));
        assert_eq!(shadow_spec(OverlayShadow::Strong), Some((0.0, 2.0, 6.0)));
    }

    #[test]
    fn status_reports_backend_capabilities() {
        let supported = OverlayCapabilities {
            placement: OverlaySupport::Supported,
            always_on_top: OverlaySupport::Supported,
            click_through: OverlaySupport::Supported,
            ..Default::default()
        };
        let mut status = Status {
            capabilities: Some(supported),
            ..Default::default()
        };
        assert!(status_text(&status).contains("supported"));

        status.capabilities = Some(OverlayCapabilities {
            placement: OverlaySupport::Unsupported,
            ..supported
        });
        assert!(status_text(&status).contains("placement unsupported"));

        status.availability = Some(Availability::Unavailable);
        status.failure = Some("no layer-shell".into());
        assert_eq!(status_text(&status), "Overlay unavailable: no layer-shell");
    }

    #[test]
    fn highlight_metrics_and_line_height_prevent_line_overlap() {
        for size in [12.0_f32, 32.0, 72.0] {
            let (pad, vpad, radius) = highlight_metrics(size);
            assert!((3.5..=5.0).contains(&pad), "size={size} pad={pad}");
            assert!((2.5..=5.0).contains(&vpad), "size={size} vpad={vpad}");
            assert!((4.0..=8.0).contains(&radius), "size={size} radius={radius}");

            let base = rune::TextStyle::new(size, 500.0);
            let card_style = caption_text_style(base, OverlayStyle::Card);
            assert_eq!(card_style, base);

            let hl_style = caption_text_style(base, OverlayStyle::TextHighlight);
            assert!(
                hl_style.line_height > size + 2.0 * vpad,
                "size={size} lh={} vpad={vpad}",
                hl_style.line_height
            );
        }
    }

    #[test]
    fn text_highlight_paints_visible_rect_independent_of_card_opacity_and_has_no_resting_border() {
        let settings = Settings {
            overlay_style: OverlayStyle::TextHighlight,
            overlay_opacity: 0.1,
            highlight_color: "#0B1B33FF".into(),
            highlight_opacity: 0.85,
            overlay_click_through: false,
            font_size: 12.0,
            ..Default::default()
        };
        let mut rt = rune::Runtime::new(
            settings,
            |settings: &Settings, _| {
                let sample = "Hello highlighted captions";
                let font =
                    caption_text_style(rune::TextStyle::new(12.0, 500.0), settings.overlay_style);
                let caption_el = apply_text_highlight(
                    text(sample)
                        .wrap_anywhere()
                        .max_lines(2)
                        .elide_head()
                        .shrink()
                        .grow(1.0)
                        .min_w(0.0)
                        .font(font)
                        .color(settings.text_color_value()),
                    sample,
                    font.size,
                    settings,
                    false,
                );
                let block = col()
                    .w(420.0)
                    .h(120.0)
                    .radius(14.0)
                    .hover_group_pointer()
                    .border(1.0, rune::Color::TRANSPARENT)
                    .hover_border(settings.text_color_value().alpha(0.24))
                    .hit()
                    .child(col().w_full().px(18.0).py(14.0).child(caption_el));
                col().w_full().h_full().child(block)
            },
            (460.0, 160.0),
            rune::Env::new(true, 1.0),
        );
        rt.frame(0.0);

        let visible_highlights = rt
            .instances
            .iter()
            .filter(|inst| inst.params[1] == 0.0 && inst.fill[3] >= 0.80)
            .count();
        assert!(
            visible_highlights >= 1,
            "expected at least one visible highlight rect (>=0.80 alpha), got instances: {:?}",
            rt.instances
                .iter()
                .map(|i| (i.params[1], i.rect, i.fill, i.border))
                .collect::<Vec<_>>()
        );

        let visible_borders = rt
            .instances
            .iter()
            .filter(|inst| inst.border[3] > 0.0)
            .count();
        assert_eq!(
            visible_borders, 0,
            "text highlight overlay must not paint a border while not hovered"
        );
    }
}

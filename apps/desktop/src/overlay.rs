use std::time::Duration;

use rune::{
    Align, Availability, Cx, DisplayTarget, Drag, El, GrowthSpec, KeyPolicy, OverlayCapabilities,
    OverlayInput, OverlayOptions, OverlayPlacement, OverlaySpec, OverlaySupport, Phase, ScreenEdge,
    ScrollSpec, TextHighlight, Tx, col, el, text,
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
const EDGE_PUSH_PT: f32 = 32.0;
const EDGE_POINTER_MARGIN: f32 = 12.0;
const EDGE_MIN_DRAG: f32 = 8.0;
const NEIGHBOR_GAP_MAX: f64 = 64.0;
const NEIGHBOR_EDGE_TOLERANCE: f64 = 8.0;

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
        display: display_target_for(settings, &rune::displays()),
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

/// Stable identifier for persisting a monitor selection in `Settings::overlay_display`.
pub fn display_key(display: &rune::Display, index: usize) -> String {
    display
        .name
        .as_deref()
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .map(str::to_owned)
        .unwrap_or_else(|| format!("display-{index}"))
}

/// Logical size of a display in points.
pub fn logical_size(display: &rune::Display) -> (f32, f32) {
    let scale = if display.scale > 0.0 && display.scale.is_finite() {
        display.scale as f32
    } else {
        1.0
    };
    (display.size.0 as f32 / scale, display.size.1 as f32 / scale)
}

/// Candidate display indices that could host the overlay right now.
///
/// When `overlay_display` is unset and no OS primary monitor is reported (Wayland),
/// `actual_area` narrows candidates by matching the live surface's logical size.
fn active_display_candidates(
    settings: &Settings,
    displays: &[rune::Display],
    actual_area: Option<(f32, f32)>,
) -> Vec<usize> {
    if displays.is_empty() {
        return Vec::new();
    }
    if let Some(selected) = settings.overlay_display.as_deref()
        && let Some(idx) = displays
            .iter()
            .enumerate()
            .position(|(i, d)| display_key(d, i) == selected)
    {
        return vec![idx];
    }
    if let Some((aw, ah)) = actual_area {
        let matched: Vec<usize> = displays
            .iter()
            .enumerate()
            .filter_map(|(idx, disp)| {
                let (dw, dh) = logical_size(disp);
                ((dw - aw).abs() <= 2.0 && (dh - ah).abs() <= 2.0).then_some(idx)
            })
            .collect();
        if !matched.is_empty() {
            return matched;
        }
    }
    if let Some(primary) = displays.iter().position(|display| display.primary) {
        return vec![primary];
    }
    (0..displays.len()).collect()
}

/// Index into `displays` of the monitor currently targeted by `settings`.
pub fn active_display_index(
    settings: &Settings,
    displays: &[rune::Display],
    actual_area: Option<(f32, f32)>,
) -> Option<usize> {
    let candidates = active_display_candidates(settings, displays, actual_area);
    if candidates.len() == 1 {
        return Some(candidates[0]);
    }
    candidates
        .iter()
        .copied()
        .find(|&idx| displays[idx].primary)
        .or_else(|| candidates.first().copied())
}

/// Resolves `settings.overlay_display` into a Rune [`DisplayTarget`].
pub fn display_target_for(settings: &Settings, displays: &[rune::Display]) -> DisplayTarget {
    match settings.overlay_display.as_deref() {
        None => DisplayTarget::Primary,
        Some(selected) => displays
            .iter()
            .enumerate()
            .find(|(i, d)| display_key(d, *i) == selected)
            .and_then(|(_, d)| d.id.clone())
            .map(DisplayTarget::Id)
            .unwrap_or(DisplayTarget::Primary),
    }
}

/// Logical size of the active overlay display, using the cached display list (no Wayland
/// roundtrips on render frames).
pub fn display_area_for(settings: &Settings) -> Option<(f32, f32)> {
    let shared = Shared::get();
    let displays = shared.displays();
    let idx = active_display_index(settings, &displays, shared.overlay_area())?;
    Some(logical_size(&displays[idx]))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum EdgeDir {
    Left,
    Right,
    Top,
    Bottom,
}

fn display_scales(display: &rune::Display) -> ((f32, f32), [f64; 4], f64, f64) {
    let (w, h) = logical_size(display);
    let nb = display.native_bounds();
    let sx = if w > 0.0 { nb[2] / f64::from(w) } else { 1.0 };
    let sy = if h > 0.0 { nb[3] / f64::from(h) } else { 1.0 };
    ((w, h), nb, sx, sy)
}

fn find_adjacent_display(
    displays: &[rune::Display],
    current_idx: usize,
    dir: EdgeDir,
    probe: (f64, f64),
) -> Option<usize> {
    let cnb = displays.get(current_idx)?.native_bounds();
    let mut best: Option<(usize, f64)> = None;
    for (idx, disp) in displays.iter().enumerate() {
        if idx == current_idx {
            continue;
        }
        let tnb = disp.native_bounds();
        let gap = match dir {
            EdgeDir::Right => tnb[0] - (cnb[0] + cnb[2]),
            EdgeDir::Left => cnb[0] - (tnb[0] + tnb[2]),
            EdgeDir::Bottom => tnb[1] - (cnb[1] + cnb[3]),
            EdgeDir::Top => cnb[1] - (tnb[1] + tnb[3]),
        };
        if !(-NEIGHBOR_EDGE_TOLERANCE..=NEIGHBOR_GAP_MAX).contains(&gap) {
            continue;
        }
        let dist_sq = rect_distance_sq(tnb, probe.0, probe.1);
        if best.is_none_or(|(_, prev)| dist_sq < prev) {
            best = Some((idx, dist_sq));
        }
    }
    best.map(|(idx, _)| idx)
}

/// Geometry of an active caption move drag on the current display.
#[derive(Clone, Copy, Debug)]
pub struct DragSample {
    pub unclamped_origin: (f32, f32),
    pub pointer: [f32; 2],
    pub size: (f32, f32),
    pub delta: (f32, f32),
}

/// Detects an active edge push during `Phase::Move` so dragging toward an adjacent monitor
/// transfers the overlay before Wayland's `wl_pointer.leave` ends surface input.
pub fn edge_push_transfer(
    displays: &[rune::Display],
    current_idx: usize,
    sample: DragSample,
) -> Option<(usize, (f32, f32))> {
    if displays.len() < 2 {
        return None;
    }
    let DragSample {
        unclamped_origin,
        pointer,
        size,
        delta,
    } = sample;
    let current = displays.get(current_idx)?;
    let ((cw, ch), cnb, cx_scale, cy_scale) = display_scales(current);

    let push_right = delta.0 >= EDGE_MIN_DRAG
        && ((unclamped_origin.0 + size.0) - cw >= EDGE_PUSH_PT
            || pointer[0] >= cw - EDGE_POINTER_MARGIN);
    let push_left = delta.0 <= -EDGE_MIN_DRAG
        && (-unclamped_origin.0 >= EDGE_PUSH_PT || pointer[0] <= EDGE_POINTER_MARGIN);
    let push_bottom = delta.1 >= EDGE_MIN_DRAG
        && ((unclamped_origin.1 + size.1) - ch >= EDGE_PUSH_PT
            || pointer[1] >= ch - EDGE_POINTER_MARGIN);
    let push_top = delta.1 <= -EDGE_MIN_DRAG
        && (-unclamped_origin.1 >= EDGE_PUSH_PT || pointer[1] <= EDGE_POINTER_MARGIN);

    let dir = if push_right {
        EdgeDir::Right
    } else if push_left {
        EdgeDir::Left
    } else if push_bottom {
        EdgeDir::Bottom
    } else if push_top {
        EdgeDir::Top
    } else {
        return None;
    };

    let center_x = (unclamped_origin.0 + size.0 * 0.5).clamp(0.0, cw);
    let center_y = (unclamped_origin.1 + size.1 * 0.5).clamp(0.0, ch);
    let probe = match dir {
        EdgeDir::Right => (
            cnb[0] + cnb[2] + 4.0,
            cnb[1] + f64::from(center_y) * cy_scale,
        ),
        EdgeDir::Left => (cnb[0] - 4.0, cnb[1] + f64::from(center_y) * cy_scale),
        EdgeDir::Bottom => (
            cnb[0] + f64::from(center_x) * cx_scale,
            cnb[1] + cnb[3] + 4.0,
        ),
        EdgeDir::Top => (cnb[0] + f64::from(center_x) * cx_scale, cnb[1] - 4.0),
    };

    let target_idx = find_adjacent_display(displays, current_idx, dir, probe)?;
    let ((tw, th), tnb, tx_scale, ty_scale) = display_scales(&displays[target_idx]);

    let mapped_x = ((probe.0 - tnb[0]) / tx_scale) as f32;
    let mapped_y = ((probe.1 - tnb[1]) / ty_scale) as f32;
    let landing = match dir {
        EdgeDir::Right => (MARGIN, mapped_y - size.1 * 0.5),
        EdgeDir::Left => ((tw - size.0 - MARGIN).max(0.0), mapped_y - size.1 * 0.5),
        EdgeDir::Bottom => (mapped_x - size.0 * 0.5, MARGIN),
        EdgeDir::Top => (mapped_x - size.0 * 0.5, (th - size.1 - MARGIN).max(0.0)),
    };
    Some((target_idx, clamp_origin(landing, size, (tw, th))))
}

/// Edge-push transfer that also resolves ambiguous equal-resolution Wayland monitors when
/// `settings.overlay_display` has not been persisted yet: if `current_idx` has no neighbor in the
/// pushed direction, checks whether exactly one equal-sized candidate display does.
pub fn edge_push_transfer_for_settings(
    settings: &Settings,
    displays: &[rune::Display],
    actual_area: Option<(f32, f32)>,
    current_idx: usize,
    sample: DragSample,
) -> Option<(usize, (f32, f32))> {
    if let Some(result) = edge_push_transfer(displays, current_idx, sample) {
        return Some(result);
    }
    if settings.overlay_display.is_some() {
        return None;
    }
    let candidates = active_display_candidates(settings, displays, actual_area);
    if candidates.len() < 2 {
        return None;
    }
    let mut matched: Option<(usize, (f32, f32))> = None;
    for candidate_idx in candidates {
        if candidate_idx == current_idx {
            continue;
        }
        if let Some(result) = edge_push_transfer(displays, candidate_idx, sample) {
            if matched.is_some() {
                return None;
            }
            matched = Some(result);
        }
    }
    matched
}

/// Transfers a drag using an absolute physical desktop pointer coordinate (X11/Windows/macOS).
fn transfer_screen_point_to_display(
    displays: &[rune::Display],
    current_idx: usize,
    screen_px: (i32, i32),
    size: (f32, f32),
) -> Option<(usize, (f32, f32))> {
    if displays.len() < 2 {
        return None;
    }
    let (px, py) = (f64::from(screen_px.0), f64::from(screen_px.1));
    let mut best: Option<(usize, f64)> = None;
    for (idx, disp) in displays.iter().enumerate() {
        let b = [
            f64::from(disp.position.0),
            f64::from(disp.position.1),
            f64::from(disp.size.0),
            f64::from(disp.size.1),
        ];
        let d_sq = rect_distance_sq(b, px, py);
        if best.is_none_or(|(_, prev)| d_sq < prev) {
            best = Some((idx, d_sq));
        }
    }
    let (target_idx, _) = best?;
    if target_idx == current_idx {
        return None;
    }
    let target = &displays[target_idx];
    let (tw, th) = logical_size(target);
    let scale = if target.scale > 0.0 && target.scale.is_finite() {
        target.scale
    } else {
        1.0
    };
    let local_x = ((px - f64::from(target.position.0)) / scale) as f32;
    let local_y = ((py - f64::from(target.position.1)) / scale) as f32;
    Some((
        target_idx,
        clamp_origin(
            (local_x - size.0 * 0.5, local_y - size.1 * 0.5),
            size,
            (tw, th),
        ),
    ))
}

fn rect_distance_sq(bounds: [f64; 4], x: f64, y: f64) -> f64 {
    let cx = x.clamp(bounds[0], bounds[0] + bounds[2]);
    let cy = y.clamp(bounds[1], bounds[1] + bounds[3]);
    let dx = x - cx;
    let dy = y - cy;
    dx * dx + dy * dy
}

/// If a dragged caption block's center crossed out of `displays[current_idx]` toward another
/// display, returns `(target_idx, clamped_local_origin)` on that target display.
pub fn transfer_drag_to_display(
    displays: &[rune::Display],
    current_idx: usize,
    unclamped_origin: (f32, f32),
    size: (f32, f32),
) -> Option<(usize, (f32, f32))> {
    if displays.len() < 2 {
        return None;
    }
    let current = displays.get(current_idx)?;
    let (cw, ch) = logical_size(current);
    let cnb = current.native_bounds();
    let cx_scale = if cw > 0.0 {
        cnb[2] / f64::from(cw)
    } else {
        1.0
    };
    let cy_scale = if ch > 0.0 {
        cnb[3] / f64::from(ch)
    } else {
        1.0
    };

    let gx = cnb[0] + f64::from(unclamped_origin.0 + size.0 * 0.5) * cx_scale;
    let gy = cnb[1] + f64::from(unclamped_origin.1 + size.1 * 0.5) * cy_scale;

    let current_dist_sq = rect_distance_sq(cnb, gx, gy);
    if current_dist_sq == 0.0 {
        return None;
    }

    let mut best: Option<(usize, f64)> = None;
    for (idx, disp) in displays.iter().enumerate() {
        if idx == current_idx {
            continue;
        }
        let d_sq = rect_distance_sq(disp.native_bounds(), gx, gy);
        if d_sq < current_dist_sq && best.is_none_or(|(_, prev)| d_sq < prev) {
            best = Some((idx, d_sq));
        }
    }

    let (target_idx, _) = best?;
    let target = &displays[target_idx];
    let (tw, th) = logical_size(target);
    let tnb = target.native_bounds();
    let tx_scale = if tw > 0.0 {
        tnb[2] / f64::from(tw)
    } else {
        1.0
    };
    let ty_scale = if th > 0.0 {
        tnb[3] / f64::from(th)
    } else {
        1.0
    };

    let local_cx = ((gx - tnb[0]) / tx_scale) as f32;
    let local_cy = ((gy - tnb[1]) / ty_scale) as f32;
    let origin = clamp_origin(
        (local_cx - size.0 * 0.5, local_cy - size.1 * 0.5),
        size,
        (tw, th),
    );
    Some((target_idx, origin))
}

fn apply_transferred_display(
    shared: &Shared,
    displays: &[rune::Display],
    target_idx: usize,
    origin: (f32, f32),
) {
    let key = display_key(&displays[target_idx], target_idx);
    let target_area = logical_size(&displays[target_idx]);
    {
        let mut lock = shared.settings.lock().unwrap();
        lock.overlay_display = Some(key);
        lock.overlay_pos = Some([origin.0, origin.1]);
    }
    shared.set_overlay_area(target_area);
    crate::apply_overlay_options();
    shared.save_settings();
}

fn on_move_drag(_: &mut State, d: &mut Drag, _: &mut Tx) {
    let shared = Shared::get();
    let settings = shared.settings();
    let size = (settings.overlay_width, settings.overlay_height);
    match d.phase {
        Phase::Down => {
            let displays = shared.refresh_displays_if_stale(Duration::from_secs(5));
            let Some(current_idx) =
                active_display_index(&settings, &displays, shared.overlay_area())
            else {
                return;
            };
            let area = shared
                .overlay_area()
                .unwrap_or_else(|| logical_size(&displays[current_idx]));
            let origin = block_origin(&settings, size, area);
            let had = settings.overlay_pos.is_some() as u8 as f32;
            d.data = 0.0;
            d.set_data_rect([origin.0, origin.1, had, current_idx as f32]);
        }
        Phase::Move => {
            if d.data > 0.5 {
                return;
            }
            let displays = shared.displays();
            let [start_x, start_y, _, idx_f] = d.data_rect();
            let current_idx = (idx_f.max(0.0) as usize).min(displays.len().saturating_sub(1));
            let Some(current_display) = displays.get(current_idx) else {
                return;
            };
            let area = shared
                .overlay_area()
                .unwrap_or_else(|| logical_size(current_display));
            let unclamped = (start_x + d.dx, start_y + d.dy);
            if let Some((target_idx, origin)) = edge_push_transfer_for_settings(
                &settings,
                &displays,
                shared.overlay_area(),
                current_idx,
                DragSample {
                    unclamped_origin: unclamped,
                    pointer: d.window_point(),
                    size,
                    delta: (d.dx, d.dy),
                },
            ) {
                d.data = 1.0;
                apply_transferred_display(shared, &displays, target_idx, origin);
                return;
            }
            let (x, y) = moved_origin((start_x, start_y), (d.dx, d.dy), size, area);
            let became_custom = {
                let mut lock = shared.settings.lock().unwrap();
                let was_none = lock.overlay_pos.is_none();
                lock.overlay_pos = Some([x, y]);
                was_none
            };
            if became_custom {
                shared.publish();
            } else {
                shared.publish_overlay();
            }
        }
        Phase::Up => {
            if d.data > 0.5 {
                return;
            }
            if d.cancelled() {
                let [start_x, start_y, had, _] = d.data_rect();
                shared.settings.lock().unwrap().overlay_pos =
                    (had > 0.5).then_some([start_x, start_y]);
                shared.publish();
                return;
            }
            let displays = shared.displays();
            let [start_x, start_y, _, idx_f] = d.data_rect();
            let current_idx = (idx_f.max(0.0) as usize).min(displays.len().saturating_sub(1));
            let unclamped = (start_x + d.dx, start_y + d.dy);
            let transferred = d
                .screen_point()
                .and_then(|pt| transfer_screen_point_to_display(&displays, current_idx, pt, size))
                .or_else(|| transfer_drag_to_display(&displays, current_idx, unclamped, size));
            if let Some((target_idx, origin)) = transferred {
                apply_transferred_display(shared, &displays, target_idx, origin);
            } else {
                shared.save_settings();
            }
        }
    }
}

fn on_resize_drag(_: &mut State, d: &mut Drag, _: &mut Tx) {
    let shared = Shared::get();
    let settings = shared.settings();
    let size = (settings.overlay_width, settings.overlay_height);
    let Some(area) = display_area_for(&settings) else {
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
            shared.publish_overlay();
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

pub fn view_overlay(_: &State, cx: &mut Cx<State>) -> El {
    let shared = Shared::get();
    let settings = shared.settings();
    let snapshot = shared.snapshot();
    let both_mode =
        settings.effective_translation_enabled() && settings.caption_mode == CaptionMode::Both;
    let translated_only = settings.effective_translation_enabled()
        && settings.caption_mode == CaptionMode::Translated;
    let font_key = {
        let font = shared.font.lock().unwrap();
        (font.family, font.size.to_bits())
    };
    let style_key = (
        settings.overlay_style == OverlayStyle::TextHighlight,
        settings.max_lines,
        match settings.overlay_shadow {
            OverlayShadow::Off => 0u8,
            OverlayShadow::Soft => 1,
            OverlayShadow::Strong => 2,
        },
        settings.text_color.as_str(),
        settings.highlight_color.as_str(),
        settings.highlight_opacity.to_bits(),
    );

    let mut body = col()
        .w_full()
        .min_w(0.0)
        .px(18.0)
        .py(14.0)
        .gap(6.0)
        .growth(GrowthSpec::default());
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
            let line_id = line.id;
            let version = (
                font_key,
                style_key,
                both_mode,
                translated_only,
                line.text.as_str(),
                line.translated_text.as_deref(),
            );
            body = body.child(
                rune::memo(format!("ov-cap-{line_id}"), version, || {
                    overlay_caption_line(
                        &line.text,
                        line.translated_text.as_deref(),
                        shared,
                        &settings,
                        both_mode,
                        translated_only,
                        false,
                    )
                })
                .key(format!("ov-cap-{line_id}")),
            );
        }
        if partial_shown {
            body = body.child(
                overlay_caption_line(
                    &snapshot.partial,
                    snapshot.partial_translation.as_deref(),
                    shared,
                    &settings,
                    both_mode,
                    translated_only,
                    true,
                )
                .key("ov-cap-partial")
                .streaming(true)
                .adaptive_stream(6.0),
            );
        }
    }

    let size = (settings.overlay_width, settings.overlay_height);
    let live_area = cx
        .layout_with("overlay", |r| (r[2], r[3]))
        .filter(|(w, h)| *w > 1.0 && *h > 1.0)
        .or_else(|| shared.overlay_area())
        .or_else(|| display_area_for(&settings));
    let origin = live_area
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

    col()
        .key("overlay")
        .w_full()
        .h_full()
        .on_layout(|_: &mut State, r| Shared::get().set_overlay_area((r[2], r[3])))
        .child(block)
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

fn overlay_caption_line(
    raw_text: &str,
    translated: Option<&str>,
    shared: &Shared,
    settings: &Settings,
    both_mode: bool,
    translated_only: bool,
    italic: bool,
) -> El {
    let source_display = || crate::captions_view::display_source_text(raw_text);
    if both_mode {
        match translated {
            Some(tr) => col()
                .w_full()
                .min_w(0.0)
                .gap(2.0)
                .child(caption_styled(
                    &source_display(),
                    shared,
                    settings,
                    italic,
                    0.72,
                    if italic { 0.62 } else { 0.68 },
                ))
                .child(caption(tr, shared, settings, italic)),
            None => caption_styled(
                &source_display(),
                shared,
                settings,
                italic,
                1.0,
                if italic { 0.68 } else { 0.72 },
            ),
        }
    } else if translated_only {
        match translated {
            Some(tr) => caption(tr, shared, settings, italic),
            None => caption_styled(
                &source_display(),
                shared,
                settings,
                italic,
                1.0,
                if italic { 0.62 } else { 0.68 },
            ),
        }
    } else {
        caption(raw_text, shared, settings, italic)
    }
}

fn caption(content: &str, shared: &Shared, settings: &Settings, italic: bool) -> El {
    caption_styled(
        content,
        shared,
        settings,
        italic,
        1.0,
        if italic { 0.82 } else { 1.0 },
    )
}

fn caption_styled(
    content: &str,
    shared: &Shared,
    settings: &Settings,
    italic: bool,
    size_scale: f32,
    alpha: f32,
) -> El {
    let ink = settings.text_color_value().alpha(alpha);
    let mut base = shared.caption_style(italic);
    if (size_scale - 1.0).abs() > f32::EPSILON {
        base.size = (base.size * size_scale).max(11.0);
        base = base.lh(base.size * 1.38);
    }
    let font = caption_text_style(base, settings.overlay_style);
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

    fn fake_display(
        raw_id: u64,
        name: Option<&str>,
        position: (i32, i32),
        size: (u32, u32),
        scale: f64,
        primary: bool,
    ) -> rune::Display {
        rune::Display {
            id: Some(rune::DisplayId::from_raw(raw_id)),
            name: name.map(str::to_owned),
            position,
            size,
            scale,
            primary,
        }
    }

    #[test]
    fn display_target_resolves_primary_named_and_disconnected() {
        let displays = vec![
            fake_display(1, Some("DP-1"), (0, 0), (1920, 1080), 1.0, true),
            fake_display(2, Some("HDMI-A-1"), (1920, 0), (2560, 1440), 1.0, false),
        ];
        let mut s = Settings::default();
        assert_eq!(display_target_for(&s, &displays), DisplayTarget::Primary);
        assert_eq!(active_display_index(&s, &displays, None), Some(0));

        s.overlay_display = Some("HDMI-A-1".into());
        assert_eq!(
            display_target_for(&s, &displays),
            DisplayTarget::Id(rune::DisplayId::from_raw(2))
        );
        assert_eq!(active_display_index(&s, &displays, None), Some(1));

        s.overlay_display = Some("DISCONNECTED-1".into());
        assert_eq!(display_target_for(&s, &displays), DisplayTarget::Primary);
        assert_eq!(active_display_index(&s, &displays, None), Some(0));
    }

    #[test]
    fn wayland_active_display_disambiguates_via_actual_area_when_no_primary() {
        let displays = vec![
            fake_display(1, Some("HDMI-A-1"), (1366, 0), (1920, 1080), 1.0, false),
            fake_display(2, Some("eDP-1"), (0, 0), (1366, 768), 1.0, false),
        ];
        let s = Settings::default();
        assert_eq!(
            active_display_index(&s, &displays, Some((1366.0, 768.0))),
            Some(1)
        );
        assert_eq!(
            active_display_index(&s, &displays, Some((1920.0, 1080.0))),
            Some(0)
        );
    }

    #[test]
    fn equal_resolution_wayland_monitors_transfer_in_either_direction_when_unset() {
        let displays = vec![
            fake_display(1, Some("DP-1"), (0, 0), (1920, 1080), 1.0, false),
            fake_display(2, Some("DP-2"), (1920, 0), (1920, 1080), 1.0, false),
        ];
        let s = Settings::default();
        let size = (500.0, 140.0);

        // Even if active_display_index guessed 0 (DP-1), pushing left resolves unambiguously
        // from DP-2 -> DP-1 when overlay_display is None.
        let (target_left, origin_left) = edge_push_transfer_for_settings(
            &s,
            &displays,
            Some((1920.0, 1080.0)),
            0,
            DragSample {
                unclamped_origin: (-40.0, 300.0),
                pointer: [8.0, 370.0],
                size,
                delta: (-80.0, 0.0),
            },
        )
        .expect("push left on equal-res dual monitor");
        assert_eq!(target_left, 0);
        assert!((origin_left.0 - (1920.0 - size.0 - MARGIN)).abs() < 0.01);

        // Pushing right resolves from DP-1 -> DP-2.
        let (target_right, origin_right) = edge_push_transfer_for_settings(
            &s,
            &displays,
            Some((1920.0, 1080.0)),
            0,
            DragSample {
                unclamped_origin: (1460.0, 300.0),
                pointer: [1915.0, 370.0],
                size,
                delta: (80.0, 0.0),
            },
        )
        .expect("push right on equal-res dual monitor");
        assert_eq!(target_right, 1);
        assert!((origin_right.0 - MARGIN).abs() < 0.01);
    }

    #[test]
    fn edge_push_transfers_live_during_move_across_shared_borders_only() {
        let displays = vec![
            fake_display(1, Some("HDMI-A-1"), (1366, 0), (1920, 1080), 1.0, false),
            fake_display(2, Some("eDP-1"), (0, 0), (1366, 768), 1.0, false),
        ];
        let size = (500.0, 140.0);

        // Dragging right inside eDP-1 (not yet at edge) stays on eDP-1.
        assert_eq!(
            edge_push_transfer(
                &displays,
                1,
                DragSample {
                    unclamped_origin: (700.0, 300.0),
                    pointer: [950.0, 370.0],
                    size,
                    delta: (100.0, 0.0),
                },
            ),
            None
        );

        // Pushing past eDP-1's left (outer) edge does not transfer (no neighbor to the left).
        assert_eq!(
            edge_push_transfer(
                &displays,
                1,
                DragSample {
                    unclamped_origin: (-80.0, 300.0),
                    pointer: [2.0, 370.0],
                    size,
                    delta: (-120.0, 0.0),
                },
            ),
            None
        );

        // Pushing block past eDP-1's right edge transfers onto HDMI-A-1 near its left edge.
        let (target, origin) = edge_push_transfer(
            &displays,
            1,
            DragSample {
                unclamped_origin: (930.0, 300.0),
                pointer: [1180.0, 370.0],
                size,
                delta: (180.0, 0.0),
            },
        )
        .expect("push right from eDP-1 to HDMI-A-1");
        assert_eq!(target, 0);
        assert!((origin.0 - MARGIN).abs() < 0.01, "{origin:?}");
        assert!((0.0..=1080.0 - size.1).contains(&origin.1), "{origin:?}");

        // Pointer reaching the right border of eDP-1 while dragging right also triggers transfer
        // even when grabbed near the block's right edge (before wl_pointer.leave fires).
        let (target2, _) = edge_push_transfer(
            &displays,
            1,
            DragSample {
                unclamped_origin: (866.0, 300.0),
                pointer: [1362.0, 370.0],
                size,
                delta: (40.0, 0.0),
            },
        )
        .expect("pointer near right border triggers transfer");
        assert_eq!(target2, 0);

        // Pushing left from HDMI-A-1 transfers back onto eDP-1 near its right edge.
        let (back, back_origin) = edge_push_transfer(
            &displays,
            0,
            DragSample {
                unclamped_origin: (-60.0, 300.0),
                pointer: [140.0, 370.0],
                size,
                delta: (-120.0, 0.0),
            },
        )
        .expect("push left from HDMI-A-1 to eDP-1");
        assert_eq!(back, 1);
        assert!(
            (back_origin.0 - (1366.0 - size.0 - MARGIN)).abs() < 0.01,
            "{back_origin:?}"
        );
        assert!(
            (0.0..=768.0 - size.1).contains(&back_origin.1),
            "{back_origin:?}"
        );
    }

    #[test]
    fn drag_across_monitor_edges_transfers_and_clamps_on_target() {
        let displays = vec![
            fake_display(1, Some("DP-1"), (0, 0), (1920, 1080), 1.0, true),
            fake_display(2, Some("HDMI-A-1"), (1920, 0), (2560, 1440), 2.0, false),
        ];
        let size = (480.0, 180.0);

        // Staying inside DP-1 does not transfer.
        assert_eq!(
            transfer_drag_to_display(&displays, 0, (1200.0, 400.0), size),
            None
        );

        // Pushing past the outer left edge (no monitor there) does not transfer.
        assert_eq!(
            transfer_drag_to_display(&displays, 0, (-400.0, 400.0), size),
            None
        );

        // Dragging right into HDMI-A-1 (2560x1440 @ 2.0x => 1280x720 logical).
        let (target, origin) =
            transfer_drag_to_display(&displays, 0, (1900.0, 400.0), size).expect("transfer right");
        assert_eq!(target, 1);
        assert!((0.0..=1280.0 - size.0).contains(&origin.0), "{origin:?}");
        assert!((0.0..=720.0 - size.1).contains(&origin.1), "{origin:?}");

        // Dragging left from HDMI-A-1 back into DP-1.
        let (back, back_origin) =
            transfer_drag_to_display(&displays, 1, (-400.0, 300.0), size).expect("transfer left");
        assert_eq!(back, 0);
        assert!(
            (0.0..=1920.0 - size.0).contains(&back_origin.0),
            "{back_origin:?}"
        );
        assert!(
            (0.0..=1080.0 - size.1).contains(&back_origin.1),
            "{back_origin:?}"
        );
    }

    #[test]
    fn drag_across_vertical_monitors_transfers() {
        let displays = vec![
            fake_display(1, Some("Top"), (0, 0), (1920, 1080), 1.0, true),
            fake_display(2, Some("Bottom"), (0, 1080), (1920, 1080), 1.0, false),
        ];
        let size = (480.0, 180.0);
        let (target, origin) =
            transfer_drag_to_display(&displays, 0, (600.0, 1100.0), size).expect("transfer down");
        assert_eq!(target, 1);
        assert!((0.0..=1920.0 - size.0).contains(&origin.0), "{origin:?}");
        assert!((0.0..=1080.0 - size.1).contains(&origin.1), "{origin:?}");
    }
}

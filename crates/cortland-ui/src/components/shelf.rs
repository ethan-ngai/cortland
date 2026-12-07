use super::{
    glass::{SpringIconButton, icon},
    scroll_edge_blur::scroll_edge_blur,
    scroll_gesture::{SCROLL_GESTURE_GAP, dominant_axis},
};
use crate::{
    app::CortlandApp,
    assets::CortlandIcon,
    theme::{CortlandTheme, SHELF_SCROLL_EDGE_LENGTHS, display_font},
};
use gpui_kit::{
    base::{Link, Spring, spring},
    prelude::FluentBuilder as _,
    *,
};
use std::{
    cell::RefCell,
    rc::Rc,
    time::{Duration, Instant},
};

const CONTROLS_VIS_SPRING: Spring = Spring::new(Duration::from_millis(200)).with_damping(0.88);
const CHEVRON_HOVER_SPRING: Spring = Spring::new(Duration::from_millis(165)).with_damping(0.88);
const PAGING_SPRING: Spring = Spring::new(Duration::from_millis(290)).with_epsilon(0.35);
const SHELF_CONTROL_SIZE: f32 = 28.0;

#[derive(Default)]
struct ShelfScroll {
    axis: Option<Axis>,
    last_event: Option<Instant>,
    contact_active: bool,
}

impl ShelfScroll {
    fn route(&mut self, event: &ScrollEvent, delta: Point<Pixels>, now: Instant) -> Option<Pixels> {
        let dominant_axis = dominant_axis(delta);
        if !event.delta.precise() {
            return (dominant_axis == Some(Axis::Horizontal)).then_some(delta.x);
        }

        let phase = event.touch_phase;
        let timed_out = !self.contact_active
            && self
                .last_event
                .is_some_and(|last| now.duration_since(last) >= SCROLL_GESTURE_GAP);
        if phase == TouchPhase::Started || timed_out {
            *self = Self::default();
        }
        self.axis = self.axis.or(dominant_axis);
        self.last_event = Some(now);

        // Momentum is reported as Moved on macOS, even after Ended.
        match phase {
            TouchPhase::Started => self.contact_active = true,
            TouchPhase::Ended => self.contact_active = false,
            TouchPhase::Cancelled => {
                let horizontal = self.axis == Some(Axis::Horizontal);
                *self = Self::default();
                return horizontal.then_some(Pixels::ZERO);
            }
            TouchPhase::Moved => {}
        }
        (self.axis == Some(Axis::Horizontal)).then_some(delta.x)
    }
}

/// Geometry for a horizontal shelf of cards or columns.
pub(crate) struct ShelfLayout {
    width: f32,
    pub(crate) column_width: f32,
    column_widths: Vec<f32>,
    pub(crate) gap: f32,
    pub(crate) left_inset: f32,
    right_inset: f32,
    pub(crate) vertical_padding: f32,
    columns_per_step: f32,
}

impl ShelfLayout {
    pub(crate) fn cards(width: f32, inset: f32, compact: bool) -> Self {
        let natural_width: f32 = if compact { 148. } else { 174. };
        Self {
            width,
            column_width: natural_width.min((width - 2. * inset).max(1.)),
            column_widths: Vec::new(),
            gap: 18.,
            left_inset: inset,
            right_inset: inset,
            vertical_padding: 0.,
            columns_per_step: 2.,
        }
    }

    pub(crate) fn editorial(width: f32, inset: f32, card_width: f32) -> Self {
        Self {
            column_width: card_width.min((width - 2. * inset).max(1.)),
            columns_per_step: 1.,
            ..Self::cards(width, inset, false)
        }
    }

    pub(crate) fn rows(width: f32, inset: f32, compact: bool) -> Self {
        let natural_width: f32 = if compact { 268. } else { 304. };
        Self {
            width,
            column_width: natural_width.min((width - 2. * inset).max(1.)),
            column_widths: Vec::new(),
            gap: 20.,
            left_inset: inset,
            right_inset: inset,
            vertical_padding: 0.,
            columns_per_step: 1.,
        }
    }

    /// Gives mixed-aspect cards a shared height and keeps the widest card in the viewport.
    pub(crate) fn with_column_aspects(mut self, aspects: impl Iterator<Item = f32>) -> Self {
        let aspects: Vec<_> = aspects.collect();
        let widest = aspects.iter().copied().fold(1., f32::max);
        let available = (self.width - self.left_inset - self.right_inset).max(1.);
        self.column_width = self.column_width.min(available / widest);
        self.column_widths = aspects
            .into_iter()
            .map(|aspect| self.column_width * aspect)
            .collect();
        self
    }

    pub(crate) fn width_for_column(&self, index: usize) -> f32 {
        self.column_widths
            .get(index)
            .copied()
            .unwrap_or(self.column_width)
    }
}

pub(crate) struct Shelf {
    pub(crate) id: SharedString,
    pub(crate) title: SharedString,
    pub(crate) layout: ShelfLayout,
    pub(crate) columns: Vec<AnyElement>,
    pub(crate) collection_targets: Vec<Option<String>>,
}

impl Shelf {
    pub(crate) fn render(
        self,
        theme: CortlandTheme,
        surface: [Hsla; 2],
        open_section: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
        window: &mut Window,
        cx: &mut Context<CortlandApp>,
    ) -> Div {
        self.render_optional(theme, surface, Some(open_section), window, cx)
    }

    pub(crate) fn render_optional(
        self,
        theme: CortlandTheme,
        surface: [Hsla; 2],
        open_section: Option<impl Fn(&ClickEvent, &mut Window, &mut App) + 'static>,
        window: &mut Window,
        cx: &mut Context<CortlandApp>,
    ) -> Div {
        let Self {
            id,
            title,
            layout,
            columns,
            collection_targets,
        } = self;
        let viewport = layout.width - layout.left_inset - layout.right_inset;
        let column_widths: Vec<_> = (0..columns.len())
            .map(|index| layout.width_for_column(index))
            .collect();
        let mut next_start = 0.;
        let column_starts: Vec<_> = column_widths
            .iter()
            .map(|width| {
                let start = next_start;
                next_start += width + layout.gap;
                start
            })
            .collect();
        let content = (next_start - layout.gap).max(0.);
        let scroll = window
            .use_keyed_state((ElementId::from(id.clone()), "handle"), cx, |_, _| {
                ScrollHandle::new()
            })
            .read(cx)
            .clone();
        let page_target =
            window.use_keyed_state((ElementId::from(id.clone()), "page-target"), cx, |_, _| {
                None::<f32>
            });
        let gesture = window.use_keyed_state(
            (ElementId::from(id.clone()), "scroll-gesture"),
            cx,
            |_, _| RefCell::new(ShelfScroll::default()),
        );
        let view = window.current_view();
        let reduce_motion = theme.reduce_motion || cx.reduce_motion();

        let overflow = content > viewport;
        let max_x = f32::from(scroll.max_offset().x).max(0.0);
        let current = scroll.offset();
        let pending = *page_target.read(cx);
        // Track the native scroll position while no paging animation is active.
        let target = pending
            .unwrap_or_else(|| f32::from(current.x))
            .clamp(-max_x, 0.0);
        let offset = spring(
            (id.clone(), "page-offset"),
            target,
            PAGING_SPRING.with_travel(pending.is_some() && !reduce_motion),
            window,
            cx,
        )
        .clamp(-max_x, 0.0);
        if pending.is_some() {
            scroll.set_offset(point(px(offset), current.y));
            if offset == target {
                page_target.update(cx, |target, _| *target = None);
            }
        }

        let can_prev = overflow && offset < -1.0;
        let can_next = overflow && (max_x <= 1.0 || offset > 1.0 - max_x);
        let controls = spring(
            (id.clone(), "controls"),
            if overflow { 1.0_f32 } else { 0.0 },
            CONTROLS_VIS_SPRING.with_travel(!reduce_motion),
            window,
            cx,
        )
        .clamp(0.0, 1.0);

        let heading = section_heading(&title, &theme);
        let heading = if let Some(open_section) = open_section.filter(|_| content > 2.0 * viewport)
        {
            let hover = window.use_keyed_state(
                (ElementId::from(id.clone()), "heading-hover"),
                cx,
                |_, _| false,
            );
            let tint = spring(
                (id.clone(), "heading-tint"),
                if *hover.read(cx) { 1.0_f32 } else { 0.0 },
                CHEVRON_HOVER_SPRING.with_travel(!reduce_motion),
                window,
                cx,
            )
            .clamp(0.0, 1.0);
            Link::new(format!("{id}-heading"))
                .flex()
                .items_center()
                .gap_1()
                .cursor_pointer()
                .focus_visible(|style| style.opacity(0.72))
                .on_hover(move |entered, _, cx| {
                    hover.update(cx, |hovered, cx| {
                        if *hovered != *entered {
                            *hovered = *entered;
                            cx.notify();
                        }
                    });
                })
                .on_activate(open_section)
                .child(heading)
                .child(icon(
                    CortlandIcon::ChevronRight,
                    px(16.),
                    theme.text_muted.blend(theme.text_primary.opacity(tint)),
                ))
                .into_any_element()
        } else {
            heading.into_any_element()
        };

        let step = (layout.column_width + layout.gap) * layout.columns_per_step;
        let app = cx.weak_entity();
        let prefetch_edge = Rc::new(move |offset: f32, moving_right: bool, cx: &mut App| {
            let edge = if moving_right { viewport } else { 0. };
            let column = column_starts
                .partition_point(|&start| start <= edge - offset)
                .saturating_sub(1);
            if let Some(Some(id)) = collection_targets.get(column) {
                let _ = app.update(cx, |app, cx| app.collection_artwork_intent(id, true, cx));
            }
        });
        let buttons = [
            ("previous", CortlandIcon::ChevronLeft, can_prev, -step),
            ("next", CortlandIcon::ChevronRight, can_next, step),
        ]
        .map(|(direction, glyph, enabled, delta)| {
            let handle = scroll.clone();
            let page_target = page_target.clone();
            let prefetch_edge = prefetch_edge.clone();
            SpringIconButton::new(
                format!("{id}-{direction}"),
                glyph,
                SHELF_CONTROL_SIZE,
                14.0,
                false,
                if enabled {
                    theme.text_primary.alpha(0.90)
                } else {
                    theme.text_muted.alpha(0.45)
                },
                theme.accent_soft,
                theme.row_hover,
                move |_, _, cx| {
                    let current = f32::from(handle.offset().x);
                    let max_x = f32::from(handle.max_offset().x).max(0.0);
                    let next = (page_target.read(cx).unwrap_or(current) - delta).clamp(-max_x, 0.);
                    page_target.update(cx, |target, cx| {
                        *target = Some(next);
                        cx.notify();
                    });
                    prefetch_edge(next, delta > 0., cx);
                },
            )
            .accessibility_label(format!("Scroll {title} {direction}"))
            .disabled(!enabled)
        });

        let edge_scroll = scroll.clone();
        div()
            .w_full()
            .min_w_0()
            .flex()
            .flex_col()
            .gap_3p5()
            .child(
                div()
                    .pl(px(layout.left_inset))
                    .pr(px(layout.right_inset))
                    .min_h(px(SHELF_CONTROL_SIZE))
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(heading)
                    .when(controls > 0.02, |el| {
                        el.child(div().opacity(controls).flex().gap_1p5().children(buttons))
                    }),
            )
            .child(
                div()
                    .relative()
                    .w_full()
                    .min_w_0()
                    .child(
                        div()
                            .id(format!("{id}-scroll"))
                            .w_full()
                            .min_w_0()
                            .overflow_hidden()
                            .track_scroll(&scroll)
                            .on_scroll(move |event, window, cx| {
                                let delta = event.delta.pixel_delta(window.line_height());
                                let Some(dx) = gesture.read(cx).borrow_mut().route(
                                    event,
                                    delta,
                                    cx.background_executor().now(),
                                ) else {
                                    return;
                                };
                                // Consume horizontal gestures even at the shelf's ends.
                                cx.stop_propagation();
                                if dx.is_zero() {
                                    return;
                                }
                                if page_target.read(cx).is_some() {
                                    page_target.update(cx, |target, cx| {
                                        *target = None;
                                        cx.notify();
                                    });
                                }
                                let current = scroll.offset();
                                let next =
                                    (current.x + dx).clamp(-scroll.max_offset().x, Pixels::ZERO);
                                if next != current.x {
                                    scroll.set_offset(point(next, current.y));
                                    prefetch_edge(f32::from(next), next < current.x, cx);
                                    cx.notify(view);
                                }
                            })
                            .pl(px(layout.left_inset))
                            .pr(px(layout.right_inset))
                            .py(px(layout.vertical_padding))
                            .flex()
                            .items_start()
                            .gap(px(layout.gap))
                            .children(columns.into_iter().zip(column_widths).map(
                                |(column, width)| {
                                    div().w(px(width)).min_w_0().flex_none().child(column)
                                },
                            )),
                    )
                    .child(scroll_edge_blur(
                        &edge_scroll,
                        Axis::Horizontal,
                        surface,
                        SHELF_SCROLL_EDGE_LENGTHS,
                    )),
            )
    }
}

pub(crate) fn section_heading(title: impl Into<SharedString>, theme: &CortlandTheme) -> Div {
    div()
        .font(display_font())
        .text_size(px(18.))
        .line_height(relative(1.2))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(theme.text_primary)
        .child(title.into())
}

#[cfg(test)]
mod tests {
    use super::{ShelfLayout, ShelfScroll};
    use gpui_kit::{ScrollDelta, ScrollEvent, TouchPhase, point, px};
    use std::time::{Duration, Instant};

    #[test]
    fn mixed_card_aspects_share_a_height_and_fit_narrow_shelves() {
        let video = 16. / 9.;
        for (width, expected_height) in [(700., 174.), (200., 90.)] {
            let layout = ShelfLayout::cards(width, 20., false)
                .with_column_aspects([video, 1., video].into_iter());
            assert_eq!(layout.width_for_column(1), expected_height);
            assert_eq!(layout.width_for_column(0), expected_height * video);
            assert_eq!(layout.width_for_column(2), layout.width_for_column(0));
            assert!(layout.width_for_column(0) <= width - 40.);
        }
    }

    #[test]
    fn shelf_owns_horizontal_swipe_until_momentum_ends() {
        let mut gesture = ShelfScroll::default();
        let start = Instant::now();
        let mut route = |phase, x, y, millis| {
            let delta = point(px(x), px(y));
            let event = ScrollEvent {
                delta: ScrollDelta::Pixels(delta),
                touch_phase: phase,
                ..Default::default()
            };
            gesture.route(&event, delta, start + Duration::from_millis(millis))
        };

        assert_eq!(route(TouchPhase::Started, 0., 0., 0), None);
        assert_eq!(route(TouchPhase::Moved, -18., -4., 16), Some(px(-18.)));
        assert_eq!(route(TouchPhase::Moved, 0., -8., 190), Some(px(0.)));
        assert_eq!(route(TouchPhase::Ended, 0., 0., 210), Some(px(0.)));
        assert_eq!(route(TouchPhase::Moved, -2., -6., 250), Some(px(-2.)));
        assert_eq!(route(TouchPhase::Moved, 0., -5., 430), None);
        assert_eq!(route(TouchPhase::Started, 1., -12., 450), None);
        assert_eq!(route(TouchPhase::Moved, -8., -1., 470), None);
        assert_eq!(route(TouchPhase::Started, -12., -1., 490), Some(px(-12.)));
    }
}

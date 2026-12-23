use super::{
    destination_link::{DestinationLinkAction, destination_link_with_hover},
    glass::{ArtworkReveal, ArtworkShape, SpringIconButton, icon},
    scroll_edge_blur::{CanvasGradient, scroll_edge_blur},
    scroll_gesture::{SCROLL_GESTURE_GAP, dominant_axis},
};
use crate::{
    app::CortlandApp,
    artwork::CoverImage,
    assets::CortlandIcon,
    theme::{
        ARTWORK_CORNER_FRACTION, CortlandTheme, SHELF_HEADING_ARTWORK_SIZE,
        SHELF_HEADING_ARTWORK_TITLE_SIZE, SHELF_HEADING_EYEBROW_SIZE, SHELF_HEADING_PORTRAIT_SIZE,
        SHELF_SCROLL_EDGE_LENGTHS, display_font,
    },
};
use cortland_core::{RecommendationKind, RecommendationSubject};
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
        Self::scaled_cards(width, inset, compact, 1.)
    }

    pub(crate) fn scaled_cards(width: f32, inset: f32, compact: bool, scale: f32) -> Self {
        let natural_width = if compact { 148. } else { 174. } * scale;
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

    /// Interpolate the natural column size without changing the scroll handle or paging.
    pub(crate) fn responsive(
        layout: fn(f32, f32, bool) -> Self,
        width: f32,
        inset: f32,
        regular: f32,
    ) -> Self {
        let mut narrow = layout(width, inset, true);
        let wide = layout(width, inset, false);
        narrow.column_width += (wide.column_width - narrow.column_width) * regular;
        narrow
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

pub(crate) struct ShelfHeading {
    title: SharedString,
    eyebrow: Option<SharedString>,
    artwork: Option<HeadingArtwork>,
    destination: Option<(DestinationLinkAction, String)>,
    has_full_listing: bool,
}

struct HeadingArtwork {
    cover: CoverImage,
    placeholder: CoverImage,
    size: Pixels,
    shape: ArtworkShape,
    demand: Option<AnyElement>,
}

impl From<&str> for ShelfHeading {
    fn from(title: &str) -> Self {
        Self {
            title: title.into(),
            eyebrow: None,
            artwork: None,
            destination: None,
            has_full_listing: false,
        }
    }
}

impl ShelfHeading {
    /// A separate listing can contain more items even when the preview fits.
    pub(crate) fn with_full_listing(mut self) -> Self {
        self.has_full_listing = true;
        self
    }

    pub(crate) fn recommendation(
        subject: &RecommendationSubject,
        catalog_title: Option<&str>,
        app: &CortlandApp,
        window: &Window,
        cx: &Context<CortlandApp>,
    ) -> Self {
        let name = subject.name.as_str();
        let (title, eyebrow, size) = match subject.kind {
            RecommendationKind::Album => {
                let label = catalog_title
                    .and_then(|title| title.strip_suffix(name))
                    .map(str::trim)
                    .filter(|label| !label.is_empty());
                let (title, eyebrow) = match (catalog_title, label) {
                    (None, _) => (name, Some("More Like")),
                    (_, Some(label)) => (name, Some(label)),
                    (Some(title), None) => (title, None),
                };
                (title.into(), eyebrow, SHELF_HEADING_ARTWORK_SIZE)
            }
            RecommendationKind::Artist => (
                catalog_title
                    .map_or_else(|| format!("{name} Fans Like").into(), SharedString::from),
                None,
                SHELF_HEADING_PORTRAIT_SIZE,
            ),
        };
        let size = size.to_pixels(window.rem_size());
        Self {
            title,
            eyebrow: eyebrow.map(Into::into),
            destination: None,
            has_full_listing: false,
            artwork: Some(HeadingArtwork {
                cover: app.cover_for(&subject.artwork_id),
                placeholder: app.placeholder_cover(),
                size,
                shape: match subject.kind {
                    RecommendationKind::Album => {
                        ArtworkShape::Cover(size * ARTWORK_CORNER_FRACTION)
                    }
                    RecommendationKind::Artist => ArtworkShape::Artist,
                },
                demand: app.demand_cover(
                    &subject.artwork_id,
                    subject.artwork_url.as_deref(),
                    size,
                    cx,
                ),
            }),
        }
    }

    pub(crate) fn link_subject(
        mut self,
        subject: &RecommendationSubject,
        cx: &Context<CortlandApp>,
    ) -> Self {
        let id = subject.id.clone();
        let kind = subject.kind;
        let label = match kind {
            RecommendationKind::Album => "Open album",
            RecommendationKind::Artist => "Open artist",
        };
        self.destination = Some((
            Rc::new(cx.listener(move |app, _, _, cx| match kind {
                RecommendationKind::Album => app.select_collection(&id, cx),
                RecommendationKind::Artist => app.select_artist(&id, cx),
            })),
            format!("{label} {}", subject.name),
        ));
        self
    }

    fn label(&self) -> SharedString {
        self.eyebrow.as_ref().map_or_else(
            || self.title.clone(),
            |eyebrow| format!("{eyebrow} {}", self.title).into(),
        )
    }

    pub(crate) fn render(
        self,
        id: &SharedString,
        theme: CortlandTheme,
        chevron: Option<Svg>,
    ) -> Div {
        let artwork =
            self.artwork.map(|artwork| {
                div().relative().flex_none().children(artwork.demand).child(
                    ArtworkReveal::with_shape(
                        format!("{id}-heading-cover"),
                        artwork.cover,
                        artwork.placeholder,
                        artwork.size,
                        artwork.shape,
                        theme,
                    ),
                )
            });
        let title = section_heading(self.title, &theme)
            .min_w_0()
            .truncate()
            .when(artwork.is_some(), |title| {
                title.text_size(SHELF_HEADING_ARTWORK_TITLE_SIZE)
            });
        div()
            .min_w_0()
            .flex()
            .items_center()
            .gap_3()
            .children(artwork)
            .child(
                div()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .children(self.eyebrow.map(|eyebrow| {
                        div()
                            .truncate()
                            .text_size(SHELF_HEADING_EYEBROW_SIZE)
                            .line_height(relative(1.2))
                            .text_color(theme.text_muted)
                            .child(eyebrow)
                    }))
                    .child(
                        div()
                            .min_w_0()
                            .flex()
                            .items_center()
                            .gap_1()
                            .child(title)
                            .children(chevron.map(|chevron| chevron.flex_none())),
                    ),
            )
    }
}

pub(crate) struct Shelf {
    pub(crate) id: SharedString,
    pub(crate) heading: ShelfHeading,
    pub(crate) layout: ShelfLayout,
    pub(crate) columns: Vec<AnyElement>,
}

impl Shelf {
    pub(crate) fn render(
        self,
        theme: CortlandTheme,
        surface: CanvasGradient,
        open_section: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
        window: &mut Window,
        cx: &mut Context<CortlandApp>,
    ) -> Div {
        self.render_optional(theme, surface, Some(open_section), window, cx)
    }

    pub(crate) fn render_optional(
        self,
        theme: CortlandTheme,
        surface: CanvasGradient,
        open_section: Option<impl Fn(&ClickEvent, &mut Window, &mut App) + 'static>,
        window: &mut Window,
        cx: &mut Context<CortlandApp>,
    ) -> Div {
        let mut columns = self.columns.into_iter().map(Some).collect::<Vec<_>>();
        Self::render_lazy_optional(
            self.id,
            self.heading,
            self.layout,
            columns.len(),
            |index, _, _| columns[index].take().expect("shelf column built once"),
            theme,
            surface,
            open_section,
            window,
            cx,
        )
    }

    /// Keeps the horizontal position of a shelf that is not built this draw.
    pub(crate) fn retain_scroll(
        id: &SharedString,
        window: &mut Window,
        cx: &mut App,
    ) -> ScrollHandle {
        window
            .use_keyed_state((ElementId::from(id.clone()), "handle"), cx, |_, _| {
                ScrollHandle::new()
            })
            .read(cx)
            .clone()
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn render_lazy_optional(
        id: SharedString,
        heading: ShelfHeading,
        layout: ShelfLayout,
        column_count: usize,
        mut build_column: impl FnMut(usize, &mut Window, &mut Context<CortlandApp>) -> AnyElement,
        theme: CortlandTheme,
        surface: CanvasGradient,
        open_section: Option<impl Fn(&ClickEvent, &mut Window, &mut App) + 'static>,
        window: &mut Window,
        cx: &mut Context<CortlandApp>,
    ) -> Div {
        let viewport = layout.width - layout.left_inset - layout.right_inset;
        let content = (0..column_count)
            .map(|index| layout.width_for_column(index) + layout.gap)
            .sum::<f32>()
            - layout.gap;
        let content = content.max(0.);
        let scroll = Self::retain_scroll(&id, window, cx);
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

        let mut heading = heading;
        let title = heading.label();
        let heading = if let Some(destination) = heading.destination.take() {
            destination_link_with_hover(
                format!("{id}-heading"),
                |_| {
                    heading.render(
                        &id,
                        theme,
                        Some(icon(CortlandIcon::ChevronRight, px(16.), theme.text_muted)),
                    )
                },
                destination,
                None,
                &theme,
                window,
                cx,
            )
            .flex()
            .into_any_element()
        } else if let Some(open_section) =
            open_section.filter(|_| heading.has_full_listing || content > 2.0 * viewport)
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
                .min_w_0()
                .accessibility_label(title.clone())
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
                .child(heading.render(
                    &id,
                    theme,
                    Some(icon(
                        CortlandIcon::ChevronRight,
                        px(16.),
                        theme.text_muted.blend(theme.text_primary.opacity(tint)),
                    )),
                ))
                .into_any_element()
        } else {
            heading.render(&id, theme, None).into_any_element()
        };

        let step = (layout.column_width + layout.gap) * layout.columns_per_step;
        let buttons = [
            ("previous", CortlandIcon::ChevronLeft, can_prev, -step),
            ("next", CortlandIcon::ChevronRight, can_next, step),
        ]
        .map(|(direction, glyph, enabled, delta)| {
            let handle = scroll.clone();
            let page_target = page_target.clone();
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
                },
            )
            .accessibility_label(format!("Scroll {title} {direction}"))
            .disabled(!enabled)
        });

        let edge_scroll = scroll.clone();
        let app = cx.weak_entity();
        let (first_visible, last_visible, leading_spacer, trailing_spacer) =
            if window.is_a11y_active() || column_count == 0 {
                (0, column_count, 0.0_f32, 0.0_f32)
            } else {
                let scroll_left = (-offset).max(0.0);
                let overscan = layout.column_width + layout.gap;
                let min_x = (scroll_left - overscan).max(0.0);
                let max_x_vis = scroll_left + viewport + layout.left_inset + overscan;
                let mut cursor = layout.left_inset;
                let mut first = column_count;
                let mut last = 0;
                for index in 0..column_count {
                    let col_w = layout.width_for_column(index);
                    let col_end = cursor + col_w;
                    if col_end >= min_x && cursor <= max_x_vis {
                        first = first.min(index);
                        last = index + 1;
                    }
                    cursor = col_end + layout.gap;
                }
                if first >= last {
                    first = 0;
                    last = column_count.min(1);
                }
                let leading = if first > 0 {
                    ((0..first)
                        .map(|i| layout.width_for_column(i) + layout.gap)
                        .sum::<f32>()
                        - layout.gap)
                        .max(0.0)
                } else {
                    0.0
                };
                let trailing = if last < column_count {
                    ((last..column_count)
                        .map(|i| layout.width_for_column(i) + layout.gap)
                        .sum::<f32>()
                        - layout.gap)
                        .max(0.0)
                } else {
                    0.0
                };
                (first, last, leading, trailing)
            };
        let visible_columns: Vec<Div> = (first_visible..last_visible)
            .map(|index| {
                let column = build_column(index, window, cx);
                div()
                    .w(px(layout.width_for_column(index)))
                    .min_w_0()
                    .flex_none()
                    .child(column)
            })
            .collect();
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
                        el.child(
                            div()
                                .flex_none()
                                .opacity(controls)
                                .flex()
                                .gap_1p5()
                                .children(buttons),
                        )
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
                                    let _ = app.update(cx, |app, _| app.cancel_artwork_intent());
                                    cx.notify(view);
                                }
                            })
                            .pl(px(layout.left_inset))
                            .pr(px(layout.right_inset))
                            .py(px(layout.vertical_padding))
                            .flex()
                            .items_start()
                            .gap(px(layout.gap))
                            .when(leading_spacer > 0.0, |row| {
                                row.child(div().w(px(leading_spacer)).flex_none())
                            })
                            .children(visible_columns)
                            .when(trailing_spacer > 0.0, |row| {
                                row.child(div().w(px(trailing_spacer)).flex_none())
                            }),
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

const SECTION_HEADING_SIZE: f32 = 18.;
const SECTION_HEADING_LINE_HEIGHT: f32 = 1.2;
pub(crate) const SECTION_HEADING_HEIGHT: f32 = SECTION_HEADING_SIZE * SECTION_HEADING_LINE_HEIGHT;

pub(crate) fn section_heading(title: impl Into<SharedString>, theme: &CortlandTheme) -> Div {
    div()
        .font(display_font())
        .text_size(px(SECTION_HEADING_SIZE))
        .line_height(relative(SECTION_HEADING_LINE_HEIGHT))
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

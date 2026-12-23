use super::shelf::{Shelf, ShelfLayout};
use crate::app::CortlandApp;
use gpui_kit::*;
use std::{cell::RefCell, collections::HashMap, ops::Range, rc::Rc};

/// Sections build this far beyond the clip.
const OVERSCAN: Pixels = px(480.);
/// A clipped section that lands this close to the clip after layout asks for another draw.
const REBUILD_MARGIN: Pixels = px(160.);

/// The inputs that determine a section's height. A measurement stays valid while they match.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct SectionKey {
    pub column_width: f32,
    pub rem: Pixels,
    /// The page width for sections whose height follows it, otherwise zero.
    pub page_width: f32,
    pub variant: usize,
    /// Whether the section holds keyboard controls, which keep their place while it is clipped.
    pub tab_stops: bool,
}

/// One row of an equal-card grid.
pub(crate) struct GridRow {
    /// Known before layout, unless provider text can break onto more lines.
    pub height: Option<Pixels>,
    pub tab_stops: bool,
}

impl SectionKey {
    /// A shelf whose height depends only on its column size.
    pub(crate) fn cards(layout: &ShelfLayout, window: &Window) -> Self {
        Self {
            column_width: layout.column_width,
            rem: window.rem_size(),
            ..Self::default()
        }
    }
}

/// Section geometry that outlives a visit, so a page reopens without building every section.
#[derive(Default)]
pub(crate) struct SectionSlots(HashMap<SharedString, Slot>);

struct Slot {
    key: SectionKey,
    /// Top in scroll content coordinates, and height.
    extent: Option<(Pixels, Pixels)>,
    within: FocusHandle,
    /// Tab stops standing in for the first and last controls of a clipped section.
    proxies: [FocusHandle; 2],
}

/// Builds page sections near the scroll clip and reserves the height of the others.
pub(crate) struct SectionViewport {
    slots: Rc<RefCell<SectionSlots>>,
    scroll: ScrollHandle,
    page_focus: FocusHandle,
    visible: Range<Pixels>,
    eager: bool,
}

impl SectionViewport {
    pub(crate) fn new(
        slots: Rc<RefCell<SectionSlots>>,
        scroll: &ScrollHandle,
        page_focus: &FocusHandle,
        window: &Window,
    ) -> Self {
        let mut clip = scroll.bounds();
        if clip.size.height <= Pixels::ZERO {
            clip = Bounds::new(Point::default(), window.viewport_size());
        }
        let offset = scroll.offset().y;
        Self {
            slots,
            scroll: scroll.clone(),
            page_focus: page_focus.clone(),
            visible: clip.top() - offset - OVERSCAN..clip.bottom() - offset + OVERSCAN,
            eager: window.is_a11y_active(),
        }
    }

    /// Defers a shelf once its height has been measured.
    pub(crate) fn shelf(
        &self,
        id: &SharedString,
        key: SectionKey,
        window: &mut Window,
        cx: &mut Context<CortlandApp>,
        build: impl FnOnce(&mut Window, &mut Context<CortlandApp>) -> Div,
    ) -> Div {
        Shelf::retain_scroll(id, window, cx);
        let key = SectionKey {
            tab_stops: true,
            ..key
        };
        self.section(id, key, None, window, cx, build)
    }

    /// `expected` is the top and height of a section whose size is known before layout.
    /// A section without it builds until it has been measured.
    pub(crate) fn section(
        &self,
        id: &SharedString,
        key: SectionKey,
        expected: Option<(Pixels, Pixels)>,
        window: &mut Window,
        cx: &mut Context<CortlandApp>,
        build: impl FnOnce(&mut Window, &mut Context<CortlandApp>) -> Div,
    ) -> Div {
        let (extent, within, proxies) = {
            let mut slots = self.slots.borrow_mut();
            let slot = slots.0.entry(id.clone()).or_insert_with(|| Slot {
                key,
                extent: None,
                within: cx.focus_handle(),
                proxies: std::array::from_fn(|_| cx.focus_handle().tab_stop(true)),
            });
            if slot.key != key {
                slot.key = key;
                slot.extent = None;
            }
            (
                slot.extent.or(expected),
                slot.within.clone(),
                slot.proxies.clone(),
            )
        };
        let entered = proxies.iter().position(|proxy| proxy.is_focused(window));
        let near = extent.is_none_or(|(top, height)| {
            top + height >= self.visible.start && top <= self.visible.end
        });
        let built = self.eager || near || entered.is_some() || within.contains_focused(window, cx);
        let track = self.track(id.clone(), built, cx);
        if !built {
            return div()
                .relative()
                .w_full()
                .flex_none()
                .h(extent.map_or(Pixels::ZERO, |(_, height)| height))
                .children(proxies.iter().filter(|_| key.tab_stops).map(proxy))
                .child(track);
        }
        if within.is_focused(window) {
            // A click on empty space belongs to the page, not to this tracking handle.
            let (within, page) = (within.clone(), self.page_focus.clone());
            window.defer(cx, move |window, cx| {
                if within.is_focused(window) {
                    page.focus(window, cx);
                }
            });
        }
        let section = build(window, cx)
            .relative()
            .track_focus(&within)
            .child(track);
        let Some(end) = entered else {
            return section;
        };
        // Hand focus to the control this proxy stood in for once that control exists.
        let entry = proxies[end].clone();
        window.defer(cx, {
            let entry = entry.clone();
            move |window, cx| match end {
                _ if !entry.is_focused(window) => {}
                0 => window.focus_next(cx),
                _ => window.focus_prev(cx),
            }
        });
        let entry = proxy(&entry);
        let slot = div().relative().w_full().flex_none();
        if end == 0 {
            slot.child(entry).child(section)
        } else {
            slot.child(section).child(entry)
        }
    }

    /// Lays out equal cards in rows and defers the rows outside the clip. `top` is the
    /// approximate position of the grid before its first layout.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn grid(
        &self,
        id: &str,
        count: usize,
        (available, card, gap): (Pixels, Pixels, Pixels),
        (top, row): (Pixels, impl Fn(Range<usize>) -> GridRow),
        window: &mut Window,
        cx: &mut Context<CortlandApp>,
        mut tile: impl FnMut(usize, &mut Window, &mut Context<CortlandApp>) -> AnyElement,
    ) -> Div {
        let columns = grid_columns(available, card, gap);
        let mut top = Some(top);
        let mut grid = div().flex_none().flex().flex_col().gap(gap);
        for start in (0..count).step_by(columns) {
            let items = start..(start + columns).min(count);
            let row = row(items.clone());
            let expected = top.zip(row.height);
            top = expected.map(|(top, height)| top + height + gap);
            grid = grid.child(self.section(
                &format!("{id}:{start}").into(),
                SectionKey {
                    column_width: card.into(),
                    rem: window.rem_size(),
                    variant: items.len(),
                    tab_stops: row.tab_stops,
                    ..Default::default()
                },
                expected,
                window,
                cx,
                |window, cx| {
                    div()
                        .flex()
                        .gap(gap)
                        .children(items.map(|index| tile(index, window, cx)))
                },
            ));
        }
        grid
    }

    fn track(
        &self,
        id: SharedString,
        built: bool,
        cx: &mut Context<CortlandApp>,
    ) -> impl IntoElement + use<> {
        let slots = self.slots.clone();
        let scroll = self.scroll.clone();
        let app = cx.weak_entity();
        canvas(
            move |bounds, window, cx| {
                if let Some(slot) = slots.borrow_mut().0.get_mut(&id) {
                    slot.extent = Some((bounds.top() - scroll.offset().y, bounds.size.height));
                }
                let clip = window.content_mask().bounds;
                if !built
                    && !clip.is_empty()
                    && bounds.top() <= clip.bottom() + REBUILD_MARGIN
                    && bounds.bottom() >= clip.top() - REBUILD_MARGIN
                {
                    // Content above moved since this draw chose its sections.
                    window.defer(cx, move |_, cx| {
                        let _ = app.update(cx, |_, cx| cx.notify());
                    });
                }
            },
            |_, (), _, _| {},
        )
        .absolute()
        .inset_0()
    }
}

fn grid_columns(available: Pixels, card: Pixels, gap: Pixels) -> usize {
    (((available + gap) / (card + gap)).floor() as usize).max(1)
}

fn proxy(handle: &FocusHandle) -> impl IntoElement + use<> {
    div()
        .id(ElementId::from(handle))
        .absolute()
        .size_0()
        .track_focus(handle)
}

#[cfg(test)]
mod tests {
    use super::grid_columns;
    use gpui_kit::px;

    #[test]
    fn grid_rows_break_where_equal_cards_would_wrap() {
        for (available, columns) in [(100., 1), (148., 1), (311., 1), (312., 2), (1000., 6)] {
            assert_eq!(grid_columns(px(available), px(148.), px(16.)), columns);
        }
    }
}

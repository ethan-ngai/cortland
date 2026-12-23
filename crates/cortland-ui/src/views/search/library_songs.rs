use super::*;
use std::ops::Range;

/// Mounts the visible part of the live song list from one layout slot per run.
pub(in crate::views::search) struct SongViewport {
    items: LibraryViewport,
    row_height: Pixels,
    nearby: Pixels,
    retained: Vec<usize>,
}

impl SongViewport {
    pub(in crate::views::search) fn prepare(
        app: &CortlandApp,
        group: &'static str,
        (row_height, nearby): (Pixels, Pixels),
        window: &mut Window,
        cx: &mut Context<CortlandApp>,
    ) -> Option<Self> {
        // Rows resolve their songs from the library, so the viewport holds only focus.
        let mut items = LibraryViewport::prepare(group, &[], true, window, cx)?;
        let mut retained: Vec<_> = std::mem::take(&mut items.retained)
            .into_iter()
            .filter_map(|(id, row)| app.library_song_row(&id, row))
            .collect();
        retained.sort_unstable();
        Some(Self {
            items,
            row_height,
            nearby,
            retained,
        })
    }

    fn song(&self, row: usize, cx: &App) -> Option<SearchResultId> {
        item_id(self.items.app.upgrade()?.read(cx).library_song(row)?)
    }

    fn mount(
        &self,
        row: usize,
        id: &SearchResultId,
        visible: bool,
        window: &mut Window,
        cx: &mut App,
    ) -> FocusHandle {
        self.items
            .item_handles(row, id, false, visible, window, cx)
            .tile
    }

    /// Finds a song that was focused while the whole list was mounted.
    fn eager_row(&self, window: &mut Window, cx: &mut App) -> Option<usize> {
        let (focused, items) = self.items.eager_focus.as_ref()?;
        let app = self.items.app.upgrade()?;
        items.iter().find_map(|id| {
            let row = app.read(cx).library_song_row(id, 0)?;
            (&self.mount(row, id, false, window, cx) == focused).then_some(row)
        })
    }

    /// Registers both ends of a clipped run in tab order.
    fn proxies(&self, gap: Range<usize>, window: &mut Window, cx: &mut App) -> Vec<AnyElement> {
        let Some((first, id)) = gap
            .clone()
            .find_map(|row| self.song(row, cx).map(|id| (row, id)))
        else {
            return Vec::new();
        };
        let mut proxies = vec![focus_proxy(self.mount(first, &id, false, window, cx))];
        if let Some((last, id)) = (first + 1..gap.end)
            .rev()
            .find_map(|row| self.song(row, cx).map(|id| (row, id)))
        {
            proxies.push(focus_proxy(self.mount(last, &id, false, window, cx)));
        }
        proxies
    }

    /// Keeps a row with its own layout mounted, wherever it is.
    pub(in crate::views::search) fn retain(
        self: Rc<Self>,
        row: usize,
        body: AnyElement,
    ) -> AnyElement {
        div()
            .relative()
            .child(div().absolute().size_0().child(viewport_elements(
                gpui_kit::size(px(0.).into(), px(0.).into()),
                move |_, window, cx| {
                    if let Some(id) = self.song(row, cx) {
                        self.mount(row, &id, false, window, cx);
                    }
                    [None]
                },
            )))
            .child(body)
            .into_any_element()
    }

    pub(in crate::views::search) fn run<F>(
        self: Rc<Self>,
        rows: Range<usize>,
        build: Rc<F>,
    ) -> impl IntoElement
    where
        F: Fn(
                &CortlandApp,
                usize,
                SearchHit<'_>,
                &mut Window,
                &mut Context<CortlandApp>,
            ) -> AnyElement
            + 'static,
    {
        let height = self.row_height * rows.len() as f32;
        viewport_elements(
            size(relative(1.).into(), height.into()),
            move |bounds, window, cx| {
                let near = window.content_mask().bounds.dilate(self.nearby);
                let mut mounted = if near.intersects(&bounds) {
                    visible_rows(
                        near.top() - bounds.top(),
                        near.bottom() - bounds.top(),
                        self.row_height,
                        rows.len(),
                    )
                    .map(|row| rows.start + row)
                    .collect()
                } else {
                    Vec::new()
                };
                mounted.extend(
                    self.retained
                        .iter()
                        .copied()
                        .chain(self.eager_row(window, cx))
                        .filter(|row| rows.contains(row)),
                );
                mounted.sort_unstable();
                mounted.dedup();

                let mut list = div().relative().size_full();
                let mut next = rows.start;
                for row in mounted {
                    list = list.children(self.proxies(next..row, window, cx));
                    next = row + 1;
                    if let Some(id) = self.song(row, cx) {
                        self.mount(row, &id, true, window, cx);
                    }
                    let body = self
                        .items
                        .app
                        .update(cx, |app, cx| {
                            let hit = app.library_song(row)?;
                            Some(build(app, row, hit, window, cx))
                        })
                        .ok()
                        .flatten();
                    list = list.children(body.map(|body| {
                        div()
                            .absolute()
                            .top(self.row_height * (row - rows.start) as f32)
                            .left_0()
                            .w_full()
                            .child(body)
                    }));
                }
                [Some(
                    list.children(self.proxies(next..rows.end, window, cx))
                        .into_any_element(),
                )]
            },
        )
    }
}

/// Rows of equal height that overlap the open interval between two offsets.
fn visible_rows(top: Pixels, bottom: Pixels, height: Pixels, count: usize) -> Range<usize> {
    let first = ((top / height).floor().max(0.) as usize).min(count);
    let end = ((bottom / height).ceil().max(0.) as usize).clamp(first, count);
    first..end
}

#[cfg(test)]
mod tests {
    use super::visible_rows;
    use gpui_kit::px;

    #[test]
    fn visible_rows_match_a_scan_of_every_row() {
        let height = px(50.);
        for count in [0, 1, 7, 40] {
            for top in (-300..2300).step_by(5) {
                for extent in [5, 50, 700] {
                    let (top, bottom) = (px(top as f32), px((top + extent) as f32));
                    let expected: Vec<_> = (0..count)
                        .filter(|row| {
                            top < height * (row + 1) as f32 && bottom > height * *row as f32
                        })
                        .collect();
                    let rows = visible_rows(top, bottom, height, count);
                    assert_eq!(rows.collect::<Vec<_>>(), expected);
                }
            }
        }
    }
}

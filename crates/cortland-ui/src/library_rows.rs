//! Display order and filter matches for a paged library section. Pages merge
//! into the current order, so a frame never sorts or searches the whole library.
use std::cmp::Ordering;

pub(super) type SortKey = (String, String);

/// Sorted item indices. Items without a key keep their arrival order after these.
#[derive(Default)]
pub(super) struct RowOrder {
    keys: Vec<SortKey>,
    rows: Vec<u32>,
}

impl RowOrder {
    pub(super) fn len(&self) -> usize {
        self.keys.len()
    }

    #[cfg(test)]
    pub(super) fn is_empty(&self) -> bool {
        self.keys.is_empty()
    }

    pub(super) fn clear(&mut self) {
        *self = Self::default();
    }

    /// Adds keys for the next items. Equal keys keep item order.
    pub(super) fn extend(&mut self, keys: impl IntoIterator<Item = SortKey>) {
        let first = index(self.keys.len());
        self.keys.extend(keys);
        let mut added: Vec<_> = (first..index(self.keys.len())).collect();
        let keys = &self.keys;
        let order = |a: u32, b: u32| compare(keys, a, b);
        added.sort_unstable_by(|a, b| order(*a, *b));
        merge(&mut self.rows, &added, order);
    }

    pub(super) fn rows(&self) -> &[u32] {
        &self.rows
    }

    /// The item at a display position within a list of `len` items.
    pub(super) fn item(&self, row: usize, len: usize) -> Option<usize> {
        match self.rows.get(row) {
            Some(item) => Some(*item as usize),
            None => (row < len).then_some(row),
        }
    }

    pub(super) fn compare(&self, a: u32, b: u32) -> Ordering {
        match (
            (a as usize) < self.keys.len(),
            (b as usize) < self.keys.len(),
        ) {
            (true, true) => compare(&self.keys, a, b),
            _ => a.cmp(&b),
        }
    }
}

fn compare(keys: &[SortKey], a: u32, b: u32) -> Ordering {
    keys[a as usize].cmp(&keys[b as usize]).then(a.cmp(&b))
}

fn index(value: usize) -> u32 {
    u32::try_from(value).expect("a library holds fewer than four billion items")
}

/// Merges sorted `added` rows by moving the blocks between insertion points.
fn merge(rows: &mut Vec<u32>, added: &[u32], order: impl Fn(u32, u32) -> Ordering) {
    let mut end = rows.len();
    rows.resize(end + added.len(), 0);
    for (remaining, row) in added.iter().enumerate().rev() {
        let at = rows[..end].partition_point(|other| order(*other, *row).is_lt());
        rows.copy_within(at..end, at + remaining + 1);
        rows[at + remaining] = *row;
        end = at;
    }
}

/// Items matching a query, in display order. Later pages and longer queries
/// reuse the previous matches.
#[derive(Default)]
pub(super) struct RowFilter {
    query: String,
    rows: Vec<u32>,
    scanned: usize,
}

impl RowFilter {
    /// `matches` must depend only on the item and the query terms.
    pub(super) fn sync(
        &mut self,
        query: &str,
        order: &RowOrder,
        len: usize,
        mut matches: impl FnMut(usize, &[&str]) -> bool,
    ) {
        if query.is_empty() {
            *self = Self::default();
            return;
        }
        let terms: Vec<_> = query.split_whitespace().collect();
        let mut test = |row: &u32| matches(*row as usize, &terms);
        if self.query != query {
            // Every match for the longer query already matched each shorter term.
            let narrowed = !self.query.is_empty()
                && self
                    .query
                    .split_whitespace()
                    .all(|old| terms.iter().any(|term| term.contains(old)));
            if narrowed {
                self.rows.retain(&mut test);
            } else {
                self.rows = (0..len)
                    .filter_map(|row| order.item(row, len))
                    .map(index)
                    .filter(&mut test)
                    .collect();
                self.scanned = len;
            }
            query.clone_into(&mut self.query);
        }
        if self.scanned < len {
            let mut added: Vec<_> = (index(self.scanned)..index(len)).filter(test).collect();
            added.sort_unstable_by(|a, b| order.compare(*a, *b));
            merge(&mut self.rows, &added, |a, b| order.compare(a, b));
            self.scanned = len;
        }
    }

    /// Call when the display order of already scanned items changes.
    pub(super) fn clear(&mut self) {
        *self = Self::default();
    }

    pub(super) fn active(&self) -> bool {
        !self.query.is_empty()
    }

    pub(super) fn rows(&self) -> &[u32] {
        &self.rows
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    fn key(seed: usize) -> SortKey {
        // Few distinct values force ties within and across pages.
        let value = seed.wrapping_mul(2_654_435_761) >> 7;
        (format!("artist {}", value % 7), format!("t{}", value % 11))
    }

    fn display(order: &RowOrder, len: usize) -> Vec<usize> {
        (0..len).filter_map(|row| order.item(row, len)).collect()
    }

    #[test]
    fn merged_pages_match_a_full_sort_with_ties_in_item_order() {
        let mut order = RowOrder::default();
        let mut expected = BTreeSet::new();
        for page in [0, 1, 100, 99, 3, 250] {
            let start = order.len();
            order.extend((start..start + page).map(key));
            expected.extend((start..start + page).map(|item| (key(item), item)));
            assert_eq!(
                display(&order, order.len()),
                expected.iter().map(|(_, item)| *item).collect::<Vec<_>>()
            );
        }
        // Rows without keys follow in arrival order.
        assert_eq!(order.item(453, 455), Some(453));
        assert_eq!(order.item(455, 455), None);
        order.clear();
        assert!(order.is_empty());
        assert_eq!(display(&order, 3), [0, 1, 2]);
    }

    #[test]
    fn incremental_filters_match_a_complete_search() {
        let text = |item: usize| format!("{} {}", key(item).0, key(item).1);
        for sorted in [false, true] {
            let mut order = RowOrder::default();
            let mut filter = RowFilter::default();
            let mut len = 0;
            for query in [
                "", "a", "ar", "artist", "artist t", "3 t1", "t1", "t10", "zzz", "zz", "t1", "",
                "6",
            ] {
                for added in [0, 40] {
                    if sorted {
                        order.extend((len..len + added).map(key));
                    }
                    len += added;
                    filter.sync(query, &order, len, |item, terms| {
                        terms.iter().all(|term| text(item).contains(term))
                    });
                    let expected: Vec<_> = display(&order, len)
                        .into_iter()
                        .filter(|item| {
                            query
                                .split_whitespace()
                                .all(|term| text(*item).contains(term))
                        })
                        .map(index)
                        .collect();
                    assert_eq!(filter.active(), !query.is_empty());
                    if filter.active() {
                        assert_eq!(filter.rows(), expected, "{query:?} {sorted} {len}");
                    }
                }
            }
        }
    }
}

//! Ordered multi-selection shared by every song list. Lists own their order and
//! pass it in, so a selection survives paging, filtering and reordering.
use std::{collections::HashSet, hash::Hash};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SelectionGesture {
    /// Add or remove one row and start later ranges there.
    Toggle,
    /// Select from the last toggled row through this one.
    Extend,
}

#[derive(Clone, Debug)]
pub struct Selection<K> {
    rows: HashSet<K>,
    anchor: Option<K>,
    /// The moving end of the current range.
    head: Option<K>,
}

impl<K> Default for Selection<K> {
    fn default() -> Self {
        Self {
            rows: HashSet::new(),
            anchor: None,
            head: None,
        }
    }
}

impl<K: Clone + Eq + Hash> Selection<K> {
    pub fn contains(&self, row: &K) -> bool {
        self.rows.contains(row)
    }

    pub fn is_empty(&self) -> bool {
        self.rows.is_empty()
    }

    pub fn len(&self) -> usize {
        self.rows.len()
    }

    pub fn clear(&mut self) {
        *self = Self::default();
    }

    /// Selected rows in display order. Rows missing from the list are skipped.
    pub fn ordered(&self, order: &[K]) -> Vec<K> {
        order
            .iter()
            .filter(|row| self.contains(row))
            .cloned()
            .collect()
    }

    pub fn apply(&mut self, row: K, gesture: SelectionGesture, order: &[K]) {
        match gesture {
            SelectionGesture::Toggle => {
                if !self.rows.remove(&row) {
                    self.rows.insert(row.clone());
                }
                self.anchor = Some(row.clone());
                self.head = Some(row);
            }
            SelectionGesture::Extend => self.extend_to(row, order),
        }
    }

    /// Move the range's end by one row. Starts at the list's near edge when
    /// nothing is selected. Returns the row that should be scrolled into view.
    pub fn step(&mut self, forward: bool, order: &[K]) -> Option<K> {
        let at = self
            .head
            .as_ref()
            .and_then(|head| order.iter().position(|row| row == head));
        let next = match at {
            Some(at) if forward => (at + 1).min(order.len() - 1),
            Some(at) => at.saturating_sub(1),
            None if forward => 0,
            None => order.len().checked_sub(1)?,
        };
        let row = order.get(next)?.clone();
        self.extend_to(row.clone(), order);
        Some(row)
    }

    pub fn select_all(&mut self, order: &[K]) {
        self.rows = order.iter().cloned().collect();
        self.anchor = order.first().cloned();
        self.head = order.last().cloned();
    }

    /// Replace the whole selection, keeping it a single range when possible.
    pub fn replace(&mut self, rows: impl IntoIterator<Item = K>) {
        let rows: Vec<_> = rows.into_iter().collect();
        self.select_all(&rows);
    }

    /// Forget rows that left the list.
    pub fn retain(&mut self, order: &[K]) {
        let present: HashSet<_> = order.iter().collect();
        self.rows.retain(|row| present.contains(row));
        self.anchor = self.anchor.take().filter(|row| present.contains(row));
        self.head = self.head.take().filter(|row| present.contains(row));
    }

    fn extend_to(&mut self, row: K, order: &[K]) {
        let position = |row: &K| order.iter().position(|candidate| candidate == row);
        let Some(to) = position(&row) else { return };
        let anchor = self.anchor.as_ref().and_then(position);
        let Some(anchor) = anchor else {
            self.rows.insert(row.clone());
            self.anchor = Some(row.clone());
            self.head = Some(row);
            return;
        };
        // Shrinking a range releases its old tail but keeps separate picks.
        if let Some(head) = self.head.as_ref().and_then(position) {
            for old in &order[anchor.min(head)..=anchor.max(head)] {
                self.rows.remove(old);
            }
        }
        self.rows
            .extend(order[anchor.min(to)..=anchor.max(to)].iter().cloned());
        self.head = Some(row);
    }
}

#[cfg(test)]
mod tests {
    use super::{Selection, SelectionGesture::*};

    #[test]
    fn ranges_pivot_on_the_anchor_and_keep_separate_picks() {
        let order: Vec<_> = (0..10).collect();
        let mut selection = Selection::default();
        selection.apply(0, Toggle, &order);
        selection.apply(4, Toggle, &order);
        selection.apply(7, Extend, &order);
        assert_eq!(selection.ordered(&order), [0, 4, 5, 6, 7]);
        selection.apply(3, Extend, &order);
        assert_eq!(selection.ordered(&order), [0, 3, 4]);
        selection.apply(3, Toggle, &order);
        assert_eq!(selection.ordered(&order), [0, 4]);
    }

    #[test]
    fn keyboard_steps_grow_and_shrink_without_leaving_the_list() {
        let order: Vec<_> = (0..3).collect();
        let mut selection = Selection::default();
        assert_eq!(selection.step(true, &order), Some(0));
        assert_eq!(selection.step(true, &order), Some(1));
        assert_eq!(selection.step(true, &order), Some(2));
        assert_eq!(selection.step(true, &order), Some(2));
        assert_eq!(selection.len(), 3);
        assert_eq!(selection.step(false, &order), Some(1));
        assert_eq!(selection.ordered(&order), [0, 1]);
        assert_eq!(Selection::<usize>::default().step(true, &[]), None);
    }

    #[test]
    fn retained_rows_follow_the_list() {
        let mut selection = Selection::default();
        selection.select_all(&['a', 'b', 'c']);
        selection.retain(&['c', 'a']);
        assert_eq!(selection.ordered(&['c', 'a']), ['c', 'a']);
        // The lost range end must not resurrect a removed row.
        selection.apply('c', Extend, &['c', 'a']);
        assert_eq!(selection.ordered(&['c', 'a']), ['c', 'a']);
        assert!(!selection.contains(&'b'));
    }
}

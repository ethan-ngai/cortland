//! Reorder arithmetic shared by playlists and the queue.
use std::collections::HashSet;

/// The row order after gathering `picked` into one block at the gap before
/// `before`. Returns `None` when the drop leaves every row in place.
pub fn move_block(len: usize, picked: &[usize], before: usize) -> Option<Vec<usize>> {
    let picked: HashSet<_> = picked.iter().copied().filter(|&row| row < len).collect();
    let before = before.min(len);
    let kept = |range: std::ops::Range<usize>| range.filter(|row| !picked.contains(row));
    let order: Vec<_> = kept(0..before)
        .chain((0..len).filter(|row| picked.contains(row)))
        .chain(kept(before..len))
        .collect();
    order
        .iter()
        .enumerate()
        .any(|(index, &row)| index != row)
        .then_some(order)
}

enum PatchRow<T> {
    /// A row from the current list.
    Kept(usize),
    New(T),
}

/// A list edit that can be reversed without copying the list. Applying a patch
/// returns the one that undoes it.
pub struct ListPatch<T> {
    rows: Vec<PatchRow<T>>,
    /// The length of the list this patch describes.
    len: usize,
}

impl<T> ListPatch<T> {
    /// Keep the listed rows, in this order.
    pub fn arrange(len: usize, order: &[usize]) -> Self {
        Self {
            rows: order.iter().map(|&row| PatchRow::Kept(row)).collect(),
            len,
        }
    }

    pub fn insert(len: usize, before: usize, items: Vec<T>) -> Self {
        let before = before.min(len);
        Self {
            rows: (0..before)
                .map(PatchRow::Kept)
                .chain(items.into_iter().map(PatchRow::New))
                .chain((before..len).map(PatchRow::Kept))
                .collect(),
            len,
        }
    }

    /// For each new row, the row it comes from. `None` marks an added item.
    pub fn origins(&self) -> impl Iterator<Item = Option<usize>> + '_ {
        self.rows.iter().map(|row| match row {
            PatchRow::Kept(row) => Some(*row),
            PatchRow::New(_) => None,
        })
    }

    /// Returns `None`, leaving the list alone, if it is not the one described.
    pub fn apply(self, list: &mut Vec<T>) -> Option<Self> {
        let mut seen = vec![false; list.len()];
        let valid = self.len == list.len()
            && self.rows.iter().all(|row| match row {
                PatchRow::Kept(row) => seen
                    .get_mut(*row)
                    .is_some_and(|seen| !std::mem::replace(seen, true)),
                PatchRow::New(_) => true,
            });
        if !valid {
            return None;
        }
        let len = self.rows.len();
        let mut old: Vec<_> = list.drain(..).map(PatchRow::New).collect();
        for (index, row) in self.rows.into_iter().enumerate() {
            list.push(match row {
                PatchRow::New(item) => item,
                PatchRow::Kept(row) => {
                    match std::mem::replace(&mut old[row], PatchRow::Kept(index)) {
                        PatchRow::New(item) => item,
                        PatchRow::Kept(_) => unreachable!("each row is kept once"),
                    }
                }
            });
        }
        Some(Self { rows: old, len })
    }
}

#[cfg(test)]
mod tests {
    use super::{ListPatch, move_block};

    #[test]
    fn patches_undo_and_redo_moves_removals_and_inserts() {
        let base = vec!["a", "b", "c", "d"];
        for (patch, expected) in [
            (
                ListPatch::arrange(4, &[2, 0, 1, 3]),
                vec!["c", "a", "b", "d"],
            ),
            (ListPatch::arrange(4, &[3, 0]), vec!["d", "a"]),
            (ListPatch::arrange(4, &[]), vec![]),
            (
                ListPatch::insert(4, 1, vec!["x", "y"]),
                vec!["a", "x", "y", "b", "c", "d"],
            ),
        ] {
            let mut list = base.clone();
            let undo = patch.apply(&mut list).unwrap();
            assert_eq!(list, expected);
            let redo = undo.apply(&mut list).unwrap();
            assert_eq!(list, base);
            redo.apply(&mut list).unwrap();
            assert_eq!(list, expected);
        }
    }

    #[test]
    fn patches_for_another_list_change_nothing() {
        for patch in [
            ListPatch::arrange(3, &[0, 1, 2]),
            ListPatch::arrange(2, &[0, 0]),
            ListPatch::arrange(2, &[2]),
        ] {
            let mut list = vec![1, 2];
            assert!(patch.apply(&mut list).is_none());
            assert_eq!(list, [1, 2]);
        }
    }

    #[test]
    fn blocks_gather_in_display_order_at_the_gap() {
        assert_eq!(move_block(5, &[3, 0], 2), Some(vec![1, 0, 3, 2, 4]));
        assert_eq!(move_block(5, &[0], 5), Some(vec![1, 2, 3, 4, 0]));
        assert_eq!(move_block(5, &[4], 0), Some(vec![4, 0, 1, 2, 3]));
        // Both gaps beside a block are its current position.
        for gap in 1..=3 {
            assert_eq!(move_block(5, &[1, 2], gap), None);
        }
        assert_eq!(move_block(3, &[9], 0), None);
    }
}

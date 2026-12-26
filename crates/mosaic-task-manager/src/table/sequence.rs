//! Find disjoint splices anchored around a longest increasing subsequence of retained keys.
//! Never splice numerical updates or re-create objects for reordered rows.
use std::{collections::HashMap, hash::Hash, ops::Range};
pub fn edits<K: Eq + Hash + Copy>(old: &[K], new: &[K]) -> Vec<(usize, usize, Range<usize>)> {
    let before: HashMap<_, _> = old
        .iter()
        .copied()
        .enumerate()
        .map(|(i, k)| (k, i))
        .collect();
    let mut tails = Vec::<(usize, usize)>::new();
    let mut chain = Vec::<(usize, usize, Option<usize>)>::new();
    for (j, k) in new.iter().enumerate() {
        if let Some(&i) = before.get(k) {
            let t = tails.partition_point(|(x, _)| *x < i);
            let pred = t.checked_sub(1).map(|n| tails[n].1);
            let at = chain.len();
            chain.push((i, j, pred));
            if t == tails.len() {
                tails.push((i, at))
            } else {
                tails[t] = (i, at)
            }
        }
    }
    let mut anchors = Vec::new();
    let mut end = tails.last().map(|x| x.1);
    while let Some(at) = end {
        let (i, j, pred) = chain[at];
        anchors.push((i, j));
        end = pred;
    }
    anchors.reverse();
    anchors.push((old.len(), new.len()));
    let (mut a, mut b) = (0, 0);
    let mut out = Vec::new();
    for (i, j) in anchors {
        if a < i || b < j {
            out.push((a, i, b..j));
        }
        a = i + 1;
        b = j + 1;
    }
    // A dense ranking change can otherwise send thousands of GListModel events.
    // Keep the 31 longest untouched runs; bridge shorter gaps with the SAME row objects.
    const MAX_EDITS: usize = 32;
    if out.len() <= MAX_EDITS {
        return out;
    }
    let mut gaps: Vec<_> = out
        .windows(2)
        .enumerate()
        .map(|(i, w)| (w[1].0 - w[0].1, i + 1))
        .collect();
    gaps.select_nth_unstable_by(MAX_EDITS - 1, |a, b| b.cmp(a));
    let keep: std::collections::HashSet<_> =
        gaps[..MAX_EDITS - 1].iter().map(|(_, i)| *i).collect();
    let mut compressed = Vec::<(usize, usize, Range<usize>)>::with_capacity(MAX_EDITS);
    for (i, (a, b, ins)) in out.into_iter().enumerate() {
        if i == 0 || keep.contains(&i) {
            compressed.push((a, b, ins));
        } else if let Some((_start, end, range)) = compressed.last_mut() {
            *end = b;
            range.end = ins.end;
        }
    }
    compressed
}
#[cfg(test)]
mod tests {
    #[test]
    fn sparse_changes_never_rebind_unrelated_items() {
        let a = [1, 2, 3, 4, 5, 6];
        let b = [1, 8, 3, 4, 9, 6];
        assert_eq!(super::edits(&a, &b), vec![(1, 2, 1..2), (4, 5, 4..5)]);
    }
    #[test]
    fn permutations_match_including_births_and_exits() {
        for seed in 0..128usize {
            let mut a = (0..35).collect::<Vec<_>>();
            let b = (0..32).map(|n| (n * 17 + seed) % 43).collect::<Vec<_>>();
            for (s, e, r) in super::edits(&a, &b).into_iter().rev() {
                a.splice(s..e, b[r].iter().copied());
            }
            assert_eq!(a, b);
        }
    }
    #[test]
    fn dense_reorder_has_a_bounded_gtk_notification_count() {
        let old: Vec<_> = (0..6000).collect();
        let new: Vec<_> = (0..3000).flat_map(|i| [i + 3000, i]).collect();
        let patches = super::edits(&old, &new);
        assert!(
            patches.len() <= 32,
            "{} GTK emissions for one reorder",
            patches.len()
        );
        let mut got = old;
        for (s, e, r) in patches.into_iter().rev() {
            got.splice(s..e, new[r].iter().copied());
        }
        assert_eq!(got, new);
    }
}

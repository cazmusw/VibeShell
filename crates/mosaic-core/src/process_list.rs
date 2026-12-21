//! Search and incremental updates for process lists without presentation types.
use std::ops::Range;

pub fn matches_query(
    query: &str,
    own_only: bool,
    own: bool,
    name: &str,
    pid: i32,
    user: &str,
) -> bool {
    (!own_only || own)
        && (query.is_empty()
            || name.to_lowercase().contains(query)
            || pid.to_string().contains(query)
            || user.to_lowercase().contains(query))
}

#[derive(Debug, PartialEq, Eq)]
pub struct RowPatch {
    pub remove: Range<usize>,
    pub insert: Range<usize>,
}

pub fn changed_rows<T: Eq>(before: &[T], after: &[T]) -> Option<RowPatch> {
    if before == after {
        return None;
    }

    let prefix = before.iter().zip(after).take_while(|(a, b)| a == b).count();
    let suffix = before[prefix..]
        .iter()
        .rev()
        .zip(after[prefix..].iter().rev())
        .take_while(|(a, b)| a == b)
        .count();
    Some(RowPatch {
        remove: prefix..before.len() - suffix,
        insert: prefix..after.len() - suffix,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filter_matches_name_pid_or_user_and_respects_current_user() {
        for query in ["проц", "812", "польз", ""] {
            assert!(matches_query(
                query,
                true,
                true,
                "Процесс",
                812,
                "Пользователь"
            ));
            assert!(!matches_query(
                query,
                true,
                false,
                "Процесс",
                812,
                "Пользователь"
            ));
            assert!(matches_query(
                query,
                false,
                false,
                "Процесс",
                812,
                "Пользователь"
            ));
        }
        assert!(!matches_query(
            "other",
            false,
            true,
            "Процесс",
            812,
            "Пользователь"
        ));
    }

    #[test]
    fn changed_span_leaves_equal_prefix_and_suffix_untouched() {
        type Case<'a> = (&'a [u32], &'a [u32], Range<usize>, Range<usize>);
        let cases: &[Case<'_>] = &[
            (&[0, 1, 2, 3], &[0, 4, 3], 1..3, 1..2),
            (&[1, 3], &[1, 2, 3], 1..1, 1..2),
            (&[1, 2, 3], &[1, 3], 1..2, 1..1),
            (&[], &[1, 2], 0..0, 0..2),
        ];
        for (old, new, removed, inserted) in cases {
            let patch = changed_rows(old, new).unwrap();
            assert_eq!(&patch.remove, removed);
            assert_eq!(&patch.insert, inserted);
            let mut rows = old.to_vec();
            rows.splice(patch.remove, new[patch.insert].iter().copied());
            assert_eq!(rows, *new);
        }
        assert_eq!(changed_rows(&[1, 2], &[1, 2]), None);
    }
}

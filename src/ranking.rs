pub const RANK_GAP: i64 = 1000;

/// Computes a rank strictly between `before` and `after` (whichever are
/// present), or `None` if no integer fits — the caller must then rebalance
/// the whole scope with fresh, gapped ranks (see `docs/superpowers/specs/2026-08-21-concurrent-usage-design.md` §2).
pub fn midpoint_rank(before: Option<i64>, after: Option<i64>) -> Option<i64> {
    match (before, after) {
        (None, None) => Some(RANK_GAP),
        (None, Some(a)) => {
            let candidate = a / 2;
            if candidate > 0 && candidate < a { Some(candidate) } else { None }
        }
        (Some(b), None) => Some(b + RANK_GAP),
        (Some(b), Some(a)) => {
            let candidate = b + (a - b) / 2;
            if candidate > b && candidate < a { Some(candidate) } else { None }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_scope_starts_at_the_gap() {
        assert_eq!(midpoint_rank(None, None), Some(RANK_GAP));
    }

    #[test]
    fn moving_to_the_front_halves_the_first_rank() {
        assert_eq!(midpoint_rank(None, Some(1000)), Some(500));
    }

    #[test]
    fn moving_to_the_back_adds_a_full_gap() {
        assert_eq!(midpoint_rank(Some(1000), None), Some(2000));
    }

    #[test]
    fn moving_between_two_ranks_takes_the_midpoint() {
        assert_eq!(midpoint_rank(Some(1000), Some(2000)), Some(1500));
    }

    #[test]
    fn adjacent_ranks_have_no_room_and_return_none() {
        assert_eq!(midpoint_rank(Some(1000), Some(1001)), None);
    }

    #[test]
    fn no_room_below_rank_one_returns_none() {
        assert_eq!(midpoint_rank(None, Some(1)), None);
    }

    #[test]
    fn tight_gap_below_rank_two_still_finds_room() {
        assert_eq!(midpoint_rank(None, Some(2)), Some(1));
    }
}

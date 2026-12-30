//! What someone changed, brought on what is saved now: who edits read it
//! some time before, and in between another window, or another device, may
//! have changed it too.

/// A value read, edited (`mine`) and as it's `now`: the one that changed;
/// `None` when both did, to different values: nobody's is lost unsaid.
pub fn merged<T: PartialEq>(read: &T, mine: T, now: T) -> Option<T> {
    match (mine == *read, now == *read) {
        (true, _) => Some(now),
        (false, true) => Some(mine),
        (false, false) => (mine == now).then_some(mine),
    }
}

/// `added` in `list`, each after the one it follows in `order` (at the
/// start when none of those before it is there).
pub fn woven<T: PartialEq + Clone>(list: Vec<T>, order: &[T], added: &[T]) -> Vec<T> {
    order
        .iter()
        .enumerate()
        .filter(|(_, item)| added.contains(item))
        .fold(list, |mut list, (i, item)| {
            let before = order.iter().take(i).rev();
            let at = before
                .filter_map(|b| list.iter().position(|there| there == b))
                .map(|found| found + 1)
                .next()
                .unwrap_or(0);
            list.insert(at.min(list.len()), item.clone());
            list
        })
}

/// Of the forms `mine` and `now`, the one `part` is taken from, by the
/// rule of `merged`; `None` when it changed in both, to different values.
pub fn from<'a, F, K: PartialEq>(
    read: &F,
    mine: &'a F,
    now: &'a F,
    part: impl Fn(&F) -> K,
) -> Option<&'a F> {
    let (was, here, there) = (part(read), part(mine), part(now));
    match (here == was, there == was) {
        (true, _) => Some(now),
        (false, true) => Some(mine),
        (false, false) => (here == there).then_some(mine),
    }
}

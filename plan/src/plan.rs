//! Decides which shared layers a machine should have, given the improvements that are wanted.
//!
//! A layer holds whole pages. If two improvements change the same page, the higher layer hides the lower one there.
//! Five rules keep that safe:
//! 1. Each layer is built on top of all code layers below it, including those of withdrawn improvements ([`below`]).
//! 2. A code layer is never removed from a running machine, because a thread may be executing inside it. Only the door
//!    is removed.
//! 3. A machine that has an improvement also has all code layers below it.
//! 4. An improvement whose pages contain another improvement's door rests on it, and is withdrawn together with it
//!    ([`rests_on`]).
//! 5. A door gets a new name each time it opens: `x.door`, `x.door.2`, and so on. Virtax expects a layer name to be
//!    used once. When no machine has a door, the pool drops that layer. Saving it again under the same name could leave
//!    two copies in the pool.

/// One improvement: a faster version of one function, for every machine that has the layer `parent`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Improvement {
    pub id: String,
    /// The shared layer this improvement sits on: the highest layer that holds a page it changes.
    pub parent: String,
    /// The layers to insert above the parent, lowest first. The last one is the door.
    pub layers: Vec<String>,
    /// Percentage of the family's machines that should have it. 0 means it is withdrawn.
    pub share: u8,
    /// Position among the improvements of the same parent. A higher order sits higher in the stack, and no two are
    /// equal.
    pub order: u64,
    /// Improvements whose doors are in pages that this one also changes.
    pub rests_on: Vec<String>,
}

/// Whether `machine` is in the first `share` percent. The answer depends only on the machine's ID, so a machine that is
/// included at 5% is still included at 50%.
pub fn chosen(improvement: &Improvement, machine: &str) -> bool {
    let mut hash = 0xcbf2_9ce4_8422_2325_u64; // FNV-1a
    for byte in improvement.id.bytes().chain([0]).chain(machine.bytes()) {
        hash = (hash ^ u64::from(byte)).wrapping_mul(0x0000_0100_0000_01b3);
    }
    (hash >> 32) % 100 < u64::from(improvement.share)
}

/// The shared layers `machine` should have, lowest first, given the layers it has now. The function is idempotent. It
/// never moves or drops a layer that belongs to no improvement, and it keeps existing code layers: only doors are
/// removed.
pub fn wanted(under: &[String], machine: &str, improvements: &[Improvement]) -> Vec<String> {
    lay(under, improvements, |one| chosen(one, machine), |code| under.contains(code))
}

/// The layers to build a new improvement on, given a family's layers up to and including its parent. These are all code
/// layers ever rolled out, plus the doors of all improvements that are not withdrawn, except the one being replaced.
pub fn below(under: &[String], improvements: &[Improvement], replaces: Option<&str>) -> Vec<String> {
    lay(under, improvements, |one| one.share > 0 && Some(one.id.as_str()) != replaces, |_| true)
}

/// Improvements whose layers were built on top of the code of `one`.
fn needs_code_of<'a>(one: &Improvement, improvements: &'a [Improvement]) -> impl Iterator<Item = &'a str> {
    improvements.iter().filter(|higher| higher.parent == one.parent && higher.order > one.order).map(|higher| higher.id.as_str())
}

/// Every layer that must be available before a machine gets `one`: its own layers, and the code layers it was built on.
pub fn needs<'a>(one: &'a Improvement, improvements: &'a [Improvement]) -> impl Iterator<Item = &'a String> {
    let lower = improvements.iter().filter(|lower| lower.parent == one.parent && lower.order < one.order);
    lower.flat_map(|lower| lower.layers.split_last().map_or(&[][..], |(_, code)| code)).chain(&one.layers)
}

/// Whether `layer` is a current or former door of `one`.
fn is_door_of(one: &Improvement, layer: &str) -> bool {
    let id = one.layers.last().and_then(|door| door.rsplit_once(".door")).map(|(id, _)| id);
    let rest = id.and_then(|id| layer.strip_prefix(id)).and_then(|rest| rest.strip_prefix(".door"));
    rest.is_some_and(|rest| rest.is_empty() || rest.starts_with('.'))
}

/// The next name for a door that is currently called `door`.
pub fn next_door(door: &str) -> String {
    let (id, number) = door.rsplit_once(".door").unwrap_or((door, ""));
    let number: u64 = number.trim_start_matches('.').parse().unwrap_or(1);
    format!("{id}.door.{}", number + 1)
}

fn lay(
    under: &[String],
    improvements: &[Improvement],
    asked: impl Fn(&Improvement) -> bool,
    keeps: impl Fn(&String) -> bool,
) -> Vec<String> {
    let mut sorted: Vec<&Improvement> = improvements.iter().collect();
    sorted.sort_by_key(|one| one.order);
    let mut open: Vec<&str> = Vec::new();
    for one in &sorted {
        if asked(one) && one.rests_on.iter().all(|id| open.contains(&id.as_str())) {
            open.push(&one.id);
        }
    }
    let ours = |layer: &String| improvements.iter().any(|one| one.layers.contains(layer) || is_door_of(one, layer));
    let mut wanted = Vec::new();
    for layer in under.iter().filter(|layer| !ours(layer)) {
        wanted.push(layer.clone());
        for one in sorted.iter().filter(|one| one.parent == *layer) {
            let Some((door, code)) = one.layers.split_last() else { continue };
            let is_open = open.contains(&one.id.as_str());
            // A higher improvement was built on this code, and its door may jump through a stepping stone in it.
            let needed = is_open || needs_code_of(one, improvements).any(|higher| open.contains(&higher));
            wanted.extend(code.iter().filter(|layer| needed || keeps(layer)).cloned());
            wanted.extend(is_open.then(|| door.clone()));
        }
    }
    wanted
}

/// One call to the host module.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Step {
    TakeOut { layer: String },
    Insert { layer: String, above: String },
}

/// The calls that take a running machine from `under` to `wanted`. Layers are removed from the top down and inserted
/// from the bottom up. So a door closes before its code is removed, and code is in place before its door opens.
pub fn steps(under: &[String], wanted: &[String]) -> Vec<Step> {
    let mut steps: Vec<Step> = under
        .iter()
        .rev()
        .filter(|layer| !wanted.contains(layer))
        .map(|layer| Step::TakeOut { layer: layer.clone() })
        .collect();
    for pair in wanted.windows(2).filter(|pair| !under.contains(&pair[1])) {
        steps.push(Step::Insert { layer: pair[1].clone(), above: pair[0].clone() });
    }
    steps
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(names: &[&str]) -> Vec<String> {
        names.iter().map(ToString::to_string).collect()
    }

    fn faster(share: u8) -> Improvement {
        Improvement {
            id: "adler-1".into(),
            parent: "base".into(),
            layers: names(&["code", "door"]),
            share,
            order: 1,
            rests_on: vec![],
        }
    }

    fn second(share: u8, rests_on: &[&str]) -> Improvement {
        let layers = names(&["code2", "door2"]);
        Improvement { id: "crc-1".into(), layers, order: 2, rests_on: names(rests_on), ..faster(share) }
    }

    #[test]
    fn a_new_fork_of_an_old_point_gets_the_layers_above_the_parent() {
        assert_eq!(wanted(&names(&["base", "point"]), "m1", &[faster(100)]), names(&["base", "code", "door", "point"]));
    }

    #[test]
    fn a_door_from_an_earlier_time_goes_when_the_next_one_comes_and_with_a_withdrawal() {
        assert_eq!(next_door("kin-a_1-1.door"), "kin-a_1-1.door.2");
        assert_eq!(next_door("kin-a_1-1.door.9"), "kin-a_1-1.door.10");
        let mut one = Improvement { layers: names(&["kin-a-1.code", "kin-a-1.door.2"]), ..faster(100) };
        let slept = names(&["base", "kin-a-1.code", "kin-a-1.door", "own"]);
        assert_eq!(wanted(&slept, "m", &[one.clone()]), names(&["base", "kin-a-1.code", "kin-a-1.door.2", "own"]));
        one.share = 0;
        assert_eq!(wanted(&slept, "m", &[one.clone()]), names(&["base", "kin-a-1.code", "own"]));
        // Another improvement's name may start with the same text.
        let other = names(&["base", "kin-a-12.door", "own"]);
        assert_eq!(wanted(&other, "m", &[one]), other);
    }

    #[test]
    fn asking_twice_changes_nothing() {
        let once = wanted(&names(&["base", "point"]), "m1", &[faster(100)]);
        assert_eq!(wanted(&once, "m1", &[faster(100)]), once);
        assert_eq!(steps(&once, &once), vec![]);
    }

    #[test]
    fn the_code_goes_in_before_the_door_and_only_the_door_goes_out() {
        let insert = |layer: &str, above: &str| Step::Insert { layer: layer.into(), above: above.into() };
        let old = names(&["base", "point"]);
        let new = wanted(&old, "m1", &[faster(100)]);
        assert_eq!(steps(&old, &new), vec![insert("code", "base"), insert("door", "code")]);
        let back = wanted(&new, "m1", &[faster(0)]);
        assert_eq!(back, names(&["base", "code", "point"]));
        assert_eq!(steps(&new, &back), vec![Step::TakeOut { layer: "door".into() }]);
        let again = wanted(&back, "m1", &[faster(100)]);
        assert_eq!(steps(&back, &again), vec![insert("door", "code")]);
    }

    #[test]
    fn a_machine_that_never_had_it_and_a_stranger_get_nothing() {
        assert_eq!(wanted(&names(&["base", "point"]), "m1", &[faster(0)]), names(&["base", "point"]));
        assert_eq!(wanted(&names(&["other", "point"]), "m1", &[faster(100)]), names(&["other", "point"]));
    }

    #[test]
    fn a_growing_share_only_adds_machines_and_comes_out_about_right() {
        let machines: Vec<String> = (0..1000).map(|index| format!("mch_{index}")).collect();
        let at = |share| machines.iter().filter(|machine| chosen(&faster(share), machine)).collect::<Vec<_>>();
        let (few, half) = (at(5), at(50));
        assert!(few.iter().all(|machine| half.contains(machine)));
        assert!((25..=85).contains(&few.len()) && (430..=570).contains(&half.len()), "{} {}", few.len(), half.len());
        assert_eq!((at(0).len(), at(100).len()), (0, 1000));
    }

    #[test]
    fn two_improvements_of_one_parent_lie_in_their_order_whatever_order_they_are_told_in() {
        let both = names(&["base", "code", "door", "code2", "door2", "point"]);
        let start = names(&["base", "point"]);
        assert_eq!(wanted(&start, "m1", &[second(100, &[]), faster(100)]), both);
        assert_eq!(wanted(&both, "m1", &[faster(0), second(100, &[])]), names(&["base", "code", "code2", "door2", "point"]));
        let only_second = wanted(&start, "m1", &[faster(0), second(100, &[])]);
        assert_eq!(only_second, names(&["base", "code", "code2", "door2", "point"]));
        let insert = |layer: &str, above: &str| Step::Insert { layer: layer.into(), above: above.into() };
        assert_eq!(steps(&only_second, &both), vec![insert("door", "code")]);
    }

    #[test]
    fn who_gets_an_improvement_gets_the_code_below_it_which_has_the_stepping_stones() {
        let never_had_the_first = wanted(&names(&["base", "point"]), "m1", &[faster(0), second(100, &[])]);
        assert_eq!(never_had_the_first, names(&["base", "code", "code2", "door2", "point"]));
        assert_eq!(needs(&second(100, &[]), &[faster(0), second(100, &[])]).collect::<Vec<_>>(), ["code", "code2", "door2"]);
        assert_eq!(needs(&faster(100), &[faster(100), second(100, &[])]).collect::<Vec<_>>(), ["code", "door"]);
    }

    #[test]
    fn what_rests_on_a_withdrawn_improvement_goes_with_it_the_higher_door_first() {
        let both = names(&["base", "code", "door", "code2", "door2", "point"]);
        let back = wanted(&both, "m1", &[faster(0), second(100, &["adler-1"])]);
        assert_eq!(back, names(&["base", "code", "code2", "point"]));
        let out = |layer: &str| Step::TakeOut { layer: layer.into() };
        assert_eq!(steps(&both, &back), vec![out("door2"), out("door")]);
        assert_eq!(wanted(&names(&["base"]), "m1", &[second(100, &["lost"])]), names(&["base"]));
    }

    #[test]
    fn a_new_one_is_made_over_every_code_layer_and_the_doors_still_open() {
        let family = names(&["base"]);
        assert_eq!(below(&family, &[faster(5), second(0, &[])], None), names(&["base", "code", "door", "code2"]));
        assert_eq!(below(&family, &[faster(100)], Some("adler-1")), names(&["base", "code"]));
    }
}

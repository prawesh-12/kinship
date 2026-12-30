//! Computes the bytes that switch a function to its new version. The new code goes into free space after the library's
//! code. A *door* sends callers there: a jump that replaces exactly one instruction at the old function's entry.
//!
//! That instruction has four bytes, which is too short for a long jump. So a door has two steps: a short jump at the
//! entry to a nearby spot that no program executes, and a long jump at that spot. A thread can be between the two when
//! the door is removed, and it must then return to the original function. Two kinds of spots allow that:
//! 1. The padding right before the function. Without the door, it is a no-op that runs into the function.
//! 2. Padding before another function that holds a *stepping stone*: a permanent jump back into the body of the
//!    original function. An open door only changes the target of that jump. The stone is added with the first
//!    improvement of its page, below every door on that page, and is never removed ([`stones`]).
//!
//! An internal function starts with real work, so its first instruction cannot be replaced safely. Its callers use
//! plain `call` instructions that contain the target address, so the door goes into each of those calls instead
//! ([`redirect_calls`]). A call that Kinship does not know about still reaches the original.

const PAGE: usize = 4096;
/// `endbr64` does nothing in a normal program. A function can have a door at its entry only if it starts with this
/// instruction.
pub const ENDBR64: [u8; 4] = [0xf3, 0x0f, 0x1e, 0xfa];

/// Bytes to replace, all within one 4 KiB page. `at` is an offset from the start of the given code.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Edit {
    pub at: usize,
    pub old: Vec<u8>,
    pub new: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NoDoor {
    /// The function does not start with `endbr64`.
    OtherFirstInstruction,
    /// There are not five unused bytes close enough in the same page, or the first improvement of this page added no
    /// stepping stone for this function.
    NoPaddingNearby,
    /// A given call site is not a call to the function, or it crosses a page boundary.
    OtherCall,
    /// The space for the new code is not empty, or it crosses a page boundary.
    NoRoom,
}

/// The strictest alignment that new code may need. GCC aligns the 32-byte constants of AVX2 this way.
pub const ALIGNED: usize = 32;

/// Finds space for `length` bytes of new code: the first multiple of 32 after the library's last code byte at `end` and
/// after all code added before, within one page. `code` is the same as in [`redirect`]. It must be read through every
/// layer that the new improvement is built on, so that used space is never handed out twice.
pub fn room(code: &[u8], end: usize, length: usize) -> Option<usize> {
    let used = code.iter().rposition(|&byte| byte != 0).map_or(0, |last| last + 1);
    let at = used.max(end).next_multiple_of(ALIGNED);
    (length > 0 && at + length <= code.len() && at / PAGE == (at + length - 1) / PAGE).then_some(at)
}

/// Finds where an earlier improvement already placed this exact code, so that rolling it out again uses no more space.
/// `original` is where the code continues when it passes a call to the original: after the first instruction, or at
/// `entry` if the function has no door there.
pub fn lies_at(code: &[u8], new: &[u8], entry: usize, at_the_entry: bool) -> Option<usize> {
    let original = if at_the_entry { entry + ENDBR64.len() } else { entry };
    let there = |at: &usize| aimed(new, original, *at).is_some_and(|new| code[*at..].starts_with(&new));
    let last_page = code.len().saturating_sub(1) / PAGE * PAGE;
    (last_page..code.len()).step_by(ALIGNED).find(there).filter(|_| !new.is_empty())
}

/// The edits for the new code at `free` and the door at `entry`. `code` is the library's code as it is in memory, from
/// the start of a page. The `code` edits go into the first layer and the `door` edits into the second.
pub fn redirect(code: &[u8], entry: usize, free: usize, new: &[u8]) -> Result<(Edit, Vec<Edit>), NoDoor> {
    if code.get(entry..entry + 4) != Some(&ENDBR64[..]) {
        return Err(NoDoor::OtherFirstInstruction);
    }
    let placed = placed(code, free, new, entry + 4)?;
    let step = before(code, entry).or_else(|| stone_of(code, entry)).ok_or(NoDoor::NoPaddingNearby)?;
    let short = i8::try_from(step as i64 - (entry as i64 + 2)).map_err(|_| NoDoor::NoPaddingNearby)?;
    // Two bytes jump, and the other two are never reached. The whole first instruction is replaced, so none of it is
    // left behind.
    let door = vec![0xeb, short as u8, 0xcc, 0xcc];
    Ok((placed, vec![jump(code, step, free).ok_or(NoDoor::NoRoom)?, edit(code, entry, door)]))
}

/// The placeholder address of the original function that new code is linked against. It is far away from the new code
/// itself. See [`aimed`].
pub const ORIGINAL: i64 = 0x1000_0000;

/// The offsets in `new` of jumps and calls to the original, [`ORIGINAL`].
pub fn to_original(new: &[u8]) -> Vec<usize> {
    let leads = |at: &usize| {
        let far = new[*at..*at + 4].try_into().map(i32::from_le_bytes).unwrap_or(0);
        i64::from(far) == ORIGINAL - (*at as i64 + 4)
    };
    (0..new.len().saturating_sub(3)).filter(leads).collect()
}

/// `new` as it must look at `free`: its jumps to the original function now go to `original`. That is the address after
/// the first instruction if the door replaces that instruction.
fn aimed(new: &[u8], original: usize, free: usize) -> Option<Vec<u8>> {
    let mut aimed = new.to_vec();
    for at in to_original(new) {
        let far = i32::try_from(original as i64 - (free + at + 4) as i64).ok()?;
        aimed[at..at + 4].copy_from_slice(&far.to_le_bytes());
    }
    Some(aimed)
}

/// The new code at `free`, with its jumps to the original pointing at `original`. Fails unless the space is empty or
/// already holds this code.
fn placed(code: &[u8], free: usize, new: &[u8], original: usize) -> Result<Edit, NoDoor> {
    let place = code.get(free..free + new.len()).ok_or(NoDoor::NoRoom)?;
    let aimed = aimed(new, original, free).ok_or(NoDoor::NoRoom)?;
    let is_free = place.iter().all(|&byte| byte == 0) || place == aimed;
    if new.is_empty() || !is_free || free / PAGE != (free + new.len() - 1) / PAGE {
        return Err(NoDoor::NoRoom);
    }
    Ok(edit(code, free, aimed))
}

/// Like [`redirect`], but the door is at `calls`: every plain call or jump to the function at `entry`.
pub fn redirect_calls(
    code: &[u8],
    calls: &[usize],
    entry: usize,
    free: usize,
    new: &[u8],
) -> Result<(Edit, Vec<Edit>), NoDoor> {
    let door = |at: &usize| {
        let there = code.get(*at..*at + 5).ok_or(NoDoor::OtherCall)?;
        let leads = |to: usize| Some(i32::try_from(to as i64 - (*at as i64 + 5)).ok()?.to_le_bytes());
        if !matches!(there[0], 0xe8 | 0xe9) || leads(entry).is_none_or(|far| there[1..] != far) || !fits_a_page(*at, 5) {
            return Err(NoDoor::OtherCall);
        }
        let mut new = vec![there[0]];
        new.extend(leads(free).ok_or(NoDoor::NoRoom)?);
        Ok(edit(code, *at, new))
    };
    if calls.is_empty() {
        return Err(NoDoor::OtherCall);
    }
    Ok((placed(code, free, new, entry)?, calls.iter().map(door).collect::<Result<_, _>>()?))
}

/// Whether `length` bytes from `at` are within one page. Only then does a program see all of them change at the same
/// time.
pub fn fits_a_page(at: usize, length: usize) -> bool {
    at / PAGE == (at + length - 1) / PAGE
}

/// The stepping stones to add with the first improvement of a page. Each function in `entries` that may get a door
/// later and has no padding of its own gets one. A function with no usable spot nearby gets none.
pub fn stones(code: &[u8], entries: &[usize]) -> Vec<Edit> {
    let mut taken: Vec<usize> = entries.iter().filter_map(|entry| before(code, *entry)).collect();
    let mut stones = Vec::new();
    for entry in entries.iter().filter(|entry| before(code, **entry).is_none()) {
        let free = |at: &usize| taken.iter().all(|other| other.abs_diff(*at) >= 5);
        if code.get(*entry..entry + 4) == Some(&ENDBR64[..])
            && let Some(at) = padding(code, *entry).filter(free).min_by_key(|at| at.abs_diff(*entry))
            && let Some(stone) = jump(code, at, entry + 4)
        {
            taken.push(at);
            stones.push(stone);
        }
    }
    stones
}

/// `code` with `edits` applied.
pub fn with(code: &[u8], edits: &[Edit]) -> Vec<u8> {
    let mut code = code.to_vec();
    for edit in edits {
        code[edit.at..edit.at + edit.new.len()].copy_from_slice(&edit.new);
    }
    code
}

fn edit(code: &[u8], at: usize, new: Vec<u8>) -> Edit {
    Edit { at, old: code[at..at + new.len()].to_vec(), new }
}

/// A long jump from `at` to `to`.
fn jump(code: &[u8], at: usize, to: usize) -> Option<Edit> {
    let mut new = vec![0xe9];
    new.extend(i32::try_from(to as i64 - (at as i64 + 5)).ok()?.to_le_bytes());
    Some(edit(code, at, new))
}

/// Where the no-op of at least five bytes right before `entry` starts, in the same page. The shortest match is taken,
/// because a prefix in front of it may belong to the end of another function. Without that prefix, the rest is still a
/// no-op.
fn before(code: &[u8], entry: usize) -> Option<usize> {
    let filler = LONG.iter().filter(|filler| code[..entry].ends_with(filler)).min_by_key(|filler| filler.len())?;
    Some(entry - filler.len()).filter(|at| at / PAGE == entry / PAGE)
}

/// The offsets that a two-byte jump at `entry` can reach within its page.
fn near(code: &[u8], entry: usize) -> std::ops::Range<usize> {
    let page = entry / PAGE * PAGE;
    let last = (page + PAGE).min(code.len());
    entry.saturating_sub(126).max(page)..(entry + 129).min(last.saturating_sub(4))
}

/// The stepping stone that jumps into the body of the function at `entry`.
fn stone_of(code: &[u8], entry: usize) -> Option<usize> {
    near(code, entry).find(|at| jump(code, *at, entry + 4).is_some_and(|stone| stone.old == stone.new))
}

/// Finds five bytes of padding between two functions near `entry`. Only padding that ends at a 16-byte boundary before
/// an `endbr64` counts, so it can never be part of a function.
fn padding(code: &[u8], entry: usize) -> impl Iterator<Item = usize> {
    near(code, entry)
        .filter(move |at| *at >= entry + 4 || at + 5 <= entry)
        .filter(|at| (at + 5).is_multiple_of(16) && code.get(at + 5..at + 9) == Some(&ENDBR64[..]))
        .filter(|at| fills(&code[at.saturating_sub(16)..at + 5]))
}

/// The no-ops of at least five bytes that compilers use as padding.
const LONG: [&[u8]; 6] = [
    &[0x0f, 0x1f, 0x44, 0x00, 0x00],
    &[0x66, 0x0f, 0x1f, 0x44, 0x00, 0x00],
    &[0x0f, 0x1f, 0x80, 0x00, 0x00, 0x00, 0x00],
    &[0x0f, 0x1f, 0x84, 0x00, 0x00, 0x00, 0x00, 0x00],
    &[0x66, 0x0f, 0x1f, 0x84, 0x00, 0x00, 0x00, 0x00, 0x00],
    &[0x66, 0x2e, 0x0f, 0x1f, 0x84, 0x00, 0x00, 0x00, 0x00, 0x00],
];

/// Whether the given bytes end in one piece of padding: a run of `int3`, or one long no-op.
fn fills(bytes: &[u8]) -> bool {
    bytes.ends_with(&[0xcc; 5]) || LONG.iter().any(|filler| bytes.ends_with(filler))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn library() -> Vec<u8> {
        let mut code = vec![0u8; 2 * PAGE];
        code[0x40..0x44].copy_from_slice(&ENDBR64);
        code[0x44..0x50].fill(0x90);
        code[0x50] = 0xc3;
        code[0x51..0x56].fill(0x90);
        code[0x56..0x60].copy_from_slice(&[0x66, 0x2e, 0x0f, 0x1f, 0x84, 0, 0, 0, 0, 0]);
        code[0x60..0x64].copy_from_slice(&ENDBR64);
        code
    }

    /// Where a thread at `at` ends up if it only passes no-ops and jumps.
    fn runs_on(code: &[u8], mut at: usize) -> usize {
        loop {
            at = match code[at] {
                0xe9 => (at as i64 + 5 + i64::from(i32::from_le_bytes(code[at + 1..at + 5].try_into().unwrap()))) as usize,
                0xeb => (at as i64 + 2 + i64::from(code[at + 1] as i8)) as usize,
                _ => match LONG.iter().rev().find(|filler| code[at..].starts_with(filler)) {
                    Some(filler) => at + filler.len(),
                    None => return at,
                },
            };
        }
    }

    #[test]
    fn a_door_replaces_one_instruction_and_leads_to_the_new_code() {
        for entry in [0x40, 0x60] {
            let plain = library();
            let code = with(&plain, &stones(&plain, &[entry]));
            let (new, door) = redirect(&code, entry, 0x1800, &[0xc3; 32]).unwrap();
            assert_eq!((new.at, new.new.len()), (0x1800, 32));
            assert_eq!((door[1].at, &door[1].old[..], door[1].new.len()), (entry, &ENDBR64[..], 4));
            assert_eq!(runs_on(&with(&code, &door), entry), 0x1800);
        }
    }

    /// Wherever a thread is inside a door when the door is removed, it returns to the original function and not into a
    /// different one.
    #[test]
    fn a_thread_in_a_door_that_is_taken_out_goes_on_in_the_original() {
        let mut both = library();
        // There are too few bytes before the first function, so it needs a stepping stone. The second has its own
        // padding.
        both[0x90..0xa0].copy_from_slice(&[0x90, 0xc3, 0x0f, 0x1f, 0x40, 0, 0x66, 0x0f, 0x1f, 0x84, 0, 0, 0, 0, 0, 0][..16]);
        both[0x90..0x97].fill(0x90);
        both[0x97..0xa0].copy_from_slice(LONG[4]);
        both[0xa0..0xa4].copy_from_slice(&ENDBR64);
        let entries = [0x40, 0x60, 0xa0];
        let laid = stones(&both, &entries[..2]);
        assert_eq!(laid.len(), 1, "only the first needs one");
        let code = with(&both, &laid);
        for entry in &entries[..2] {
            let (_, door) = redirect(&code, *entry, 0x1800, &[0xc3; 32]).unwrap();
            let open = with(&code, &door);
            let mut at = *entry;
            while at != 0x1800 {
                let back = runs_on(&code, at);
                assert!(back == *entry || back == entry + 4, "from {at:#x} of the door of {entry:#x} to {back:#x}");
                at = match open[at] {
                    0xeb => (at as i64 + 2 + i64::from(open[at + 1] as i8)) as usize,
                    _ => runs_on(&open, at),
                };
            }
        }
    }

    #[test]
    fn new_code_can_hand_a_call_to_the_original() {
        // `ret`, then `jmp original`, then a constant that only resembles that jump.
        let mut new = vec![0xc3, 0xe9, 0, 0, 0, 0, 0xff, 0xff, 0xff, 0x0f];
        new[2..6].copy_from_slice(&((ORIGINAL - 6) as i32).to_le_bytes());
        assert_eq!(to_original(&new), vec![2]);
        let (made, _) = redirect(&library(), 0x60, 0x1800, &new).unwrap();
        let far = i32::from_le_bytes(made.new[2..6].try_into().unwrap());
        assert_eq!(0x1800 + 6 + far, 0x64, "behind the original's first instruction");
        assert_eq!((made.new[..2].to_vec(), made.new[6..].to_vec()), (new[..2].to_vec(), new[6..].to_vec()));
    }

    #[test]
    fn a_function_that_begins_with_real_work_has_its_door_at_the_calls() {
        let mut code = library();
        let call = |at: usize, to: usize| [&[0xe8][..], &((to as i64 - at as i64 - 5) as i32).to_le_bytes()].concat();
        code[0x200..0x205].copy_from_slice(&call(0x200, 0x300));
        code[0x700..0x705].copy_from_slice(&call(0x700, 0x300));
        code[0xffd..0x1002].copy_from_slice(&call(0xffd, 0x300));
        let mut new = vec![0xe9, 0, 0, 0, 0];
        new[1..].copy_from_slice(&((ORIGINAL - 5) as i32).to_le_bytes());
        let (made, doors) = redirect_calls(&code, &[0x200, 0x700], 0x300, 0x1800, &new).unwrap();
        assert_eq!(doors.iter().map(|door| (door.at, door.new.clone())).collect::<Vec<_>>(), vec![(0x200, call(0x200, 0x1800)), (0x700, call(0x700, 0x1800))]);
        assert_eq!(made.new[1..], ((0x300_i64 - 0x1805) as i32).to_le_bytes(), "back to the whole original");
        assert_eq!(redirect_calls(&code, &[0xffd], 0x300, 0x1800, &new), Err(NoDoor::OtherCall), "in two pages");
        assert_eq!(redirect_calls(&code, &[0x200], 0x304, 0x1800, &new), Err(NoDoor::OtherCall), "to another function");
        assert_eq!(redirect_calls(&code, &[], 0x300, 0x1800, &new), Err(NoDoor::OtherCall));
    }

    #[test]
    fn a_function_without_a_filler_of_its_own_needs_a_stone_first() {
        let plain = library();
        assert_eq!(redirect(&plain, 0x40, 0x1800, &[0xc3]), Err(NoDoor::NoPaddingNearby));
    }

    #[test]
    fn room_is_after_the_code_and_after_what_was_put_there_before() {
        let mut code = library();
        assert_eq!(room(&code, 0x1234, 100), Some(0x1240));
        code[0x1240..0x1251].fill(0xcc);
        assert_eq!(room(&code, 0x1234, 100), Some(0x1260));
        assert_eq!(room(&code, 0x1234, 0xda0), Some(0x1260));
        assert_eq!(room(&code, 0x1234, 0xda1), None);
    }

    #[test]
    fn code_that_lies_there_already_takes_no_more_room() {
        let library = library();
        // Contains a jump to the original, so the bytes differ at every location.
        let mut new = vec![0xe9];
        new.extend((ORIGINAL as i32 - 5).to_le_bytes());
        let (code, _) = redirect(&library, 0x60, 0x1240, &new).unwrap();
        assert_eq!(lies_at(&library, &new, 0x60, true), None);
        let given = with(&library, &[code]);
        assert_eq!(lies_at(&given, &new, 0x60, true), Some(0x1240));
        assert_eq!(lies_at(&given, &new, 0x60, false), None);
        let (again, _) = redirect(&given, 0x60, 0x1240, &new).unwrap();
        assert_eq!(again.old, again.new);
        assert_eq!(redirect(&given, 0x60, 0x1240, &[0xc3; 5]), Err(NoDoor::NoRoom));
    }

    #[test]
    fn a_function_that_cannot_have_a_door_is_refused() {
        let library = library();
        assert_eq!(redirect(&library, 0x44, 0x1800, &[0xc3]), Err(NoDoor::OtherFirstInstruction));
        assert_eq!(redirect(&library, 0x60, 0x1ff0, &[0xc3; 32]), Err(NoDoor::NoRoom));
        assert_eq!(redirect(&library, 0x60, 0x40, &[0xc3; 4]), Err(NoDoor::NoRoom));
        let mut bare = library.clone();
        bare[0x56..0x60].fill(0x90);
        assert_eq!(stones(&bare, &[0x40, 0x60]), vec![]);
        assert_eq!(redirect(&bare, 0x60, 0x1800, &[0xc3]), Err(NoDoor::NoPaddingNearby));
    }
}

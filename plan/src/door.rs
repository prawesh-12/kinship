//! Turning "use the new function" into bytes: the new code in free space after the library's code, and a door at the
//! old function's entry that replaces exactly one instruction.
//!
//! That instruction has four bytes, too few for a long jump. So a door has two steps: a short jump at the entry to a
//! place nearby that no program runs, and a long jump there. A thread may stand between the two when the door is
//! taken out, and must come back to the original function. There are two such places:
//! 1. The filler right before the function. Without the door it is a no-operation that leads into the function.
//! 2. A filler before another function, with a *stepping stone* in it: a jump back into the original function's body.
//!    The door only changes where it leads. It is laid with the first improvement of its page, below every door there,
//!    and never taken out ([`stones`]).

const PAGE: usize = 4096;
/// `endbr64`, which does nothing in a program: every function begins with it that can have a door.
pub const ENDBR64: [u8; 4] = [0xf3, 0x0f, 0x1e, 0xfa];

/// Bytes to replace, all inside one 4 KB page. `at` counts from the start of the code given.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Edit {
    pub at: usize,
    pub old: Vec<u8>,
    pub new: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NoDoor {
    /// The function does not begin with `endbr64`.
    OtherFirstInstruction,
    /// No five unused bytes lie near enough, in the same page, or the first improvement of this page laid no stepping
    /// stone for this function.
    NoPaddingNearby,
    /// The new code's place is not empty, or lies in more than one page.
    NoRoom,
}

/// What new code may ask of its place: gcc aligns the 32-byte constants of AVX2 so.
pub const ALIGNED: usize = 32;

/// Where `length` bytes of new code can go: the first multiple of 32 after the library's last code byte at `end` and
/// after everything put there before, all in one page. `code` is as in [`redirect`], read through every layer that a
/// new improvement is made over, so that room once given is never given again.
pub fn room(code: &[u8], end: usize, length: usize) -> Option<usize> {
    let used = code.iter().rposition(|&byte| byte != 0).map_or(0, |last| last + 1);
    let at = used.max(end).next_multiple_of(ALIGNED);
    (length > 0 && at + length <= code.len() && at / PAGE == (at + length - 1) / PAGE).then_some(at)
}

/// The edits for the new code at `free` and the door at `entry`. `code` is the library's code as it is in memory,
/// starting at a page's start. The `code` edits go into the first layer, the `door` edits into the second.
pub fn redirect(code: &[u8], entry: usize, free: usize, new: &[u8]) -> Result<(Edit, Vec<Edit>), NoDoor> {
    if code.get(entry..entry + 4) != Some(&ENDBR64[..]) {
        return Err(NoDoor::OtherFirstInstruction);
    }
    let place = code.get(free..free + new.len()).ok_or(NoDoor::NoRoom)?;
    if new.is_empty() || place.iter().any(|&byte| byte != 0) || free / PAGE != (free + new.len() - 1) / PAGE {
        return Err(NoDoor::NoRoom);
    }
    let step = before(code, entry).or_else(|| stone_of(code, entry)).ok_or(NoDoor::NoPaddingNearby)?;
    let short = i8::try_from(step as i64 - (entry as i64 + 2)).map_err(|_| NoDoor::NoPaddingNearby)?;
    // Two bytes jump, two are never reached: the whole first instruction is replaced, so none is left half.
    let door = vec![0xeb, short as u8, 0xcc, 0xcc];
    let new = aimed(new, entry, free).ok_or(NoDoor::NoRoom)?;
    Ok((edit(code, free, new), vec![jump(code, step, free).ok_or(NoDoor::NoRoom)?, edit(code, entry, door)]))
}

/// Where new code is linked to believe the original is: far from anything of its own. See [`aimed`].
pub const ORIGINAL: i64 = 0x1000_0000;

/// The places in `new` that lead to the original: jumps and calls to [`ORIGINAL`].
pub fn to_original(new: &[u8]) -> Vec<usize> {
    let leads = |at: &usize| {
        let far = new[*at..*at + 4].try_into().map(i32::from_le_bytes).unwrap_or(0);
        i64::from(far) == ORIGINAL - (*at as i64 + 4)
    };
    (0..new.len().saturating_sub(3)).filter(leads).collect()
}

/// `new` as it is to lie at `free`: where it hands a call to the original, it goes on behind that one's first
/// instruction, where the door is not.
fn aimed(new: &[u8], entry: usize, free: usize) -> Option<Vec<u8>> {
    let mut aimed = new.to_vec();
    for at in to_original(new) {
        let far = i32::try_from(entry as i64 + 4 - (free + at + 4) as i64).ok()?;
        aimed[at..at + 4].copy_from_slice(&far.to_le_bytes());
    }
    Some(aimed)
}

/// The stepping stones to lay with the first improvement of a page: one for each of `entries`, all functions there that
/// may ever get a door, that has no filler of its own. A function for which there is no place gets none.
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

/// `code` with `edits` made.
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

/// A long jump at `at` to `to`.
fn jump(code: &[u8], at: usize, to: usize) -> Option<Edit> {
    let mut new = vec![0xe9];
    new.extend(i32::try_from(to as i64 - (at as i64 + 5)).ok()?.to_le_bytes());
    Some(edit(code, at, new))
}

/// Where the no-operation of at least five bytes right before `entry` begins, in the same page. The shortest that fits:
/// a prefix before it may be the end of another function's code, and without it the rest is a no-operation too.
fn before(code: &[u8], entry: usize) -> Option<usize> {
    let filler = LONG.iter().filter(|filler| code[..entry].ends_with(filler)).min_by_key(|filler| filler.len())?;
    Some(entry - filler.len()).filter(|at| at / PAGE == entry / PAGE)
}

/// The places within reach of a two-byte jump at `entry`, in its page.
fn near(code: &[u8], entry: usize) -> std::ops::Range<usize> {
    let page = entry / PAGE * PAGE;
    let last = (page + PAGE).min(code.len());
    entry.saturating_sub(126).max(page)..(entry + 129).min(last.saturating_sub(4))
}

/// The stepping stone that leads into the body of the function at `entry`.
fn stone_of(code: &[u8], entry: usize) -> Option<usize> {
    near(code, entry).find(|at| jump(code, *at, entry + 4).is_some_and(|stone| stone.old == stone.new))
}

/// Five bytes of filler between two functions, near `entry`. Only filler that ends at a 16-byte boundary before an
/// `endbr64` counts, so that it is never part of a function.
fn padding(code: &[u8], entry: usize) -> impl Iterator<Item = usize> {
    near(code, entry)
        .filter(move |at| *at >= entry + 4 || at + 5 <= entry)
        .filter(|at| (at + 5).is_multiple_of(16) && code.get(at + 5..at + 9) == Some(&ENDBR64[..]))
        .filter(|at| fills(&code[at.saturating_sub(16)..at + 5]))
}

/// The no-operations of at least five bytes that compilers fill with.
const LONG: [&[u8]; 6] = [
    &[0x0f, 0x1f, 0x44, 0x00, 0x00],
    &[0x66, 0x0f, 0x1f, 0x44, 0x00, 0x00],
    &[0x0f, 0x1f, 0x80, 0x00, 0x00, 0x00, 0x00],
    &[0x0f, 0x1f, 0x84, 0x00, 0x00, 0x00, 0x00, 0x00],
    &[0x66, 0x0f, 0x1f, 0x84, 0x00, 0x00, 0x00, 0x00, 0x00],
    &[0x66, 0x2e, 0x0f, 0x1f, 0x84, 0x00, 0x00, 0x00, 0x00, 0x00],
];

/// Whether the last bytes given are one filler: a run of int3, or one long no-operation.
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

    /// Where a thread that stands at `at` comes to, over no-operations and jumps alone.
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

    /// Wherever a thread stands in a door, it comes back to the original function when the door is taken out, and not
    /// into another one.
    #[test]
    fn a_thread_in_a_door_that_is_taken_out_goes_on_in_the_original() {
        let mut both = library();
        // Before the first function there are too few bytes: it needs a stone. The second has its own filler.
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
        // ret; jmp original; and a constant that only looks a little like it.
        let mut new = vec![0xc3, 0xe9, 0, 0, 0, 0, 0xff, 0xff, 0xff, 0x0f];
        new[2..6].copy_from_slice(&((ORIGINAL - 6) as i32).to_le_bytes());
        assert_eq!(to_original(&new), vec![2]);
        let (made, _) = redirect(&library(), 0x60, 0x1800, &new).unwrap();
        let far = i32::from_le_bytes(made.new[2..6].try_into().unwrap());
        assert_eq!(0x1800 + 6 + far, 0x64, "behind the original's first instruction");
        assert_eq!((made.new[..2].to_vec(), made.new[6..].to_vec()), (new[..2].to_vec(), new[6..].to_vec()));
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

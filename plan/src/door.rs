//! Turning "use the new function" into bytes: the new code in free space after the library's code, and a door at the
//! old function's entry that replaces exactly one instruction.

const PAGE: usize = 4096;
const ENDBR64: [u8; 4] = [0xf3, 0x0f, 0x1e, 0xfa];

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
    /// No five unused bytes lie near enough, in the same page.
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
    let step = padding(code, entry).ok_or(NoDoor::NoPaddingNearby)?;
    let edit = |at: usize, new: Vec<u8>| Edit { at, old: code[at..at + new.len()].to_vec(), new };
    let long = i32::try_from(free as i64 - (step as i64 + 5)).map_err(|_| NoDoor::NoRoom)?;
    let short = i8::try_from(step as i64 - (entry as i64 + 2)).map_err(|_| NoDoor::NoPaddingNearby)?;
    let mut jump = vec![0xe9];
    jump.extend(long.to_le_bytes());
    // Two bytes jump, two are never reached: the whole first instruction is replaced, so none is left half.
    let door = vec![0xeb, short as u8, 0xcc, 0xcc];
    Ok((edit(free, new.to_vec()), vec![edit(step, jump), edit(entry, door)]))
}

/// Five bytes of padding between two functions, in the page of `entry` and within reach of a two-byte jump. Only
/// padding that ends at a 16-byte boundary before another `endbr64` counts, so that it is never part of a function.
fn padding(code: &[u8], entry: usize) -> Option<usize> {
    let page = entry / PAGE * PAGE;
    let last = (page + PAGE).min(code.len());
    let near = entry.saturating_sub(126).max(page)..(entry + 129).min(last.saturating_sub(4));
    near.filter(|at| *at >= entry + 4 || at + 5 <= entry)
        .filter(|at| (at + 5).is_multiple_of(16) && code.get(at + 5..at + 9) == Some(&ENDBR64[..]))
        .filter(|at| fills(&code[at.saturating_sub(16)..at + 5]))
        .min_by_key(|at| at.abs_diff(entry))
}

/// Whether the last bytes given are one filler: a run of int3, or one of the long no-operations compilers write, that
/// is at least five bytes long.
fn fills(bytes: &[u8]) -> bool {
    const LONG: [&[u8]; 6] = [
        &[0x0f, 0x1f, 0x44, 0x00, 0x00],
        &[0x66, 0x0f, 0x1f, 0x44, 0x00, 0x00],
        &[0x0f, 0x1f, 0x80, 0x00, 0x00, 0x00, 0x00],
        &[0x0f, 0x1f, 0x84, 0x00, 0x00, 0x00, 0x00, 0x00],
        &[0x66, 0x0f, 0x1f, 0x84, 0x00, 0x00, 0x00, 0x00, 0x00],
        &[0x66, 0x2e, 0x0f, 0x1f, 0x84, 0x00, 0x00, 0x00, 0x00, 0x00],
    ];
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

    #[test]
    fn a_door_replaces_one_instruction_and_leads_to_the_new_code() {
        let (code, door) = redirect(&library(), 0x40, 0x1800, &[0xc3; 32]).unwrap();
        assert_eq!((code.at, code.new.len()), (0x1800, 32));
        assert_eq!(door[0].at, 0x5b);
        assert_eq!(door[0].new[0], 0xe9);
        let long = i32::from_le_bytes(door[0].new[1..].try_into().unwrap());
        assert_eq!(0x5b + 5 + long, 0x1800);
        assert_eq!((door[1].at, &door[1].new[..], &door[1].old[..]), (0x40, &[0xeb, 0x19, 0xcc, 0xcc][..], &ENDBR64[..]));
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
        assert_eq!(redirect(&library, 0x40, 0x1ff0, &[0xc3; 32]), Err(NoDoor::NoRoom));
        assert_eq!(redirect(&library, 0x40, 0x40, &[0xc3; 4]), Err(NoDoor::NoRoom));
        let mut bare = library.clone();
        bare[0x56..0x60].fill(0x90);
        assert_eq!(redirect(&bare, 0x40, 0x1800, &[0xc3]), Err(NoDoor::NoPaddingNearby));
    }
}

//! Tests a door on a library as Ubuntu ships it: this process switches its own adler32_z to a new version, uses it, and
//! switches it back.
use kinship_plan::door::{Edit, redirect};

type Adler = unsafe extern "C" fn(libc::c_ulong, *const u8, libc::size_t) -> libc::c_ulong;

/// The start address of the library's code in this process, and the number of whole pages that are mapped.
fn mapped(address: usize) -> (usize, usize) {
    let maps = std::fs::read_to_string("/proc/self/maps").unwrap();
    maps.lines()
        .find_map(|line| {
            let (from, rest) = line.split_once('-')?;
            let (to, _) = rest.split_once(' ')?;
            let (from, to) = (usize::from_str_radix(from, 16).ok()?, usize::from_str_radix(to, 16).ok()?);
            (from..to).contains(&address).then_some((from, to - from))
        })
        .unwrap()
}

fn write(base: usize, edit: &Edit, bytes: &[u8]) {
    // SAFETY: the edit lies inside the library's mapped code, which only this thread uses.
    unsafe { std::ptr::copy_nonoverlapping(bytes.as_ptr(), (base + edit.at) as *mut u8, bytes.len()) };
}

#[test]
fn the_shipped_function_is_redirected_and_given_back() {
    let Ok(new) = std::fs::read(std::env::var("KINSHIP_CANDIDATE").unwrap_or_default()) else {
        eprintln!("skipped: KINSHIP_CANDIDATE names no candidate (GOOD.bin of evidence/twin-runs/build.sh <dir> real)");
        return;
    };
    // SAFETY: plain dlopen and dlsym of a library whose function has this type; the mapping is made writable for this process alone.
    let (function, base, size) = unsafe {
        let library = libc::dlopen(c"libz.so.1".as_ptr(), libc::RTLD_NOW);
        let symbol = libc::dlsym(library, c"adler32_z".as_ptr());
        assert!(!symbol.is_null());
        let (base, size) = mapped(symbol as usize);
        assert_eq!(libc::mprotect(base as *mut _, size, libc::PROT_READ | libc::PROT_WRITE | libc::PROT_EXEC), 0);
        (std::mem::transmute::<*mut libc::c_void, Adler>(symbol), base, size)
    };
    // SAFETY: the library's code, mapped and readable for as long as the test runs.
    let code = unsafe { std::slice::from_raw_parts(base as *const u8, size) }.to_vec();
    let last = code.iter().rposition(|&byte| byte != 0).unwrap();
    let free = (last + 16) / 16 * 16;
    let (body, door) = redirect(&code, function as usize - base, free, &new).unwrap();
    let data: Vec<u8> = (0..100_000u32).map(|at| (at * 7 + at / 251) as u8).collect();
    // SAFETY: the pointer and length are of a live slice.
    let sums = || (0..3000).map(|n| unsafe { function(1, data[n..].as_ptr(), n * 31) }).collect::<Vec<_>>();
    let timed = || { let from = std::time::Instant::now(); (0..2000).for_each(|_| { std::hint::black_box(unsafe { function(1, data.as_ptr(), data.len()) }); }); from.elapsed() };
    let (old, before) = (sums(), timed());
    write(base, &body, &body.new);
    door.iter().for_each(|edit| write(base, edit, &edit.new));
    let (improved, after) = (sums(), timed());
    door.iter().rev().for_each(|edit| write(base, edit, &edit.old));
    write(base, &body, &body.old);
    let (back, again) = (sums(), timed());
    println!("adler32_z on 100,000 bytes: {before:?} before, {after:?} with the door, {again:?} after taking it back");
    assert_eq!(old, improved);
    assert_eq!(old, back);
    assert!(after * 2 < before && again > after * 2);
    // SAFETY: as above.
    assert_eq!(unsafe { std::slice::from_raw_parts(base as *const u8, size) }, &code[..]);
}

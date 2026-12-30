//! Checks the doors of all functions that have cards, on the libz of this computer. Each door must be safe to remove.
use kinship_plan::door::{redirect, room, stones, with};

/// The offset of a function in the library's file, according to `nm`.
fn entry(name: &str) -> Option<usize> {
    let said = std::process::Command::new("nm").args(["-D", "--defined-only", LIBZ]).output().ok()?;
    String::from_utf8_lossy(&said.stdout).lines().find_map(|line| {
        let mut words = line.split(' ');
        let (at, named) = (words.next()?, words.nth(1)?);
        (named.split('@').next() == Some(name)).then(|| usize::from_str_radix(at, 16).ok())?
    })
}

const LIBZ: &str = "/usr/lib/x86_64-linux-gnu/libz.so.1";

#[test]
fn adler32_z_and_crc32_z_can_both_have_a_door_at_the_same_time() {
    let (Ok(file), Some(adler), Some(crc)) = (std::fs::read(LIBZ), entry("adler32_z"), entry("crc32_z")) else {
        eprintln!("skipped: no {LIBZ} here, or no nm");
        return;
    };
    // In Ubuntu's libz, the code has the same offset in the file and in memory, and it starts at a page boundary.
    let start = adler.min(crc) / 4096 * 4096;
    let mut code = file[start..start + 4096].to_vec();
    code.resize(2 * 4096, 0);
    let free = room(&code, 4096, 64).unwrap();
    let entries = [adler - start, crc - start];
    let mut code = with(&code, &stones(&code, &entries));
    for entry in entries {
        let (_, door) = redirect(&code, entry, free, &[0xc3; 64]).unwrap_or_else(|why| panic!("{entry:#x}: {why:?}"));
        code = with(&code, &door);
    }
}

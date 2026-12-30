use std::collections::BTreeSet;
use std::path::PathBuf;

use kinship::gate;

fn fixture(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/gate")
        .join(name)
}

fn out_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("kinship-gate-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    dir
}

fn basic_flags() -> BTreeSet<String> {
    ["pni", "ssse3", "sse4_1", "sse4_2", "popcnt", "pclmulqdq"]
        .into_iter()
        .map(String::from)
        .collect()
}

#[test]
fn refuses_memcpy_call() {
    let r = gate::check(&fixture("calls-memcpy.c"), &out_dir("memcpy"), 1900, Some(&basic_flags()), None).unwrap();
    assert!(!r.passed, "expected refusal: {r:?}");
    assert!(
        r.reasons.iter().any(|s| s.contains("memcpy")),
        "expected memcpy reason, got {:?}",
        r.reasons
    );
}

#[test]
fn refuses_static_counter() {
    let r = gate::check(&fixture("has-static-counter.c"), &out_dir("counter"), 1900, Some(&basic_flags()), None).unwrap();
    assert!(!r.passed, "expected refusal: {r:?}");
}

#[test]
fn refuses_wrong_name() {
    let r = gate::check(&fixture("wrong-name.c"), &out_dir("wrong-name"), 1900, Some(&basic_flags()), None).unwrap();
    assert!(!r.passed, "expected refusal: {r:?}");
    assert!(
        r.reasons.iter().any(|s| s.contains("kinship_new")),
        "expected kinship_new reason, got {:?}",
        r.reasons
    );
}

#[test]
fn refuses_syscall() {
    let r = gate::check(&fixture("syscall.c"), &out_dir("syscall"), 1900, Some(&basic_flags()), None).unwrap();
    assert!(!r.passed, "expected refusal: {r:?}");
    assert!(
        r.reasons.iter().any(|s| s.to_lowercase().contains("syscall")),
        "expected syscall reason, got {:?}",
        r.reasons
    );
}

#[test]
fn allows_jump_table_switch() {
    let r = gate::check(&fixture("jump-table.c"), &out_dir("switch"), 1900, Some(&basic_flags()), None).unwrap();
    assert!(r.passed, "expected pass, got {:?}", r.reasons);
}

#[test]
fn refuses_aligned_64() {
    let r = gate::check(&fixture("aligned-64.c"), &out_dir("align64"), 1900, Some(&basic_flags()), None).unwrap();
    assert!(!r.passed, "expected refusal: {r:?}");
    assert!(
        r.reasons.iter().any(|s| s.contains("alignment")),
        "expected alignment reason, got {:?}",
        r.reasons
    );
}

#[test]
fn refuses_too_large() {
    let r = gate::check(&fixture("too-large.c"), &out_dir("toolarge"), 64, Some(&basic_flags()), None).unwrap();
    assert!(!r.passed, "expected refusal: {r:?}");
    assert!(
        r.reasons.iter().any(|s| s.contains("only 64 are free")),
        "expected room reason, got {:?}",
        r.reasons
    );
}

#[test]
fn refuses_avx512() {
    let r = gate::check(&fixture("avx512.c"), &out_dir("avx512"), 1900, Some(&basic_flags()), None).unwrap();
    assert!(!r.passed, "expected refusal: {r:?}");
    assert!(
        r.reasons.iter().any(|s| s.contains("avx512f")),
        "expected avx512f reason, got {:?}",
        r.reasons
    );
}

#[test]
fn allows_const_table() {
    let r = gate::check(&fixture("table.c"), &out_dir("table"), 1900, Some(&basic_flags()), None).unwrap();
    assert!(r.passed, "expected pass, got {:?}", r.reasons);
}

#[test]
fn refuses_syntax_error() {
    let r = gate::check(&fixture("does-not-compile.c"), &out_dir("syntax"), 1900, Some(&basic_flags()), None).unwrap();
    assert!(!r.passed, "expected refusal: {r:?}");
    assert!(
        r.reasons.iter().any(|s| s.contains("gcc failed")),
        "expected gcc failed reason, got {:?}",
        r.reasons
    );
}

#[test]
fn allows_leaving_a_call_to_the_original() {
    let dir = out_dir("old");
    let r = gate::check(&fixture("uses-old.c"), &dir, 1900, Some(&basic_flags()), None).unwrap();
    assert!(r.passed, "expected pass, got {:?}", r.reasons);
    let new = std::fs::read(dir.join("new.bin")).unwrap();
    assert_eq!(kinship_plan::door::to_original(&new).len(), 1);
}

#[test]
fn refuses_to_keep_the_address_of_the_original() {
    let r = gate::check(&fixture("keeps-old.c"), &out_dir("keeps-old"), 1900, Some(&basic_flags()), None).unwrap();
    assert!(!r.passed, "expected refusal: {r:?}");
}

/// A version that never reports an attack behaves the same on nearly every call.
#[test]
fn refuses_a_version_that_its_functions_own_check_refuses() {
    let folder = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../functions/git/at_374dc0");
    let blind = folder.join("versions/wrong-blind.c");
    let without = gate::check(&blind, &out_dir("blind"), 100_000, None, None).unwrap();
    assert!(without.passed, "{:?}", without.reasons);
    let check = gate::own_check(&folder.join("card.json")).unwrap();
    let with = gate::check(&blind, &out_dir("blind-checked"), 100_000, None, Some(&check)).unwrap();
    assert!(with.reasons.iter().any(|why| why.contains("shattered-1")), "{:?}", with.reasons);
}

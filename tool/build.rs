fn main() {
    println!("cargo::rerun-if-changed=guest/atlas.c");
    let out = std::env::var("OUT_DIR").expect("OUT_DIR must be set by cargo");
    let status = std::process::Command::new("gcc")
        .args(["-O2", "-static", "-o", &format!("{out}/atlas"), "guest/atlas.c"])
        .status();
    assert!(
        status.is_ok_and(|s| s.success()),
        "guest/atlas.c failed to build: gcc and static libc are required"
    );
}

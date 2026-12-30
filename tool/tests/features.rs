use std::process::Command;

/// The task text tells the author of a version to use these names in `target("...")`.
#[test]
fn gcc_knows_every_feature_by_the_name_the_task_text_gives() {
    for (_, name) in kinship::gate::known_features() {
        let source = format!("__attribute__((target(\"{name}\"))) int f(void) {{ return 1; }}");
        let shell = format!("echo '{source}' | gcc -Werror -x c -c -o /dev/null -");
        let done = Command::new("sh").args(["-c", &shell]).output().unwrap();
        assert!(done.status.success(), "{name}: {}", String::from_utf8_lossy(&done.stderr));
    }
}

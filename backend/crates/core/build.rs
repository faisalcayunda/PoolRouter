// `sqlx::migrate!` in `src/skema.rs` embeds the files present at compile time. Without this line a NEW
// migration file does not trigger a rebuild (cargo only tracks files it already read), and the version
// the startup guard compares against would go stale.
fn main() {
    println!("cargo:rerun-if-changed=../../migrations");
}

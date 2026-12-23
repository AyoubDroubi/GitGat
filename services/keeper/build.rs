//! `sqlx::migrate!` alone does not notice a new migration file on stable Rust.
fn main() {
    println!("cargo:rerun-if-changed=migrations");
}

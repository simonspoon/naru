//! rust-embed's derive requires `frontend/dist-plugins/cc-dashboard` to exist
//! at compile time. It is untracked frontend build output, so a fresh clone
//! or CI checkout lacks it: create it here (as the root build.rs does for
//! `frontend/dist`) so `cargo build` works without a frontend build.

use std::{env, fs, path::PathBuf};

fn main() {
    let root = PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap());
    let dist = root.join("../../frontend/dist-plugins/cc-dashboard");
    fs::create_dir_all(&dist).expect("failed to create frontend/dist-plugins/cc-dashboard");
    println!("cargo:rerun-if-changed=../../frontend/dist-plugins/cc-dashboard");
}

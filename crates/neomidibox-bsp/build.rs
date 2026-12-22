//! Selects the memory layout and makes it visible to the linker as `memory.x`.

use std::{env, fs, path::PathBuf};

fn main() {
    let layout = if env::var_os("CARGO_FEATURE_STANDALONE").is_some() {
        "memory-standalone.x"
    } else {
        "memory-mios32.x"
    };
    let out = PathBuf::from(env::var_os("OUT_DIR").expect("OUT_DIR is set by cargo"));
    fs::copy(layout, out.join("memory.x")).expect("copy memory layout");
    println!("cargo:rustc-link-search={}", out.display());
    println!("cargo:rerun-if-changed=memory-mios32.x");
    println!("cargo:rerun-if-changed=memory-standalone.x");
    println!("cargo:rerun-if-changed=build.rs");
}

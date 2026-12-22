//! Linker setup for the firmware image.

fn main() {
    // `link.x` comes from cortex-m-rt and pulls in the board's `memory.x`.
    println!("cargo:rustc-link-arg-bins=-Tlink.x");
    // Do not page-align sections; there is no MMU and flash is precious.
    println!("cargo:rustc-link-arg-bins=--nmagic");
    println!("cargo:rerun-if-changed=build.rs");
}

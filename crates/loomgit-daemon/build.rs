use std::env;

fn main() {
    if env::var("TARGET").as_deref() == Ok("x86_64-pc-windows-gnu")
        && env::var("CARGO_ENCODED_RUSTFLAGS").unwrap_or_default().contains("linker-flavor=ld.lld")
    {
        println!("cargo:rustc-link-arg-bin=loomgit-daemon=--gc-sections");
        println!("cargo:rustc-link-arg-bin=loomgit-daemon=--icf=all");
    }
}

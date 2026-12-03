use std::env;

fn main() {
    let target = env::var("TARGET").unwrap_or_default();
    let flags = env::var("CARGO_ENCODED_RUSTFLAGS").unwrap_or_default();
    let direct_lld = flags.contains("linker-flavor=ld.lld")
        || flags.split('\u{1f}').any(|arg| {
            arg.strip_prefix("linker=").is_some_and(|path| {
                path.ends_with("rust-lld") || path.ends_with("rust-lld.exe")
            })
        });
    if target == "x86_64-pc-windows-gnu" && direct_lld
    {
        println!("cargo:rustc-link-arg-bin=loomgit-daemon=--gc-sections");
        println!("cargo:rustc-link-arg-bin=loomgit-daemon=--icf=all");
    } else if target == "x86_64-unknown-linux-musl" {
        // musl's static PIE startup decodes RELR, saving one RELA entry per pointer.
        if direct_lld {
            println!("cargo:rustc-link-arg-bin=loomgit-daemon=-z");
            println!("cargo:rustc-link-arg-bin=loomgit-daemon=pack-relative-relocs");
        } else {
            println!("cargo:rustc-link-arg-bin=loomgit-daemon=-Wl,-z,pack-relative-relocs");
        }
    }
}

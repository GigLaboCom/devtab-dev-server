//! Windows (MSVC): `devtab-open.exe` is linked reproducibly (`/Brepro`). The linker writes a hash of the image where
//! it would write the time of the link, so two links of the same code give the same bytes: `devtab init` copies a
//! placed helper again when it is another build's, compared byte for byte (`integrate-refresh`), and a link made again
//! without a change of code is no other build. Nothing changes on the other systems, whose linkers write no time.

#![forbid(unsafe_code)]

fn main() {
    println!("cargo::rerun-if-changed=build.rs");
    if std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc") {
        println!("cargo::rustc-link-arg-bins=/Brepro");
    }
}

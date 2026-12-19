//! Checks the product's links a build is given (`DEVTAB_LINK_SITE`, `DEVTAB_LINK_SOURCE`, `DEVTAB_LINK_ISSUES`;
//! `src/links_input.rs`) and fails the build on a value that is not a link, so that a release never ships an address
//! it would not show. The crate reads them with `option_env!`; a changed value rebuilds it (`rerun-if-env-changed`
//! here, and cargo tracks `option_env!` itself).

#[path = "src/links_input.rs"]
mod links_input;

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=src/links_input.rs");
    for name in links_input::VARIABLES {
        println!("cargo:rerun-if-env-changed={name}");
        if let Ok(value) = std::env::var(name)
            && !value.is_empty()
            && let Err(why) = links_input::link(&value)
        {
            panic!("{name}={value:?}: {why}");
        }
    }
}

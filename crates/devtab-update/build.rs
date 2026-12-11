//! Checks what a release build is given (`DEVTAB_UPDATE_SERVICE_URL`, `DEVTAB_UPDATE_GITHUB_REPO`, `DEVTAB_RELEASE`;
//! `src/build_input.rs`) and fails the build on a value that is not one, so that a release never ships an updater that
//! would refuse its own addresses, or a typo that makes it a development build. The crate reads them with
//! `option_env!`; a changed value rebuilds it (`rerun-if-env-changed` here, and cargo tracks `option_env!` itself).

#[path = "src/build_input.rs"]
mod build_input;

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=src/build_input.rs");
    for name in [
        build_input::SERVICE_VARIABLE,
        build_input::REPOSITORY_VARIABLE,
        build_input::RELEASE_VARIABLE,
    ] {
        println!("cargo:rerun-if-env-changed={name}");
    }
    let given = |name: &str| std::env::var(name).ok().filter(|value| !value.is_empty());
    if let Some(value) = given(build_input::SERVICE_VARIABLE)
        && let Err(why) = build_input::service_origin(&value)
    {
        panic!("{}={value:?}: {why}", build_input::SERVICE_VARIABLE);
    }
    if let Some(value) = given(build_input::REPOSITORY_VARIABLE)
        && let Err(why) = build_input::github_repository(&value)
    {
        panic!("{}={value:?}: {why}", build_input::REPOSITORY_VARIABLE);
    }
    if let Some(value) = given(build_input::RELEASE_VARIABLE)
        && let Err(why) = build_input::release(&value)
    {
        panic!("{}={value:?}: {why}", build_input::RELEASE_VARIABLE);
    }
}

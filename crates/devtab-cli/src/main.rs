//! `devtab`: see `devtab --help`. Started as `devtab-git` (a link to it), it is the git of the server inside
//! `devtabd` and does nothing else (`devtab_cli::server_git`).

fn main() -> std::process::ExitCode {
    if devtab_cli::server_git::invoked_as() {
        return devtab_cli::server_git::run();
    }
    // With the product's site as the last line of `devtab --help`, in a build that has it.
    devtab_cli::run::run(devtab_cli::cli::parse())
}

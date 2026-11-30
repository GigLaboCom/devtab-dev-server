//! `devtab`: see `devtab --help`. Started as `devtab-git` (a link to it), it is the git of the server inside
//! `devtabd` and does nothing else (`devtab_cli::server_git`).

use clap::Parser as _;

fn main() -> std::process::ExitCode {
    if devtab_cli::server_git::invoked_as() {
        return devtab_cli::server_git::run();
    }
    devtab_cli::run::run(devtab_cli::cli::Cli::parse())
}

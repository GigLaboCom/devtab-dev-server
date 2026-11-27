//! `devtab`: see `devtab --help`.

use clap::Parser as _;

fn main() -> std::process::ExitCode {
    devtab_cli::run::run(devtab_cli::cli::Cli::parse())
}

//! The command tree of `devtab`. Every command and flag has help; every command has examples (`tests/help.rs`).

use crate::help as h;
use clap::{Args, Parser, Subcommand, ValueEnum};
use std::path::PathBuf;

#[derive(Debug, Parser)]
#[command(
    name = "devtab",
    version,
    about = h::ROOT_ABOUT,
    long_about = h::ROOT_LONG,
    after_long_help = h::ROOT_AFTER,
    after_help = "Run `devtab help <command>` for what a command changes, examples and how to undo it.",
    term_width = 100,
    max_term_width = 100,
    disable_help_subcommand = false
)]
pub struct Cli {
    #[command(subcommand)]
    pub command: Command,
}

#[derive(Debug, Subcommand)]
pub enum Command {
    #[command(about = h::INIT_ABOUT, long_about = h::INIT_LONG, after_long_help = h::INIT_AFTER)]
    Init(InitArgs),
    #[command(about = h::ADD_ABOUT, long_about = h::ADD_LONG, after_long_help = h::ADD_AFTER)]
    Add(AddArgs),
    #[command(about = h::READ_ONLY_ABOUT, long_about = h::READ_ONLY_LONG, after_long_help = h::READ_ONLY_AFTER)]
    ReadOnly(ReadOnlyArgs),
    #[command(about = h::REMOVE_ABOUT, long_about = h::REMOVE_LONG, after_long_help = h::REMOVE_AFTER)]
    Remove(RemoveArgs),
    #[command(about = h::LIST_ABOUT, long_about = h::LIST_LONG, after_long_help = h::LIST_AFTER)]
    List,
    #[command(about = h::TRUST_ABOUT, long_about = h::TRUST_LONG, after_long_help = h::TRUST_AFTER)]
    Trust(TrustArgs),
    #[command(about = h::UNTRUST_ABOUT, long_about = h::UNTRUST_LONG, after_long_help = h::UNTRUST_AFTER)]
    Untrust(UntrustArgs),
    #[command(
        about = h::ENV_ABOUT,
        long_about = h::ENV_LONG,
        after_long_help = h::ENV_AFTER,
        subcommand_required = true
    )]
    Env(EnvArgs),
    #[command(
        about = h::HISTORY_ABOUT,
        long_about = h::HISTORY_LONG,
        after_long_help = h::HISTORY_AFTER,
        subcommand_required = true
    )]
    History(HistoryArgs),
    #[command(about = h::OPEN_ABOUT, long_about = h::OPEN_LONG, after_long_help = h::OPEN_AFTER)]
    Open(OpenArgs),
    #[command(
        about = h::FILES_ABOUT,
        long_about = h::FILES_LONG,
        after_long_help = h::FILES_AFTER,
        subcommand_required = true
    )]
    Files(FilesArgs),
    #[command(about = h::STATUS_ABOUT, long_about = h::STATUS_LONG, after_long_help = h::STATUS_AFTER)]
    Status,
    #[command(about = h::DOCTOR_ABOUT, long_about = h::DOCTOR_LONG, after_long_help = h::DOCTOR_AFTER)]
    Doctor(DoctorArgs),
    #[command(about = h::JOURNAL_ABOUT, long_about = h::JOURNAL_LONG, after_long_help = h::JOURNAL_AFTER)]
    Journal(JournalArgs),
    #[command(
        about = h::RESUME_REQUESTS_ABOUT,
        long_about = h::RESUME_REQUESTS_LONG,
        after_long_help = h::RESUME_REQUESTS_AFTER
    )]
    ResumeRequests,
    #[command(about = h::INSTALL_HOST_ABOUT, long_about = h::INSTALL_HOST_LONG, after_long_help = h::INSTALL_HOST_AFTER)]
    InstallHost(InstallHostArgs),
    #[command(about = h::START_ABOUT, long_about = h::START_LONG, after_long_help = h::START_AFTER)]
    Start,
    #[command(about = h::STOP_ABOUT, long_about = h::STOP_LONG, after_long_help = h::STOP_AFTER)]
    Stop,
    #[command(about = h::ABOUT_ABOUT, long_about = h::ABOUT_LONG, after_long_help = h::ABOUT_AFTER)]
    About(AboutArgs),
    #[command(about = h::COMPLETIONS_ABOUT, long_about = h::COMPLETIONS_LONG, after_long_help = h::COMPLETIONS_AFTER)]
    Completions(CompletionsArgs),
}

// Help texts name chrome://extensions as people type it.
#[allow(clippy::doc_markdown)]
#[derive(Debug, Args)]
pub struct InitArgs {
    /// Also register the browser host for this development extension id (32 letters a–p, from
    /// chrome://extensions)
    #[arg(long, value_name = "ID")]
    pub extension_id: Option<String>,
    /// Ask nothing: set up the agent, the browser host and the environment, and print the state (for scripts and
    /// sessions without a terminal)
    #[arg(long)]
    pub yes: bool,
    /// Print what would be written and run, and change nothing
    #[arg(long)]
    pub dry_run: bool,
}

#[derive(Debug, Args)]
pub struct AddArgs {
    /// The project's folder (default: the current folder)
    #[arg(value_name = "PATH", default_value = ".")]
    pub path: PathBuf,
    /// Make the project writable ("mine"). Without a window for the current folder or a folder inside it, and
    /// inside a writable trusted folder; for another folder you type its name to confirm
    #[arg(long)]
    pub write: bool,
}

#[derive(Debug, Args)]
pub struct ReadOnlyArgs {
    /// The project's folder (default: the current folder) or its id from `devtab list`
    #[arg(value_name = "PATH|ID", default_value = ".")]
    pub project: String,
}

#[derive(Debug, Args)]
pub struct RemoveArgs {
    /// The project's folder (default: the current folder) or its id from `devtab list`
    #[arg(value_name = "PATH|ID", default_value = ".")]
    pub project: String,
}

#[derive(Debug, Args)]
#[command(group(clap::ArgGroup::new("mode").args(["read_only", "writable"])))]
pub struct TrustArgs {
    /// The folder to trust, or a trusted folder to change
    #[arg(value_name = "FOLDER", required_unless_present = "list")]
    pub folder: Option<PathBuf>,
    /// The folder's name, shown on the Projects page (1–40 characters; default: the folder's own name)
    #[arg(long, value_name = "NAME")]
    pub name: Option<String>,
    /// Projects inside are added without a window but stay read-only ("view")
    #[arg(long)]
    pub read_only: bool,
    /// Projects inside are writable ("mine"), the default for a new folder; for a folder other than the current
    /// one you type its name to confirm
    #[arg(long)]
    pub writable: bool,
    /// List the trusted folders instead
    #[arg(long, conflicts_with_all = ["folder", "name", "read_only", "writable"])]
    pub list: bool,
}

#[derive(Debug, Args)]
pub struct UntrustArgs {
    /// The trusted folder, or its name
    #[arg(value_name = "FOLDER|NAME")]
    pub location: String,
}

#[derive(Debug, Args)]
pub struct EnvArgs {
    #[command(subcommand)]
    pub command: EnvCommand,
}

#[derive(Debug, Subcommand)]
pub enum EnvCommand {
    #[command(about = h::ENV_CAPTURE_ABOUT, long_about = h::ENV_CAPTURE_LONG, after_long_help = h::ENV_CAPTURE_AFTER)]
    Capture,
    #[command(about = h::ENV_SHOW_ABOUT, long_about = h::ENV_SHOW_LONG, after_long_help = h::ENV_SHOW_AFTER)]
    Show,
    #[command(
        about = h::ENV_PATH_ADD_ABOUT,
        long_about = h::ENV_PATH_ADD_LONG,
        after_long_help = h::ENV_PATH_ADD_AFTER
    )]
    PathAdd(EnvPathAddArgs),
    #[command(about = h::ENV_KEEP_ABOUT, long_about = h::ENV_KEEP_LONG, after_long_help = h::ENV_KEEP_AFTER)]
    Keep(EnvKeepArgs),
}

#[derive(Debug, Args)]
pub struct EnvPathAddArgs {
    /// The folder to put in front of PATH (absolute, or relative to the current folder)
    #[arg(value_name = "FOLDER")]
    pub folder: PathBuf,
    /// Only for this project: its folder or its id from `devtab list` (default: every project)
    #[arg(long, value_name = "PATH|ID")]
    pub project: Option<String>,
    /// Allow a folder inside an added project (hooks would run programs from the project's files)
    #[arg(long)]
    pub inside_project: bool,
    /// Take the folder away instead
    #[arg(long)]
    pub remove: bool,
}

#[derive(Debug, Args)]
pub struct EnvKeepArgs {
    /// NAME to take from your login shell (every project), or NAME=VALUE with --project
    #[arg(value_name = "NAME[=VALUE]")]
    pub name: String,
    /// Only for this project: its folder or its id from `devtab list`
    #[arg(long, value_name = "PATH|ID")]
    pub project: Option<String>,
    /// Forget the name instead (give the name only)
    #[arg(long)]
    pub remove: bool,
}

#[derive(Debug, Args)]
pub struct HistoryArgs {
    #[command(subcommand)]
    pub command: HistoryCommand,
}

#[derive(Debug, Subcommand)]
pub enum HistoryCommand {
    #[command(
        about = h::HISTORY_PURGE_ABOUT,
        long_about = h::HISTORY_PURGE_LONG,
        after_long_help = h::HISTORY_PURGE_AFTER
    )]
    Purge(HistoryPurgeArgs),
    #[command(
        about = h::HISTORY_EXCLUDE_ABOUT,
        long_about = h::HISTORY_EXCLUDE_LONG,
        after_long_help = h::HISTORY_EXCLUDE_AFTER
    )]
    Exclude(HistoryPatternArgs),
    #[command(
        about = h::HISTORY_INCLUDE_ABOUT,
        long_about = h::HISTORY_INCLUDE_LONG,
        after_long_help = h::HISTORY_INCLUDE_AFTER
    )]
    Include(HistoryPatternArgs),
}

#[derive(Debug, Args)]
pub struct HistoryPurgeArgs {
    /// The project's folder (default: the current folder) or its id from `devtab list`; also a removed project
    #[arg(value_name = "PATH|ID", default_value = ".")]
    pub project: String,
    /// Delete without asking (for scripts and sessions without a terminal)
    #[arg(long)]
    pub yes: bool,
}

#[derive(Debug, Args)]
pub struct HistoryPatternArgs {
    /// The pattern: `*` any characters in a name, `?` one, `**` any folders; without / a name anywhere, with / from
    /// the project's root; a trailing / matches folders only
    #[arg(value_name = "PATTERN")]
    pub pattern: String,
    /// The project: its folder or its id from `devtab list` (default: the current folder)
    #[arg(long, value_name = "PATH|ID", default_value = ".")]
    pub project: String,
}

#[derive(Debug, Args)]
pub struct OpenArgs {
    /// The file to open (absolute, or relative to the current folder)
    #[arg(value_name = "FILE")]
    pub file: PathBuf,
    /// The line to show, or the line and the column: N or N:M, counted from 1
    #[arg(long, value_name = "N[:M]")]
    pub line: Option<String>,
    /// Open it read-only, even where it could be written
    #[arg(long)]
    pub read_only: bool,
}

#[derive(Debug, Args)]
pub struct FilesArgs {
    #[command(subcommand)]
    pub command: FilesCommand,
}

#[derive(Debug, Subcommand)]
pub enum FilesCommand {
    #[command(about = h::FILES_LIST_ABOUT, long_about = h::FILES_LIST_LONG, after_long_help = h::FILES_LIST_AFTER)]
    List,
    #[command(
        about = h::FILES_FORGET_ABOUT,
        long_about = h::FILES_FORGET_LONG,
        after_long_help = h::FILES_FORGET_AFTER
    )]
    Forget(FilesForgetArgs),
    #[command(
        about = h::FILES_POLICY_ABOUT,
        long_about = h::FILES_POLICY_LONG,
        after_long_help = h::FILES_POLICY_AFTER
    )]
    Policy(FilesPolicyArgs),
}

#[derive(Debug, Args)]
pub struct FilesForgetArgs {
    /// The open file: its path, or its id from `devtab files list`
    #[arg(value_name = "FILE|ID", required_unless_present = "all")]
    pub file: Option<String>,
    /// Forget every open file
    #[arg(long, conflicts_with = "file")]
    pub all: bool,
}

#[derive(Debug, Clone, Copy, ValueEnum)]
pub enum ExecutesMode {
    /// Writable, marked; every write has its own journal line and a copy before it (the default)
    Edit,
    /// Read-only
    Read,
}

#[derive(Debug, Args)]
pub struct FilesPolicyArgs {
    /// Whether open files that run by themselves (~/.zshrc, ~/.gitconfig, launch agents, …) are writable (`edit`) or
    /// read-only (`read`); without it, print the setting
    #[arg(long, value_enum, value_name = "MODE")]
    pub executes: Option<ExecutesMode>,
}

#[derive(Debug, Args)]
pub struct DoctorArgs {
    /// Also print project folders and file paths
    #[arg(long)]
    pub verbose: bool,
    /// Also check a writable project's commit: its environment, its hooks, and a real run of its pre-commit hook
    /// (the project's folder or its id)
    #[arg(long, value_name = "PATH|ID")]
    pub commit: Option<String>,
}

#[derive(Debug, Args)]
pub struct JournalArgs {
    /// How many of the last lines to print
    #[arg(long, value_name = "N", default_value_t = 50)]
    pub lines: usize,
}

#[allow(clippy::doc_markdown)]
#[derive(Debug, Args)]
pub struct InstallHostArgs {
    /// Allow a development (unpacked) extension; needs --extension-id. Only in development builds of the companion
    #[cfg(feature = "dev")]
    #[arg(long, requires = "extension_id")]
    pub dev: bool,
    /// The development extension's id: 32 letters a–p, as chrome://extensions shows it
    #[arg(long, value_name = "ID")]
    pub extension_id: Option<String>,
    /// A browser profile folder to register in, instead of the browsers found (repeat for several)
    #[arg(long, value_name = "DIR")]
    pub browser_dir: Vec<PathBuf>,
    /// Remove every manifest this command wrote, and host.toml
    #[arg(long, conflicts_with_all = ["extension_id", "browser_dir"])]
    pub remove: bool,
    /// Print what would be written, and change nothing
    #[arg(long)]
    pub dry_run: bool,
}

#[derive(Debug, Args)]
pub struct AboutArgs {
    /// Print the companion's licence, and the server's licence and notices, in full
    #[arg(long)]
    pub licence: bool,
}

#[derive(Debug, Clone, Copy, ValueEnum)]
pub enum Shell {
    Bash,
    Zsh,
    Fish,
}

#[derive(Debug, Args)]
pub struct CompletionsArgs {
    /// The shell to print completions for
    #[arg(value_enum, value_name = "SHELL")]
    pub shell: Shell,
}

/// The command tree, for help, documents and completions.
pub fn command() -> clap::Command {
    <Cli as clap::CommandFactory>::command()
}

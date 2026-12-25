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
    #[command(
        about = h::PROFILE_ABOUT,
        long_about = h::PROFILE_LONG,
        after_long_help = h::PROFILE_AFTER,
        subcommand_required = true
    )]
    Profile(ProfileArgs),
    #[command(about = h::TRUST_ABOUT, long_about = h::TRUST_LONG, after_long_help = h::TRUST_AFTER)]
    Trust(TrustArgs),
    #[command(about = h::UNTRUST_ABOUT, long_about = h::UNTRUST_LONG, after_long_help = h::UNTRUST_AFTER)]
    Untrust(UntrustArgs),
    #[command(about = h::PUSH_ALLOW_ABOUT, long_about = h::PUSH_ALLOW_LONG, after_long_help = h::PUSH_ALLOW_AFTER)]
    PushAllow(PushAllowArgs),
    #[command(about = h::PUSH_FORGET_ABOUT, long_about = h::PUSH_FORGET_LONG, after_long_help = h::PUSH_FORGET_AFTER)]
    PushForget(PushForgetArgs),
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
    #[command(
        about = h::SCRATCH_ABOUT,
        long_about = h::SCRATCH_LONG,
        after_long_help = h::SCRATCH_AFTER,
        subcommand_required = true
    )]
    Scratch(ScratchArgs),
    #[command(
        about = h::SECRETS_ABOUT,
        long_about = h::SECRETS_LONG,
        after_long_help = h::SECRETS_AFTER,
        subcommand_required = true
    )]
    Secrets(SecretsArgs),
    #[command(
        about = h::BROWSER_ABOUT,
        long_about = h::BROWSER_LONG,
        after_long_help = h::BROWSER_AFTER,
        subcommand_required = true
    )]
    Browser(BrowserArgs),
    #[command(about = h::INTEGRATE_ABOUT, long_about = h::INTEGRATE_LONG, after_long_help = h::INTEGRATE_AFTER)]
    Integrate(IntegrateArgs),
    #[command(
        about = h::MENUBAR_ABOUT,
        long_about = h::MENUBAR_LONG,
        after_long_help = h::MENUBAR_AFTER,
        subcommand_required = true
    )]
    Menubar(MenubarArgs),
    #[command(
        about = h::SERVER_ABOUT,
        long_about = h::SERVER_LONG,
        after_long_help = h::SERVER_AFTER,
        subcommand_required = true
    )]
    Server(ServerArgs),
    #[command(about = h::STATUS_ABOUT, long_about = h::STATUS_LONG, after_long_help = h::STATUS_AFTER)]
    Status(StatusArgs),
    #[command(about = h::DOCTOR_ABOUT, long_about = h::DOCTOR_LONG, after_long_help = h::DOCTOR_AFTER)]
    Doctor(DoctorArgs),
    #[command(about = h::JOURNAL_ABOUT, long_about = h::JOURNAL_LONG, after_long_help = h::JOURNAL_AFTER)]
    Journal(JournalArgs),
    #[command(
        about = h::LOG_ABOUT,
        long_about = h::LOG_LONG,
        after_long_help = h::LOG_AFTER,
        subcommand_required = true
    )]
    Log(LogArgs),
    #[command(
        about = h::RESUME_REQUESTS_ABOUT,
        long_about = h::RESUME_REQUESTS_LONG,
        after_long_help = h::RESUME_REQUESTS_AFTER
    )]
    ResumeRequests,
    #[command(about = h::PAUSE_ABOUT, long_about = h::PAUSE_LONG, after_long_help = h::PAUSE_AFTER)]
    Pause,
    #[command(about = h::RESUME_ABOUT, long_about = h::RESUME_LONG, after_long_help = h::RESUME_AFTER)]
    Resume,
    #[command(about = h::TERMINAL_ABOUT, long_about = h::TERMINAL_LONG, after_long_help = h::TERMINAL_AFTER)]
    Terminal(TerminalArgs),
    #[command(about = h::RUN_ABOUT, long_about = h::RUN_LONG, after_long_help = h::RUN_AFTER)]
    Run(RunArgs),
    #[command(about = h::INSTALL_HOST_ABOUT, long_about = h::INSTALL_HOST_LONG, after_long_help = h::INSTALL_HOST_AFTER)]
    InstallHost(InstallHostArgs),
    #[command(about = h::UNINSTALL_ABOUT, long_about = h::UNINSTALL_LONG, after_long_help = h::UNINSTALL_AFTER)]
    Uninstall(UninstallArgs),
    #[command(about = h::START_ABOUT, long_about = h::START_LONG, after_long_help = h::START_AFTER)]
    Start,
    #[command(about = h::STOP_ABOUT, long_about = h::STOP_LONG, after_long_help = h::STOP_AFTER)]
    Stop,
    #[command(about = h::ABOUT_ABOUT, long_about = h::ABOUT_LONG, after_long_help = h::ABOUT_AFTER)]
    About(AboutArgs),
    #[command(about = h::COMPLETIONS_ABOUT, long_about = h::COMPLETIONS_LONG, after_long_help = h::COMPLETIONS_AFTER)]
    Completions(CompletionsArgs),
    #[command(
        about = h::SHELL_INTEGRATION_ABOUT,
        long_about = h::SHELL_INTEGRATION_LONG,
        after_long_help = h::SHELL_INTEGRATION_AFTER
    )]
    ShellIntegration(ShellIntegrationArgs),
    #[command(about = h::UPDATE_ABOUT, long_about = h::UPDATE_LONG, after_long_help = h::UPDATE_AFTER)]
    Update(UpdateArgs),
}

#[derive(Debug, Args)]
#[command(args_conflicts_with_subcommands = true)]
pub struct UpdateArgs {
    #[command(subcommand)]
    pub command: Option<UpdateCommand>,
    /// Only ask whether a newer version exists and say what was found; download and install nothing (exit 0: none,
    /// 1: there is one, 2: the check failed or was refused)
    #[arg(long)]
    pub check: bool,
    /// With --check: print the answer as JSON
    #[arg(long, requires = "check")]
    pub json: bool,
    /// Install without asking, even while terminal sessions run programs (they end when the companion restarts)
    #[arg(long, conflicts_with = "check")]
    pub yes: bool,
}

#[derive(Debug, Clone, Copy, ValueEnum)]
pub enum UpdateModeChoice {
    /// Download and check a newer version and install it when nothing is busy (the default)
    Auto,
    /// Download and check a newer version, tell you once, and install it when you say so
    Notify,
    /// Ask nothing unless you run `devtab update` or choose "Check for Updates…"
    Off,
}

#[derive(Debug, Clone, Copy, ValueEnum)]
pub enum UpdateChannelChoice {
    /// The released versions (the default)
    Stable,
    /// Beta versions too, when there are any; until then the same as stable
    Beta,
}

#[derive(Debug, Clone, Copy, ValueEnum)]
pub enum UpdateSourceChoice {
    /// The release service first, GitHub when it does not answer (the default)
    Auto,
    /// GitHub first, the release service when GitHub does not answer
    Github,
}

#[derive(Debug, Args)]
pub struct UpdateModeArgs {
    /// How updates happen from now on
    #[arg(value_enum, value_name = "MODE")]
    pub mode: UpdateModeChoice,
}

#[derive(Debug, Args)]
pub struct UpdateChannelArgs {
    /// Which versions are offered
    #[arg(value_enum, value_name = "CHANNEL")]
    pub channel: UpdateChannelChoice,
}

#[derive(Debug, Args)]
pub struct UpdateSourceArgs {
    /// Which source is asked first
    #[arg(value_enum, value_name = "SOURCE")]
    pub source: UpdateSourceChoice,
}

#[derive(Debug, Subcommand)]
pub enum UpdateCommand {
    #[command(
        about = h::UPDATE_STATUS_ABOUT,
        long_about = h::UPDATE_STATUS_LONG,
        after_long_help = h::UPDATE_STATUS_AFTER
    )]
    Status,
    #[command(
        about = h::UPDATE_MODE_ABOUT,
        long_about = h::UPDATE_MODE_LONG,
        after_long_help = h::UPDATE_MODE_AFTER
    )]
    Mode(UpdateModeArgs),
    #[command(
        about = h::UPDATE_CHANNEL_ABOUT,
        long_about = h::UPDATE_CHANNEL_LONG,
        after_long_help = h::UPDATE_CHANNEL_AFTER
    )]
    Channel(UpdateChannelArgs),
    #[command(
        about = h::UPDATE_SOURCE_ABOUT,
        long_about = h::UPDATE_SOURCE_LONG,
        after_long_help = h::UPDATE_SOURCE_AFTER
    )]
    Source(UpdateSourceArgs),
    // Not in the listings: the companion's own step.
    #[command(
        about = h::UPDATE_APPLY_ABOUT,
        long_about = h::UPDATE_APPLY_LONG,
        after_long_help = h::UPDATE_APPLY_AFTER,
        hide = true
    )]
    Apply(UpdateApplyArgs),
}

#[derive(Debug, Args)]
pub struct UpdateApplyArgs {
    /// The version the companion handed over (updates/VERSION/job.json in the companion's folder)
    #[arg(value_name = "VERSION")]
    pub version: String,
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
    /// Do not put the companion's icon in the menu bar (`devtab menubar on` does it later)
    #[arg(long)]
    pub no_menubar: bool,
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
    /// The browser profile whose Projects page shows it: its name or id from `devtab profile list`; may be given more
    /// than once. Without it, the profile of `devtab profile use`, else the one whose page was active last
    #[arg(long = "profile", value_name = "NAME|ID")]
    pub profiles: Vec<String>,
}

#[derive(Debug, Args)]
pub struct ProfileArgs {
    #[command(subcommand)]
    pub command: ProfileCommand,
}

#[derive(Debug, Subcommand)]
pub enum ProfileCommand {
    #[command(about = h::PROFILE_LIST_ABOUT, long_about = h::PROFILE_LIST_LONG, after_long_help = h::PROFILE_LIST_AFTER)]
    List,
    #[command(about = h::PROFILE_RENAME_ABOUT, long_about = h::PROFILE_RENAME_LONG, after_long_help = h::PROFILE_RENAME_AFTER)]
    Rename(ProfileRenameArgs),
    #[command(about = h::PROFILE_USE_ABOUT, long_about = h::PROFILE_USE_LONG, after_long_help = h::PROFILE_USE_AFTER)]
    Use(ProfileUseArgs),
    #[command(about = h::PROFILE_CLEAR_ABOUT, long_about = h::PROFILE_CLEAR_LONG, after_long_help = h::PROFILE_CLEAR_AFTER)]
    Clear(ProfileClearArgs),
}

#[derive(Debug, Args)]
pub struct ProfileRenameArgs {
    /// The profile: its name now, or its id from `devtab profile list`
    #[arg(value_name = "NAME|ID")]
    pub profile: String,
    /// Its new name (1–100 characters; none of / \ : * ? " < > |)
    #[arg(value_name = "NEW NAME")]
    pub name: String,
}

#[derive(Debug, Args)]
pub struct ProfileUseArgs {
    /// The profile: its name or its id from `devtab profile list`
    #[arg(value_name = "NAME|ID", required_unless_present = "none")]
    pub profile: Option<String>,
    /// Choose none: back to the profile whose page was active last
    #[arg(long, conflicts_with = "profile")]
    pub none: bool,
}

#[derive(Debug, Args)]
pub struct ProfileClearArgs {
    /// The profile: its name or its id from `devtab profile list`
    #[arg(value_name = "NAME|ID")]
    pub profile: String,
}

#[derive(Debug, Args)]
pub struct ReadOnlyArgs {
    /// The project's folder (default: the current folder) or its id from `devtab list`
    #[arg(value_name = "PATH|ID", default_value = ".")]
    pub project: String,
}

#[derive(Debug, Args)]
pub struct PushAllowArgs {
    /// The remote's name (default: the remote a push of the current branch goes to)
    #[arg(value_name = "REMOTE")]
    pub remote: Option<String>,
}

#[derive(Debug, Args)]
pub struct PushForgetArgs {
    /// The remote's name (default: every remote of the project)
    #[arg(value_name = "REMOTE")]
    pub remote: Option<String>,
}

#[derive(Debug, Args)]
pub struct RemoveArgs {
    /// The project's folder (default: the current folder) or its id from `devtab list`
    #[arg(value_name = "PATH|ID", default_value = ".")]
    pub project: String,
    /// Take it out of this browser profile only: its name or id from `devtab profile list`. The project stays while
    /// another profile has it; without the flag it leaves every profile
    #[arg(long, value_name = "NAME|ID")]
    pub profile: Option<String>,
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
    #[arg(value_name = "NAME[=VALUE]", help = h::ENV_KEEP_NAME)]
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
    #[command(
        about = h::HISTORY_KEEP_ABOUT,
        long_about = h::HISTORY_KEEP_LONG,
        after_long_help = h::HISTORY_KEEP_AFTER
    )]
    Keep(HistoryKeepArgs),
    #[command(
        about = h::HISTORY_STATUS_ABOUT,
        long_about = h::HISTORY_STATUS_LONG,
        after_long_help = h::HISTORY_STATUS_AFTER
    )]
    Status(HistoryStatusArgs),
    #[command(
        about = h::HISTORY_WATCH_ABOUT,
        long_about = h::HISTORY_WATCH_LONG,
        after_long_help = h::HISTORY_WATCH_AFTER
    )]
    Watch(HistoryWatchArgs),
    #[command(
        about = h::HISTORY_LABEL_ABOUT,
        long_about = h::HISTORY_LABEL_LONG,
        after_long_help = h::HISTORY_LABEL_AFTER
    )]
    Label(HistoryLabelArgs),
    #[command(
        about = h::HISTORY_LABELS_ABOUT,
        long_about = h::HISTORY_LABELS_LONG,
        after_long_help = h::HISTORY_LABELS_AFTER
    )]
    Labels(HistoryLabelsArgs),
    #[command(
        about = h::HISTORY_RELABEL_ABOUT,
        long_about = h::HISTORY_RELABEL_LONG,
        after_long_help = h::HISTORY_RELABEL_AFTER
    )]
    Relabel(HistoryRelabelArgs),
    #[command(
        about = h::HISTORY_UNLABEL_ABOUT,
        long_about = h::HISTORY_UNLABEL_LONG,
        after_long_help = h::HISTORY_UNLABEL_AFTER
    )]
    Unlabel(HistoryUnlabelArgs),
    #[command(
        about = h::HISTORY_REPORT_ABOUT,
        long_about = h::HISTORY_REPORT_LONG,
        after_long_help = h::HISTORY_REPORT_AFTER
    )]
    Report(HistoryReportArgs),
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
#[allow(clippy::struct_excessive_bools)] // command-line flags
pub struct HistoryKeepArgs {
    /// The project: its folder or its id from `devtab list`; also a removed project (default: the current folder)
    #[arg(long, value_name = "PATH|ID")]
    pub project: Option<String>,
    /// Every project without a term or size of its own (and open files)
    #[arg(long)]
    pub all: bool,
    /// Working days to keep: days on which something was kept (1 to 365)
    #[arg(long, value_name = "N")]
    pub days: Option<u32>,
    /// Per project, in each of the two stores: 64 MiB to 2 GiB (512 MiB, 1 GiB)
    #[arg(long, value_name = "SIZE")]
    pub size: Option<String>,
    /// Take the project's own values back (with --all: back to 5 days and 512 MiB)
    #[arg(long)]
    pub reset: bool,
    /// Do not ask, even when versions would be removed (scripts)
    #[arg(long)]
    pub yes: bool,
}

#[derive(Debug, Args)]
pub struct HistoryStatusArgs {
    /// One project: its folder or its id from `devtab list` (default: every project)
    #[arg(value_name = "PATH|ID")]
    pub project: Option<String>,
}

#[derive(Debug, Clone, Copy, ValueEnum)]
pub enum HistoryWatchMode {
    /// The companion's own watching of each project's files
    Own,
    /// The server's own history, as before
    Server,
}

#[derive(Debug, Args)]
pub struct HistoryWatchArgs {
    /// own: the companion's own watching (the default); server: the server's own history, as before — kept for one
    /// release. Without it, print who records and how each project is watched
    #[arg(value_enum, value_name = "own|server", hide_possible_values = true)]
    pub mode: Option<HistoryWatchMode>,
}

#[derive(Debug, Args)]
pub struct HistoryLabelArgs {
    /// The label's name: 1 to 100 characters, without a line end, a tab or an invisible character (quote it)
    #[arg(value_name = "NAME")]
    pub name: String,
    /// The project: its folder or its id from `devtab list` (default: the current folder)
    #[arg(long, value_name = "PATH|ID", default_value = ".")]
    pub project: String,
    /// Print the companion's answer as one line of JSON
    #[arg(long)]
    pub json: bool,
}

#[derive(Debug, Args)]
pub struct HistoryLabelsArgs {
    /// The project: its folder or its id from `devtab list` (default: the current folder)
    #[arg(long, value_name = "PATH|ID", default_value = ".")]
    pub project: String,
    /// Print the companion's answer as one line of JSON
    #[arg(long)]
    pub json: bool,
}

#[derive(Debug, Args)]
pub struct HistoryRelabelArgs {
    /// The label's id, as `devtab history labels` shows it (m_ and 10 characters)
    #[arg(value_name = "ID")]
    pub mark: String,
    /// The new name: 1 to 100 characters, without a line end, a tab or an invisible character (quote it)
    #[arg(value_name = "NAME")]
    pub name: String,
    /// The project: its folder or its id from `devtab list` (default: the current folder)
    #[arg(long, value_name = "PATH|ID", default_value = ".")]
    pub project: String,
    /// Print the companion's answer as one line of JSON
    #[arg(long)]
    pub json: bool,
}

#[derive(Debug, Args)]
pub struct HistoryUnlabelArgs {
    /// The label's id, as `devtab history labels` shows it (m_ and 10 characters)
    #[arg(value_name = "ID")]
    pub mark: String,
    /// The project: its folder or its id from `devtab list` (default: the current folder)
    #[arg(long, value_name = "PATH|ID", default_value = ".")]
    pub project: String,
    /// Print the companion's answer as one line of JSON
    #[arg(long)]
    pub json: bool,
}

#[derive(Debug, Args)]
pub struct HistoryReportArgs {
    /// One project: its folder or its id from `devtab list`; also a removed one (default: all)
    #[arg(long, value_name = "PATH|ID")]
    pub project: Option<String>,
    /// Print the report as one JSON object, with project ids and numbers only (no paths)
    #[arg(long)]
    pub json: bool,
    /// Start counting again for every project (takes no --project)
    #[arg(long)]
    pub reset: bool,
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

#[derive(Debug, Args)]
pub struct ScratchArgs {
    #[command(subcommand)]
    pub command: ScratchCommand,
}

#[derive(Debug, Subcommand)]
pub enum ScratchCommand {
    #[command(about = h::SCRATCH_NEW_ABOUT, long_about = h::SCRATCH_NEW_LONG, after_long_help = h::SCRATCH_NEW_AFTER)]
    New(ScratchNewArgs),
    #[command(about = h::SCRATCH_LIST_ABOUT, long_about = h::SCRATCH_LIST_LONG, after_long_help = h::SCRATCH_LIST_AFTER)]
    List(ScratchListArgs),
    #[command(about = h::SCRATCH_LANGUAGES_ABOUT, long_about = h::SCRATCH_LANGUAGES_LONG, after_long_help = h::SCRATCH_LANGUAGES_AFTER)]
    Languages,
    #[command(about = h::SCRATCH_OPEN_ABOUT, long_about = h::SCRATCH_OPEN_LONG, after_long_help = h::SCRATCH_OPEN_AFTER)]
    Open(ScratchOpenArgs),
    #[command(about = h::SCRATCH_PATH_ABOUT, long_about = h::SCRATCH_PATH_LONG, after_long_help = h::SCRATCH_PATH_AFTER)]
    Path,
    #[command(about = h::SCRATCH_DIR_ABOUT, long_about = h::SCRATCH_DIR_LONG, after_long_help = h::SCRATCH_DIR_AFTER)]
    Dir(ScratchDirArgs),
}

#[derive(Debug, Args)]
pub struct ScratchDirArgs {
    /// The folder to keep the scratches in (made 0700 if it is not there; its parent must be); without it and
    /// without --default, print the folder in effect
    #[arg(value_name = "FOLDER", conflicts_with = "default")]
    pub folder: Option<PathBuf>,
    /// Go back to the default folder, in the companion's state folder
    #[arg(long)]
    pub default: bool,
}

#[derive(Debug, Args)]
pub struct ScratchListArgs {
    /// Only the scratches of this browser profile: its name or id from `devtab profile list`
    #[arg(long, value_name = "NAME|ID")]
    pub profile: Option<String>,
}

#[derive(Debug, Args)]
pub struct ScratchNewArgs {
    /// Make the scratch only: do not start the page on it
    #[arg(long)]
    pub no_open: bool,
    /// The scratch's language, an id of the page's editor such as python or rust (`devtab scratch languages` lists
    /// them); plain text without it
    #[arg(long, value_name = "ID")]
    pub language: Option<String>,
    /// The browser profile to make it in: its name or id from `devtab profile list`. Without it, the profile of
    /// `devtab profile use`, else the one whose page was active last
    #[arg(long, value_name = "NAME|ID")]
    pub profile: Option<String>,
}

#[derive(Debug, Args)]
pub struct TerminalArgs {
    #[command(subcommand)]
    pub command: Option<TerminalCommand>,
}

#[derive(Debug, Subcommand)]
pub enum TerminalCommand {
    #[command(
        about = h::TERMINAL_STATUS_ABOUT,
        long_about = h::TERMINAL_STATUS_LONG,
        after_long_help = h::TERMINAL_STATUS_AFTER
    )]
    Status,
    #[command(
        about = h::TERMINAL_ALLOW_ABOUT,
        long_about = h::TERMINAL_ALLOW_LONG,
        after_long_help = h::TERMINAL_ALLOW_AFTER
    )]
    Allow,
    #[command(
        about = h::TERMINAL_WATCH_ABOUT,
        long_about = h::TERMINAL_WATCH_LONG,
        after_long_help = h::TERMINAL_WATCH_AFTER
    )]
    Watch,
    #[command(
        about = h::TERMINAL_OFF_ABOUT,
        long_about = h::TERMINAL_OFF_LONG,
        after_long_help = h::TERMINAL_OFF_AFTER
    )]
    Off,
    #[command(
        about = h::TERMINAL_LOST_AFTER_ABOUT,
        long_about = h::TERMINAL_LOST_AFTER_LONG,
        after_long_help = h::TERMINAL_LOST_AFTER_AFTER
    )]
    LostAfter(TerminalLostAfterArgs),
    #[command(
        about = h::TERMINAL_END_ABOUT,
        long_about = h::TERMINAL_END_LONG,
        after_long_help = h::TERMINAL_END_AFTER
    )]
    End(TerminalEndArgs),
    #[command(
        about = h::TERMINAL_REVEAL_ABOUT,
        long_about = h::TERMINAL_REVEAL_LONG,
        after_long_help = h::TERMINAL_REVEAL_AFTER
    )]
    Reveal(TerminalRevealArgs),
}

#[derive(Debug, Args)]
pub struct TerminalRevealArgs {
    /// The notification's id (n_ and 10 letters and digits), as the menu bar program sends it on a click
    #[arg(value_name = "ID")]
    pub id: String,
}

#[derive(Debug, Args)]
pub struct TerminalLostAfterArgs {
    /// After how long: 15m, 1h, 8h, 24h (the default), 1w, or never
    #[arg(value_name = "AFTER", value_parser = ["15m", "1h", "8h", "24h", "1w", "never"])]
    pub after: String,
}

#[derive(Debug, Args)]
pub struct TerminalEndArgs {
    /// The session's id, from `devtab terminal status` (t_ and 10 letters and digits)
    #[arg(value_name = "ID", required_unless_present_any = ["page", "without_view"])]
    pub id: Option<String>,
    /// End every session the extension's page opened that no page shows now
    #[arg(long, conflicts_with_all = ["id", "page"])]
    pub without_view: bool,
    /// End every session the extension's page opened
    #[arg(long, conflicts_with = "id")]
    pub page: bool,
}

#[derive(Debug, Args)]
pub struct RunArgs {
    /// The session's title in the browser, 1 to 64 characters; without it, the program's name
    #[arg(long, value_name = "TITLE")]
    pub title: Option<String>,
    /// The program and its arguments, after --, as you would type them without devtab run
    #[arg(value_name = "PROGRAM", last = true, required = true)]
    pub command: Vec<std::ffi::OsString>,
}

#[derive(Debug, Args)]
pub struct ScratchOpenArgs {
    /// The scratch's id, from `devtab scratch list`
    #[arg(value_name = "ID")]
    pub id: String,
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
pub struct SecretsArgs {
    #[command(subcommand)]
    pub command: SecretsCommand,
}

#[derive(Debug, Subcommand)]
pub enum SecretsCommand {
    #[command(
        about = h::SECRETS_LIST_ABOUT,
        long_about = h::SECRETS_LIST_LONG,
        after_long_help = h::SECRETS_LIST_AFTER
    )]
    List,
    #[command(
        about = h::SECRETS_ADD_ABOUT,
        long_about = h::SECRETS_ADD_LONG,
        after_long_help = h::SECRETS_ADD_AFTER
    )]
    Add(SecretsPatternArgs),
    #[command(
        about = h::SECRETS_EXCEPT_ABOUT,
        long_about = h::SECRETS_EXCEPT_LONG,
        after_long_help = h::SECRETS_EXCEPT_AFTER
    )]
    Except(SecretsPatternArgs),
}

#[derive(Debug, Args)]
pub struct SecretsPatternArgs {
    /// A file name, or a name pattern with one `*` for any run of characters (`*.vault`, `prod-*`); compared without
    /// case, in any folder. Quote it in the shell
    #[arg(value_name = "PATTERN")]
    pub pattern: String,
    /// Take the pattern away from your list instead
    #[arg(long)]
    pub remove: bool,
}

#[derive(Debug, Args)]
pub struct ServerArgs {
    #[command(subcommand)]
    pub command: ServerCommand,
}

#[derive(Debug, Subcommand)]
pub enum ServerCommand {
    #[command(about = h::SERVER_GIT_ABOUT, long_about = h::SERVER_GIT_LONG, after_long_help = h::SERVER_GIT_AFTER)]
    Git(ServerGitArgs),
    #[command(
        about = h::SERVER_LINE_SEPARATOR_ABOUT,
        long_about = h::SERVER_LINE_SEPARATOR_LONG,
        after_long_help = h::SERVER_LINE_SEPARATOR_AFTER
    )]
    LineSeparator(ServerLineSeparatorArgs),
}

#[derive(Debug, Clone, Copy, ValueEnum)]
pub enum LineSeparatorMode {
    /// LF on every system, as the page sends text (the default)
    Lf,
    /// CRLF on every system
    Crlf,
    /// The system's own: LF on macOS and Linux, CRLF on Windows
    System,
}

#[derive(Debug, Args)]
pub struct ServerLineSeparatorArgs {
    /// The line ends of the files the page creates, from the companion's next start: `lf`, `crlf` or `system`;
    /// without it, print the setting
    #[arg(long = "use", value_enum, value_name = "ENDS")]
    pub line_separator: Option<LineSeparatorMode>,
}

#[derive(Debug, Clone, Copy, ValueEnum)]
pub enum ServerGitMode {
    /// Through devtab-git, which closes every descriptor of the companion's process but the standard streams before
    /// git runs (the default)
    DevtabGit,
    /// The server runs git itself: a descriptor the companion is opening at that very moment may reach it
    Direct,
}

#[derive(Debug, Args)]
pub struct ServerGitArgs {
    /// How the server runs git from the companion's next start: through `devtab-git` or `direct`; without it, print
    /// the setting
    #[arg(long = "use", value_enum, value_name = "MODE")]
    pub way: Option<ServerGitMode>,
}

#[derive(Debug, Args)]
pub struct BrowserArgs {
    #[command(subcommand)]
    pub command: BrowserCommand,
}

#[derive(Debug, Subcommand)]
pub enum BrowserCommand {
    #[command(
        about = h::BROWSER_DETECT_ABOUT,
        long_about = h::BROWSER_DETECT_LONG,
        after_long_help = h::BROWSER_DETECT_AFTER
    )]
    Detect,
    #[command(
        about = h::BROWSER_SET_ABOUT,
        long_about = h::BROWSER_SET_LONG,
        after_long_help = h::BROWSER_SET_AFTER
    )]
    Set(BrowserSetArgs),
    #[command(
        about = h::BROWSER_SHOW_ABOUT,
        long_about = h::BROWSER_SHOW_LONG,
        after_long_help = h::BROWSER_SHOW_AFTER
    )]
    Show,
    #[command(
        about = h::BROWSER_OPEN_ABOUT,
        long_about = h::BROWSER_OPEN_LONG,
        after_long_help = h::BROWSER_OPEN_AFTER
    )]
    Open,
}

#[derive(Debug, Args)]
pub struct MenubarArgs {
    #[command(subcommand)]
    pub command: MenubarCommand,
}

#[derive(Debug, Subcommand)]
pub enum MenubarCommand {
    #[command(
        about = h::MENUBAR_ON_ABOUT,
        long_about = h::MENUBAR_ON_LONG,
        after_long_help = h::MENUBAR_ON_AFTER
    )]
    On(MenubarSwitchArgs),
    #[command(
        about = h::MENUBAR_OFF_ABOUT,
        long_about = h::MENUBAR_OFF_LONG,
        after_long_help = h::MENUBAR_OFF_AFTER
    )]
    Off(MenubarSwitchArgs),
    #[command(
        about = h::MENUBAR_STATUS_ABOUT,
        long_about = h::MENUBAR_STATUS_LONG,
        after_long_help = h::MENUBAR_STATUS_AFTER
    )]
    Status,
    #[command(
        about = h::MENUBAR_AUTOSTART_ABOUT,
        long_about = h::MENUBAR_AUTOSTART_LONG,
        after_long_help = h::MENUBAR_AUTOSTART_AFTER
    )]
    Autostart(MenubarAutostartArgs),
}

#[derive(Debug, Args)]
pub struct MenubarAutostartArgs {
    /// on, off, or status (the default)
    #[arg(value_enum)]
    pub state: Option<AutostartState>,
}

#[derive(Debug, Clone, Copy, ValueEnum)]
pub enum AutostartState {
    On,
    Off,
    Status,
}

#[derive(Debug, Args)]
pub struct MenubarSwitchArgs {
    /// Print what would be written and run, and change nothing
    #[arg(long)]
    pub dry_run: bool,
}

#[derive(Debug, Clone, Copy, ValueEnum)]
pub enum BrowserChoice {
    Chrome,
    Edge,
    Brave,
    Vivaldi,
    Chromium,
    Firefox,
}

/// The extension an opening starts, as `--extension` takes it: `dev` only in a development build.
pub fn extension_choice(
    value: &str,
    dev_build: bool,
) -> Result<devtab_companion_api::admin::ExtensionChannel, String> {
    use devtab_companion_api::admin::ExtensionChannel;
    match value {
        "store" => Ok(ExtensionChannel::Store),
        "dev" if dev_build => Ok(ExtensionChannel::Dev),
        "dev" => {
            Err("`dev` exists only in a development build of the companion; use `store`".into())
        }
        _ if dev_build => Err("expected `store` or `dev`".into()),
        _ => Err("expected `store`".into()),
    }
}

fn parse_extension(value: &str) -> Result<devtab_companion_api::admin::ExtensionChannel, String> {
    extension_choice(value, cfg!(feature = "dev"))
}

#[derive(Debug, Args)]
#[command(group(clap::ArgGroup::new("change").args(["browser", "extension", "reset"]).multiple(true).required(true)))]
pub struct BrowserSetArgs {
    /// The browser an opening starts: chrome, edge, brave, vivaldi, chromium or firefox (Arc is not supported).
    /// Another browser than the one set forgets the --path and --profile set for it
    #[arg(long, value_enum, value_name = "BROWSER")]
    pub browser: Option<BrowserChoice>,
    /// Its executable, when it is not in /Applications or ~/Applications (absolute, or relative to the current
    /// folder); needs --browser
    #[arg(long, value_name = "EXECUTABLE", requires = "browser")]
    pub path: Option<PathBuf>,
    /// The profile folder to start, as `devtab browser detect` lists it ("Default", "Profile 1"); needs --browser,
    /// and not firefox, which opens the profile it chooses itself
    #[arg(long, value_name = "FOLDER", requires = "browser")]
    pub profile: Option<String>,
    /// Which extension's page opens: `store`, or `dev` for the unpacked development extension (only in a development
    /// build of the companion)
    #[arg(long, value_name = "store|dev", value_parser = parse_extension)]
    pub extension: Option<devtab_companion_api::admin::ExtensionChannel>,
    /// Forget everything set with this command: the companion finds the browser and the profile again
    #[arg(long, conflicts_with_all = ["browser", "path", "profile", "extension"])]
    pub reset: bool,
}

#[derive(Debug, Clone, Copy, ValueEnum)]
pub enum WhenClosedChoice {
    /// Start the browser in the profile with the extension, on the extension's page (the default)
    Start,
    /// Only tell you; the file waits two minutes for the page
    Notify,
}

#[derive(Debug, Args)]
#[command(args_conflicts_with_subcommands = true)]
pub struct IntegrateArgs {
    #[command(subcommand)]
    pub command: Option<IntegrateCommand>,
    /// What `devtab open` and Open With do when no DevTab.Dev page is open: `start` the browser on the page (the
    /// default) or only `notify`
    #[arg(long, value_enum, value_name = "WHAT")]
    pub when_closed: Option<WhenClosedChoice>,
}

#[derive(Debug, Subcommand)]
pub enum IntegrateCommand {
    #[command(
        about = h::INTEGRATE_STATUS_ABOUT,
        long_about = h::INTEGRATE_STATUS_LONG,
        after_long_help = h::INTEGRATE_STATUS_AFTER
    )]
    Status,
    #[command(
        about = h::INTEGRATE_ON_ABOUT,
        long_about = h::INTEGRATE_ON_LONG,
        after_long_help = h::INTEGRATE_ON_AFTER
    )]
    On(IntegrateOnArgs),
    #[command(
        about = h::INTEGRATE_OFF_ABOUT,
        long_about = h::INTEGRATE_OFF_LONG,
        after_long_help = h::INTEGRATE_OFF_AFTER
    )]
    Off(IntegrateOffArgs),
}

#[derive(Debug, Clone, Copy, ValueEnum)]
pub enum EntryChoice {
    /// Finder's Open With
    OpenWith,
    /// Links of the companion's own scheme, devtab
    Url,
    /// Both: open-with and url
    All,
}

#[derive(Debug, Args)]
pub struct IntegrateOnArgs {
    /// Which entry: open-with (Finder's Open With), url (links of the scheme devtab) or all
    #[arg(value_enum, value_name = "ENTRY")]
    pub entry: EntryChoice,
    /// The file types Open With opens: file name extensions separated by commas (md,txt,py), * for any file, or
    /// default
    #[arg(long, value_name = "TYPES")]
    pub types: Option<String>,
    /// Files whose name has no extension (.zshrc, .gitconfig, LICENSE, Makefile): accept them (the default; how they
    /// open is up to the rules of places) or refuse them
    #[arg(long, value_enum, value_name = "WHAT")]
    pub no_extension: Option<NoExtensionChoice>,
    /// A link to a file outside the added projects: refuse it (the default) or confirm it in the companion's
    /// window, then open it read-only (this version has no window, so it is refused either way)
    #[arg(long, value_enum, value_name = "WHAT")]
    pub outside: Option<OutsideChoice>,
}

#[derive(Debug, Clone, Copy, ValueEnum)]
pub enum NoExtensionChoice {
    /// Accept them: secrets open read-only, files that run by themselves editable with a mark (the default)
    Accept,
    /// Refuse them with a sentence
    Refuse,
}

#[derive(Debug, Clone, Copy, ValueEnum)]
pub enum OutsideChoice {
    /// Refuse it in a sentence: links open only files of the added projects (the default)
    Refuse,
    /// Ask in the companion's window ("Cancel" by default); confirmed, the file opens read-only
    Confirm,
}

#[derive(Debug, Args)]
pub struct IntegrateOffArgs {
    /// Which entry: open-with (Finder's Open With), url (links of the scheme devtab) or all
    #[arg(value_enum, value_name = "ENTRY")]
    pub entry: EntryChoice,
}

#[derive(Debug, Args)]
pub struct StatusArgs {
    /// Also print where the server comes from (the repository and the commit of its source) and how it runs git
    #[arg(long)]
    pub verbose: bool,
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

#[derive(Debug, Args)]
pub struct LogArgs {
    #[command(subcommand)]
    pub command: LogCommand,
}

#[derive(Debug, Subcommand)]
pub enum LogCommand {
    #[command(about = h::LOG_STATUS_ABOUT, long_about = h::LOG_STATUS_LONG, after_long_help = h::LOG_STATUS_AFTER)]
    Status,
    #[command(about = h::LOG_LEVEL_ABOUT, long_about = h::LOG_LEVEL_LONG, after_long_help = h::LOG_LEVEL_AFTER)]
    Level(LogLevelArgs),
    #[command(about = h::LOG_TAIL_ABOUT, long_about = h::LOG_TAIL_LONG, after_long_help = h::LOG_TAIL_AFTER)]
    Tail(LogTailArgs),
    #[command(about = h::LOG_BROWSER_ABOUT, long_about = h::LOG_BROWSER_LONG, after_long_help = h::LOG_BROWSER_AFTER)]
    Browser(LogBrowserArgs),
    #[command(about = h::LOG_PATH_ABOUT, long_about = h::LOG_PATH_LONG, after_long_help = h::LOG_PATH_AFTER)]
    Path,
    #[command(about = h::LOG_INIT_ABOUT, long_about = h::LOG_INIT_LONG, after_long_help = h::LOG_INIT_AFTER)]
    Init(LogInitArgs),
    #[command(about = h::LOG_CLEAR_ABOUT, long_about = h::LOG_CLEAR_LONG, after_long_help = h::LOG_CLEAR_AFTER)]
    Clear(LogClearArgs),
}

// Help texts name targets as people type them.
#[allow(clippy::doc_markdown)]
#[derive(Debug, Args)]
pub struct LogLevelArgs {
    /// A level for everything else (trace, debug, info, warn, error, off) or target=level, such as devtabd::git=debug
    /// or ide=info; several at once, or comma-separated
    #[arg(value_name = "DIRECTIVE", required_unless_present = "reset")]
    pub directives: Vec<String>,
    /// Put back the default levels (warn,devtabd=info)
    #[arg(long, conflicts_with = "directives")]
    pub reset: bool,
}

#[derive(Debug, Clone, Copy, ValueEnum)]
pub enum LevelChoice {
    Trace,
    Debug,
    Info,
    Warn,
    Error,
}

#[derive(Debug, Args)]
pub struct LogTailArgs {
    /// How many of the last lines to print
    #[arg(long, short = 'n', value_name = "N", default_value_t = 50)]
    pub lines: usize,
    /// Keep printing new lines as they are written, until Ctrl-C
    #[arg(long, short = 'f')]
    pub follow: bool,
    /// Only records at this level or above (lines without a level are kept)
    #[arg(long, value_enum, value_name = "LEVEL")]
    pub level: Option<LevelChoice>,
    /// Only the records of one connection of the page (the number in conn=)
    #[arg(long, value_name = "N")]
    pub conn: Option<u64>,
    /// Print the lines as they are in the file (JSON Lines), not as text
    #[arg(long)]
    pub json: bool,
    /// Which log: the companion's own (devtabd.log), the extension's records (browser.log), or both by time
    #[arg(long, value_enum, value_name = "LOG", default_value = "all")]
    pub source: LogSource,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum LogSource {
    Companion,
    Browser,
    All,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum OnOff {
    On,
    Off,
}

#[derive(Debug, Clone, Copy, ValueEnum)]
pub enum BrowserLevelChoice {
    Debug,
    Info,
    Warn,
    Error,
}

impl BrowserLevelChoice {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Debug => "debug",
            Self::Info => "info",
            Self::Warn => "warn",
            Self::Error => "error",
        }
    }
}

#[derive(Debug, Args)]
pub struct LogBrowserArgs {
    /// on: write the extension's records to logs/browser.log; off: take none
    #[arg(value_enum, value_name = "on|off")]
    pub state: OnOff,
    /// The most detail taken from the page: debug, info, warn (the default) or error
    #[arg(long, value_enum, value_name = "LEVEL")]
    pub level: Option<BrowserLevelChoice>,
}

#[derive(Debug, Args)]
pub struct LogInitArgs {
    /// Replace an existing logging.toml (your changes and comments in it are lost)
    #[arg(long)]
    pub force: bool,
}

#[derive(Debug, Args)]
pub struct LogClearArgs {
    /// Do not ask: delete the logs at once (for scripts and sessions without a terminal)
    #[arg(long)]
    pub yes: bool,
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
pub struct UninstallArgs {
    /// Also delete the state folder: your projects list, settings, local history, scratches kept there, the journal
    /// and the logs
    #[arg(long)]
    pub purge: bool,
    /// With --purge: delete without asking (for scripts and sessions without a terminal)
    #[arg(long, requires = "purge")]
    pub yes: bool,
    /// Print what would be removed and run, and change nothing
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

/// A shell `devtab shell-integration` prints the marks of.
#[derive(Debug, Clone, Copy, ValueEnum)]
pub enum MarkedShell {
    Bash,
    Zsh,
    Fish,
    /// PowerShell (pwsh, and Windows PowerShell)
    Pwsh,
}

#[derive(Debug, Args)]
pub struct ShellIntegrationArgs {
    /// The shell to print the marks for
    #[arg(value_enum, value_name = "SHELL")]
    pub shell: MarkedShell,
}

/// The command tree, for help, documents and completions.
pub fn command() -> clap::Command {
    <Cli as clap::CommandFactory>::command()
}

/// The command line as `devtab` reads it: the command tree with the product's site as the last line of the root's
/// help, in a build that has the site (`devtab_companion_api::links`). The documents and the completions are made from
/// [`command`], so they do not change with the build.
pub fn parse() -> Cli {
    let mut cmd = with_site(command(), devtab_companion_api::links::Links::built().site);
    let mut matches = cmd.clone().get_matches();
    <Cli as clap::FromArgMatches>::from_arg_matches_mut(&mut matches)
        .map_err(|e| e.format(&mut cmd))
        .unwrap_or_else(|e| e.exit())
}

/// `cmd` with `Website: <site>` after the root's help, short and long; `cmd` as it is without a site.
pub fn with_site(cmd: clap::Command, site: Option<&str>) -> clap::Command {
    let Some(site) = site else {
        return cmd;
    };
    let line = format!("Website: {site}");
    let after = |help: Option<&clap::builder::StyledStr>| {
        help.map_or_else(|| line.clone(), |h| format!("{h}\n\n{line}"))
    };
    let short = after(cmd.get_after_help());
    let long = after(cmd.get_after_long_help());
    cmd.after_help(short).after_long_help(long)
}

#[cfg(test)]
mod tests {
    use super::*;
    use devtab_companion_api::admin::ExtensionChannel;

    #[test]
    fn a_release_build_refuses_the_development_extension() {
        assert_eq!(
            extension_choice("store", false),
            Ok(ExtensionChannel::Store)
        );
        assert!(
            extension_choice("dev", false)
                .unwrap_err()
                .contains("development build")
        );
        assert_eq!(extension_choice("dev", true), Ok(ExtensionChannel::Dev));
        assert!(extension_choice("beta", true).is_err());
    }

    #[test]
    fn browser_set_needs_something_to_set_and_path_and_profile_need_a_browser() {
        let parse = |args: &[&str]| Cli::try_parse_from(args).map(|_| ());
        assert!(parse(&["devtab", "browser", "set"]).is_err());
        assert!(parse(&["devtab", "browser", "set", "--profile", "Default"]).is_err());
        assert!(parse(&["devtab", "browser", "set", "--path", "/x"]).is_err());
        assert!(parse(&["devtab", "browser", "set", "--browser", "arc"]).is_err());
        assert!(parse(&["devtab", "browser", "set", "--reset", "--browser", "chrome"]).is_err());
        assert!(
            parse(&[
                "devtab",
                "browser",
                "set",
                "--browser",
                "chrome",
                "--profile",
                "Profile 1"
            ])
            .is_ok()
        );
        assert!(parse(&["devtab", "browser", "set", "--reset"]).is_ok());
        assert!(parse(&["devtab", "integrate", "--when-closed", "notify"]).is_ok());
        assert!(parse(&["devtab", "integrate", "--when-closed", "later"]).is_err());
        assert!(parse(&["devtab", "integrate"]).is_ok());
        assert!(parse(&["devtab", "integrate", "status"]).is_ok());
        assert!(parse(&["devtab", "integrate", "on", "open-with"]).is_ok());
        assert!(
            parse(&[
                "devtab",
                "integrate",
                "on",
                "open-with",
                "--types",
                "md,txt"
            ])
            .is_ok()
        );
        assert!(parse(&["devtab", "integrate", "off", "all"]).is_ok());
        assert!(
            parse(&[
                "devtab",
                "integrate",
                "on",
                "open-with",
                "--no-extension",
                "refuse"
            ])
            .is_ok()
        );
        assert!(
            parse(&[
                "devtab",
                "integrate",
                "on",
                "open-with",
                "--no-extension",
                "maybe"
            ])
            .is_err()
        );
        assert!(parse(&["devtab", "integrate", "on", "url"]).is_ok());
        assert!(parse(&["devtab", "integrate", "on"]).is_err());
        assert!(parse(&["devtab", "integrate", "on", "finder"]).is_err());
        assert!(parse(&["devtab", "integrate", "off", "open-with", "--types", "md"]).is_err());
        assert!(
            parse(&["devtab", "integrate", "--when-closed", "notify", "status"]).is_err(),
            "the flag and a command do not mix"
        );
    }

    #[test]
    fn the_site_is_the_last_line_of_the_root_help_only_in_a_build_with_it() {
        let help = |cmd: clap::Command, long: bool| {
            let mut cmd = cmd;
            if long {
                cmd.render_long_help().to_string()
            } else {
                cmd.render_help().to_string()
            }
        };
        for long in [false, true] {
            let with = help(with_site(command(), Some("https://devtab.dev/")), long);
            assert_eq!(
                with.trim_end().lines().last(),
                Some("Website: https://devtab.dev/")
            );
            let without = help(with_site(command(), None), long);
            assert!(!without.contains("Website:"));
            assert_eq!(without, help(command(), long));
        }
    }
}

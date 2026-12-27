//! What each command does.

use crate::cli::{
    AboutArgs, AddArgs, AutostartState, BrowserArgs, BrowserChoice, BrowserCommand, Cli, Command,
    CompletionsArgs, DoctorArgs, EntryChoice, EnvArgs, EnvCommand, ExecutesMode, FilesArgs,
    FilesCommand, HistoryArgs, HistoryCommand, InitArgs, InstallHostArgs, IntegrateArgs,
    IntegrateCommand, JournalArgs, LineSeparatorMode, LogArgs, MenubarArgs, MenubarCommand,
    OpenArgs, ProfileArgs, ProfileCommand, PushAllowArgs, PushForgetArgs, ReadOnlyArgs, RemoveArgs,
    ScratchArgs, ScratchCommand, ScratchDirArgs, SecretsArgs, SecretsCommand, ServerArgs,
    ServerCommand, ServerGitMode, Shell, StatusArgs, TerminalArgs, TerminalCommand, TrustArgs,
    UntrustArgs, WhenClosedChoice,
};
use crate::doctor;
use crate::elevate;
use crate::install::{
    companion_binary, menu_bar_plist, menu_bar_program, origin_for, plist,
    prepare_menu_bar_stderr_log, prepare_stderr_log, read_host_config, write_file,
};
#[cfg(not(windows))]
use crate::install::{found_browsers, manifest, manifest_path};
use devtab_companion_api::admin::{
    Added, AdminRequest, AdminResponse, Check, EnvShown, HistoryKeepFrom, LocationLine, PauseShown,
    PausedLine, ProjectLine, Status, TerminalEnded, TerminalPosition, TerminalSessionLine,
    TerminalShown, Trusted,
};
use devtab_companion_api::frames::{read_frame, write_frame};
use devtab_companion_api::layout::{ADMIN_SOCKET, HostConfig, Layout, connect_in};
use devtab_companion_api::methods::{CreatedVia, LocationMode};
use devtab_companion_api::platform::{
    AGENT_KIND, MENU_BAR_PLACE, OPEN_WITH_MENU, SERVICE_MANAGER_NAME, SERVICE_TOOL, ServiceAction,
    service_commands,
};
use devtab_companion_api::{COMPANION_VERSION, LAUNCHD_LABEL, MENU_BAR_LAUNCHD_LABEL};
use devtab_server_client::pin::{SERVER_VERSION, UPSTREAM_COMMIT, UPSTREAM_REPOSITORY};
use serde_json::Value;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::{Duration, Instant};

pub const EXIT_FAILED: u8 = 1;
pub const EXIT_USAGE: u8 = 2;
pub const EXIT_REFUSED: u8 = 3;
pub const EXIT_NOT_RUNNING: u8 = 4;

const SERVER_LICENSE: &str = include_str!("../../../licenses/openidea-server/LICENSE");
const SERVER_NOTICE: &str = include_str!("../../../licenses/openidea-server/NOTICE");
/// The server's notices of the third-party parts it builds in: installed next to the binaries, named by
/// `devtab about --licence`, never printed (it is long).
const SERVER_THIRD_PARTY: &str = "THIRD_PARTY_LICENSES.md";
const COMPANION_LICENSE: &str = include_str!("../../../LICENSE.md");

/// A command's failure: the exit code and the message (which names the command that fixes it).
pub struct Fail(pub u8, pub String);

pub(crate) type Done = Result<(), Fail>;

pub(crate) fn fail(code: u8, message: impl Into<String>) -> Fail {
    Fail(code, message.into())
}

fn not_running() -> Fail {
    fail(
        EXIT_NOT_RUNNING,
        "the companion is not running: start it with `devtab start` (`devtab init` the first time)",
    )
}

/// Sends one request on `admin.sock`, answers the confirmation it may ask for on this terminal, and returns the
/// answer.
pub fn admin(layout: &Layout, request: &AdminRequest) -> Result<Value, Fail> {
    admin_coded(layout, request).map_err(|(_, fail)| fail)
}

/// [`admin`], with the error's code when the supervisor answered one (`None`: it did not answer).
pub(crate) fn admin_coded(
    layout: &Layout,
    request: &AdminRequest,
) -> Result<Value, (Option<String>, Fail)> {
    let bare = |fail: Fail| (None, fail);
    // The socket is reached by its name inside its folder (a socket path is short); the current folder is then
    // set back, because the supervisor reads it from the system to tell "this folder" from "another folder".
    let here = std::env::current_dir().ok();
    let connected = connect_in(&layout.run(), ADMIN_SOCKET);
    if let Some(here) = &here {
        let _ = std::env::set_current_dir(here);
    }
    let mut stream = connected.map_err(|e| {
        bare(if e.kind() == std::io::ErrorKind::PermissionDenied {
            fail(
                EXIT_REFUSED,
                "this process may not reach the companion's socket (a sandbox?); run devtab from your own terminal",
            )
        } else {
            not_running()
        })
    })?;
    let body = serde_json::to_vec(request).map_err(|e| bare(fail(EXIT_FAILED, e.to_string())))?;
    write_frame(&mut stream, &body, 1 << 20).map_err(|_| bare(not_running()))?;
    loop {
        let answer = read_frame(&mut stream, 16 << 20)
            .map_err(|_| bare(not_running()))?
            .ok_or_else(|| bare(not_running()))?;
        match serde_json::from_slice::<AdminResponse>(&answer) {
            Ok(AdminResponse::Ok { result }) => return Ok(result),
            Ok(AdminResponse::Error { code, message }) => {
                let exit = if matches!(
                    code.as_str(),
                    "refused"
                        | "peer-not-allowed"
                        | "confirmation-declined"
                        | "confirmation-unavailable"
                        | "confirmation-busy"
                        | "rate-limited"
                        | "protected-path"
                        | "invalid-folder"
                        | "terminal-unsafe-peer"
                ) {
                    EXIT_REFUSED
                } else {
                    EXIT_FAILED
                };
                return Err((Some(code), fail(exit, message)));
            }
            Ok(AdminResponse::Confirm { lines, answer }) => {
                let typed = elevate::ask(&lines, &answer);
                let reply =
                    serde_json::to_vec(&devtab_companion_api::admin::ConfirmAnswer { typed })
                        .map_err(|e| bare(fail(EXIT_FAILED, e.to_string())))?;
                write_frame(&mut stream, &reply, 1 << 20).map_err(|_| bare(not_running()))?;
            }
            Err(_) => {
                return Err(bare(fail(
                    EXIT_FAILED,
                    "the companion's answer was not understood; is it the same version? (`devtab about`)",
                )));
            }
        }
    }
}

pub(crate) fn parse<T: serde::de::DeserializeOwned>(v: Value) -> Result<T, Fail> {
    serde_json::from_value(v)
        .map_err(|_| fail(EXIT_FAILED, "the companion's answer was not understood"))
}

pub fn run(cli: Cli) -> ExitCode {
    let Some(layout) = Layout::from_env() else {
        eprintln!("devtab: HOME is not set to an absolute path");
        return ExitCode::from(EXIT_USAGE);
    };
    let result = match cli.command {
        Command::Init(a) => init(&layout, &a),
        Command::Add(a) => add(&layout, &a),
        Command::ReadOnly(a) => read_only(&layout, &a),
        Command::Remove(a) => remove(&layout, &a),
        Command::List => list(&layout),
        Command::Profile(a) => profile(&layout, &a),
        Command::Trust(a) => trust(&layout, &a),
        Command::Untrust(a) => untrust(&layout, &a),
        Command::PushAllow(a) => push_allow(&layout, &a),
        Command::PushForget(a) => push_forget(&layout, &a),
        Command::Env(a) => env(&layout, &a),
        Command::History(a) => history(&layout, &a),
        Command::Open(a) => open(&layout, &a),
        Command::Files(a) => files(&layout, &a),
        Command::Scratch(a) => scratch(&layout, &a),
        Command::Secrets(a) => secrets(&layout, &a),
        Command::Browser(a) => browser(&layout, &a),
        Command::Server(a) => server(&layout, &a),
        Command::Integrate(a) => integrate(&layout, &a),
        Command::Menubar(a) => menubar(&layout, &a),
        Command::ResumeRequests => resume_requests(&layout),
        Command::Pause => pause(&layout),
        Command::Resume => resume(&layout),
        Command::Terminal(a) => terminal(&layout, &a),
        // Ends with the program's own exit code.
        Command::Run(a) => return crate::program::run(&layout, &a),
        Command::Status(a) => status(&layout, &a),
        Command::Doctor(a) => doctor(&layout, &a),
        Command::Journal(a) => journal(&layout, &a),
        Command::Log(a) => log(&layout, &a),
        Command::InstallHost(a) => install_host(&layout, &a),
        Command::Start => start(&layout),
        Command::Stop => stop(&layout),
        Command::About(a) => about(&layout, &a),
        Command::Completions(a) => completions(&a),
        Command::ShellIntegration(a) => shell_integration(&a),
        Command::Update(a) => return crate::update::run(&layout, &a),
        Command::Uninstall(a) => crate::uninstall::run(&layout, &a),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(Fail(code, message)) => {
            eprintln!("devtab: {message}");
            ExitCode::from(code)
        }
    }
}

fn canonical(path: &Path) -> Result<PathBuf, Fail> {
    devtab_companion_api::platform::canonicalize(path)
        .map_err(|_| fail(EXIT_FAILED, format!("no such folder: {}", path.display())))
}

fn absolute(path: &Path) -> Result<PathBuf, Fail> {
    let cwd = std::env::current_dir()
        .map_err(|_| fail(EXIT_FAILED, "the current folder cannot be resolved"))?;
    Ok(cwd.join(path))
}

fn class_words(class: &str) -> &'static str {
    if class == "mine" {
        "writable"
    } else {
        "read-only"
    }
}

fn add(layout: &Layout, a: &AddArgs) -> Done {
    let path = canonical(&absolute(&a.path)?)?;
    let added: Added = parse(admin(
        layout,
        &AdminRequest::Add {
            path: path.to_string_lossy().into_owned(),
            write: a.write,
            tty: elevate::has_terminal(),
            profiles: a.profiles.clone(),
        },
    )?)?;
    let folder = added
        .location
        .as_deref()
        .map_or_default(|l| format!(", in the trusted folder {l}"));
    if added.new {
        println!(
            "Added {} as {}: {} ({}, via {}{folder}).",
            added.display_path,
            added.id,
            class_words(&added.class),
            added.class,
            added.via
        );
    } else if added.changed {
        println!(
            "{} ({}) is now {} ({}, via {}{folder}).",
            added.display_path,
            added.id,
            class_words(&added.class),
            added.class,
            added.via
        );
    } else {
        println!(
            "{} is already added as {}: {} ({}, via {}{folder}).",
            added.display_path,
            added.id,
            class_words(&added.class),
            added.class,
            added.via
        );
    }
    if added.class == "mine" {
        println!(
            "The Projects page can read it and save, create and rename its files (never secrets or .git). To undo: devtab read-only"
        );
    } else {
        println!("The Projects page can read it. To undo: devtab remove (in the same folder)");
    }
    if !added.new && !added.joined.is_empty() {
        println!(
            "Now in {} too, with the same class and history. To take it out of one: devtab remove --profile <name>",
            in_profiles(&added.joined)
        );
    } else if !added.profiles.is_empty() {
        println!("It is in {}.", in_profiles(&added.profiles));
    }
    Ok(())
}

/// "the browser profile Work", "the browser profiles Work, Home".
fn in_profiles(names: &[String]) -> String {
    let s = if names.len() == 1 { "" } else { "s" };
    format!("the browser profile{s} {}", names.join(", "))
}

pub(crate) fn project_key(project: &str) -> Result<String, Fail> {
    if project.starts_with("p_") {
        Ok(project.to_owned())
    } else {
        Ok(canonical(&absolute(Path::new(project))?)?
            .to_string_lossy()
            .into_owned())
    }
}

fn read_only(layout: &Layout, a: &ReadOnlyArgs) -> Done {
    let added: Added = parse(admin(
        layout,
        &AdminRequest::ReadOnly {
            project: project_key(&a.project)?,
        },
    )?)?;
    println!(
        "{} ({}) is read-only: the page can read it, nothing more. A trusted folder does not make it writable again; \
         `devtab add --write` in its folder does.",
        added.display_path, added.id
    );
    Ok(())
}

fn push_allow(layout: &Layout, a: &PushAllowArgs) -> Done {
    let allowed: devtab_companion_api::admin::PushAllowed = parse(admin(
        layout,
        &AdminRequest::PushAllow {
            remote: a.remote.clone(),
        },
    )?)?;
    let already = if allowed.changed {
        ""
    } else {
        " (it already was)"
    };
    println!(
        "The page may push {} ({}) to {} at {}{already}. A new address of the remote needs this again; \
         `devtab push-forget` takes it back.",
        allowed.display_path, allowed.id, allowed.remote, allowed.address
    );
    Ok(())
}

fn push_forget(layout: &Layout, a: &PushForgetArgs) -> Done {
    let forgotten: devtab_companion_api::admin::PushForgotten = parse(admin(
        layout,
        &AdminRequest::PushForget {
            remote: a.remote.clone(),
        },
    )?)?;
    if forgotten.remotes.is_empty() {
        println!(
            "{} ({}) had no permission to push to forget.",
            forgotten.display_path, forgotten.id
        );
    } else {
        println!(
            "Forgot the permission to push {} ({}) to {}. The page's next push there needs `devtab push-allow` \
             again.",
            forgotten.display_path,
            forgotten.id,
            forgotten.remotes.join(", ")
        );
    }
    Ok(())
}

fn remove(layout: &Layout, a: &RemoveArgs) -> Done {
    let removed: devtab_companion_api::admin::Removed = parse(admin(
        layout,
        &AdminRequest::Remove {
            project: project_key(&a.project)?,
            profile: a.profile.clone(),
        },
    )?)?;
    if !removed.still_in.is_empty() {
        println!(
            "Took {} out of {}. It stays in {}; `devtab add --profile <name>` in its folder brings it back.",
            removed.id,
            in_profiles(&removed.profiles),
            in_profiles(&removed.still_in)
        );
        return Ok(());
    }
    let from = if removed.profiles.is_empty() {
        String::new()
    } else {
        format!(" (it was in {})", in_profiles(&removed.profiles))
    };
    println!(
        "Removed {}{from}. Its history stays (the server's index of it is deleted); `devtab add` in its folder brings it back.",
        removed.id
    );
    Ok(())
}

/// `devtab profile …`.
fn profile(layout: &Layout, a: &ProfileArgs) -> Done {
    use devtab_companion_api::profile::{ProfileCleared, ProfileLine};
    match &a.command {
        ProfileCommand::List => {
            let list: Vec<ProfileLine> = parse(admin(layout, &AdminRequest::ProfileList)?)?;
            if list.is_empty() {
                println!(
                    "No browser profiles yet: the first DevTab.Dev page that connects makes one."
                );
            }
            for p in &list {
                let seen = if p.connected {
                    "connected".to_owned()
                } else {
                    ago(p.seen_ms)
                };
                println!(
                    "{}  {:<20}  {:<10}  {:>3} projects  {:>4} scratches  {seen}",
                    p.id,
                    p.name,
                    browsers(&p.browsers),
                    p.projects,
                    p.scratches
                );
            }
            if let Some(p) = list.iter().find(|p| p.target) {
                let why = if p.used {
                    "chosen; `devtab profile use --none` goes back to the one active last"
                } else {
                    "active last; `devtab profile use` chooses one"
                };
                eprintln!(
                    "(a folder added without --profile goes to {}: {why})",
                    p.name
                );
            }
        }
        ProfileCommand::Rename(r) => {
            let p: ProfileLine = parse(admin(
                layout,
                &AdminRequest::ProfileRename {
                    profile: r.profile.clone(),
                    name: r.name.clone(),
                },
            )?)?;
            println!("{} is now named {}.", p.id, p.name);
        }
        ProfileCommand::Use(u) => {
            let p: Option<ProfileLine> = parse(admin(
                layout,
                &AdminRequest::ProfileUse {
                    profile: u.profile.clone(),
                    none: u.none,
                },
            )?)?;
            match p {
                Some(p) if p.used => println!(
                    "Folders and scratches from this terminal and the menu bar go to {} ({}). To undo: devtab profile \
                     use --none",
                    p.name, p.id
                ),
                Some(p) => println!(
                    "Folders and scratches from this terminal and the menu bar go to the browser profile active last: \
                     {} ({}) now.",
                    p.name, p.id
                ),
                None => println!("No browser profile is chosen, and none is known yet."),
            }
        }
        ProfileCommand::Clear(c) => {
            let c: ProfileCleared = parse(admin(
                layout,
                &AdminRequest::ProfileClear {
                    profile: c.profile.clone(),
                },
            )?)?;
            cleared(&c);
        }
    }
    Ok(())
}

/// The browsers of a profile in one column: `-` while no page of it has said one.
fn browsers(of: &[devtab_companion_api::profile::PageBrowser]) -> String {
    if of.is_empty() {
        return "-".to_owned();
    }
    let names: Vec<_> = of.iter().map(|b| b.display_name()).collect();
    names.join(", ")
}

/// What `devtab profile clear` prints: what left the profile, and what stayed because no other has it.
fn cleared(c: &devtab_companion_api::profile::ProfileCleared) {
    let name = &c.profile.name;
    if c.projects.is_empty() && c.scratches.is_empty() {
        println!("Nothing left {name}: no other browser profile has what it has.");
    } else {
        println!(
            "Out of {name}, still in another browser profile: {} projects, {} scratches.",
            c.projects.len(),
            c.scratches.len()
        );
    }
    for p in &c.projects {
        println!("  {p}");
    }
    for s in &c.scratches {
        println!("  scratch {s}");
    }
    if !(c.projects_left.is_empty() && c.scratches_left.is_empty()) {
        println!("Stays in {name}, the only browser profile that has it:");
        for p in &c.projects_left {
            println!("  {p}");
        }
        for s in &c.scratches_left {
            println!("  scratch {s}");
        }
        println!("Remove these one by one: `devtab remove <folder>`, and a scratch on the page.");
    }
}

fn list(layout: &Layout) -> Done {
    let projects: Vec<ProjectLine> = parse(admin(layout, &AdminRequest::List)?)?;
    if projects.is_empty() {
        println!("No projects. Add one: cd <project> && devtab add");
    }
    for p in projects {
        let folder = p.location.map_or_default(|l| format!("  [{l}]"));
        let profiles = if p.profiles.is_empty() {
            String::new()
        } else {
            format!("  ({})", p.profiles.join(", "))
        };
        println!(
            "{}  {:<4}  {:<8}  {:<7}  {}{folder}{profiles}",
            p.id, p.class, p.via, p.state, p.display_path
        );
    }
    Ok(())
}

fn mode_word(mode: LocationMode) -> &'static str {
    match mode {
        LocationMode::Write => "write",
        LocationMode::ReadOnly => "read-only",
    }
}

fn print_location(l: &LocationLine) {
    let lost = if l.lost {
        "  LOST (moved or became a symlink: run `devtab trust` on it again)"
    } else {
        ""
    };
    println!(
        "{:<16}  {:<9}  {}  ({} project(s), {} writable through it; created by {}){lost}",
        l.name,
        mode_word(l.mode),
        l.display_path,
        l.projects,
        l.mine_through_it,
        match l.created_via {
            CreatedVia::Terminal => "devtab trust",
            CreatedVia::Dialog => "the companion's window",
            CreatedVia::Init => "devtab init",
        }
    );
}

fn trust(layout: &Layout, a: &TrustArgs) -> Done {
    if a.list {
        let list: Vec<LocationLine> = parse(admin(layout, &AdminRequest::TrustList)?)?;
        if list.is_empty() {
            println!("No trusted folders. Trust one: devtab trust ~/work --name Work");
        }
        for l in &list {
            print_location(l);
        }
        return Ok(());
    }
    let folder = a
        .folder
        .as_deref()
        .ok_or_else(|| fail(EXIT_USAGE, "name a folder, or use --list"))?;
    let mode = if a.read_only {
        Some(LocationMode::ReadOnly)
    } else if a.writable {
        Some(LocationMode::Write)
    } else {
        None
    };
    trust_folder(
        layout,
        folder,
        a.name.as_deref(),
        mode,
        CreatedVia::Terminal,
    )
}

fn trust_folder(
    layout: &Layout,
    folder: &Path,
    name: Option<&str>,
    mode: Option<LocationMode>,
    origin: CreatedVia,
) -> Done {
    let path = canonical(&absolute(folder)?)?;
    let t: Trusted = parse(admin(
        layout,
        &AdminRequest::Trust {
            path: path.to_string_lossy().into_owned(),
            name: name.map(str::to_owned),
            mode,
            origin,
            tty: elevate::has_terminal(),
        },
    )?)?;
    let l = &t.location;
    match t.action.as_str() {
        "created" => println!(
            "Trusted {} as \"{}\" ({}).",
            l.display_path,
            l.name,
            mode_word(l.mode)
        ),
        "changed" => println!(
            "Changed {}: \"{}\" ({}).",
            l.display_path,
            l.name,
            mode_word(l.mode)
        ),
        _ => println!(
            "{} is already trusted as \"{}\" ({}).",
            l.display_path,
            l.name,
            mode_word(l.mode)
        ),
    }
    if l.mode == LocationMode::Write {
        println!(
            "Projects you or the page add inside it are writable without asking. {} project(s) became writable.",
            t.raised
        );
    } else {
        println!(
            "Projects you or the page add inside it are read-only, without asking. {} project(s) became read-only.",
            t.lowered
        );
    }
    for w in &t.warnings {
        println!("warning: {w}");
    }
    println!(
        "To undo: devtab untrust {}",
        crate::elevate::path_word(layout, &l.display_path)
    );
    Ok(())
}

fn untrust(layout: &Layout, a: &UntrustArgs) -> Done {
    // A folder (a path, even one that no longer exists) or a name.
    let key = if a.location.contains('/') || a.location == "." {
        let abs = absolute(Path::new(&a.location))?;
        devtab_companion_api::platform::canonicalize(&abs)
            .unwrap_or(abs)
            .to_string_lossy()
            .into_owned()
    } else {
        a.location.clone()
    };
    let t: Trusted = parse(admin(layout, &AdminRequest::Untrust { location: key })?)?;
    println!(
        "{} (\"{}\") is no longer trusted; {} project(s) writable only through it are read-only now.",
        t.location.display_path, t.location.name, t.lowered
    );
    println!(
        "To undo: devtab trust {}",
        crate::elevate::path_word(layout, &t.location.display_path)
    );
    Ok(())
}

fn print_env(e: &EnvShown) {
    match e.captured_at {
        Some(ms) => println!("captured   {} (Unix time, seconds)", ms / 1000),
        None => println!("captured   never: run `devtab env capture`"),
    }
    for dir in &e.path {
        println!("PATH       {dir}");
    }
    for (k, v) in &e.vars {
        println!("{k:<10} {v}");
    }
    println!(
        "git        {}",
        e.git
            .as_deref()
            .unwrap_or("not found on PATH (/usr/bin/git is used)")
    );
    let from_registry = from_windows_login(e);
    println!(
        "shell      {}",
        match e.shell.as_deref() {
            Some(shell) => shell,
            None if from_registry =>
                "none: Windows has no login shell; a capture takes the environment Windows built at sign-in",
            None => "unknown (SHELL is not set)",
        }
    );
    for dir in &e.path_add {
        println!("added      PATH {dir} (every project, in front)");
    }
    let kept_from = if from_registry {
        "the environment Windows built at sign-in"
    } else {
        "your login shell"
    };
    for name in &e.keep {
        println!("kept       {name} (taken from {kept_from} at a capture)");
    }
    for p in &e.projects {
        for dir in &p.path_add {
            println!(
                "project    {} ({}): PATH {dir} (in front)",
                p.id, p.display_path
            );
        }
        for (k, v) in &p.keep {
            println!("project    {} ({}): {k}={v}", p.id, p.display_path);
        }
    }
}

/// Whether the values came not from a login shell but from what Windows built at sign-in (Windows, no shell known):
/// the supervisor captures so there (`capture::from_inherited`).
fn from_windows_login(e: &EnvShown) -> bool {
    cfg!(windows) && e.shell.is_none()
}

fn env(layout: &Layout, a: &EnvArgs) -> Done {
    match &a.command {
        EnvCommand::Capture => {
            let e: EnvShown = parse(admin(layout, &AdminRequest::EnvCapture)?)?;
            if from_windows_login(&e) {
                println!(
                    "Captured from the environment Windows built at sign-in (your variables and the system's, from \
                     the registry):"
                );
            } else {
                println!("Captured from your login shell:");
            }
            print_env(&e);
        }
        EnvCommand::Show => {
            let e: EnvShown = parse(admin(layout, &AdminRequest::EnvShow)?)?;
            print_env(&e);
        }
        EnvCommand::PathAdd(a) => {
            let folder = absolute(&a.folder)?;
            let project = a.project.as_deref().map(project_key).transpose()?;
            let e: EnvShown = parse(admin(
                layout,
                &AdminRequest::EnvPathAdd {
                    folder: folder.to_string_lossy().into_owned(),
                    project,
                    inside_project: a.inside_project,
                    remove: a.remove,
                    tty: elevate::has_terminal(),
                },
            )?)?;
            if a.remove {
                println!("Took {} away from PATH.", folder.display());
            } else {
                println!(
                    "{} is in front of PATH for {} when git and its hooks run. To undo: the same command with --remove",
                    folder.display(),
                    if a.project.is_some() {
                        "this project"
                    } else {
                        "every project"
                    }
                );
            }
            print_env(&e);
        }
        EnvCommand::Keep(a) => {
            let (name, value) = match a.name.split_once('=') {
                Some((n, v)) => (n.to_owned(), Some(v.to_owned())),
                None => (a.name.clone(), None),
            };
            let project = a.project.as_deref().map(project_key).transpose()?;
            let e: EnvShown = parse(admin(
                layout,
                &AdminRequest::EnvKeep {
                    name: name.clone(),
                    value: value.clone(),
                    project,
                    remove: a.remove,
                    tty: elevate::has_terminal(),
                },
            )?)?;
            if a.remove {
                println!("Forgot {name}.");
            } else if value.is_some() {
                println!(
                    "{name} is set for this project when git and its hooks run. To undo: devtab env keep --project \
                     <PATH|ID> --remove {name}"
                );
            } else {
                #[cfg(not(windows))]
                let source = "your login shell";
                #[cfg(windows)]
                let source = "the environment Windows built at sign-in";
                println!(
                    "{name} is taken from {source} at the next capture: run `devtab env capture`. To undo: \
                     devtab env keep --remove {name}"
                );
            }
            print_env(&e);
        }
    }
    Ok(())
}

/// A project key for the history: a folder or an id; a folder that no longer exists (a removed project) is passed
/// as typed, absolute.
fn history_key(project: &str) -> Result<String, Fail> {
    if project.starts_with("p_") {
        return Ok(project.to_owned());
    }
    let path = absolute(Path::new(project))?;
    Ok(devtab_companion_api::platform::canonicalize(&path)
        .unwrap_or(path)
        .to_string_lossy()
        .into_owned())
}

/// `--line N[:M]`, counted from 1, as the 0-based line and column the companion takes.
fn line_and_column(raw: Option<&str>) -> Result<(Option<u32>, Option<u32>), Fail> {
    let Some(raw) = raw else {
        return Ok((None, None));
    };
    let usage = || {
        fail(
            EXIT_USAGE,
            "--line takes N or N:M, counted from 1 (for example --line 42:7)",
        )
    };
    let number = |s: &str| {
        s.parse::<u32>()
            .ok()
            .filter(|n| *n >= 1)
            .map(|n| n - 1)
            .ok_or_else(usage)
    };
    match raw.split_once(':') {
        None => Ok((Some(number(raw)?), None)),
        Some((line, column)) => Ok((Some(number(line)?), Some(number(column)?))),
    }
}

/// How an open file may be used, in words.
fn open(layout: &Layout, a: &OpenArgs) -> Done {
    use devtab_companion_api::admin::Opened;
    let (line, column) = line_and_column(a.line.as_deref())?;
    let path = absolute(&a.file)?;
    let o: Opened = parse(admin(
        layout,
        &AdminRequest::Open {
            path: path.to_string_lossy().into_owned(),
            line,
            column,
            read_only: a.read_only,
        },
    )?)?;
    for line in o.sentences() {
        println!("{line}");
    }
    if o.target == "file" {
        println!(
            "To undo: devtab files forget {}",
            crate::elevate::path_word(layout, &o.display_path)
        );
    }
    Ok(())
}

/// How long ago, in words.
fn ago(ms: u64) -> String {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX));
    let s = now.saturating_sub(ms) / 1000;
    match s {
        0..60 => "just now".into(),
        60..3600 => format!("{} min ago", s / 60),
        3600..86_400 => format!("{} h ago", s / 3600),
        _ => format!("{} d ago", s / 86_400),
    }
}

/// What `devtab scratch new` and `devtab scratch open` print: the scratch, then whether the page was started.
fn scratch_opened(o: &devtab_companion_api::scratch::ScratchOpened, made: bool) -> Done {
    let s = &o.scratch.scratch;
    if made {
        let profiles = &o.scratch.profiles;
        let place = if profiles.is_empty() {
            String::new()
        } else {
            format!(", in {}", in_profiles(profiles))
        };
        println!(
            "Made the scratch {} ({}): {}{place}",
            s.id, s.name, o.scratch.display_path
        );
    }
    match (&o.problem, o.opened) {
        (_, true) if o.claimed => {
            println!("The open DevTab.Dev page shows it.");
            Ok(())
        }
        (_, true) => {
            println!("The DevTab.Dev page is opening on it.");
            Ok(())
        }
        (Some(problem), false) => Err(fail(
            EXIT_FAILED,
            format!("the page was not opened: {problem}"),
        )),
        (None, false) => Ok(()),
    }
}

fn scratch(layout: &Layout, a: &ScratchArgs) -> Done {
    use devtab_companion_api::scratch::{ScratchListed, ScratchOpened};
    match &a.command {
        ScratchCommand::Path => {
            // What config.toml names: the companion takes the same at its start and writes it at each change.
            let (dir, source) = devtab_companion_api::scratch::configured_dir(layout);
            println!("{}", dir.display());
            eprintln!("({}; `devtab scratch dir` changes it)", source.words());
            Ok(())
        }
        ScratchCommand::Dir(d) => scratch_dir(layout, d),
        ScratchCommand::List(only) => {
            let list: Vec<ScratchListed> = parse(admin(
                layout,
                &AdminRequest::ScratchList {
                    profile: only.profile.clone(),
                },
            )?)?;
            if list.is_empty() {
                match &only.profile {
                    None => println!("No scratches on disk. Make one: devtab scratch new"),
                    Some(name) => println!("No scratches in the browser profile {name}."),
                }
            }
            for l in list {
                let s = &l.scratch;
                let profiles = if l.profiles.is_empty() {
                    String::new()
                } else {
                    format!("  ({})", l.profiles.join(", "))
                };
                println!(
                    "{}  {:<10}  {:>8} B  {:<10}  {}  {}{profiles}",
                    s.id,
                    s.language,
                    s.size,
                    ago(s.modified),
                    s.name,
                    l.display_path
                );
            }
            Ok(())
        }
        ScratchCommand::New(n) => {
            let o: ScratchOpened = parse(admin(
                layout,
                &AdminRequest::ScratchNew {
                    open: !n.no_open,
                    language: n.language.clone(),
                    profile: n.profile.clone(),
                },
            )?)?;
            scratch_opened(&o, true)
        }
        ScratchCommand::Languages => {
            use devtab_companion_api::scratch::{ScratchLanguagesShown, ScratchLanguagesSource};
            let shown: ScratchLanguagesShown =
                parse(admin(layout, &AdminRequest::ScratchLanguages)?)?;
            for l in &shown.languages {
                println!("{:<12}  {:<20}  {}", l.id, l.label, l.extensions.join(" "));
            }
            match shown.source {
                ScratchLanguagesSource::Page => eprintln!(
                    "(as the page named them{}{})",
                    shown
                        .extension
                        .as_deref()
                        .map_or_else(String::new, |v| format!(", extension {v}")),
                    shown
                        .received
                        .map_or_else(String::new, |at| format!(", {}", ago(at)))
                ),
                ScratchLanguagesSource::BuiltIn => eprintln!(
                    "(the companion's own list: no DevTab.Dev page has connected since it was installed)"
                ),
            }
            Ok(())
        }
        ScratchCommand::Open(o) => {
            let opened: ScratchOpened = parse(admin(
                layout,
                &AdminRequest::ScratchOpen {
                    scratch: o.id.clone(),
                },
            )?)?;
            scratch_opened(&opened, false)
        }
    }
}

/// `path` absolute from the current folder, with `.` and `..` taken out by the names alone (no symlink is followed
/// here: the companion checks what it gets).
fn plain_absolute(path: &Path) -> Result<PathBuf, Fail> {
    use std::path::Component;
    let mut out = PathBuf::new();
    for part in absolute(path)?.components() {
        match part {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            other => out.push(other),
        }
    }
    Ok(out)
}

/// `devtab scratch dir [<folder> | --default]`.
fn scratch_dir(layout: &Layout, a: &ScratchDirArgs) -> Done {
    use devtab_companion_api::scratch::ScratchDirShown;
    let dir = match &a.folder {
        Some(folder) => Some(plain_absolute(folder)?.to_string_lossy().into_owned()),
        None => None,
    };
    let shown: ScratchDirShown = parse(admin(
        layout,
        &AdminRequest::ScratchDir {
            dir,
            reset: a.default,
        },
    )?)?;
    println!(
        "Scratches folder: {} ({}).",
        shown.display_path,
        shown.source.words()
    );
    if shown.changed {
        let deleted = match shown.moved_deleted {
            0 => String::new(),
            1 => " and 1 deleted one".into(),
            n => format!(" and {n} deleted ones"),
        };
        let what = if shown.moved == 1 {
            "scratch"
        } else {
            "scratches"
        };
        println!("Moved {} {what}{deleted} there.", shown.moved);
    } else if a.folder.is_some() || a.default {
        println!("Unchanged: it already was.");
    }
    if let Some(left_in) = &shown.left_in {
        println!("Left in {left_in}, as they were:");
        for l in &shown.left {
            let kind = if l.deleted { " (deleted)" } else { "" };
            println!("  {}{kind}: {}", l.id, l.reason);
        }
        println!("Move them by hand, or set the folder back: their files are untouched.");
    }
    for w in &shown.warnings {
        eprintln!("warning: {w}");
    }
    if shown.source == devtab_companion_api::scratch::ScratchDirSource::Setting && !a.default {
        println!("Back to the default: devtab scratch dir --default");
    }
    Ok(())
}

fn files(layout: &Layout, a: &FilesArgs) -> Done {
    use devtab_companion_api::admin::{FilesForgotten, FilesPolicyShown, OpenFileLine};
    use devtab_companion_api::methods::FileMode;
    match &a.command {
        FilesCommand::List => {
            let list: Vec<OpenFileLine> = parse(admin(layout, &AdminRequest::FilesList)?)?;
            if list.is_empty() {
                println!("No open files. Open one: devtab open <file>");
            }
            for f in list {
                let mut marks = f
                    .reason
                    .as_ref()
                    .map_or_default(|r| format!("  [read-only: {r}]"));
                if f.executes {
                    marks.push_str("  [executes]");
                }
                println!(
                    "{}  {:<4}  {:<9}  {:<10}  {}{marks}",
                    f.id,
                    f.mode,
                    f.via,
                    ago(f.opened_ms),
                    f.display_path
                );
            }
        }
        FilesCommand::Forget(f) => {
            let key = match &f.file {
                Some(k) if k.starts_with("f_") => Some(k.clone()),
                Some(k) => Some(absolute(Path::new(k))?.to_string_lossy().into_owned()),
                None => None,
            };
            let gone: FilesForgotten = parse(admin(
                layout,
                &AdminRequest::FilesForget {
                    file: key,
                    all: f.all,
                },
            )?)?;
            if gone.forgotten.is_empty() {
                println!("No open files.");
            }
            for path in &gone.forgotten {
                println!(
                    "Forgot {path}: the page can no longer open it, and the companion's copies of it are deleted."
                );
            }
        }
        FilesCommand::Policy(p) => {
            let executes = p.executes.map(|m| match m {
                ExecutesMode::Edit => FileMode::Edit,
                ExecutesMode::Read => FileMode::Read,
            });
            let shown: FilesPolicyShown =
                parse(admin(layout, &AdminRequest::FilesPolicy { executes })?)?;
            let words = if shown.executes == "read" {
                "read-only"
            } else {
                "writable, marked, with a journal line and a copy before each write"
            };
            let now = if shown.changed { "now " } else { "" };
            println!(
                "Open files that run by themselves (~/.zshrc, ~/.gitconfig, launch agents, …) are {now}{words} \
                 (executes = {}).",
                shown.executes
            );
            if shown.changed {
                let other = if shown.executes == "read" {
                    "edit"
                } else {
                    "read"
                };
                println!("To undo: devtab files policy --executes {other}");
            }
        }
    }
    Ok(())
}

fn secrets(layout: &Layout, a: &SecretsArgs) -> Done {
    use devtab_companion_api::admin::SecretsShown;
    let (request, change) = match &a.command {
        SecretsCommand::List => (AdminRequest::SecretsList, None),
        SecretsCommand::Add(p) => (
            AdminRequest::SecretsAdd {
                pattern: p.pattern.clone(),
                remove: p.remove,
            },
            Some(("add", p)),
        ),
        SecretsCommand::Except(p) => (
            AdminRequest::SecretsExcept {
                pattern: p.pattern.clone(),
                remove: p.remove,
            },
            Some(("except", p)),
        ),
    };
    let shown: SecretsShown = parse(admin(layout, &request)?)?;
    for line in secrets_lines(&shown, change.map(|(c, p)| (c, p.pattern.trim(), p.remove))) {
        println!("{line}");
    }
    Ok(())
}

/// A pattern as it is typed again in a terminal of this system; `<pattern>` when it cannot be written for its shells
/// (a `"` on Windows).
fn quoted(pattern: &str) -> String {
    devtab_companion_api::command::Form::HERE
        .word(pattern)
        .unwrap_or_else(|| "<pattern>".to_owned())
}

/// What `devtab secrets` prints: after a change, what it did and how to undo it; then the list in effect.
pub fn secrets_lines(
    s: &devtab_companion_api::admin::SecretsShown,
    change: Option<(&str, &str, bool)>,
) -> Vec<String> {
    use devtab_companion_api::admin::SecretFrom;
    let mut out = Vec::new();
    if let Some((command, pattern, remove)) = change {
        let q = quoted(pattern);
        let undo = if remove {
            format!("devtab secrets {command} {q}")
        } else {
            format!("devtab secrets {command} --remove {q}")
        };
        let what = match (command, remove) {
            ("add", false) => format!("Files named {pattern} are secrets now."),
            ("add", true) => format!("{pattern} is no longer one of your secret patterns."),
            (_, false) => format!(
                "Files named {pattern} are not secrets now, unless they are in a secret place."
            ),
            (_, true) => format!("{pattern} is no longer one of your exceptions."),
        };
        if s.changed {
            out.push(format!("{what} To undo: {undo}"));
        } else {
            out.push(format!(
                "Nothing changed: the list holds {pattern} already."
            ));
        }
        out.push(String::new());
    }
    let width = s
        .patterns
        .iter()
        .map(|p| p.pattern.chars().count())
        .max()
        .unwrap_or(0)
        .max(12);
    let row = |p: &devtab_companion_api::admin::SecretPattern| {
        let taken = if p.unsecrets.is_empty() {
            String::new()
        } else {
            format!(
                " (takes names from the built-in {}; see `devtab doctor`)",
                p.unsecrets.join(", ")
            )
        };
        format!(
            "  {:<width$}  {}{taken}",
            p.pattern,
            p.from.words(),
            width = width
        )
    };
    out.push(
        "Secret files, by name (compared without case; * stands for any run of characters):".into(),
    );
    out.extend(
        s.patterns
            .iter()
            .filter(|p| matches!(p.from, SecretFrom::BuiltIn | SecretFrom::Yours))
            .map(row),
    );
    out.push(
        "Not secrets, even where a pattern above matches (yours win over every pattern):".into(),
    );
    out.extend(
        s.patterns
            .iter()
            .filter(|p| {
                matches!(
                    p.from,
                    SecretFrom::BuiltInException | SecretFrom::YourException
                )
            })
            .map(row),
    );
    out.push(
        "The page reads a secret, flagged, and never writes it; the companion's copies leave it out; an open file \
         with such a name is read-only; a link to one is refused. Files in secret places (~/.ssh, ~/.aws, …) stay \
         secret whatever the exceptions say."
            .into(),
    );
    if change.is_none() {
        out.push(
            "Yours: devtab secrets add '<pattern>'; not a secret: devtab secrets except '<name>'; --remove takes \
             either back."
                .into(),
        );
    }
    out
}

fn server(layout: &Layout, a: &ServerArgs) -> Done {
    use devtab_companion_api::admin::{ServerGit, ServerGitShown};
    match &a.command {
        ServerCommand::Git(g) => {
            let git = g.way.map(|m| match m {
                ServerGitMode::DevtabGit => ServerGit::DevtabGit,
                ServerGitMode::Direct => ServerGit::Direct,
            });
            let shown: ServerGitShown = parse(admin(layout, &AdminRequest::ServerGit { git })?)?;
            for line in server_git_lines(&shown) {
                println!("{line}");
            }
        }
        ServerCommand::LineSeparator(l) => {
            use devtab_companion_api::admin::{LineSeparator, LineSeparatorShown};
            let line_separator = l.line_separator.map(|m| match m {
                LineSeparatorMode::Lf => LineSeparator::Lf,
                LineSeparatorMode::Crlf => LineSeparator::Crlf,
                LineSeparatorMode::System => LineSeparator::System,
            });
            let shown: LineSeparatorShown = parse(admin(
                layout,
                &AdminRequest::ServerLineSeparator { line_separator },
            )?)?;
            for line in line_separator_lines(&shown, cfg!(windows)) {
                println!("{line}");
            }
        }
    }
    Ok(())
}

/// What `devtab server line-separator` prints: the setting and what it means on this system (`windows`), what the
/// running companion gave its server, and when a change takes effect.
pub fn line_separator_lines(
    s: &devtab_companion_api::admin::LineSeparatorShown,
    windows: bool,
) -> Vec<String> {
    use devtab_companion_api::admin::LineSeparator;
    const RESTART: &str = "restart it with `devtab stop`, then `devtab start`";
    let ends = |l: LineSeparator| {
        let ends = if l.crlf_on(windows) { "CRLF" } else { "LF" };
        match l {
            LineSeparator::System => format!("{ends}, the system's"),
            _ => ends.to_owned(),
        }
    };
    let setting = s.setting;
    let value = setting.as_str();
    let mut out = Vec::new();
    if s.changed {
        out.push(format!(
            "From the companion's next start, new files get {} line ends ([server] line_separator = \"{value}\").",
            ends(setting)
        ));
        match s.running {
            Some(r) if r == setting => {
                out.push("The running companion does so already: nothing to restart.".into());
            }
            Some(r) => out.push(format!(
                "The companion is running and gives new files {}: {RESTART}.",
                ends(r)
            )),
            None => {}
        }
    } else {
        match s.running {
            Some(r) if r == setting => out.push(format!(
                "New files get {} line ends ([server] line_separator = \"{value}\").",
                ends(r)
            )),
            Some(r) => out.push(format!(
                "New files get {}; config.toml says \"{value}\" from the companion's next start: {RESTART}.",
                ends(r)
            )),
            None => out.push(format!("[server] line_separator = \"{value}\" in config.toml.")),
        }
    }
    out.push(
        "A file that exists keeps its own line ends. The project's .editorconfig, .gitattributes and \
         .openidea/settings.toml are stronger, in this order (`devtab help server line-separator`)."
            .into(),
    );
    if s.changed {
        out.push(format!(
            "To undo: devtab server line-separator --use {}",
            s.before.as_str()
        ));
    }
    out
}

/// What `devtab server git` prints: the setting, what the running companion does, and when a change takes effect.
pub fn server_git_lines(s: &devtab_companion_api::admin::ServerGitShown) -> Vec<String> {
    use devtab_companion_api::admin::ServerGit;
    const RESTART: &str = "restart it with `devtab stop`, then `devtab start`";
    let how = |g: ServerGit| match g {
        ServerGit::DevtabGit => {
            "through devtab-git, which closes every descriptor of the companion's process but the standard streams \
             before git runs"
        }
        ServerGit::Direct => {
            "directly: a descriptor the companion is opening at that very moment may reach git (a known limitation, \
             docs/security.md)"
        }
    };
    let short = |g: ServerGit| match g {
        ServerGit::DevtabGit => "through devtab-git",
        ServerGit::Direct => "directly",
    };
    let setting = s.setting;
    let value = setting.as_str();
    let mut out = Vec::new();
    if s.changed {
        out.push(format!(
            "From the companion's next start, the server runs git {} ([server] git = \"{value}\").",
            how(setting)
        ));
        match s.running {
            Some(r) if r == setting && s.problem.is_none() => {
                out.push("The running companion does so already: nothing to restart.".into());
            }
            Some(r) => out.push(format!(
                "The companion is running and started {}: {RESTART}.",
                short(r)
            )),
            None => {}
        }
        let other = match setting {
            ServerGit::DevtabGit => ServerGit::Direct,
            ServerGit::Direct => ServerGit::DevtabGit,
        };
        out.push(format!(
            "To undo: devtab server git --use {}",
            other.as_str()
        ));
    } else {
        match s.running {
            Some(r) if r == setting => out.push(format!(
                "The server inside the companion runs git {} ([server] git = \"{value}\").",
                how(r)
            )),
            Some(r) => out.push(format!(
                "The server inside the companion runs git {}; config.toml says \"{value}\" from its next start: \
                 {RESTART}.",
                short(r)
            )),
            None => out.push(format!("[server] git = \"{value}\" in config.toml.")),
        }
    }
    // After a change the restart above is the way out; the refusal's own advice would repeat it.
    if let (Some(problem), false) = (&s.problem, s.changed) {
        out.push(format!("Refused: {problem}."));
    }
    out
}

fn history(layout: &Layout, a: &HistoryArgs) -> Done {
    use devtab_companion_api::admin::{HistoryPatterns, Purged};
    match &a.command {
        HistoryCommand::Purge(p) => {
            let purged: Purged = parse(admin(
                layout,
                &AdminRequest::HistoryPurge {
                    project: history_key(&p.project)?,
                    yes: p.yes,
                    tty: elevate::has_terminal(),
                },
            )?)?;
            println!(
                "Deleted the local history of {} ({}): the companion's copies and {} server history folder(s){}.",
                purged.display_path,
                purged.id,
                purged.server_folders,
                if purged.server_index {
                    ", and the server's index of it"
                } else {
                    ""
                }
            );
            if purged.added {
                println!("The project is open again; its history starts anew from now.");
            } else {
                println!("The project was removed; its id is forgotten.");
            }
        }
        HistoryCommand::Exclude(p) | HistoryCommand::Include(p) => {
            let include = matches!(a.command, HistoryCommand::Include(_));
            let project = project_key(&p.project)?;
            let request = if include {
                AdminRequest::HistoryInclude {
                    project,
                    pattern: p.pattern.clone(),
                }
            } else {
                AdminRequest::HistoryExclude {
                    project,
                    pattern: p.pattern.clone(),
                }
            };
            let patterns: HistoryPatterns = parse(admin(layout, &request)?)?;
            if include {
                println!(
                    "Paths matching {} are copied again in {} ({}).",
                    p.pattern, patterns.display_path, patterns.id
                );
            } else {
                println!(
                    "Paths matching {} are left out of the automatic copies of {} ({}). To undo: devtab history \
                     include --project {} '{}'",
                    p.pattern, patterns.display_path, patterns.id, patterns.id, p.pattern
                );
            }
            if patterns.exclude.is_empty() {
                println!("Excluded besides the defaults: nothing.");
            } else {
                println!(
                    "Excluded besides the defaults: {}",
                    patterns.exclude.join(", ")
                );
            }
        }
        HistoryCommand::Keep(k) => history_keep(layout, k)?,
        HistoryCommand::Status(st) => history_status(layout, st.project.as_deref())?,
        HistoryCommand::Watch(w) => history_watch(layout, w)?,
        HistoryCommand::Label(_)
        | HistoryCommand::Labels(_)
        | HistoryCommand::Relabel(_)
        | HistoryCommand::Unlabel(_) => history_labels(layout, &a.command)?,
        HistoryCommand::Report(r) => history_report(layout, r)?,
    }
    Ok(())
}

/// `devtab history watch [own|server]`.
fn history_watch(layout: &Layout, w: &crate::cli::HistoryWatchArgs) -> Done {
    use crate::cli::HistoryWatchMode;
    use devtab_companion_api::admin::{HistoryWatch, HistoryWatchShown};
    let set = w.mode.map(|m| match m {
        HistoryWatchMode::Own => HistoryWatch::Own,
        HistoryWatchMode::Server => HistoryWatch::Server,
    });
    let shown: HistoryWatchShown = parse(admin(layout, &AdminRequest::HistoryWatch { set })?)?;
    for line in history_watch_lines(&shown) {
        println!("{line}");
    }
    Ok(())
}

/// What `devtab history watch` prints: who records the changes made outside the page, each added project's watching,
/// and how to go the other way.
fn history_watch_lines(s: &devtab_companion_api::admin::HistoryWatchShown) -> Vec<String> {
    use devtab_companion_api::admin::HistoryWatch;
    let default = if s.setting == s.default {
        " (the default)"
    } else {
        ""
    };
    let mut out = Vec::new();
    match (s.setting, s.changed) {
        (HistoryWatch::Server, true) => {
            out.push(
                "The server's own history records changes made outside the page again, as before this version. The \
                 companion's own watching is stopped. Changes both recorded meanwhile show twice in the history; \
                 nothing is lost."
                    .to_owned(),
            );
            out.push("To go back: devtab history watch own".to_owned());
            return out;
        }
        (HistoryWatch::Own, true) => out.push(
            "Changes made outside the page are recorded by the companion's own watching from now on; the server's \
             own history keeps the versions from before."
                .to_owned(),
        ),
        (HistoryWatch::Own, false) => out.push(format!(
            "Changes made outside the page are recorded by the companion's own watching{default}."
        )),
        (HistoryWatch::Server, false) => out.push(format!(
            "Changes made outside the page are recorded by the server's own history, as before{default}."
        )),
    }
    if s.projects.is_empty() {
        out.push("  No projects. Add one: cd <project> && devtab add".to_owned());
    }
    let width = s
        .projects
        .iter()
        .map(|p| p.display_path.chars().count())
        .max()
        .unwrap_or(0);
    for p in &s.projects {
        let pad = width - p.display_path.chars().count();
        out.push(format!(
            "  {}  {}{}  {}",
            p.id,
            p.display_path,
            " ".repeat(pad),
            watching_words(&p.watching)
        ));
    }
    out.push(match (s.setting, s.changed) {
        (HistoryWatch::Own, true) => "To go back: devtab history watch server".to_owned(),
        (HistoryWatch::Own, false) => {
            "`devtab history watch server` goes back to the server's own history; that way is kept for one release."
                .to_owned()
        }
        (HistoryWatch::Server, _) => {
            "`devtab history watch own` turns the companion's own watching on.".to_owned()
        }
    });
    out
}

/// How a project is watched, in the words of `devtab history watch`.
fn watching_words(w: &devtab_companion_api::admin::ProjectWatching) -> String {
    use devtab_companion_api::admin::{NotWatchedReason, ProjectWatching};
    let since = |ms: u64| {
        devtab_log::record::at_ms(ms, devtab_log::config::Time::Utc)
            .and_then(|t| t.get(..16).map(|t| t.replacen('T', " ", 1)))
            .unwrap_or_else(|| "?".to_owned())
    };
    let full = |full: bool| {
        if full {
            "; more than 200,000 files: changes are recorded, a check of the whole project looks only at the files it \
             knows"
        } else {
            ""
        }
    };
    match w {
        ProjectWatching::Server => "the server's own history".to_owned(),
        ProjectWatching::Starting => "not watched yet: its watching is starting".to_owned(),
        ProjectWatching::Events {
            since_ms,
            files,
            full: f,
        } => format!(
            "watched since {} (UTC), {} files known{}",
            since(*since_ms),
            thousands(*files),
            full(*f)
        ),
        ProjectWatching::Polling {
            since_ms,
            full: f,
            reason,
            ..
        } => format!(
            "watched since {} (UTC), checked every 2 seconds: {reason}{}",
            since(*since_ms),
            full(*f)
        ),
        ProjectWatching::NotWatched {
            reason: NotWatchedReason::FolderGone,
        } => "not watched: the folder is not there".to_owned(),
        ProjectWatching::NotWatched {
            reason: NotWatchedReason::NetworkVolume,
        } => "not watched: the folder is on a network volume".to_owned(),
    }
}

/// `devtab history report`: the counts of how complete the local history is, as text, or as one JSON object without
/// the projects' folders; `--reset` starts counting again.
fn history_report(layout: &Layout, r: &crate::cli::HistoryReportArgs) -> Done {
    use devtab_companion_api::admin::HistoryReportShown;
    if r.reset && (r.project.is_some() || r.json) {
        return Err(fail(EXIT_USAGE, "--reset takes no --project or --json"));
    }
    let key = r.project.as_deref().map(history_key).transpose()?;
    let mut shown: HistoryReportShown = parse(admin(
        layout,
        &AdminRequest::HistoryReport {
            project: key,
            reset: r.reset,
        },
    )?)?;
    if r.reset {
        let at = devtab_log::record::at_ms(shown.began_ms, devtab_log::config::Time::Utc)
            .and_then(|t| t.get(..16).map(|t| t.replace('T', " ")))
            .unwrap_or_default();
        println!(
            "Counting starts again from now ({at} UTC). Nothing else changed: the history itself is untouched."
        );
        return Ok(());
    }
    if r.json {
        for p in &mut shown.projects {
            p.display_path = None;
        }
        let line = serde_json::to_string(&shown).map_err(|e| fail(EXIT_FAILED, e.to_string()))?;
        println!("{line}");
        return Ok(());
    }
    for line in history_report_lines(&shown, r.project.is_some()) {
        println!("{line}");
    }
    Ok(())
}

/// A count with a comma between thousands: `4,210`.
fn thousands(n: u64) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

/// A length of time as the report says it: `3 d 2 h`, `14 h 2 m`, `5 m`, `40 s`.
fn span(ms: u64) -> String {
    let s = ms / 1000;
    let (d, h, m) = (s / 86_400, s % 86_400 / 3600, s % 3600 / 60);
    if d > 0 {
        format!("{d} d {h} h")
    } else if h > 0 {
        format!("{h} h {m} m")
    } else if m > 0 {
        format!("{m} m")
    } else {
        format!("{s} s")
    }
}

/// Lines of columns: the first left-aligned, the others right-aligned, two spaces apart.
fn columns(rows: &[Vec<String>]) -> Vec<String> {
    let n = rows.iter().map(Vec::len).max().unwrap_or(0);
    let widths: Vec<usize> = (0..n)
        .map(|i| {
            rows.iter()
                .filter_map(|r| r.get(i))
                .map(|c| c.chars().count())
                .max()
                .unwrap_or(0)
        })
        .collect();
    rows.iter()
        .map(|r| {
            r.iter()
                .enumerate()
                .map(|(i, c)| {
                    if i == 0 {
                        format!("{c:<w$}", w = widths[0])
                    } else {
                        format!("{c:>w$}", w = widths[i])
                    }
                })
                .collect::<Vec<_>>()
                .join("  ")
                .trim_end()
                .to_owned()
        })
        .collect()
}

/// What `devtab history report` prints: every project, or one (`one`).
fn history_report_lines(
    shown: &devtab_companion_api::admin::HistoryReportShown,
    one: bool,
) -> Vec<String> {
    let began = devtab_log::record::at_ms(shown.began_ms, devtab_log::config::Time::Utc)
        .and_then(|t| t.get(..10).map(str::to_owned))
        .unwrap_or_default();
    let mut out = Vec::new();
    let whose = match (one, shown.projects.first()) {
        (true, Some(p)) => format!(
            " of {} ({})",
            p.display_path.as_deref().unwrap_or_default(),
            p.id
        ),
        _ => String::new(),
    };
    out.push(format!(
        "History report{whose}, {} – {} (UTC). Counting began {began}; the last 90 days are kept.",
        shown.since, shown.until
    ));
    out.push(String::new());
    out.push(format!(
        "Sessions with a hole: {} of {} (while the companion was running: {})",
        shown.hole_sessions, shown.sessions, shown.running_hole_sessions
    ));
    out.push(
        "  A working session is a project's day (UTC) with a change to its files or a version kept.".to_owned(),
    );
    out.push(
        "  A hole: a gap with changed files, file events the system lost, or a change kept without its version for \
         lack of room."
            .to_owned(),
    );
    out.push(String::new());
    out.extend(report_gap_lines(&shown.gaps));
    let c = &shown.changes;
    out.push(format!(
        "Changes recorded: {}; without a version for lack of room: {}; failed to write: {}.",
        thousands(c.recorded),
        thousands(c.no_room),
        thousands(c.failed)
    ));
    // The batches of the server's file events matter only while its history records (`devtab history watch server`).
    if shown.watch == devtab_companion_api::admin::HistoryWatch::Server {
        let b = &shown.batches;
        out.push(format!(
            "Batches of file events: {}. Above 400 files: {}; above 500: {} — {} files without a server version, {} \
             without any.",
            thousands(b.count),
            thousands(b.over400),
            thousands(b.over500),
            thousands(b.server_left_out),
            thousands(b.without_point)
        ));
        out.push(if b.dropped_paths > 0 {
            format!(
                "Batches not looked at (the history's queue was full): {}, {} files in them.",
                thousands(b.dropped),
                thousands(b.dropped_paths)
            )
        } else {
            format!(
                "Batches not looked at (the history's queue was full): {}.",
                thousands(b.dropped)
            )
        });
    }
    if !one {
        out.push(format!(
            "Starts of the companion: {}.",
            thousands(shown.starts)
        ));
    }
    out.push(
        "Not measurable: versions overwritten while nothing watched; writes to one file closer than 2 seconds."
            .to_owned(),
    );
    if !one {
        out.push(String::new());
        out.push("By project".to_owned());
        out.extend(report_project_lines(&shown.projects));
    }
    out
}

/// The report's table of gaps by their cause.
fn report_gap_lines(g: &devtab_companion_api::admin::HistoryReportGaps) -> Vec<String> {
    let mut rows = vec![vec![
        "Gaps (the history may miss changes)".to_owned(),
        "count".to_owned(),
        "with changes".to_owned(),
        "total".to_owned(),
        "longest".to_owned(),
        "kept".to_owned(),
        "not kept".to_owned(),
    ]];
    for (words, c) in [
        ("stopped (devtab stop, the menu bar's Quit)", &g.stopped),
        (
            "ended without devtab stop (the system's shutdown or log out, a crash, a kill)",
            &g.not_stopped,
        ),
        ("the server failed", &g.server_failed),
        ("the project could not be opened", &g.not_open),
        ("before counting began", &g.unknown),
        ("added again after removal (not a hole)", &g.readded),
        (
            "file events were lost (the companion checked the whole project)",
            &g.lost_events,
        ),
    ] {
        let time = |ms: u64| {
            if c.count == 0 {
                "—".to_owned()
            } else {
                span(ms)
            }
        };
        rows.push(vec![
            format!("  {words}"),
            thousands(c.count),
            thousands(c.with_changes),
            time(c.ms),
            time(c.longest_ms),
            thousands(c.paths),
            thousands(c.not_kept),
        ]);
    }
    columns(&rows)
}

/// The report's table of projects, after `By project`: every column left-aligned.
fn report_project_lines(
    projects: &[devtab_companion_api::admin::HistoryReportProject],
) -> Vec<String> {
    if projects.is_empty() {
        return vec!["  0 projects".to_owned()];
    }
    let rows: Vec<[String; 4]> = projects
        .iter()
        .map(|p| {
            let sessions = if p.sessions == 0 {
                "0 sessions".to_owned()
            } else {
                format!(
                    "{} sessions, {} with a hole",
                    thousands(p.sessions),
                    thousands(p.hole_sessions)
                )
            };
            [
                format!("  {}", p.id),
                p.display_path.clone().unwrap_or_default(),
                sessions,
                if p.removed {
                    "removed".to_owned()
                } else {
                    String::new()
                },
            ]
        })
        .collect();
    let widths: Vec<usize> = (0..4)
        .map(|i| rows.iter().map(|r| r[i].chars().count()).max().unwrap_or(0))
        .collect();
    rows.iter()
        .map(|r| {
            r.iter()
                .enumerate()
                .map(|(i, c)| format!("{c:<w$}", w = widths[i]))
                .collect::<Vec<_>>()
                .join("  ")
                .trim_end()
                .to_owned()
        })
        .collect()
}

/// When a label was put, in local time.
fn label_time(ms: u64) -> String {
    devtab_log::record::at_ms(ms, devtab_log::config::Time::Local).unwrap_or_else(|| ms.to_string())
}

/// What `devtab history labels` says of a mark's kind: `label` for a person's, the git operation for the companion's.
fn label_kind(mark: &devtab_companion_api::methods::Mark) -> String {
    match mark.operation {
        Some(op) => serde_json::to_value(op)
            .ok()
            .and_then(|v| v.as_str().map(str::to_owned))
            .unwrap_or_default(),
        None => "label".to_owned(),
    }
}

/// What `devtab history labels` prints.
fn print_labels(shown: &devtab_companion_api::admin::HistoryMarks) {
    if shown.marks.is_empty() {
        println!(
            "No labels in the history of {} ({}).",
            shown.display_path, shown.id
        );
        return;
    }
    println!(
        "Labels of {} ({}), newest first:",
        shown.display_path, shown.id
    );
    for m in &shown.marks {
        println!(
            "{}  {}  {:<7} {}",
            label_time(m.time_ms),
            m.id,
            label_kind(m),
            m.name
        );
    }
}

/// `devtab history label | labels | relabel | unlabel`: a person's labels in a project's history, kept by the
/// companion. `--json` prints its answer as it is, on one line.
fn history_labels(layout: &Layout, command: &HistoryCommand) -> Done {
    use devtab_companion_api::admin::HistoryMarked;
    let (request, json) = match command {
        HistoryCommand::Label(l) => (
            AdminRequest::HistoryLabel {
                project: project_key(&l.project)?,
                name: l.name.clone(),
            },
            l.json,
        ),
        HistoryCommand::Labels(l) => (
            AdminRequest::HistoryLabels {
                project: project_key(&l.project)?,
            },
            l.json,
        ),
        HistoryCommand::Relabel(r) => (
            AdminRequest::HistoryRelabel {
                project: project_key(&r.project)?,
                mark: r.mark.clone(),
                name: r.name.clone(),
            },
            r.json,
        ),
        HistoryCommand::Unlabel(u) => (
            AdminRequest::HistoryUnlabel {
                project: project_key(&u.project)?,
                mark: u.mark.clone(),
            },
            u.json,
        ),
        _ => return Ok(()),
    };
    let answer = admin(layout, &request)?;
    if json {
        println!("{answer}");
        return Ok(());
    }
    if let HistoryCommand::Labels(_) = command {
        print_labels(&parse(answer)?);
        return Ok(());
    }
    let m: HistoryMarked = parse(answer)?;
    let mark = &m.mark;
    match command {
        HistoryCommand::Label(_) => {
            println!(
                "Put the label \"{}\" in the history of {} ({}) at {} ({}).",
                mark.name,
                m.display_path,
                m.id,
                label_time(mark.time_ms),
                mark.id
            );
            println!(
                "To undo: devtab history unlabel --project {} {}",
                m.id, mark.id
            );
        }
        HistoryCommand::Relabel(_) => {
            println!(
                "Renamed the label {} of {} ({}) to \"{}\".",
                mark.id, m.display_path, m.id, mark.name
            );
            if let Some(before) = &m.previous_name {
                println!(
                    "To undo: devtab history relabel --project {} {} {}",
                    m.id,
                    mark.id,
                    devtab_companion_api::command::Form::HERE
                        .word(before)
                        .unwrap_or_else(|| "<name>".to_owned())
                );
            }
        }
        _ => {
            println!(
                "Deleted the label \"{}\" ({}) of {} ({}).",
                mark.name, mark.id, m.display_path, m.id
            );
            println!(
                "To undo: put it again with devtab history label — it gets the time of now, not its old time."
            );
        }
    }
    Ok(())
}

/// Where a value of the history comes from, as `keep` says it.
fn keep_from(from: HistoryKeepFrom) -> &'static str {
    match from {
        HistoryKeepFrom::Default => "default",
        HistoryKeepFrom::AllProjects => "all projects",
        HistoryKeepFrom::Project => "this project",
    }
}

/// The same, short, for the table of `status`.
fn keep_from_short(from: HistoryKeepFrom) -> &'static str {
    match from {
        HistoryKeepFrom::Default => "default",
        HistoryKeepFrom::AllProjects => "all",
        HistoryKeepFrom::Project => "own",
    }
}

/// A size per store: `512 MiB`, `1 GiB`.
fn per_store(mib: u32) -> String {
    devtab_log::size::exact(u64::from(mib) * 1024 * 1024)
}

fn history_keep(layout: &Layout, k: &crate::cli::HistoryKeepArgs) -> Done {
    use devtab_companion_api::admin::HistoryKept;
    if k.project.is_some() && k.all {
        return Err(fail(EXIT_USAGE, "--project and --all cannot go together"));
    }
    if k.reset && (k.days.is_some() || k.size.is_some()) {
        return Err(fail(EXIT_USAGE, "--reset takes no --days or --size"));
    }
    if !k.reset && k.days.is_none() && k.size.is_none() {
        return Err(fail(
            EXIT_USAGE,
            "say --days, --size or --reset; `devtab history status` shows the values",
        ));
    }
    if let Some(n) = k.days.filter(|n| !(1..=365).contains(n)) {
        return Err(fail(
            EXIT_FAILED,
            format!("--days {n}: a whole number of working days from 1 to 365"),
        ));
    }
    let max_mib = match &k.size {
        Some(text) => {
            const MIB: u64 = 1024 * 1024;
            let refused = || {
                fail(
                    EXIT_FAILED,
                    format!(
                        "--size {text}: a whole number of MiB from 64 MiB to 2 GiB (512 MiB, 1 GiB)"
                    ),
                )
            };
            let bytes = devtab_log::size::parse(text).map_err(|_| refused())?;
            if !bytes.is_multiple_of(MIB) || !(64..=2048).contains(&(bytes / MIB)) {
                return Err(refused());
            }
            Some(u32::try_from(bytes / MIB).map_err(|_| refused())?)
        }
        None => None,
    };
    let project = if k.all {
        None
    } else {
        Some(history_key(k.project.as_deref().unwrap_or("."))?)
    };
    let kept: HistoryKept = parse(admin(
        layout,
        &AdminRequest::HistoryKeep {
            project,
            all: k.all,
            days: k.days,
            max_mib,
            reset: k.reset,
            yes: k.yes,
            tty: elevate::has_terminal(),
        },
    )?)?;
    for line in history_kept_lines(&kept) {
        println!("{line}");
    }
    Ok(())
}

/// What `devtab history keep` prints.
fn history_kept_lines(kept: &devtab_companion_api::admin::HistoryKept) -> Vec<String> {
    let v = &kept.keep;
    let subject = match (&kept.id, &kept.display_path) {
        (Some(id), Some(path)) => format!("{path} ({id})"),
        _ => "every project without a term of its own".to_owned(),
    };
    let mut out = Vec::new();
    if kept.no_own {
        out.push(format!(
            "{} has no term or size of its own; it follows all projects.",
            kept.display_path.as_deref().unwrap_or("The project")
        ));
        return out;
    }
    if !kept.changed {
        out.push(format!(
            "Nothing changed: {subject} already keeps {} working days and {} per store.",
            v.days,
            per_store(v.max_mib)
        ));
        return out;
    }
    out.push(match &kept.id {
        Some(_) => format!(
            "Local history of {subject}: {} working days ({}), {} per store ({}).",
            v.days,
            keep_from(v.days_from),
            per_store(v.max_mib),
            keep_from(v.max_mib_from)
        ),
        None => format!(
            "Every project without a term of its own keeps {} working days ({}), {} per store ({}).",
            v.days,
            keep_from(v.days_from),
            per_store(v.max_mib),
            keep_from(v.max_mib_from)
        ),
    });
    if kept.shorter {
        out.push(format!(
            "Removed {} versions ({}) of the companion's copies; reopened {} project(s) in the server, which prunes its \
             history as it opens them.",
            kept.removed_points,
            devtab_log::size::human(kept.removed_bytes),
            kept.reopened
        ));
        if !kept.server_running {
            out.push(
                "The server is not running: it takes the term when it opens the project."
                    .to_owned(),
            );
        }
    } else {
        out.push(
            "A longer term removes nothing; versions removed before do not come back.".to_owned(),
        );
    }
    for n in &kept.not_reopened {
        out.push(format!(
            "Not reopened: {} ({}): {}. The server keeps its previous term for it until it opens the project again.",
            n.display_path, n.id, n.why
        ));
    }
    for n in &kept.layer_notes {
        let whose = if kept.id.is_some() {
            String::new()
        } else {
            format!("{} ({}): ", n.display_path, n.id)
        };
        out.push(format!(
            "Note: {whose}its .openidea/settings.toml sets {} = {}, so the companion will not open the project again \
             until that key is removed or set to {}.",
            n.key, n.value, n.ours
        ));
    }
    out.push(match &kept.id {
        Some(id) => format!("To undo: devtab history keep --project {id} --reset"),
        None => "To undo the setting (not the removed versions): devtab history keep --all --reset"
            .to_owned(),
    });
    out
}

fn history_status(layout: &Layout, project: Option<&str>) -> Done {
    use devtab_companion_api::admin::HistoryStatusShown;
    let key = project.map(history_key).transpose()?;
    let shown: HistoryStatusShown = parse(admin(
        layout,
        &AdminRequest::HistoryStatus { project: key },
    )?)?;
    for line in history_status_lines(&shown, project.is_some()) {
        println!("{line}");
    }
    Ok(())
}

/// What `devtab history status` prints: every project, or one (`one`) in more detail.
fn history_status_lines(
    shown: &devtab_companion_api::admin::HistoryStatusShown,
    one: bool,
) -> Vec<String> {
    use devtab_log::size::human;
    let mib = |bytes: u64| bytes / (1024 * 1024);
    let mut out = Vec::new();
    if let (true, Some(p)) = (one, shown.projects.first()) {
        return history_project_lines(p);
    }
    out.push(format!(
        "Local history: {} working days and {} per project in each store unless a project has its own.",
        shown.default_days,
        per_store(shown.default_max_mib)
    ));
    out.push(format!(
        "  all projects  {} working days ({}), {} ({})",
        shown.all.days,
        keep_from(shown.all.days_from),
        per_store(shown.all.max_mib),
        keep_from(shown.all.max_mib_from)
    ));
    out.push(format!(
        "  copies        {} of {} MiB in snapshots/ — the hard budget for all projects, not a setting",
        human(shown.used_bytes),
        mib(shown.budget_bytes)
    ));
    out.push(format!(
        "  free space    {}; writes and new copies stop below {} MiB — not a setting",
        shown
            .free_bytes
            .map_or_else(|| "cannot be read".to_owned(), human),
        mib(shown.floor_bytes)
    ));
    out.push(format!(
        "  watching      {}",
        watching_summary(shown.watch, shown.watching)
    ));
    out.push(String::new());
    if shown.projects.is_empty() {
        out.push("  No projects. Add one: cd <project> && devtab add".to_owned());
    } else {
        out.extend(history_table(&shown.projects));
    }
    out.push(String::new());
    out.push(
        "A working day is a day (UTC) on which something was kept; days without changes do not count. A version kept \
         before a write from the page lives at least 24 hours. `devtab history keep` changes the term and the size."
            .to_owned(),
    );
    out
}

/// `devtab history status <project>`.
fn history_project_lines(p: &devtab_companion_api::admin::HistoryStatusLine) -> Vec<String> {
    use devtab_log::size::human;
    let mut out = Vec::new();
    out.push(format!("Local history of {} ({})", p.display_path, p.id));
    out.push(format!(
        "  term          {} working days ({})",
        p.keep.days,
        keep_from(p.keep.days_from)
    ));
    out.push(format!(
        "  size          {} per store ({})",
        per_store(p.keep.max_mib),
        keep_from(p.keep.max_mib_from)
    ));
    if let Some(d) = &p.detail {
        let oldest = d
            .oldest_ms
            .and_then(|ms| devtab_log::record::at_ms(ms, devtab_log::config::Time::Utc))
            .and_then(|t| t.get(..10).map(str::to_owned));
        out.push(match (d.versions, oldest) {
            (0, _) => format!(
                "  copies        no versions kept yet ({} in {})",
                human(p.copies_bytes),
                d.copies_folder
            ),
            (n, Some(date)) => format!(
                "  copies        {n} versions, {} in {}, the oldest from {date} (UTC)",
                human(p.copies_bytes),
                d.copies_folder
            ),
            (n, None) => format!(
                "  copies        {n} versions, {} in {}",
                human(p.copies_bytes),
                d.copies_folder
            ),
        });
        if let Some(w) = &p.watching {
            out.push(format!("  watching      {}", project_watching_words(w)));
            if matches!(
                w,
                devtab_companion_api::admin::ProjectWatching::Events { .. }
                    | devtab_companion_api::admin::ProjectWatching::Polling { .. }
            ) {
                out.push(format!(
                    "  last check    {}",
                    last_check_words(d.last_check.as_ref())
                ));
            }
            if let Some(t) = &d.today {
                out.push(format!("  today         {}", today_words(t)));
            }
        }
        let cut = d.server_until_ms.map(|ms| {
            format!(
                "its own history is shown for versions older than {} (UTC)",
                utc_minute(ms)
            )
        });
        out.push(match (d.server_folders.is_empty(), cut) {
            (true, _) => "  server        nothing kept yet".to_owned(),
            (false, None) => format!(
                "  server        {} in {}",
                human(p.server_bytes),
                d.server_folders.join(", ")
            ),
            (false, Some(cut)) => format!(
                "  server        {cut}; {} in {}",
                human(p.server_bytes),
                d.server_folders.join(", ")
            ),
        });
        if p.removed {
            out.push("  removed       the project was removed; its id is remembered".to_owned());
        }
        for n in &d.layer_notes {
            out.push(format!(
                "Note: its .openidea/settings.toml sets {} = {}, so the companion will not open the project again \
                 until that key is removed or set to {}.",
                n.key, n.value, n.ours
            ));
        }
    }
    out
}

/// "1 project", "2 projects".
fn projects_word(n: u64) -> String {
    if n == 1 {
        "1 project".to_owned()
    } else {
        format!("{n} projects")
    }
}

/// The line `watching` of `devtab history status`: who records the changes made outside the page, and how the added
/// projects are watched.
fn watching_summary(
    setting: devtab_companion_api::admin::HistoryWatch,
    c: devtab_companion_api::admin::HistoryWatchingCounts,
) -> String {
    use devtab_companion_api::admin::HistoryWatch;
    match setting {
        HistoryWatch::Server => {
            "the server's own history, as before (`devtab history watch own` turns the companion's on)".to_owned()
        }
        HistoryWatch::Own => format!(
            "the companion's own: {} by the system's file events, {} checked every 2 seconds, {} not watched",
            projects_word(c.events),
            c.polling,
            c.not_watched
        ),
    }
}

/// A time as `devtab history` says it: `2026-12-13 09:02`, UTC.
fn utc_minute(ms: u64) -> String {
    devtab_log::record::at_ms(ms, devtab_log::config::Time::Utc)
        .and_then(|t| t.get(..16).map(|t| t.replacen('T', " ", 1)))
        .unwrap_or_else(|| "?".to_owned())
}

/// The line `watching` of `devtab history status <project>`.
fn project_watching_words(w: &devtab_companion_api::admin::ProjectWatching) -> String {
    use devtab_companion_api::admin::ProjectWatching;
    let full = |full: bool| {
        if full {
            "; more than 200,000 files: changes are recorded, a check of the whole project looks only at the files it \
             knows"
        } else {
            ""
        }
    };
    match w {
        ProjectWatching::Server => "the server's own history (devtab history watch)".to_owned(),
        ProjectWatching::Events {
            since_ms,
            files,
            full: f,
        } => format!(
            "the companion's own since {} (UTC), by the system's file events; {} files known{}",
            utc_minute(*since_ms),
            thousands(*files),
            full(*f)
        ),
        ProjectWatching::Polling {
            since_ms,
            files,
            full: f,
            reason,
        } => format!(
            "the companion's own since {} (UTC), checked every 2 seconds: {reason}; {} files known{}",
            utc_minute(*since_ms),
            thousands(*files),
            full(*f)
        ),
        ProjectWatching::Starting | ProjectWatching::NotWatched { .. } => watching_words(w),
    }
}

/// The line `last check` of `devtab history status <project>`.
fn last_check_words(c: Option<&devtab_companion_api::admin::HistoryLastCheck>) -> String {
    let Some(c) = c else {
        return "none yet in this run of the companion".to_owned();
    };
    let at = utc_minute(c.at_ms);
    match (c.found, c.at_start) {
        (None, _) => {
            format!("of the whole project {at} (UTC), the first: it only took in the files")
        }
        (Some(0), _) => format!("of the whole project {at} (UTC): nothing missed"),
        (Some(n), false) => format!(
            "of the whole project {at} (UTC): {} the system did not report",
            changes_word(n)
        ),
        (Some(n), true) => format!(
            "of the whole project {at} (UTC): {} made while the companion was not running",
            changes_word(n)
        ),
    }
}

/// "1 change", "3 changes".
fn changes_word(n: u64) -> String {
    if n == 1 {
        "1 change".to_owned()
    } else {
        format!("{} changes", thousands(n))
    }
}

/// The line `today` of `devtab history status <project>`.
fn today_words(t: &devtab_companion_api::admin::HistoryWatchToday) -> String {
    let mut words = format!(
        "{} kept, {} unchanged, {} left out, {} without a version ({} binary or above 5 MiB, {} no room)",
        changes_word(t.kept),
        thousands(t.unchanged),
        thousands(t.left_out),
        thousands(t.no_text + t.no_room),
        thousands(t.no_text),
        thousands(t.no_room)
    );
    if t.failed > 0 {
        let _ = write!(words, ", {} failed", thousands(t.failed));
    }
    words
}

/// The column `WATCHING` of the table of `devtab history status`.
fn watching_column(w: Option<&devtab_companion_api::admin::ProjectWatching>) -> &'static str {
    use devtab_companion_api::admin::ProjectWatching;
    match w {
        None => "",
        Some(ProjectWatching::Server) => "server",
        Some(ProjectWatching::Events { .. }) => "events",
        Some(ProjectWatching::Polling { .. }) => "every 2 s",
        Some(ProjectWatching::Starting) => "starting",
        Some(ProjectWatching::NotWatched { .. }) => "not watched",
    }
}

/// The table of projects of `devtab history status`.
fn history_table(projects: &[devtab_companion_api::admin::HistoryStatusLine]) -> Vec<String> {
    use devtab_log::size::human;
    let mut out = Vec::new();
    let rows: Vec<[String; 7]> = projects
        .iter()
        .map(|p| {
            [
                format!("{}  {}", p.id, p.display_path),
                format!(
                    "{} working days ({})",
                    p.keep.days,
                    keep_from_short(p.keep.days_from)
                ),
                format!(
                    "{} ({})",
                    per_store(p.keep.max_mib),
                    keep_from_short(p.keep.max_mib_from)
                ),
                human(p.copies_bytes),
                human(p.server_bytes),
                watching_column(p.watching.as_ref()).to_owned(),
                if p.removed {
                    "removed".to_owned()
                } else {
                    String::new()
                },
            ]
        })
        .collect();
    let header = [
        "PROJECT".to_owned(),
        "TERM".to_owned(),
        "SIZE PER STORE".to_owned(),
        "COPIES".to_owned(),
        "SERVER".to_owned(),
        "WATCHING".to_owned(),
        String::new(),
    ];
    let width = |i: usize| {
        rows.iter()
            .chain(std::iter::once(&header))
            .map(|r| r[i].chars().count())
            .max()
            .unwrap_or(0)
    };
    let widths: Vec<usize> = (0..6).map(width).collect();
    for r in std::iter::once(&header).chain(&rows) {
        let line = format!(
            "  {:<w0$}  {:<w1$}  {:<w2$}  {:>w3$}  {:>w4$}  {:<w5$}  {}",
            r[0],
            r[1],
            r[2],
            r[3],
            r[4],
            r[5],
            r[6],
            w0 = widths[0],
            w1 = widths[1],
            w2 = widths[2],
            w3 = widths[3],
            w4 = widths[4],
            w5 = widths[5],
        );
        out.push(line.trim_end().to_owned());
    }
    out
}

fn resume_requests(layout: &Layout) -> Done {
    admin(layout, &AdminRequest::ResumeRequests)?;
    println!("The companion accepts the page's requests for confirmation again.");
    Ok(())
}

/// "by the page, 5 min ago".
fn paused_by(p: &PausedLine) -> String {
    let by = if p.by == "browser" {
        "by the page"
    } else {
        "by `devtab pause`"
    };
    if p.since_ms == 0 {
        by.to_owned()
    } else {
        format!("{by}, {}", ago(p.since_ms))
    }
}

fn pause(layout: &Layout) -> Done {
    let shown: PauseShown = parse(admin(layout, &AdminRequest::Pause)?)?;
    match (&shown.pause, shown.changed) {
        (Some(p), false) => println!("Writing was already paused ({}).", paused_by(p)),
        _ => {
            println!(
                "Writing is paused everywhere: the page still reads, but saves, new files and folders, renames, \
                 deletions, restores, commits, rollbacks, undone commits and writes to open files are refused."
            );
        }
    }
    if let Some(w) = &shown.warning {
        println!("Warning: {w}");
    }
    println!("To undo: devtab resume");
    Ok(())
}

fn resume(layout: &Layout) -> Done {
    let shown: PauseShown = parse(admin(layout, &AdminRequest::Resume)?)?;
    match &shown.pause {
        Some(p) if shown.changed => {
            println!("Writing is on again (it was paused {}).", paused_by(p));
        }
        _ => println!("Writing was not paused."),
    }
    println!("To undo: devtab pause");
    Ok(())
}

/// A time of day as the person reads it here, "14:05"; with the date when it is not today.
pub(crate) fn clock_time(ms: u64) -> String {
    use devtab_log::config::Time;
    let Some(at) = devtab_log::record::at_ms(ms, Time::Local) else {
        return "an unknown time".to_owned();
    };
    let today = devtab_log::record::now(Time::Local);
    match (at.get(..10), at.get(11..16)) {
        (Some(date), Some(time)) if today.starts_with(date) => time.to_owned(),
        (Some(date), Some(time)) => format!("{date} {time}"),
        _ => at,
    }
}

/// A time to come as the person reads it here: "18:20" today, "tomorrow 18:20", else with the date.
fn coming_time(ms: u64) -> String {
    use devtab_log::config::Time;
    let Some(at) = devtab_log::record::at_ms(ms, Time::Local) else {
        return "an unknown time".to_owned();
    };
    let today = devtab_log::record::now(Time::Local);
    let now_ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX));
    let tomorrow = devtab_log::record::at_ms(now_ms.saturating_add(86_400_000), Time::Local)
        .unwrap_or_default();
    match (at.get(..10), at.get(11..16)) {
        (Some(date), Some(time)) if today.starts_with(date) => format!("today {time}"),
        (Some(date), Some(time)) if tomorrow.starts_with(date) => format!("tomorrow {time}"),
        (Some(date), Some(time)) => format!("{date} {time}"),
        _ => at,
    }
}

/// What a session of the page without a view adds to its line: `no view since 18:20 · ends tomorrow 18:20` (only
/// the first part when it is kept until someone ends it).
fn without_view_words(s: &TerminalSessionLine) -> Option<String> {
    let since = clock_time(s.without_view_since_ms?);
    Some(match s.ends_at_ms {
        Some(end) => format!("no view since {since} · ends {}", coming_time(end)),
        None => format!("no view since {since}"),
    })
}

/// A session of `devtab terminal status`: `t_k3m9q2x7aa  page  running  zsh  120×40  started 14:06  1 view`, and
/// for a session of the page without a view `0 views  no view since 18:20 · ends tomorrow 18:20`.
fn session_line(s: &TerminalSessionLine) -> String {
    let state = match s.code {
        Some(code) => format!("{} {code}", s.state),
        None => s.state.clone(),
    };
    let views = if s.viewers == 1 {
        "1 view".to_owned()
    } else {
        format!("{} views", s.viewers)
    };
    let line = format!(
        "{}  {:<8}{:<9}{}  {}×{}  started {}  {views}",
        s.session,
        s.origin,
        state,
        s.title,
        s.columns,
        s.rows,
        clock_time(s.started_ms)
    );
    match without_view_words(s) {
        Some(words) => format!("{line}  {words}"),
        None => line,
    }
}

/// `devtab terminal [status|allow|watch|off|lost-after|end|reveal]`.
fn terminal(layout: &Layout, a: &TerminalArgs) -> Done {
    let set = |position: TerminalPosition| -> Result<TerminalShown, Fail> {
        parse(admin(
            layout,
            &AdminRequest::TerminalSet {
                position,
                via: None,
            },
        )?)
    };
    let shown = match &a.command {
        None | Some(TerminalCommand::Status) => {
            let shown: TerminalShown = parse(admin(layout, &AdminRequest::TerminalStatus)?)?;
            println!("{}", shown.sentence(&clock_time(shown.since_ms)));
            if let Some(lost) = &shown.lost_after {
                println!("{}", lost.sentence(&clock_time(lost.since_ms)));
            }
            for s in &shown.sessions {
                println!("{}", session_line(s));
            }
            return Ok(());
        }
        Some(TerminalCommand::LostAfter(l)) => {
            let set: devtab_companion_api::admin::LostAfterSet = parse(admin(
                layout,
                &AdminRequest::TerminalLostAfter {
                    after: l.after.clone(),
                    via: None,
                },
            )?)?;
            println!("{}", set.sentence());
            if let Some(w) = &set.warning {
                println!("Warning: {w}");
            }
            return Ok(());
        }
        Some(TerminalCommand::Allow) => {
            let shown = set(TerminalPosition::Allow)?;
            println!(
                "Terminal: allowed. The extension's page can now open shells on this computer and type into them \
                 as you. Turn it off with devtab terminal off."
            );
            shown
        }
        Some(TerminalCommand::Watch) => {
            let shown = set(TerminalPosition::Watch)?;
            println!(
                "Terminal: watch only. The page shows sessions you start with devtab run, and types nothing."
            );
            shown
        }
        Some(TerminalCommand::Off) => {
            let shown = set(TerminalPosition::Off)?;
            println!("Terminal: off.");
            shown
        }
        Some(TerminalCommand::End(e)) => {
            let ended: TerminalEnded = parse(admin(
                layout,
                &AdminRequest::TerminalEnd {
                    session: e.id.clone(),
                    page: e.page,
                    without_view: e.without_view,
                },
            )?)?;
            if e.without_view {
                println!(
                    "{}",
                    devtab_companion_api::admin::ended_without_view_words(ended.ended)
                );
                return Ok(());
            }
            match &e.id {
                Some(id) if ended.ended > 0 => println!("Ended {id}."),
                Some(id) => println!("No session {id}."),
                None => println!("{}", devtab_companion_api::admin::ended_words(ended.ended)),
            }
            return Ok(());
        }
        Some(TerminalCommand::Reveal(r)) => return terminal_reveal(layout, r),
    };
    if shown.ended > 0 {
        println!("{}", devtab_companion_api::admin::ended_words(shown.ended));
    }
    if let Some(w) = &shown.warning {
        println!("Warning: {w}");
    }
    Ok(())
}

/// `devtab terminal reveal <id>`.
fn terminal_reveal(layout: &Layout, r: &crate::cli::TerminalRevealArgs) -> Done {
    let shown: devtab_companion_api::admin::TerminalRevealed = parse(admin(
        layout,
        &AdminRequest::TerminalReveal {
            notice: r.id.clone(),
        },
    )?)?;
    if shown.revealed {
        println!(
            "Told the page to bring the terminal of {} to the front.",
            r.id
        );
    } else {
        println!(
            "No page waits for {}: it closed, or the notification is older than the companion remembers.",
            r.id
        );
    }
    Ok(())
}

fn status(layout: &Layout, a: &StatusArgs) -> Done {
    let s: Status = parse(admin(layout, &AdminRequest::Status)?)?;
    println!(
        "companion  {} (pid {}, started by {})",
        s.companion, s.pid, s.started_by
    );
    println!(
        "server     {}{}",
        s.server_state,
        s.server_version
            .map_or_default(|v| format!(" (openidea-server {v})"))
    );
    if a.verbose {
        match &s.server_commit {
            Some(commit) => {
                println!("           built from {UPSTREAM_REPOSITORY} at commit {commit}");
            }
            None => {
                println!("           built from an unknown commit (an older companion is running)");
            }
        }
        if let Some(build) = &s.build {
            println!("           program build {build}");
        }
        match s.server_git {
            Some(devtab_companion_api::admin::ServerGit::DevtabGit) => {
                println!("           runs git through devtab-git (`devtab server git`)");
            }
            Some(devtab_companion_api::admin::ServerGit::Direct) => println!(
                "           runs git directly (`devtab server git`): a known limitation, docs/security.md"
            ),
            None => {}
        }
    }
    println!("projects   {}", s.projects);
    println!(
        "browsers   {} connection(s){}",
        s.browser_connections,
        s.firefox_connections
            .map_or_default(|n| format!(", {n} from Firefox"))
    );
    match &s.paused {
        Some(p) => println!(
            "writing    paused {}: `devtab resume` turns it on",
            paused_by(p)
        ),
        None => println!("writing    on"),
    }
    // The menu bar's line, in this list's columns.
    if let Some(t) = &s.terminal {
        let words = t.words();
        println!(
            "terminal   {}",
            words.strip_prefix("Terminal: ").unwrap_or(&words)
        );
    }
    if let Some(u) = &s.update {
        let words = u.words();
        println!(
            "updates    {}",
            words.strip_prefix("Updates: ").unwrap_or(&words)
        );
    }
    match s.browser_log.as_deref() {
        Some("off") => {
            println!(
                "page logs  off (`devtab log browser on` accepts the extension's diagnostics)"
            );
        }
        Some(level) => println!("page logs  accepted from {level}, to logs/browser.log"),
        None => {}
    }
    for p in s.problems {
        println!("problem    {p}");
    }
    // The product's site, the last line, in a build that has it (`devtab_companion_api::links`).
    if let Some(site) = devtab_companion_api::links::Links::built().site {
        println!("website    {site}");
    }
    Ok(())
}

fn print_check(c: &Check) {
    println!("{:<4}  {}: {}", c.level, c.name, c.detail);
}

fn local_checks(layout: &Layout, verbose: bool) -> Vec<Check> {
    let check = |level: &str, name: &str, detail: String| Check {
        level: level.into(),
        name: name.into(),
        detail,
    };
    let shown = |p: &Path| {
        if verbose {
            layout.display(p)
        } else {
            p.file_name()
                .map_or_default(|n| n.to_string_lossy().into_owned())
        }
    };
    let mut out = Vec::new();
    let plist_path = layout.launch_agent_plist();
    if plist_path.is_file() {
        out.push(check(
            "ok",
            &format!("{AGENT_KIND} file"),
            shown(&plist_path),
        ));
    } else {
        out.push(check(
            "warn",
            &format!("{AGENT_KIND} file"),
            "missing: run `devtab init`".into(),
        ));
    }
    match launchctl_status(layout) {
        Some(true) => out.push(check(
            "ok",
            AGENT_KIND,
            format!("{LAUNCHD_LABEL} is loaded"),
        )),
        Some(false) => out.push(check(
            "warn",
            AGENT_KIND,
            format!("{LAUNCHD_LABEL} is not loaded: run `devtab init`"),
        )),
        None => out.push(check(
            "warn",
            AGENT_KIND,
            format!("{SERVICE_TOOL} cannot be run"),
        )),
    }
    for name in ["devtabd", "devtab-host"] {
        match companion_binary(layout, name) {
            Some(p) => out.push(check("ok", name, shown(&p))),
            None => out.push(check(
                "fail",
                name,
                "not found next to devtab or in the state folder's bin/".into(),
            )),
        }
    }
    let host = read_host_config(layout);
    if host.manifests.is_empty() {
        out.push(check(
            "warn",
            "browser host",
            // Firefox's id is known to every build.
            if devtab_companion_api::store::ids().is_empty()
                && devtab_companion_api::firefox::data_folder(&layout.home).is_none()
            {
                "not registered: run `devtab install-host --dev --extension-id <id>`".into()
            } else {
                "not registered: run `devtab install-host`".into()
            },
        ));
    }
    for path in &host.manifests {
        match std::fs::read_to_string(path)
            .ok()
            .and_then(|t| serde_json::from_str::<Value>(&t).ok())
        {
            Some(m) if crate::install::is_firefox_manifest(layout, path) => {
                out.push(firefox_manifest_check(&m, &shown(path)));
            }
            Some(m) => {
                let origins = m["allowed_origins"].as_array().map_or(0, Vec::len);
                out.push(check(
                    "ok",
                    "browser host manifest",
                    format!("{} ({origins} allowed extension id(s))", shown(path)),
                ));
            }
            None => out.push(check(
                "fail",
                "browser host manifest",
                format!("{} is missing or broken", shown(path)),
            )),
        }
    }
    out.extend(crate::log::doctor_checks(layout, verbose));
    out.extend(menu_bar_checks(layout));
    out.extend(allowed_id_checks(&host));
    out.extend(firefox_not_registered(layout, &host));
    #[cfg(target_os = "linux")]
    out.extend(snap_firefox_refused(layout));
    out
}

/// `devtab doctor`'s line of the manifest for Firefox: whether it lets the extension in there.
fn firefox_manifest_check(manifest: &Value, shown: &str) -> Check {
    let ids: Vec<&str> = manifest["allowed_extensions"]
        .as_array()
        .map_or_default(|ids| ids.iter().filter_map(Value::as_str).collect());
    let ours = ids.contains(&devtab_companion_api::firefox::EXTENSION_ID);
    Check {
        level: if ours { "ok" } else { "warn" }.into(),
        name: "browser host manifest".into(),
        detail: if ours {
            format!(
                "{shown} for Firefox ({} allowed extension id(s))",
                ids.len()
            )
        } else {
            format!("{shown} for Firefox does not let the extension connect: run `devtab init`")
        },
    }
}

/// `devtab doctor`'s line when Firefox came after the browsers were registered, or the companion that registered them
/// did not know it. Nothing when no browser is registered: that has a line of its own.
fn firefox_not_registered(layout: &Layout, host: &HostConfig) -> Option<Check> {
    let missing = !host.manifests.is_empty()
        && !host
            .manifests
            .iter()
            .any(|path| crate::install::is_firefox_manifest(layout, path))
        && devtab_companion_api::firefox::data_folder(&layout.home).is_some();
    missing.then(|| Check {
        level: "warn".into(),
        name: "browser host".into(),
        detail: "not registered in Firefox: run `devtab init`".into(),
    })
}

/// `devtab doctor`'s line when the system keeps a no to a Firefox from a Snap that starts the relay.
#[cfg(target_os = "linux")]
fn snap_firefox_refused(layout: &Layout) -> Option<Check> {
    let refused =
        devtab_companion_api::firefox::from_snap(&layout.home) && crate::portal::refused();
    refused.then(|| Check {
        level: "warn".into(),
        name: "Firefox (Snap)".into(),
        detail: format!(
            "your system does not let it start the companion: its question was answered with a no, or not in time. To be \
             asked again, run `{}`, then press \"Check again\" on the DevTab.Dev page and choose Allow",
            crate::portal::ask_again_command()
        ),
    })
}

/// `devtab doctor`'s lines of the extension ids the browser host allows.
fn allowed_id_checks(host: &HostConfig) -> Vec<Check> {
    let warn = |name: &str, detail: &str| Check {
        level: "warn".into(),
        name: name.into(),
        detail: detail.into(),
    };
    let mut out = Vec::new();
    // The browsers were registered by a companion that did not know the extension's store id yet.
    let store = devtab_companion_api::store::ids();
    let known = devtab_companion_api::store::origins_to_allow(&store, None, &[]);
    if !host.manifests.is_empty() && known.iter().any(|o| !host.allowed_origins.contains(o)) {
        out.push(warn(
            "browser host",
            "does not let the extension from the browser's store connect: run `devtab init`",
        ));
    }
    // Every other allowed id is a development id (S18).
    if host
        .allowed_origins
        .iter()
        .any(|o| !devtab_companion_api::store::is_store_origin(&store, o))
    {
        out.push(warn(
            "development extension id",
            "allowed in the browser host: fine for development only",
        ));
    }
    out
}

fn found_or(value: Option<String>) -> String {
    value.unwrap_or_else(|| "found by the companion".into())
}

fn print_browser_settings(s: &devtab_companion_api::admin::BrowserShown) {
    use devtab_companion_api::admin::{ExtensionChannel, WhenClosed};
    println!(
        "browser      {}",
        found_or(
            s.kind
                .map(|k| format!("{} ({})", k.display_name(), k.as_str()))
        )
    );
    println!("executable   {}", found_or(s.path.clone()));
    println!(
        "profile      {}",
        found_or(s.profile.as_ref().map(|p| format!("\"{p}\"")))
    );
    let extension = match (s.extension, s.dev_build) {
        (Some(ExtensionChannel::Store), _) => "store".to_owned(),
        (Some(ExtensionChannel::Dev), true) => {
            "dev (the unpacked development extension)".to_owned()
        }
        (Some(ExtensionChannel::Dev), false) => {
            "dev — ignored: only a development build of the companion takes it".to_owned()
        }
        (None, true) => "store, or the development extension (not set)".to_owned(),
        (None, false) => "store (not set)".to_owned(),
    };
    println!("extension    {extension}");
    let when = match s.when_closed {
        WhenClosed::Start => "start the browser on the page (`devtab integrate`)",
        WhenClosed::Notify => "only tell you (`devtab integrate`)",
    };
    println!("no page open {when}");
}

#[allow(clippy::too_many_lines)] // three commands' printing
fn browser(layout: &Layout, a: &BrowserArgs) -> Done {
    use devtab_companion_api::admin::{BrowserDetected, BrowserKind, BrowserShown};
    match &a.command {
        BrowserCommand::Detect => {
            let d: BrowserDetected = parse(admin(layout, &AdminRequest::BrowserDetect)?)?;
            if d.extension_ids.is_empty() {
                println!("Extension ids looked for: none known.");
            } else {
                println!("Extension ids looked for: {}", d.extension_ids.join(", "));
            }
            if d.browsers.is_empty() {
                println!(
                    "No supported browser's data folder was found (Chrome, Edge, Brave, Vivaldi, Chromium, Firefox)."
                );
            }
            for b in &d.browsers {
                println!();
                println!("{} — {}", b.kind.display_name(), b.data_folder);
                println!(
                    "  executable: {}",
                    b.executable.as_deref().unwrap_or("not found")
                );
                if let Some(known) = b.page_known {
                    println!(
                        "  {}",
                        if known {
                            "a DevTab.Dev page has connected from it: the companion knows the page's address"
                        } else {
                            "no DevTab.Dev page has connected from it yet: open DevTab.Dev in Firefox once"
                        }
                    );
                    println!(
                        "  its profiles are not looked into: Firefox chooses the one it opens"
                    );
                    continue;
                }
                if b.closed {
                    println!(
                        "  {} does not let the companion look into this folder: profiles are found by their \
                         folder names only (Default, Profile 1 to Profile 100)",
                        devtab_companion_api::platform::DATA_CLOSED_BY
                    );
                } else if b.by_name {
                    println!(
                        "  profiles are found by their folder names only (Default, Profile 1 to Profile 100)"
                    );
                }
                if b.profiles.is_empty() && b.by_name {
                    println!("  no profile folder named Default or Profile 1 to Profile 100");
                } else if b.profiles.is_empty() {
                    println!("  no profile folders");
                }
                for p in &b.profiles {
                    let label = p.label.as_ref().map_or_default(|l| format!("  ({l})"));
                    let ext = match p.extension.as_deref() {
                        Some("store") => "extension: from a store",
                        Some(_) => "extension: unpacked",
                        None => "no extension",
                    };
                    let install = if p.install {
                        ", install number found"
                    } else {
                        ""
                    };
                    println!(
                        "  {:<12} {ext}{install}{label}",
                        format!("\"{}\"", p.folder)
                    );
                }
            }
            println!();
            match (&d.chosen, &d.problem) {
                (Some(c), _) if c.kind == BrowserKind::Firefox => {
                    println!(
                        "`devtab open` starts Firefox ({}); Firefox chooses the profile.",
                        if c.how == "setting" {
                            "you set it"
                        } else {
                            "its DevTab.Dev page was the last one to connect"
                        }
                    );
                    if c.how != "setting" {
                        println!(
                            "To choose another browser: devtab browser set --browser <browser>"
                        );
                    }
                    Ok(())
                }
                (Some(c), _) if c.folder.is_none() => {
                    println!(
                        "`devtab open` starts {} without a profile: it opens the profile it used last.",
                        c.kind.display_name()
                    );
                    if let Some(note) = &d.note {
                        println!("{note}");
                    }
                    Ok(())
                }
                (Some(c), _) => {
                    let how = match c.how.as_str() {
                        "setting" => "you set it",
                        "started" => "the page opened there when the companion started it last",
                        "only" => "the only profile with the extension",
                        "install" => "found by the page's install number",
                        _ => "found by the page's install number earlier",
                    };
                    println!(
                        "`devtab open` starts {} with the profile \"{}\" ({how}).",
                        c.kind.display_name(),
                        c.folder.as_deref().unwrap_or_default()
                    );
                    if c.how != "setting" {
                        println!(
                            "To choose another: devtab browser set --browser {} --profile <folder>",
                            c.kind.as_str()
                        );
                    }
                    Ok(())
                }
                (None, Some(problem)) => Err(fail(EXIT_FAILED, problem.clone())),
                (None, None) => Err(fail(EXIT_FAILED, "no browser would be started")),
            }
        }
        BrowserCommand::Set(s) => {
            let kind = s.browser.map(|b| match b {
                BrowserChoice::Chrome => BrowserKind::Chrome,
                BrowserChoice::Edge => BrowserKind::Edge,
                BrowserChoice::Brave => BrowserKind::Brave,
                BrowserChoice::Vivaldi => BrowserKind::Vivaldi,
                BrowserChoice::Chromium => BrowserKind::Chromium,
                BrowserChoice::Firefox => BrowserKind::Firefox,
            });
            let path = match &s.path {
                Some(p) => Some(absolute(p)?.to_string_lossy().into_owned()),
                None => None,
            };
            let shown: BrowserShown = parse(admin(
                layout,
                &AdminRequest::BrowserSet {
                    kind,
                    path,
                    profile: s.profile.clone(),
                    extension: s.extension,
                    reset: s.reset,
                },
            )?)?;
            println!(
                "{}",
                if shown.changed {
                    "Browser settings changed:"
                } else {
                    "Browser settings (unchanged):"
                }
            );
            print_browser_settings(&shown);
            for note in &shown.notes {
                println!("{note}");
            }
            if shown.changed {
                println!("To undo: devtab browser set --reset");
            }
            Ok(())
        }
        BrowserCommand::Show => {
            let shown: BrowserShown = parse(admin(layout, &AdminRequest::BrowserShow)?)?;
            print_browser_settings(&shown);
            Ok(())
        }
        BrowserCommand::Open => {
            use devtab_companion_api::admin::BrowserStart;
            let started: BrowserStart = parse(admin(layout, &AdminRequest::BrowserOpen)?)?;
            match (started.browser, started.profile) {
                (Some(kind), Some(profile)) => println!(
                    "Opened the DevTab.Dev page in {}, profile \"{profile}\".",
                    kind.display_name()
                ),
                (Some(BrowserKind::Firefox), None) => {
                    println!("Opened the DevTab.Dev page in Firefox.");
                }
                _ => println!("Opened the DevTab.Dev page."),
            }
            Ok(())
        }
    }
}

fn entry_of(e: EntryChoice) -> devtab_companion_api::admin::IntegrationEntry {
    use devtab_companion_api::admin::IntegrationEntry;
    match e {
        EntryChoice::OpenWith => IntegrationEntry::OpenWith,
        EntryChoice::Url => IntegrationEntry::Url,
        EntryChoice::All => IntegrationEntry::All,
    }
}

/// What `devtab integrate status` prints.
pub fn integration_lines(s: &devtab_companion_api::admin::IntegrationShown) -> Vec<String> {
    use devtab_companion_api::admin::{LinkOutside, WhenClosed};
    let there = |present: bool, known: Option<bool>| match (present, known) {
        (false, _) => "not there",
        (true, Some(true)) => "there, known to the system",
        (true, Some(false)) => "there, but the system does not know it",
        (true, None) => "there; whether the system knows it cannot be told",
    };
    let o = &s.open_with;
    let u = &s.url;
    let types = if o.default_types {
        let first: Vec<&str> = o.types.iter().take(8).map(String::as_str).collect();
        format!(
            "the default list: {}, … ({} in all)",
            first.join(", "),
            o.types.len()
        )
    } else {
        o.types.join(", ")
    };
    let on_words = format!("on: {OPEN_WITH_MENU} lists DevTab.Dev");
    vec![
        format!(
            "Open With   {}",
            if o.on {
                on_words.as_str()
            } else {
                "off (`devtab integrate on open-with` turns it on)"
            }
        ),
        format!("  helper      {} ({})", o.place, there(o.present, o.known)),
        format!("  file types  {types}"),
        format!(
            "  no extension {}",
            if o.no_extension {
                "accepted (.zshrc, LICENSE: the rules of places decide how they open)"
            } else {
                "refused (`--no-extension accept` takes them)"
            }
        ),
        format!(
            "  assembled   {}",
            o.source
                .as_deref()
                .unwrap_or("none next to devtabd: `on` has nothing to copy")
        ),
        format!(
            "Links       {}",
            match (u.on, u.stopped) {
                (true, true) => {
                    "stopped after three cancels within ten minutes (`devtab integrate on url` turns them on again)"
                        .to_owned()
                }
                (true, false) => format!("on: links {}://file/… come to the companion", u.scheme),
                (false, _) => "off (`devtab integrate on url` turns them on)".to_owned(),
            }
        ),
        format!("  helper      {} ({})", u.place, there(u.present, u.known)),
        format!(
            "  outside     {}",
            match (u.outside, u.can_confirm) {
                (LinkOutside::Refuse, _) => {
                    "a link to a file outside the added projects is refused (outside = refuse)"
                }
                (LinkOutside::Confirm, true) => {
                    "a link to a file outside the added projects asks you first, then opens read-only (outside = \
                     confirm)"
                }
                (LinkOutside::Confirm, false) => {
                    "outside = confirm, but this version has no window to ask in: such a link is refused"
                }
            }
        ),
        format!(
            "  others      {}",
            match &u.other_handlers {
                Some(ids) if !ids.is_empty() => format!(
                    "{} also claim {}:// links; the system chooses which one opens a link",
                    ids.join(", "),
                    u.scheme
                ),
                Some(_) => format!("no other application claims {}:// links", u.scheme),
                None => "whether another application claims the links cannot be told".to_owned(),
            }
        ),
        format!(
            "  assembled   {}",
            u.source
                .as_deref()
                .unwrap_or("none next to devtabd: `on` has nothing to copy")
        ),
        format!(
            "No page     {}",
            match s.when_closed {
                WhenClosed::Start => "start the browser on the page (when_closed = start)",
                WhenClosed::Notify => "only tell you (when_closed = notify)",
            }
        ),
    ]
}

fn entry_name(e: EntryChoice) -> &'static str {
    match e {
        EntryChoice::OpenWith => "open-with",
        EntryChoice::Url => "url",
        EntryChoice::All => "all",
    }
}

fn integrate(layout: &Layout, a: &IntegrateArgs) -> Done {
    use devtab_companion_api::admin::{IntegrateShown, IntegrationShown, LinkOutside, WhenClosed};
    let print = |s: &IntegrationShown| {
        for line in &s.done {
            println!("{line}");
        }
        if !s.done.is_empty() {
            println!();
        }
        for line in integration_lines(s) {
            println!("{line}");
        }
    };
    match &a.command {
        Some(IntegrateCommand::On(o)) => {
            let shown: IntegrationShown = parse(admin(
                layout,
                &AdminRequest::IntegrateOn {
                    entry: entry_of(o.entry),
                    types: o.types.as_ref().map(|t| vec![t.clone()]),
                    no_extension: o
                        .no_extension
                        .map(|n| matches!(n, crate::cli::NoExtensionChoice::Accept)),
                    outside: o.outside.map(|w| match w {
                        crate::cli::OutsideChoice::Refuse => LinkOutside::Refuse,
                        crate::cli::OutsideChoice::Confirm => LinkOutside::Confirm,
                    }),
                },
            )?)?;
            print(&shown);
            println!("To undo: devtab integrate off {}", entry_name(o.entry));
            return Ok(());
        }
        Some(IntegrateCommand::Off(o)) => {
            let shown: IntegrationShown = parse(admin(
                layout,
                &AdminRequest::IntegrateOff {
                    entry: entry_of(o.entry),
                },
            )?)?;
            print(&shown);
            if shown.changed {
                println!("To undo: devtab integrate on {}", entry_name(o.entry));
            }
            return Ok(());
        }
        Some(IntegrateCommand::Status) | None if a.when_closed.is_none() => {
            let shown: IntegrationShown = parse(admin(layout, &AdminRequest::IntegrateStatus)?)?;
            print(&shown);
            return Ok(());
        }
        _ => {}
    }
    let when_closed = a.when_closed.map(|w| match w {
        WhenClosedChoice::Start => WhenClosed::Start,
        WhenClosedChoice::Notify => WhenClosed::Notify,
    });
    let shown: IntegrateShown = parse(admin(layout, &AdminRequest::Integrate { when_closed })?)?;
    let now = if shown.changed { "now " } else { "" };
    match shown.when_closed {
        WhenClosed::Start => println!(
            "When no DevTab.Dev page is open, `devtab open` {now}starts the browser on the page (when_closed = start)."
        ),
        WhenClosed::Notify => println!(
            "When no DevTab.Dev page is open, `devtab open` {now}only tells you (when_closed = notify)."
        ),
    }
    if shown.changed {
        let other = match shown.when_closed {
            WhenClosed::Start => "notify",
            WhenClosed::Notify => "start",
        };
        println!("To undo: devtab integrate --when-closed {other}");
    }
    Ok(())
}

fn doctor(layout: &Layout, a: &DoctorArgs) -> Done {
    if let Some(project) = &a.commit {
        return doctor::commit(layout, project);
    }
    let mut failed = false;
    for c in local_checks(layout, a.verbose) {
        failed |= c.level == "fail";
        print_check(&c);
    }
    match admin(layout, &AdminRequest::Doctor) {
        Ok(v) => {
            let checks: Vec<Check> = parse(v)?;
            for c in &checks {
                failed |= c.level == "fail";
                print_check(c);
            }
        }
        Err(Fail(code, message)) => {
            println!("fail  companion: {message}");
            return Err(Fail(code, "the companion is not running".into()));
        }
    }
    if failed {
        Err(fail(
            EXIT_FAILED,
            "some checks failed; the lines above say what to do",
        ))
    } else {
        Ok(())
    }
}

fn journal(layout: &Layout, a: &JournalArgs) -> Done {
    let lines: Vec<String> = parse(admin(layout, &AdminRequest::Journal { lines: a.lines })?)?;
    for l in lines {
        println!("{l}");
    }
    Ok(())
}

fn log(layout: &Layout, a: &LogArgs) -> Done {
    crate::log::run(layout, &a.command)
}

/// The service manager's program (`launchctl` on macOS, `systemctl` on Linux) from `PATH` (the person's own), else
/// `platform::SERVICE_MANAGER`.
fn launchctl() -> PathBuf {
    std::env::var_os("PATH")
        .and_then(|paths| {
            std::env::split_paths(&paths)
                .map(|d| d.join(SERVICE_TOOL))
                .find(|p| p.is_file())
        })
        .unwrap_or_else(|| PathBuf::from(devtab_companion_api::platform::SERVICE_MANAGER))
}

pub(crate) fn uid(layout: &Layout) -> Option<u32> {
    devtab_companion_api::platform::user_id(&layout.home)
}

/// How another program is run and waited for: to its end ([`to_its_end`]), or for a limited time by the helper of an
/// update, which must come to its own end (`update::apply`).
pub(crate) type RunProgram<'a> =
    &'a dyn Fn(&mut std::process::Command) -> std::io::Result<std::process::ExitStatus>;

/// Runs `command` and waits until it ends, however long that takes: what the person's own commands do.
pub(crate) fn to_its_end(
    command: &mut std::process::Command,
) -> std::io::Result<std::process::ExitStatus> {
    command.status()
}

pub(crate) fn run_launchctl(args: &[String]) -> Result<bool, Fail> {
    run_launchctl_by(args, &to_its_end)
}

fn run_launchctl_by(args: &[String], run: RunProgram<'_>) -> Result<bool, Fail> {
    let mut command = std::process::Command::new(launchctl());
    command
        .args(args)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    let status = run(&mut command)
        .map_err(|e| fail(EXIT_FAILED, format!("{SERVICE_TOOL} cannot be run: {e}")))?;
    Ok(status.success())
}

/// What the service manager prints for `args`; `None` when it cannot be run or fails.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub(crate) fn launchctl_output(args: &[String]) -> Option<String> {
    let out = std::process::Command::new(launchctl())
        .args(args)
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .output()
        .ok()?;
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).into_owned())
}

/// Runs the service manager's commands for `action` on the agent `label` (file `file`), in order, stopping at the
/// first that fails; true when all succeeded.
pub(crate) fn run_service(
    uid: u32,
    action: ServiceAction,
    label: &str,
    file: &Path,
) -> Result<bool, Fail> {
    run_service_by(uid, action, label, file, &to_its_end)
}

/// [`run_service`], each command run by `run`.
pub(crate) fn run_service_by(
    uid: u32,
    action: ServiceAction,
    label: &str,
    file: &Path,
    run: RunProgram<'_>,
) -> Result<bool, Fail> {
    for args in service_commands(action, label, uid, &file.to_string_lossy()) {
        if !run_launchctl_by(&args, run)? {
            return Ok(false);
        }
    }
    Ok(true)
}

/// After an agent's file was written while its agent is registered: the service manager reads it again where it reads
/// it only when asked (Linux: `systemctl --user daemon-reload`; else systemd goes on with the old definition and says
/// the file changed on disk). Nothing on macOS and Windows; a failure changes nothing that follows. Also after an
/// agent's file was removed (`devtab uninstall`).
pub(crate) fn reload_agent_files() {
    for args in devtab_companion_api::platform::reload_commands() {
        let _ = run_launchctl(&args);
    }
}

/// The service manager's commands for `action`, as the person reads them (the file shown with `~/`).
pub(crate) fn service_line(
    layout: &Layout,
    uid: u32,
    action: ServiceAction,
    label: &str,
    file: &Path,
) -> String {
    service_commands(action, label, uid, &layout.display(file))
        .iter()
        .map(|args| format!("{SERVICE_TOOL} {}", args.join(" ")))
        .collect::<Vec<_>>()
        .join(" && ")
}

fn launchctl_status(layout: &Layout) -> Option<bool> {
    launchctl_loaded(layout, LAUNCHD_LABEL)
}

/// Whether the service manager has the agent `label` loaded (launchd: in this user's graphical session; systemd:
/// enabled); `None` when it cannot be asked.
pub(crate) fn launchctl_loaded(layout: &Layout, label: &str) -> Option<bool> {
    let uid = uid(layout)?;
    run_service(uid, ServiceAction::Loaded, label, Path::new("")).ok()
}

/// What `init` says it ran to load the agent: the commands without the agent file's path (macOS: `launchctl
/// bootstrap gui/<uid>`; Linux: `systemctl --user daemon-reload && systemctl --user enable --now <unit>`).
fn loaded_words(line: &str) -> &str {
    line.split_once(" ~/").map_or(line, |(head, _)| head)
}

/// Where an install puts the menu bar program, for the sentence that says it is missing.
#[cfg(target_os = "macos")]
const MENU_BAR_MISSING: &str = "DevTab.Dev Companion.app is neither in the state folder's bin/helpers.noindex/ nor \
                                next to devtab: install the companion again (the install script, or \
                                packaging/install-dev.sh for a development install)";
#[cfg(target_os = "linux")]
const MENU_BAR_MISSING: &str = "devtab-menubar is neither in the state folder's bin/ nor next to devtab: install the \
                                companion again (the install script, or packaging/install-dev.sh for a development \
                                install)";
#[cfg(target_os = "windows")]
const MENU_BAR_MISSING: &str = "devtab-menubar.exe is neither in the state folder's bin\\ nor next to devtab.exe: \
                                build it (`cargo build --release -p devtab-menubar`) and copy it there";

/// `devtab doctor`'s lines of the menu bar program: whether it starts at login, as the system has it; on Linux a
/// library the system lacks.
fn menu_bar_checks(layout: &Layout) -> Vec<Check> {
    let check = |level: &str, name: &str, detail: String| Check {
        level: level.into(),
        name: name.into(),
        detail,
    };
    let mut out = Vec::new();
    if let Some(program) = menu_bar_program(layout) {
        let entry = devtab_companion_api::autostart::os::read(layout, &program);
        // Whenever the program is installed: it is also started by hand and by `devtab menubar on`, not only at login.
        #[cfg(target_os = "linux")]
        if let Some(missing) = crate::install::menu_bar_missing_libraries(&program) {
            out.push(check("fail", "menu bar program", missing));
        }
        let level = if entry.stale { "warn" } else { "ok" };
        out.push(check(level, "menu bar start at login", entry.words()));
    }
    out
}

/// What the service manager's answer about the menu bar's agent is called: launchd loads an agent, systemd enables a
/// unit, the Task Scheduler has a task registered.
#[cfg(target_os = "macos")]
const MENU_BAR_LOADED: (&str, &str, &str) = ("launchd", "is loaded", "is not loaded");
#[cfg(target_os = "linux")]
const MENU_BAR_LOADED: (&str, &str, &str) = ("systemd", "is enabled", "is not enabled");
#[cfg(target_os = "windows")]
const MENU_BAR_LOADED: (&str, &str, &str) = ("scheduler", "is registered", "is not registered");

/// Whether the registered agent `label` is the one `text` defines (the file `init` or `menubar on` just wrote). On
/// Windows the Task Scheduler's copy of the task is compared (`windows::task_is`): a task of another build is
/// registered again, so an older install gets what this build's task does. launchd and systemd are not asked: launchd
/// keeps a loaded agent as it is, systemd reads the written unit again (`reload_agent_files`).
fn agent_is(label: &str, text: &str) -> bool {
    #[cfg(windows)]
    {
        crate::windows::task_is(label, text)
    }
    #[cfg(not(windows))]
    {
        let _ = (label, text);
        true
    }
}

pub(crate) fn wait_for_companion(layout: &Layout, limit: Duration) -> bool {
    let deadline = Instant::now() + limit;
    while Instant::now() < deadline {
        if admin(layout, &AdminRequest::Status).is_ok() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(200));
    }
    false
}

fn init(layout: &Layout, a: &InitArgs) -> Done {
    let origin = a
        .extension_id
        .as_deref()
        .map(origin_for)
        .transpose()
        .map_err(|m| fail(EXIT_USAGE, m))?;
    let devtabd = companion_binary(layout, "devtabd").ok_or_else(|| {
        fail(
            EXIT_FAILED,
            "devtabd is not next to devtab or in the state folder's bin/",
        )
    })?;
    let plist_path = layout.launch_agent_plist();
    let plist_text = plist(layout, &devtabd);
    let uid = uid(layout).ok_or_else(|| fail(EXIT_FAILED, "the home folder cannot be read"))?;
    println!("1. Background agent {LAUNCHD_LABEL}");
    if a.dry_run {
        println!(
            "   would write {}:\n{}",
            layout.display(&plist_path),
            indent(&plist_text)
        );
        println!(
            "   would run: {}",
            service_line(layout, uid, ServiceAction::Load, LAUNCHD_LABEL, &plist_path)
        );
        println!(
            "   would ask the companion to copy again each helper of `devtab integrate` that is on and another \
             build's"
        );
    } else {
        write_file(&plist_path, &plist_text, 0o644)
            .map_err(|e| fail(EXIT_FAILED, format!("cannot write the agent file: {e}")))?;
        println!("   wrote {}", layout.display(&plist_path));
        // launchd would create the file of the supervisor's stderr world-readable.
        let _ = prepare_stderr_log(layout);
        end_stop(layout);
        load_companion(layout, uid, &plist_path, &plist_text)?;
        if wait_for_companion(layout, Duration::from_secs(10)) {
            println!("   the companion answers");
            refresh_helpers(layout);
        } else {
            println!("   the companion does not answer yet; check with `devtab doctor`");
        }
    }
    println!("2. Menu bar");
    if a.no_menubar {
        println!("   skipped (--no-menubar); later: devtab menubar on");
    } else if let Err(Fail(_, m)) = menubar_on(layout, a.dry_run) {
        println!("   not on: {m}");
        // An install without the program (install-dev's --no-menubar, a build without it): this step can be left out.
        if menu_bar_program(layout).is_none() {
            println!("   to leave it out: devtab init --no-menubar");
        }
    }
    println!("3. Browser host");
    let origins = origins_to_allow(layout, origin.as_deref());
    if origins.is_empty() {
        println!(
            "   skipped: run `devtab install-host --dev --extension-id <id>` (the id is on chrome://extensions)"
        );
    } else {
        register_host(layout, &origins, &[], a.dry_run, false)?;
    }
    init_environment_and_questions(layout, a);
    init_updates(layout, a.dry_run);
    println!("8. State");
    if a.dry_run {
        println!("   (dry run: nothing was written or started)");
    } else {
        match admin(layout, &AdminRequest::Status) {
            Ok(v) => {
                let s: Status = parse(v)?;
                println!(
                    "   companion {} running; server {}; {} project(s)",
                    s.companion, s.server_state, s.projects
                );
            }
            Err(_) => println!("   the companion is not running yet: `devtab doctor`"),
        }
    }
    println!(
        "Next: in a project's folder run `devtab add`; then open Projects in the extension and connect."
    );
    Ok(())
}

/// `init`'s first step once the agent file `path` (`text`) is written: the agent loaded, or, loaded already, registered
/// again when the service manager's copy is another build's (`agent_is`). Says what it did.
fn load_companion(layout: &Layout, uid: u32, path: &Path, text: &str) -> Done {
    let load = service_line(layout, uid, ServiceAction::Load, LAUNCHD_LABEL, path);
    let loaded = launchctl_status(layout) == Some(true);
    if loaded {
        reload_agent_files();
    }
    if loaded && agent_is(LAUNCHD_LABEL, text) {
        // A companion stopped (`devtab stop`, the menu bar's Quit) is started now, as step 1 says, and not left to the
        // service manager (Windows: the task's next minute; macOS: launchd starts one that stopped on purpose only when
        // asked; Linux: the next login): the helpers are compared only once it answers.
        let started = match admin(layout, &AdminRequest::Status).and_then(parse::<Status>) {
            Err(_) => {
                if run_service(uid, ServiceAction::Start, LAUNCHD_LABEL, Path::new(""))? {
                    ": started"
                } else {
                    ""
                }
            }
            Ok(running) if another_build(layout, &running) => {
                start_again(layout, uid, running.pid)?
            }
            Ok(_) => "",
        };
        println!("   already loaded in {SERVICE_MANAGER_NAME}{started}");
    } else if !run_service(uid, ServiceAction::Load, LAUNCHD_LABEL, path)? {
        println!(
            "   {} failed; `devtab doctor` will say more",
            loaded_words(&load)
        );
    } else if loaded {
        // A running supervisor keeps running: the task registered again keeps its instance.
        println!(
            "   registered again, its definition was another build's: {}",
            loaded_words(&load)
        );
    } else {
        println!("   loaded: {}", loaded_words(&load));
    }
    Ok(())
}

/// Whether the companion that runs (`running`, its `status`), started by the service manager, is another build than
/// the program its agent starts: an install replaced the program under it. On macOS the builds are compared
/// (`platform::program_build`, the programs' Mach-O UUIDs; the version is the same in every build), and a supervisor
/// that tells no build is of an older build. On Linux the running process's program is asked whether a new file took
/// its place (`platform::program_replaced`: an install always writes a new file, and the process keeps the old one).
/// Nothing is said to differ when neither can be read (Windows: not read yet), nor for a companion started from a
/// terminal, which stays the person's.
fn another_build(layout: &Layout, running: &Status) -> bool {
    use devtab_companion_api::platform::{program_build, program_replaced};
    running.started_by == SERVICE_MANAGER_NAME
        && (program_replaced(running.pid)
            || companion_binary(layout, "devtabd")
                .and_then(|p| program_build(&p))
                .is_some_and(|installed| running.build.as_deref() != Some(installed.as_str())))
}

/// `init`'s first step for a companion of another build that runs (process `pid`): it is stopped as `devtab stop`
/// stops it (the supervisor ends cleanly) and its agent started, so the installed build takes over without `devtab
/// stop`; one that does not stop is started again by the service manager. A connected page's relay may start the
/// agent first, as soon as the old one is gone (`devtab-host`'s kickstart): that one is the installed build too, and
/// the start asked here then finds it running. Says how it went.
fn start_again(layout: &Layout, uid: u32, pid: u32) -> Result<&'static str, Fail> {
    let stopped = admin(layout, &AdminRequest::Stop).is_ok() && gone_or_replaced(layout, pid);
    end_stop(layout);
    let action = if stopped {
        ServiceAction::Start
    } else {
        ServiceAction::Restart
    };
    Ok(if run_service(uid, action, LAUNCHD_LABEL, Path::new(""))? {
        ": started again, the companion that ran was another build"
    } else {
        ": the companion that runs is another build, and it was not started again; `devtab doctor` will say more"
    })
}

/// Whether the companion of process `pid` stopped answering after it was asked to stop, or another process answers
/// instead (10 seconds at most).
fn gone_or_replaced(layout: &Layout, pid: u32) -> bool {
    (0..50).any(|_| {
        std::thread::sleep(Duration::from_millis(200));
        admin(layout, &AdminRequest::Status)
            .and_then(parse::<Status>)
            .ok()
            .is_none_or(|s| s.pid != pid)
    })
}

/// Whether the companion stopped answering after it was asked to stop (10 seconds at most).
pub(crate) fn gone(layout: &Layout) -> bool {
    (0..50).any(|_| {
        std::thread::sleep(Duration::from_millis(200));
        admin(layout, &AdminRequest::Status).is_err()
    })
}

/// A step of `init` once the companion answers: the helpers of `devtab integrate` that are on and another build's
/// are copied again (`integrate-refresh`, where the supervisor compares them: Windows, macOS and Linux). Says only what
/// it did: nothing when every helper is this build's or none is on.
pub(crate) fn refresh_helpers(layout: &Layout) {
    say_refreshed(admin(layout, &AdminRequest::IntegrateRefresh));
}

/// What [`refresh_helpers`] says of the supervisor's `answer`.
pub(crate) fn say_refreshed(answer: Result<Value, Fail>) {
    match answer.and_then(parse::<devtab_companion_api::admin::IntegrationShown>) {
        Ok(shown) => {
            for line in &shown.done {
                println!("   {line}");
            }
        }
        Err(Fail(_, m)) => println!("   the helpers of `devtab integrate` were not compared: {m}"),
    }
}

/// What `init --dry-run` says of the capture. Windows has no login shell: `capture::from_inherited` of the supervisor,
/// which alone knows whether a shell is named there.
pub(crate) fn would_capture(windows: bool) -> &'static str {
    if windows {
        "would read the environment Windows built at sign-in once (or run the shell SHELL names, when set), and keep \
         PATH, LANG, LC_CTYPE and GNUPGHOME"
    } else {
        "would run your login shell once, in your home folder, and keep PATH, LANG, LC_CTYPE and GNUPGHOME"
    }
}

/// Steps 4–6 of `init`: the environment, then — only with a terminal and without `--yes` — the questions.
fn init_environment_and_questions(layout: &Layout, a: &InitArgs) {
    println!("4. Environment for git hooks");
    if a.dry_run {
        println!("   {}", would_capture(cfg!(windows)));
    } else {
        match admin(layout, &AdminRequest::EnvCapture).and_then(parse::<EnvShown>) {
            Ok(e) => {
                println!("   captured {} PATH folder(s):", e.path.len());
                for dir in &e.path {
                    println!("     {dir}");
                }
                println!(
                    "   git: {}",
                    e.git
                        .as_deref()
                        .unwrap_or("not found on PATH (/usr/bin/git is used)")
                );
            }
            Err(Fail(_, m)) => println!("   not captured: {m}; later: devtab env capture"),
        }
    }
    let ask = !a.yes && !a.dry_run && elevate::has_terminal();
    println!("5. Trusted folder");
    if ask {
        init_trust(layout);
    } else {
        println!(
            "   skipped (nothing is asked with --yes, --dry-run or without a terminal); later: devtab trust <folder>"
        );
    }
    println!("6. This folder");
    let here = std::env::current_dir().ok();
    match here.filter(|h| h.join(".git").exists()) {
        Some(here) if ask => {
            let shown = layout.display(&here);
            if elevate::read_line(&format!("   Add {shown} read-only? [y/N] "))
                .is_some_and(|l| l.trim().eq_ignore_ascii_case("y"))
            {
                if let Err(Fail(_, m)) = add(
                    layout,
                    &AddArgs {
                        path: here,
                        write: false,
                        profiles: Vec::new(),
                    },
                ) {
                    println!("   not added: {m}");
                }
            } else {
                println!("   not added; later: devtab add");
            }
        }
        Some(_) => {
            println!("   skipped (nothing is asked); later, in a project's folder: devtab add");
        }
        None => println!("   not a git repository; later, in a project's folder: devtab add"),
    }
}

/// Step 7 of `init`: how the companion updates itself, in one line, with how to change it (spec §10, question 4: the
/// default `auto` is said, not asked).
fn init_updates(layout: &Layout, dry_run: bool) {
    println!("7. Updates");
    let mode = if dry_run {
        None
    } else {
        admin(layout, &AdminRequest::Status)
            .and_then(parse::<Status>)
            .ok()
            .and_then(|s| s.update)
            .map(|u| u.mode)
    };
    println!(
        "   {}",
        match mode {
            Some(devtab_companion_api::updates::UpdateMode::Notify) => {
                "notify: you are told of a new version, and `devtab update` installs it; `devtab update mode auto` \
                 installs it by itself"
            }
            Some(devtab_companion_api::updates::UpdateMode::Off) => {
                "off: nothing is asked unless you run `devtab update`; `devtab update mode auto` turns the checks on"
            }
            _ => {
                "auto: once a day the companion asks for a new version and installs it when no terminal session is \
                 busy; `devtab update mode notify` only tells you, `devtab update mode off` asks nothing"
            }
        }
    );
}

/// Step 5 of `init`: the question about a trusted folder; the answer goes through `devtab trust`'s rules.
fn init_trust(layout: &Layout) {
    let Some(answer) = elevate::read_line(
        "   Trust all projects in a folder? (for example ~/work; Enter to skip): ",
    ) else {
        return;
    };
    let answer = answer.trim();
    if answer.is_empty() {
        println!("   skipped; later: devtab trust <folder>");
        return;
    }
    let folder = match answer.strip_prefix("~/") {
        Some(rest) => layout.home.join(rest),
        None if answer == "~" => layout.home.clone(),
        None => PathBuf::from(answer),
    };
    let default = folder
        .file_name()
        .map_or_default(|n| n.to_string_lossy().into_owned());
    let name = elevate::read_line(&format!(
        "   Its name on the Projects page (Enter for {default}): "
    ))
    .map(|n| n.trim().to_owned())
    .filter(|n| !n.is_empty());
    if let Err(Fail(_, m)) = trust_folder(layout, &folder, name.as_deref(), None, CreatedVia::Init)
    {
        println!("   not trusted: {m}");
    }
}

pub(crate) fn indent(text: &str) -> String {
    text.lines()
        .map(|l| format!("     {l}"))
        .collect::<Vec<_>>()
        .join("\n")
}

/// The origins `init` and `install-host` allow: the extension's in the browsers' stores and the development one, `given`
/// now or allowed before. Empty when none is known: there is nothing to register.
fn origins_to_allow(layout: &Layout, given: Option<&str>) -> Vec<String> {
    devtab_companion_api::store::origins_to_allow(
        &devtab_companion_api::store::ids(),
        given,
        &read_host_config(layout).allowed_origins,
    )
}

#[cfg(windows)]
fn register_host(
    layout: &Layout,
    origins: &[String],
    dirs: &[PathBuf],
    dry_run: bool,
    required: bool,
) -> Done {
    let relay = companion_binary(layout, "devtab-host").ok_or_else(|| {
        fail(
            EXIT_FAILED,
            "devtab-host.exe is not next to devtab or in the state folder's bin\\",
        )
    })?;
    crate::windows::register_host(layout, &relay, origins, dirs, dry_run, required)
}

#[cfg(not(windows))]
fn register_host(
    layout: &Layout,
    origins: &[String],
    dirs: &[PathBuf],
    dry_run: bool,
    required: bool,
) -> Done {
    let relay = companion_binary(layout, "devtab-host").ok_or_else(|| {
        fail(
            EXIT_FAILED,
            "devtab-host is not next to devtab or in the state folder's bin/",
        )
    })?;
    let targets: Vec<(String, PathBuf)> = if dirs.is_empty() {
        found_browsers(layout)
    } else {
        dirs.iter()
            .map(|d| (d.display().to_string(), d.clone()))
            .collect()
    };
    let firefox =
        dirs.is_empty() && devtab_companion_api::firefox::data_folder(&layout.home).is_some();
    if targets.is_empty() && !firefox {
        if !required {
            println!("   {}", crate::install::no_browser_hint(layout));
            return Ok(());
        }
        return Err(fail(
            EXIT_FAILED,
            format!(
                "{}; or name a profile folder with --browser-dir",
                crate::install::no_browser_hint(layout)
            ),
        ));
    }
    let text = manifest(&relay, origins);
    let mut files: Vec<(&str, PathBuf, String)> = targets
        .iter()
        .map(|(name, dir)| (name.as_str(), manifest_path(dir), text.clone()))
        .collect();
    if firefox {
        files.push((
            "Firefox",
            devtab_companion_api::firefox::manifest_file(layout),
            crate::install::firefox_manifest(&relay),
        ));
    }
    let mut written = Vec::new();
    for (name, path, text) in files {
        if dry_run {
            println!(
                "   would write {} ({name}):\n{}",
                layout.display(&path),
                indent(&text)
            );
        } else {
            write_file(&path, &text, 0o644).map_err(|e| {
                fail(
                    EXIT_FAILED,
                    format!("cannot write {}: {e}", layout.display(&path)),
                )
            })?;
            println!("   wrote {} ({name})", layout.display(&path));
            written.push(path);
        }
    }
    if !dry_run {
        let mut host = read_host_config(layout);
        host.allowed_origins = origins.to_vec();
        for p in written {
            if !host.manifests.contains(&p) {
                host.manifests.push(p);
            }
        }
        save_host_config(layout, &host)?;
        println!("   allowed: {}", origins.join(", "));
        if firefox {
            println!(
                "   allowed in Firefox: {}",
                devtab_companion_api::firefox::EXTENSION_ID
            );
        }
    }
    if firefox && devtab_companion_api::firefox::from_snap(&layout.home) {
        println!("   {}", crate::install::SNAP_FIREFOX_IS_ASKED);
    }
    if dirs.is_empty()
        && let Some(hint) = crate::install::sandboxed_firefox_hint(layout)
    {
        println!("   {hint}");
    }
    Ok(())
}

pub(crate) fn save_host_config(layout: &Layout, host: &HostConfig) -> Done {
    let text = toml::to_string_pretty(host).map_err(|e| fail(EXIT_FAILED, e.to_string()))?;
    write_file(
        &layout.host_config(),
        &format!("# Written by `devtab install-host`.\n{text}"),
        0o600,
    )
    .map_err(|e| fail(EXIT_FAILED, format!("cannot write host.toml: {e}")))
}

/// `devtab install-host --remove`, also step 4 of `uninstall`: every manifest `host.toml` names, and `host.toml`.
/// Says each it removes (or would); returns how many.
pub(crate) fn remove_host(layout: &Layout, dry_run: bool) -> usize {
    let host = read_host_config(layout);
    #[cfg(windows)]
    crate::windows::remove_registry_keys(&host, dry_run);
    let mut removed = 0;
    for path in &host.manifests {
        let ours = path.file_name().is_some_and(|n| {
            n == format!("{}.json", devtab_companion_api::NATIVE_HOST_NAME).as_str()
        });
        if !ours {
            continue;
        }
        if dry_run {
            println!("would remove {}", layout.display(path));
            removed += 1;
        } else if std::fs::remove_file(path).is_ok() {
            println!("removed {}", layout.display(path));
            removed += 1;
            if crate::install::is_firefox_manifest(layout, path) {
                crate::install::remove_empty_firefox_folders(path);
            }
        }
    }
    if !dry_run {
        let _ = std::fs::remove_file(layout.host_config());
    }
    removed
}

fn install_host(layout: &Layout, a: &InstallHostArgs) -> Done {
    if a.remove {
        remove_host(layout, a.dry_run);
        return Ok(());
    }
    #[cfg(feature = "dev")]
    let dev = a.dev;
    #[cfg(not(feature = "dev"))]
    let dev = false;
    let store = devtab_companion_api::store::ids();
    let given = match (&a.extension_id, dev) {
        (Some(id), _) if dev || store.contains(id) => {
            Some(origin_for(id).map_err(|m| fail(EXIT_USAGE, m))?)
        }
        (Some(_), _) => {
            return Err(fail(
                EXIT_USAGE,
                "an extension id is a development id: add --dev",
            ));
        }
        (None, _) if store.is_empty() => {
            return Err(fail(
                EXIT_USAGE,
                "the extension's store id does not exist yet: use --dev --extension-id <id> with the development build",
            ));
        }
        (None, _) => None,
    };
    let origins = origins_to_allow(layout, given.as_deref());
    register_host(layout, &origins, &a.browser_dir, a.dry_run, true)
}

/// Starts the menu bar program too when its agent is loaded and it is not running (after its Quit); nothing when it
/// is off. Linux and Windows: whenever the autostart entry exists, the system's login-time off switch or not (one rule
/// for both: `registered`, not `starts()`).
fn start_menu_bar(layout: &Layout, uid: u32) {
    #[cfg(not(target_os = "macos"))]
    {
        let _ = uid;
        if let Some(program) = menu_bar_program(layout)
            && devtab_companion_api::autostart::os::read(layout, &program).registered
            && !menu_bar_running(layout, &to_its_end)
        {
            end_menu_bar_quit(layout);
            spawn_menu_bar(layout, &program);
        }
    }
    #[cfg(target_os = "macos")]
    if launchctl_loaded(layout, MENU_BAR_LAUNCHD_LABEL) == Some(true) {
        end_menu_bar_quit(layout);
        let _ = run_service(
            uid,
            ServiceAction::Start,
            MENU_BAR_LAUNCHD_LABEL,
            Path::new(""),
        );
    }
}

/// After an update (`devtab update apply`): the menu bar program that runs is started again on its new file — on macOS
/// its agent restarted when it is loaded (`launchctl kickstart -k`), on Linux and Windows the running program ended and
/// started again. Nothing when it is off or does not run. Every other program is run by `run`.
pub(crate) fn restart_menu_bar(layout: &Layout, run: RunProgram<'_>) {
    #[cfg(target_os = "macos")]
    if let Some(uid) = uid(layout) {
        let agent =
            |action| run_service_by(uid, action, MENU_BAR_LAUNCHD_LABEL, Path::new(""), run);
        if agent(ServiceAction::Loaded).is_ok_and(|loaded| loaded) {
            let _ = agent(ServiceAction::Restart);
        }
    }
    #[cfg(not(target_os = "macos"))]
    if menu_bar_running(layout, run)
        && let Some(program) = menu_bar_program(layout)
    {
        stop_menu_bar(layout, &program, run);
        spawn_menu_bar(layout, &program);
    }
}

/// Before the service manager is asked to start the menu bar program on purpose (`devtab menubar on`, `devtab
/// start`), and when it is taken off: the person's Quit is over. On Windows its file (`Layout::menu_bar_stop_marker`)
/// keeps the task's repetition from starting the program again for the rest of the sign-in.
fn end_menu_bar_quit(layout: &Layout) {
    let _ = std::fs::remove_file(layout.menu_bar_stop_marker());
}

/// Before the service manager is asked to start the supervisor on purpose: a stop the person asked for is over. The
/// file `devtab stop` left (`Layout::stop_marker`) keeps the Task Scheduler's repetition from starting the supervisor
/// again on Windows, and the supervisor would end at once while it is there.
pub(crate) fn end_stop(layout: &Layout) {
    let _ = std::fs::remove_file(layout.stop_marker());
}

fn start(layout: &Layout) -> Done {
    if admin(layout, &AdminRequest::Status).is_ok() {
        println!("The companion is already running.");
        if let Some(uid) = uid(layout) {
            start_menu_bar(layout, uid);
        }
        return Ok(());
    }
    let uid = uid(layout).ok_or_else(|| fail(EXIT_FAILED, "the home folder cannot be read"))?;
    end_stop(layout);
    if !run_service(uid, ServiceAction::Start, LAUNCHD_LABEL, Path::new(""))? {
        return Err(fail(
            EXIT_FAILED,
            format!(
                "{SERVICE_MANAGER_NAME} did not start the companion: is it set up? run `devtab init`"
            ),
        ));
    }
    if wait_for_companion(layout, Duration::from_secs(10)) {
        println!("The companion is running.");
        start_menu_bar(layout, uid);
        Ok(())
    } else {
        Err(fail(
            EXIT_FAILED,
            "the companion did not answer in 10 seconds; see `devtab doctor`",
        ))
    }
}

fn stop(layout: &Layout) -> Done {
    admin(layout, &AdminRequest::Stop)?;
    if gone(layout) {
        println!("The companion stopped. Start it again with `devtab start`.");
        Ok(())
    } else {
        Err(fail(EXIT_FAILED, "the companion is still answering"))
    }
}

fn menubar(layout: &Layout, a: &MenubarArgs) -> Done {
    match &a.command {
        MenubarCommand::On(s) => menubar_on(layout, s.dry_run),
        MenubarCommand::Off(s) => menubar_off(layout, s.dry_run),
        MenubarCommand::Status => {
            menubar_status(layout);
            Ok(())
        }
        MenubarCommand::Autostart(s) => menubar_autostart(layout, s.state),
    }
}

/// `devtab menubar on`, also step 2 of `init`: on macOS the launchd agent ([`menubar_on_agent`]); on Linux and
/// Windows the autostart entry ([`menubar_on_entry`]).
fn menubar_on(layout: &Layout, dry_run: bool) -> Done {
    #[cfg(target_os = "macos")]
    {
        menubar_on_agent(layout, dry_run)
    }
    #[cfg(not(target_os = "macos"))]
    {
        menubar_on_entry(layout, dry_run)
    }
}

/// `devtab menubar off`, also step 2 of `uninstall`.
pub(crate) fn menubar_off(layout: &Layout, dry_run: bool) -> Done {
    #[cfg(target_os = "macos")]
    {
        menubar_off_agent(layout, dry_run, true)
    }
    #[cfg(not(target_os = "macos"))]
    {
        menubar_off_entry(layout, dry_run)
    }
}

/// `devtab menubar autostart [on|off|status]`: Settings' "Start at login" — the person's own choice, which also
/// clears an off switch of the system's list (Windows Startup apps, the desktop's `Hidden`, launchd's disabled).
fn menubar_autostart(layout: &Layout, state: Option<AutostartState>) -> Done {
    use devtab_companion_api::autostart::os;
    let program = menu_bar_program(layout).ok_or_else(|| fail(EXIT_FAILED, MENU_BAR_MISSING))?;
    let on = match state {
        None | Some(AutostartState::Status) => {
            println!(
                "Start at login: {} ({})",
                os::read(layout, &program).words(),
                os::place(layout)
            );
            return Ok(());
        }
        Some(AutostartState::On) => true,
        Some(AutostartState::Off) => false,
    };
    os::write(layout, &program, on, true).map_err(|e| fail(EXIT_FAILED, e))?;
    println!(
        "Start at login: {} ({}). The program now running is left as it is.",
        os::read(layout, &program).words(),
        os::place(layout)
    );
    Ok(())
}

/// Whether a menu bar program of this user runs (Linux: `pgrep`; Windows: the lock `run\\menubar.lock` is held — a
/// running program keeps it locked for its whole life, `startup::start` of `devtab-menubar`).
#[cfg(not(target_os = "macos"))]
fn menu_bar_running(layout: &Layout, run: RunProgram<'_>) -> bool {
    #[cfg(target_os = "linux")]
    {
        let _ = layout;
        run(std::process::Command::new("pgrep")
            .args(["-x", "-u", &uid_string(), "devtab-menubar"])
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null()))
        .is_ok_and(|s| s.success())
    }
    #[cfg(windows)]
    {
        let _ = run;
        // Opened for reading only, never created: no file, no program. Its lock is released with the handle.
        std::fs::File::open(layout.menu_bar_lock())
            .is_ok_and(|f| matches!(f.try_lock(), Err(std::fs::TryLockError::WouldBlock)))
    }
}

#[cfg(target_os = "linux")]
fn uid_string() -> String {
    std::env::var_os("HOME")
        .and_then(|h| devtab_companion_api::platform::user_id(Path::new(&h)))
        .map_or_else(|| "0".to_owned(), |u| u.to_string())
}

/// Ends the running menu bar program (Linux: SIGTERM, then a wait of up to 3 seconds; Windows: its `--quit`).
#[cfg(not(target_os = "macos"))]
fn stop_menu_bar(layout: &Layout, program: &Path, run: RunProgram<'_>) {
    #[cfg(target_os = "linux")]
    {
        let _ = program;
        let _ = run(std::process::Command::new("pkill").args([
            "-x",
            "-u",
            &uid_string(),
            "devtab-menubar",
        ]));
        let deadline = Instant::now() + Duration::from_secs(3);
        while menu_bar_running(layout, run) && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(100));
        }
    }
    #[cfg(windows)]
    {
        let _ = layout;
        if crate::windows::quit_menu_bar(program, run) == crate::windows::MenuBarQuit::StillRunning
        {
            println!("   the menu bar program did not quit within 5 seconds");
        }
    }
}

/// Starts the menu bar program, apart from this command (Linux: its own process group, stderr into its log;
/// Windows: detached). With `--from-task` on Windows, so that one running already makes it end saying nothing, as
/// `--autostart` does, but without its log saying "started at login".
#[cfg(not(target_os = "macos"))]
fn spawn_menu_bar(layout: &Layout, program: &Path) {
    let mut cmd = std::process::Command::new(program);
    cmd.stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null());
    #[cfg(target_os = "linux")]
    {
        use std::os::unix::process::CommandExt as _;
        cmd.process_group(0);
        match prepare_menu_bar_stderr_log(layout) {
            Ok(()) => match std::fs::OpenOptions::new()
                .append(true)
                .open(layout.menu_bar_stderr_log())
            {
                Ok(f) => cmd.stderr(f),
                Err(_) => cmd.stderr(std::process::Stdio::null()),
            },
            Err(_) => cmd.stderr(std::process::Stdio::null()),
        };
    }
    #[cfg(windows)]
    {
        use std::os::windows::io::AsHandle as _;
        use std::os::windows::process::CommandExt as _;
        let _ = layout;
        // Windows passes a child every inheritable handle of its parent, whatever its own three are. This process's
        // standard handles — a pipe when `devtab init` is read by another program — would stay open in the tray
        // program for as long as it runs, and the reader would never see the end. The tray program gets none of
        // them; a child started later with inherited standard handles still gets them (the standard library passes
        // copies of its own).
        devtab_fds::mark_not_inherited(std::io::stdin().as_handle());
        devtab_fds::mark_not_inherited(std::io::stdout().as_handle());
        devtab_fds::mark_not_inherited(std::io::stderr().as_handle());
        devtab_fds::mark_all_above_stderr_close_on_exec();
        // DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP
        cmd.creation_flags(0x0000_0008 | 0x0000_0200)
            .arg("--from-task")
            .stderr(std::process::Stdio::null());
    }
    if let Err(e) = cmd.spawn() {
        println!("   {} cannot be started: {e}", layout.display(program));
    }
}

/// Whether the agent of an earlier install is there: the `systemd --user` unit (Linux) or the Task Scheduler's task
/// (Windows) that started the program before its autostart entry.
#[cfg(not(target_os = "macos"))]
fn menu_bar_old_agent(layout: &Layout) -> bool {
    layout.menu_bar_agent_plist().is_file()
        || launchctl_loaded(layout, MENU_BAR_LAUNCHD_LABEL) == Some(true)
}

/// `devtab menubar on` on Linux and Windows: takes away the agent of an earlier install (the unit, the task), writes
/// the autostart entry — kept off when the person turned it off in the system's list — and starts the program now
/// (a running one ends first, so that a newly installed one takes over).
#[cfg(not(target_os = "macos"))]
fn menubar_on_entry(layout: &Layout, dry_run: bool) -> Done {
    use devtab_companion_api::autostart::os;
    let program = menu_bar_program(layout).ok_or_else(|| fail(EXIT_FAILED, MENU_BAR_MISSING))?;
    #[cfg(windows)]
    if !crate::windows::menu_bar_knows_task_keys(&program) {
        return Err(fail(EXIT_FAILED, menu_bar_too_old(layout, &program)));
    }
    #[cfg(target_os = "linux")]
    if let Some(missing) = crate::install::menu_bar_missing_libraries(&program) {
        return Err(fail(EXIT_FAILED, missing));
    }
    // A dry run asks the service manager nothing: the agent file alone says whether there is one.
    let old = if dry_run {
        layout.menu_bar_agent_plist().is_file()
    } else {
        menu_bar_old_agent(layout)
    };
    if dry_run {
        if old {
            println!(
                "   would take away the {SERVICE_MANAGER_NAME} agent of an earlier install: {}",
                layout.display(&layout.menu_bar_agent_plist())
            );
        }
        println!("   would write the autostart entry {}", os::place(layout));
        println!("   would start {}", layout.display(&program));
        return Ok(());
    }
    if old {
        println!(
            "   the {SERVICE_MANAGER_NAME} agent of an earlier install is taken away (the autostart entry starts \
             the program now)"
        );
        menubar_off_agent(layout, false, false)?;
    }
    os::write(layout, &program, true, false).map_err(|e| {
        fail(
            EXIT_FAILED,
            format!(
                "cannot write the autostart entry {}: {e}",
                os::place(layout)
            ),
        )
    })?;
    println!(
        "   start at login: {} ({})",
        os::read(layout, &program).words(),
        os::place(layout)
    );
    end_menu_bar_quit(layout);
    #[cfg(windows)]
    crate::windows::note_app_user_model_ids(&crate::windows::app_user_model_ids_note(layout));
    stop_menu_bar(layout, &program, &to_its_end);
    spawn_menu_bar(layout, &program);
    #[cfg(windows)]
    let place = crate::windows::tray_place_words(true);
    #[cfg(not(windows))]
    let place = format!("the icon is in the {MENU_BAR_PLACE}");
    println!("   started; {place}");
    println!("   To undo: devtab menubar off");
    Ok(())
}

/// `devtab menubar off` on Linux and Windows: the program ends, its autostart entry goes, and so does the agent of an
/// earlier install if one is left.
#[cfg(not(target_os = "macos"))]
fn menubar_off_entry(layout: &Layout, dry_run: bool) -> Done {
    use devtab_companion_api::autostart::os;
    let program = menu_bar_program(layout);
    let old = menu_bar_old_agent(layout);
    if dry_run {
        if old {
            println!(
                "would take away the {SERVICE_MANAGER_NAME} agent of an earlier install: {}",
                layout.display(&layout.menu_bar_agent_plist())
            );
        }
        println!(
            "would end the menu bar program and remove {}",
            os::place(layout)
        );
        return Ok(());
    }
    if let Some(p) = &program {
        stop_menu_bar(layout, p, &to_its_end);
    }
    if old {
        menubar_off_agent(layout, false, false)?;
    } else {
        #[cfg(windows)]
        crate::windows::remove_app_user_model_id(
            false,
            &crate::windows::app_user_model_ids_note(layout),
        );
    }
    end_menu_bar_quit(layout);
    os::write(
        layout,
        program.as_deref().unwrap_or(Path::new("")),
        false,
        false,
    )
    .map_err(|e| {
        fail(
            EXIT_FAILED,
            format!("cannot remove {}: {e}", os::place(layout)),
        )
    })?;
    println!(
        "The menu bar program is off: its icon is gone from the {MENU_BAR_PLACE}, and it does not start at login. \
         To undo: devtab menubar on"
    );
    Ok(())
}

/// `devtab menubar on` on macOS: writes the launchd agent dev.devtab.menubar for the program inside `DevTab.Dev
/// Companion.app` and loads it, which starts the program now and at every login; loaded already, it is started
/// again (a new build takes over). Start at login turned off (`launchctl disable`, Settings) stays off: launchd
/// loads no disabled agent, so the program is started for this session alone. Before the autostart entries the
/// same code wrote the `systemd --user` unit (Linux) and the Task Scheduler's task (Windows); there it is left unused.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn menubar_on_agent(layout: &Layout, dry_run: bool) -> Done {
    let program = menu_bar_program(layout).ok_or_else(|| fail(EXIT_FAILED, MENU_BAR_MISSING))?;
    // Windows: no task for a program of an older build, which would end at each of its starts (`--from-task`).
    #[cfg(windows)]
    if !crate::windows::menu_bar_knows_task_keys(&program) {
        return Err(fail(EXIT_FAILED, menu_bar_too_old(layout, &program)));
    }
    // Linux: a program the system lacks a library for ends at once; its unit would be "loaded" and the icon never show.
    #[cfg(target_os = "linux")]
    if let Some(missing) = crate::install::menu_bar_missing_libraries(&program) {
        return Err(fail(EXIT_FAILED, missing));
    }
    let path = layout.menu_bar_agent_plist();
    let text = menu_bar_plist(layout, &program);
    let uid = uid(layout).ok_or_else(|| fail(EXIT_FAILED, "the home folder cannot be read"))?;
    let load = service_line(
        layout,
        uid,
        ServiceAction::Load,
        MENU_BAR_LAUNCHD_LABEL,
        &path,
    );
    if dry_run {
        println!(
            "   would write {}:\n{}",
            layout.display(&path),
            indent(&text)
        );
        println!("   would run: {load}");
        return Ok(());
    }
    write_file(&path, &text, 0o644)
        .map_err(|e| fail(EXIT_FAILED, format!("cannot write the agent file: {e}")))?;
    println!("   wrote {}", layout.display(&path));
    end_menu_bar_quit(layout);
    #[cfg(target_os = "macos")]
    if devtab_companion_api::autostart::os::read(layout, &program).blocked {
        let _ = prepare_menu_bar_stderr_log(layout);
        let started = std::process::Command::new(&program)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .is_ok();
        println!(
            "   start at login is off (launchctl disable; Settings or `devtab menubar autostart on` turns it on): \
             {}",
            if started {
                "the program is started for this session"
            } else {
                "the program cannot be started"
            }
        );
        println!("   To undo: devtab menubar off");
        return Ok(());
    }
    // launchd would create the file of the program's stderr world-readable; `devtab doctor` names such a log.
    let _ = prepare_menu_bar_stderr_log(layout);
    // Before the program runs: it makes the key of its notifications' name, and the one above it when no program
    // had a name there.
    #[cfg(windows)]
    crate::windows::note_app_user_model_ids(&crate::windows::app_user_model_ids_note(layout));
    if launchctl_loaded(layout, MENU_BAR_LAUNCHD_LABEL) == Some(true) {
        reload_agent_files();
        let again = !agent_is(MENU_BAR_LAUNCHD_LABEL, &text);
        // Windows: the running program quits first, its icon with it, and the task only starts it; the task is ended
        // and started when it did not quit (an older build has nothing to ask).
        #[cfg(windows)]
        let quit = crate::windows::quit_menu_bar(&program, &to_its_end)
            == crate::windows::MenuBarQuit::Quit;
        #[cfg(not(windows))]
        let quit = false;
        let action = if quit {
            ServiceAction::Start
        } else {
            ServiceAction::Restart
        };
        run_service(uid, action, MENU_BAR_LAUNCHD_LABEL, &path)?;
        // A task of another build is registered again: the program just started stays its instance (its start then
        // is dropped).
        if again && !run_service(uid, ServiceAction::Load, MENU_BAR_LAUNCHD_LABEL, &path)? {
            return Err(fail(EXIT_FAILED, format!("{} failed", loaded_words(&load))));
        }
        if again {
            println!(
                "   already loaded in {SERVICE_MANAGER_NAME}, registered again (its definition was another \
                 build's): started again"
            );
        } else {
            println!("   already loaded in {SERVICE_MANAGER_NAME}: started again");
        }
    } else if run_service(uid, ServiceAction::Load, MENU_BAR_LAUNCHD_LABEL, &path)? {
        #[cfg(windows)]
        let place = crate::windows::tray_place_words(true);
        #[cfg(not(windows))]
        let place = format!("the icon is in the {MENU_BAR_PLACE}");
        println!("   loaded: {}; {place}", loaded_words(&load));
    } else {
        return Err(fail(
            EXIT_FAILED,
            format!(
                "{} failed; is this a graphical session? (`devtab menubar status`)",
                loaded_words(&load)
            ),
        ));
    }
    println!("   To undo: devtab menubar off");
    Ok(())
}

/// What `devtab menubar on` says of a tray program of an older build (Windows), and registers nothing for it: a Run
/// value written earlier, which would start that program at each sign-in only for it to end at once, is taken away.
#[cfg(windows)]
fn menu_bar_too_old(layout: &Layout, program: &Path) -> String {
    use devtab_companion_api::autostart::os;
    let earlier = if os::read(layout, program).registered {
        match os::write(layout, program, false, false) {
            Ok(()) => format!(
                "Nothing was registered, and the Run value written earlier ({}) was taken away",
                os::place(layout)
            ),
            Err(e) => format!(
                "Nothing was registered; the Run value written earlier ({}) stays and still starts it at sign-in, \
                 it cannot be taken away: {e}",
                os::place(layout)
            ),
        }
    } else {
        "Nothing was registered".to_owned()
    };
    format!(
        "{} is of an older build: it knows neither `--autostart` nor `--quit`, which its Run value and `devtab \
         menubar off` give it, and at each sign-in it would end at once. {earlier}; install the tray program of this \
         build (packaging\\install-dev.ps1), then run `devtab menubar on` again",
        layout.display(program)
    )
}

/// `devtab menubar off` on macOS, and the agent of an earlier install on Linux and Windows: unloads the agent (the
/// program ends) and removes its file; on Windows also the name its notifications came under
/// (`windows::remove_app_user_model_id`). `say`: the command's own words (not when it takes away an older agent).
fn menubar_off_agent(layout: &Layout, dry_run: bool, say: bool) -> Done {
    let path = layout.menu_bar_agent_plist();
    let uid = uid(layout).ok_or_else(|| fail(EXIT_FAILED, "the home folder cannot be read"))?;
    let target = service_line(
        layout,
        uid,
        ServiceAction::Unload,
        MENU_BAR_LAUNCHD_LABEL,
        &path,
    );
    let loaded = launchctl_loaded(layout, MENU_BAR_LAUNCHD_LABEL) == Some(true);
    let there = path.is_file();
    #[cfg(windows)]
    crate::windows::remove_app_user_model_id(
        dry_run,
        &crate::windows::app_user_model_ids_note(layout),
    );
    if !loaded && !there {
        if say {
            println!("The menu bar program is off already.");
        }
        return Ok(());
    }
    if dry_run {
        #[cfg(windows)]
        if let Some(program) = menu_bar_program(layout) {
            println!("would run: {} --quit", layout.display(&program));
        }
        if loaded {
            println!("would run: {target}");
        }
        if there {
            println!("would remove {}", layout.display(&path));
        }
        return Ok(());
    }
    // Windows: the program quits first, its icon with it (`/end` would leave the icon until the pointer passes over
    // it); ending the task stays the fallback.
    #[cfg(windows)]
    if let Some(program) = menu_bar_program(layout)
        && crate::windows::quit_menu_bar(&program, &to_its_end)
            == crate::windows::MenuBarQuit::StillRunning
    {
        println!("The menu bar program did not quit within 5 seconds: it is ended.");
    }
    end_menu_bar_quit(layout);
    if loaded && !run_service(uid, ServiceAction::Unload, MENU_BAR_LAUNCHD_LABEL, &path)? {
        return Err(fail(EXIT_FAILED, format!("{target} failed")));
    }
    if there {
        std::fs::remove_file(&path).map_err(|e| {
            fail(
                EXIT_FAILED,
                format!("cannot remove {}: {e}", layout.display(&path)),
            )
        })?;
    }
    if say {
        println!(
            "The menu bar program is off: its icon is gone from the {MENU_BAR_PLACE}, and it does not start at \
             login. To undo: devtab menubar on"
        );
    }
    Ok(())
}

/// `devtab menubar status`.
fn menubar_status(layout: &Layout) {
    if let Some(program) = menu_bar_program(layout) {
        use devtab_companion_api::autostart::os;
        println!(
            "autostart    {} ({})",
            os::read(layout, &program).words(),
            os::place(layout)
        );
    }
    let path = layout.menu_bar_agent_plist();
    let there = path.is_file();
    // Linux and Windows: the agent is an earlier install's, which `devtab menubar on` takes away.
    #[cfg(not(target_os = "macos"))]
    if !there && launchctl_loaded(layout, MENU_BAR_LAUNCHD_LABEL) != Some(true) {
        menubar_status_rest(layout);
        return;
    }
    #[cfg(not(target_os = "macos"))]
    println!(
        "earlier      an agent of an earlier install is left: `devtab menubar on` takes it away"
    );
    println!(
        "agent file   {}",
        if there {
            layout.display(&path)
        } else {
            "not there (off: `devtab menubar on`)".to_owned()
        }
    );
    let (manager, loaded, not_loaded) = MENU_BAR_LOADED;
    println!(
        "{manager:<13}{}",
        match launchctl_loaded(layout, MENU_BAR_LAUNCHD_LABEL) {
            Some(true) => format!("{MENU_BAR_LAUNCHD_LABEL} {loaded}"),
            Some(false) => format!("{MENU_BAR_LAUNCHD_LABEL} {not_loaded}"),
            None => format!("{SERVICE_TOOL} cannot be run"),
        }
    );
    menubar_status_rest(layout);
}

/// The lines of `devtab menubar status` after the agent's.
fn menubar_status_rest(layout: &Layout) {
    println!(
        "program      {}",
        menu_bar_program(layout).map_or_else(
            || format!("not found: {MENU_BAR_MISSING}"),
            |p| layout.display(&p)
        )
    );
    #[cfg(target_os = "linux")]
    if let Some(missing) =
        menu_bar_program(layout).and_then(|p| crate::install::menu_bar_missing_libraries(&p))
    {
        println!("libraries    {missing}");
    }
    #[cfg(windows)]
    println!(
        "icon         {}",
        crate::windows::tray_place_words(menu_bar_running(layout, &to_its_end))
    );
    #[cfg(target_os = "linux")]
    for line in linux_desktop_lines() {
        println!("{line}");
    }
    for line in menu_bar_shortcuts(layout) {
        println!("shortcut     {line}");
    }
    println!("tray icon    {}", menu_bar_tray_icon(layout));
}

/// The tray icon setting of the menu bar program's settings file, in words.
fn menu_bar_tray_icon(layout: &Layout) -> String {
    use devtab_companion_api::menubar::{MenuBarSettings, System, TrayIconStyle};
    let Ok(settings) = MenuBarSettings::read(&layout.menu_bar_settings()) else {
        return "Automatic, the default (the settings file cannot be read)".to_owned();
    };
    let chosen = settings.tray_icon;
    match chosen.on(System::CURRENT) {
        TrayIconStyle::Auto if chosen != TrayIconStyle::Auto => format!(
            "Automatic ({} is not offered on {}; Settings chooses another)",
            chosen.label(),
            System::CURRENT.name()
        ),
        TrayIconStyle::Auto => "Automatic, the default (Settings › Tray icon)".to_owned(),
        style => format!("{} (chosen in Settings)", style.label()),
    }
}

/// What the desktop lets the menu bar program do on Linux: whether a `StatusNotifierItem` host is on the session's
/// D-Bus (asked with `busctl --user`, systemd's own client: without a host — plain GNOME — the icon cannot show), and
/// whether the session is Wayland, where a program gets no system-wide shortcut.
#[cfg(target_os = "linux")]
fn linux_desktop_lines() -> Vec<String> {
    let host = std::process::Command::new("busctl")
        .args([
            "--user",
            "call",
            "org.freedesktop.DBus",
            "/org/freedesktop/DBus",
            "org.freedesktop.DBus",
            "NameHasOwner",
            "s",
            "org.kde.StatusNotifierWatcher",
        ])
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_owned());
    let tray = match host.as_deref() {
        Some("b true") => "a StatusNotifierItem host is running: the icon can show".to_owned(),
        Some("b false") => "no StatusNotifierItem host on this desktop: the icon does not show (on GNOME, the \
                            AppIndicator extension shows it; the menu bar program runs without its icon)"
            .to_owned(),
        _ => "whether this desktop shows the icon cannot be asked (`busctl --user`, no session bus?)".to_owned(),
    };
    let set = |name: &str| std::env::var_os(name).is_some_and(|d| !d.is_empty());
    // The same order as GPUI's: Wayland when it names one, then X11.
    let session = if set("WAYLAND_DISPLAY") {
        "Wayland: the shortcuts below are not registered (Wayland gives a program no system-wide shortcut)"
    } else if set("DISPLAY") {
        "X11: the shortcuts below can be registered"
    } else {
        "no display in this terminal: in an X11 session the shortcuts below are registered, in a Wayland one not"
    };
    vec![
        format!("tray         {tray}"),
        format!("session      {session}"),
    ]
}

/// The menu bar program's shortcuts (Open File, New Scratch) as its settings file sets them, in words, one line each.
fn menu_bar_shortcuts(layout: &Layout) -> Vec<String> {
    use devtab_companion_api::menubar::{MenuBarSettings, Shortcut, ShortcutAction};
    let file = layout.display(&layout.menu_bar_settings());
    let settings = match MenuBarSettings::read(&layout.menu_bar_settings()) {
        Ok(settings) => settings,
        Err(e) => {
            return vec![format!(
                "the defaults, because {file} cannot be read: {}",
                e.0
            )];
        }
    };
    ShortcutAction::ALL
        .iter()
        .map(|&action| {
            let label = action.label();
            let line = match settings.shortcut(action) {
                Shortcut::Default => {
                    let chord = action.default_chord();
                    format!("{} ({chord}), the default: {label}", chord.symbols())
                }
                Shortcut::Set(chord) => format!("{} ({chord}): {label}", chord.symbols()),
                Shortcut::Off => format!("none (cleared in Settings): {label}"),
                Shortcut::Unreadable(raw) => {
                    let why = settings
                        .shortcut(action)
                        .problem()
                        .map_or_default(|why| format!(" ({why})"));
                    format!(
                        "none: {raw:?} in {file} is not a shortcut{why} (Settings records one): {label}"
                    )
                }
            };
            let shadowed = settings
                .shortcut(action)
                .effective(action.default_chord())
                .is_some()
                && settings.effective(action).is_none();
            if shadowed {
                format!("{line} — not active: an action above has the same shortcut")
            } else {
                line
            }
        })
        .collect()
}

#[allow(clippy::unnecessary_wraps)] // every command returns `Done`
fn about(layout: &Layout, a: &AboutArgs) -> Done {
    println!(
        "devtab {COMPANION_VERSION} (DevTab.Dev companion; it writes files only in writable projects)"
    );
    println!(
        "  Licensed under the Fair Core License, Version 1.0, ALv2 Future License (FCL-1.0-ALv2): LICENSE.md of the"
    );
    println!("  companion's repository; `devtab about --licence` prints it.");
    println!("openidea-server {SERVER_VERSION}, inside devtabd, built from {UPSTREAM_REPOSITORY}");
    println!("  at commit {UPSTREAM_COMMIT}");
    println!(
        "  OpenIDEA's server, licensed under the Apache License 2.0; `devtab about --licence` prints the licence"
    );
    println!("  and its NOTICE (also in licenses/openidea-server/ of the companion's repository).");
    println!(
        "  Parts of the server's file watching are built into the companion's own code, changed (crates/devtab-watch)."
    );
    println!("state folder: {}", layout.display(&layout.root));
    // The product's links, those the build has (`devtab_companion_api::links`): what the menu bar's "Website",
    // "Source on GitHub" and "Report a Problem" open, and the release of this version, with its notes.
    let links = devtab_companion_api::links::Links::built();
    for (name, link) in [
        ("website", links.site.map(str::to_owned)),
        ("source on GitHub", links.source.map(str::to_owned)),
        (
            "what's new in this version",
            links.release(COMPANION_VERSION),
        ),
        ("report a problem", links.issues.map(str::to_owned)),
    ] {
        if let Some(link) = link {
            println!("{name}: {link}");
        }
    }
    if a.licence {
        println!("\n{COMPANION_LICENSE}");
        println!("\nopenidea-server:\n\n{SERVER_NOTICE}\n{SERVER_LICENSE}");
        println!(
            "The notices of the third-party parts built into the server (not printed here): {SERVER_THIRD_PARTY} in {} and in licenses/openidea-server/ of the companion's repository.",
            layout.display(&layout.bin().join("licenses/openidea-server"))
        );
    }
    Ok(())
}

#[allow(clippy::unnecessary_wraps)] // every command returns `Done`
fn shell_integration(a: &crate::cli::ShellIntegrationArgs) -> Done {
    use devtab_companion_api::shell_marks::MarkedShell as Marks;
    let shell = match a.shell {
        crate::cli::MarkedShell::Bash => Marks::Bash,
        crate::cli::MarkedShell::Zsh => Marks::Zsh,
        crate::cli::MarkedShell::Fish => Marks::Fish,
        crate::cli::MarkedShell::Pwsh => Marks::Pwsh,
    };
    print!("{}", shell.marks());
    Ok(())
}

#[allow(clippy::unnecessary_wraps)] // every command returns `Done`
fn completions(a: &CompletionsArgs) -> Done {
    let mut cmd = crate::cli::command();
    let mut out = std::io::stdout();
    let shell = match a.shell {
        Shell::Bash => clap_complete::Shell::Bash,
        Shell::Zsh => clap_complete::Shell::Zsh,
        Shell::Fish => clap_complete::Shell::Fish,
    };
    clap_complete::generate(shell, &mut cmd, "devtab", &mut out);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use devtab_companion_api::admin::{
        HistoryGapCounts, HistoryReportBatches, HistoryReportChanges, HistoryReportGaps,
        HistoryReportProject, HistoryReportRule, HistoryReportShown, HistoryWatch,
    };

    fn project(
        id: &str,
        path: &str,
        sessions: u64,
        holes: u64,
        removed: bool,
    ) -> HistoryReportProject {
        HistoryReportProject {
            id: id.to_owned(),
            display_path: Some(path.to_owned()),
            removed,
            sessions,
            hole_sessions: holes,
            running_hole_sessions: 0,
            gaps: HistoryReportGaps::default(),
            changes: HistoryReportChanges::default(),
            batches: HistoryReportBatches::default(),
        }
    }

    #[test]
    #[allow(clippy::too_many_lines)] // one example report, whole
    fn the_history_report_prints_its_counts_in_columns() {
        let gap = |count, with_changes, ms, longest_ms, paths| HistoryGapCounts {
            count,
            with_changes,
            ms,
            longest_ms,
            paths,
            not_kept: 0,
            unchecked: 0,
        };
        let shown = HistoryReportShown {
            version: 1,
            since: "2026-12-20".into(),
            until: "2027-01-25".into(),
            began_ms: 1_797_724_800_000,
            rule: HistoryReportRule { window_days: 90 },
            watch: HistoryWatch::Own,
            sessions: 37,
            hole_sessions: 3,
            running_hole_sessions: 2,
            starts: 14,
            gaps: HistoryReportGaps {
                stopped: gap(9, 0, 266_400_000, 50_520_000, 0),
                not_stopped: gap(4, 1, 108_000_000, 47_100_000, 3),
                unknown: gap(1, 0, 7_800_000, 7_800_000, 0),
                lost_events: gap(2, 1, 600_000, 540_000, 4),
                ..HistoryReportGaps::default()
            },
            changes: HistoryReportChanges {
                recorded: 1204,
                no_room: 1,
                failed: 0,
            },
            batches: HistoryReportBatches {
                count: 4210,
                over400: 3,
                over500: 1,
                server_left_out: 120,
                without_point: 5,
                dropped: 0,
                dropped_paths: 0,
            },
            projects: vec![
                project("p_abcdefgh23", "~/code/app", 30, 1, false),
                project("p_k2m4n6p7q2", "~/code/lib", 7, 0, false),
                project("p_z5y4x7w6v5", "~/old/tool", 0, 0, true),
            ],
        };
        let lines = history_report_lines(&shown, false);
        let text = lines.join("\n");
        for want in [
            "History report, 2026-12-20 – 2027-01-25 (UTC). Counting began 2026-12-20; the last 90 days are kept.",
            "Sessions with a hole: 3 of 37 (while the companion was running: 2)",
            "  A hole: a gap with changed files, file events the system lost, or a change kept without its version \
             for lack of room.",
            "Changes recorded: 1,204; without a version for lack of room: 1; failed to write: 0.",
            "Starts of the companion: 14.",
            "Not measurable: versions overwritten while nothing watched; writes to one file closer than 2 seconds.",
        ] {
            assert!(text.contains(want), "{want}\n{text}");
        }
        // No condition, no verdict; the batches of the server's file events only with its history.
        for gone in ["Condition", "met (", "too little data", "Batches"] {
            assert!(!text.contains(gone), "{gone}\n{text}");
        }
        let server = HistoryReportShown {
            watch: HistoryWatch::Server,
            ..shown.clone()
        };
        let text = history_report_lines(&server, false).join("\n");
        for want in [
            "Batches of file events: 4,210. Above 400 files: 3; above 500: 1 — 120 files without a server version, \
             5 without any.",
            "Batches not looked at (the history's queue was full): 0.",
        ] {
            assert!(text.contains(want), "{want}\n{text}");
        }
        let row = |start: &str| {
            lines
                .iter()
                .find(|l| l.starts_with(start))
                .unwrap_or_else(|| panic!("{start}\n{text}"))
                .split("  ")
                .map(str::trim)
                .filter(|c| !c.is_empty())
                .collect::<Vec<_>>()
        };
        assert_eq!(
            row("  stopped"),
            [
                "stopped (devtab stop, the menu bar's Quit)",
                "9",
                "0",
                "3 d 2 h",
                "14 h 2 m",
                "0",
                "0"
            ]
        );
        assert_eq!(
            row("  the server failed"),
            ["the server failed", "0", "0", "—", "—", "0", "0"]
        );
        assert_eq!(
            row("  file events were lost"),
            [
                "file events were lost (the companion checked the whole project)",
                "2",
                "1",
                "10 m",
                "9 m",
                "4",
                "0"
            ]
        );
        assert_eq!(
            row("  p_k2m4n6p7q2"),
            ["p_k2m4n6p7q2", "~/code/lib", "7 sessions, 0 with a hole"]
        );
        assert_eq!(
            row("  p_z5y4x7w6v5"),
            ["p_z5y4x7w6v5", "~/old/tool", "0 sessions", "removed"]
        );
        assert_eq!(thousands(1_234_567), "1,234,567");
        assert_eq!(span(45_000), "45 s");
        assert_eq!(span(7_800_000), "2 h 10 m");
    }

    #[test]
    #[allow(clippy::too_many_lines)] // one table of lines per state
    fn history_status_says_who_watches_each_project() {
        use devtab_companion_api::admin::{
            HistoryKeepFrom, HistoryKeepValues, HistoryLastCheck, HistoryStatusDetail,
            HistoryStatusLine, HistoryStatusShown, HistoryWatch, HistoryWatchToday,
            HistoryWatchingCounts, NotWatchedReason, ProjectWatching,
        };
        // 2026-12-13 09:02 and 14:02 (UTC).
        let since_ms = 1_797_152_520_000;
        let checked_ms = since_ms + 5 * 3_600_000;
        let keep = HistoryKeepValues {
            days: 5,
            days_from: HistoryKeepFrom::Default,
            max_mib: 512,
            max_mib_from: HistoryKeepFrom::Default,
        };
        let line = |id: &str, path: &str, watching: Option<ProjectWatching>| HistoryStatusLine {
            id: id.to_owned(),
            display_path: path.to_owned(),
            removed: watching.is_none(),
            keep,
            copies_bytes: 0,
            server_bytes: 0,
            watching,
            detail: None,
        };
        let events = ProjectWatching::Events {
            since_ms,
            files: 12_480,
            full: false,
        };
        let polling = ProjectWatching::Polling {
            since_ms,
            files: 3,
            full: true,
            reason: "the inotify watch limit is exhausted".to_owned(),
        };
        let shown = HistoryStatusShown {
            default_days: 5,
            default_max_mib: 512,
            all: keep,
            used_bytes: 0,
            budget_bytes: 2048 << 20,
            free_bytes: Some(41 << 30),
            floor_bytes: 2048 << 20,
            watch: HistoryWatch::Own,
            watching: HistoryWatchingCounts {
                events: 2,
                polling: 1,
                not_watched: 1,
            },
            projects: vec![
                line("p_abcdefgh23", "~/code/app", Some(events.clone())),
                line("p_k2m4n6p8q0", "~/code/lib", Some(polling.clone())),
                line(
                    "p_z9y8x7w6v5",
                    "~/work/mono",
                    Some(ProjectWatching::NotWatched {
                        reason: NotWatchedReason::FolderGone,
                    }),
                ),
                line("p_q1w2e3r4t5", "~/old", None),
            ],
        };
        let all = history_status_lines(&shown, false);
        assert_eq!(
            all[4],
            "  watching      the companion's own: 2 projects by the system's file events, 1 checked every 2 seconds, \
             1 not watched"
        );
        assert!(all[6].contains("WATCHING"), "{}", all[6]);
        assert_eq!(column_of(&all, "p_abcdefgh23"), "events");
        assert_eq!(column_of(&all, "p_k2m4n6p8q0"), "every 2 s");
        assert_eq!(column_of(&all, "p_z9y8x7w6v5"), "not watched");
        assert_eq!(column_of(&all, "p_q1w2e3r4t5"), "removed");
        let server = HistoryStatusShown {
            watch: HistoryWatch::Server,
            projects: vec![line(
                "p_abcdefgh23",
                "~/code/app",
                Some(ProjectWatching::Server),
            )],
            ..shown.clone()
        };
        let all = history_status_lines(&server, false);
        assert_eq!(
            all[4],
            "  watching      the server's own history, as before (`devtab history watch own` turns the companion's \
             on)"
        );
        assert_eq!(column_of(&all, "p_abcdefgh23"), "server");

        let detail = |watching: ProjectWatching, last: Option<HistoryLastCheck>| {
            let mut p = line("p_abcdefgh23", "~/code/app", Some(watching));
            p.detail = Some(HistoryStatusDetail {
                versions: 0,
                oldest_ms: None,
                copies_folder: "snapshots/p_abcdefgh23/".to_owned(),
                server_folders: vec!["server-home/data/history/k/".to_owned()],
                layer_notes: Vec::new(),
                last_check: last,
                today: Some(HistoryWatchToday {
                    kept: 214,
                    unchanged: 9,
                    left_out: 31,
                    no_text: 2,
                    no_room: 1,
                    failed: 0,
                }),
                server_until_ms: Some(since_ms),
            });
            history_project_lines(&p)
        };
        let lines = detail(
            events,
            Some(HistoryLastCheck {
                at_ms: checked_ms,
                found: Some(0),
                at_start: false,
            }),
        );
        assert_eq!(
            lines[4..],
            [
                "  watching      the companion's own since 2026-12-13 09:02 (UTC), by the system's file events; \
                 12,480 files known",
                "  last check    of the whole project 2026-12-13 14:02 (UTC): nothing missed",
                "  today         214 changes kept, 9 unchanged, 31 left out, 3 without a version (2 binary or above 5 \
                 MiB, 1 no room)",
                "  server        its own history is shown for versions older than 2026-12-13 09:02 (UTC); 0 B in \
                 server-home/data/history/k/",
            ]
        );
        let lines = detail(
            polling,
            Some(HistoryLastCheck {
                at_ms: checked_ms,
                found: Some(3),
                at_start: false,
            }),
        );
        assert_eq!(
            lines[4],
            "  watching      the companion's own since 2026-12-13 09:02 (UTC), checked every 2 seconds: the inotify \
             watch limit is exhausted; 3 files known; more than 200,000 files: changes are recorded, a check of the \
             whole project looks only at the files it knows"
        );
        assert_eq!(
            lines[5],
            "  last check    of the whole project 2026-12-13 14:02 (UTC): 3 changes the system did not report"
        );
        let lines = detail(
            ProjectWatching::NotWatched {
                reason: NotWatchedReason::NetworkVolume,
            },
            None,
        );
        assert_eq!(
            lines[4],
            "  watching      not watched: the folder is on a network volume"
        );
        assert!(lines[5].starts_with("  today "), "{lines:?}");
    }

    fn column_of(lines: &[String], id: &str) -> String {
        lines
            .iter()
            .find(|l| l.contains(id))
            .unwrap()
            .split("  ")
            .filter(|c| !c.trim().is_empty())
            .last()
            .unwrap()
            .trim()
            .to_owned()
    }

    #[test]
    #[allow(clippy::too_many_lines)] // the outputs, whole
    fn history_watch_names_who_records_and_how_each_project_is_watched() {
        use devtab_companion_api::admin::{
            HistoryWatch, HistoryWatchProject, HistoryWatchShown, NotWatchedReason, ProjectWatching,
        };
        // 2026-12-13 09:02 (UTC).
        let since_ms = 1_797_152_520_000;
        let project = |id: &str, path: &str, watching: ProjectWatching| HistoryWatchProject {
            id: id.to_owned(),
            display_path: path.to_owned(),
            watching,
        };
        let projects = vec![
            project(
                "p_abcdefgh23",
                "~/code/app",
                ProjectWatching::Events {
                    since_ms,
                    files: 12_480,
                    full: false,
                },
            ),
            project(
                "p_k2m4n6p8q0",
                "~/code/lib",
                ProjectWatching::Polling {
                    since_ms,
                    files: 3,
                    full: false,
                    reason: "the inotify watch limit is used up".to_owned(),
                },
            ),
            project(
                "p_z9y8x7w6v5",
                "~/work/mono",
                ProjectWatching::NotWatched {
                    reason: NotWatchedReason::FolderGone,
                },
            ),
        ];
        let own = HistoryWatchShown {
            setting: HistoryWatch::Own,
            default: HistoryWatch::Own,
            changed: false,
            projects: projects.clone(),
        };
        assert_eq!(
            history_watch_lines(&own),
            [
                "Changes made outside the page are recorded by the companion's own watching (the default).",
                "  p_abcdefgh23  ~/code/app   watched since 2026-12-13 09:02 (UTC), 12,480 files known",
                "  p_k2m4n6p8q0  ~/code/lib   watched since 2026-12-13 09:02 (UTC), checked every 2 seconds: the \
                 inotify watch limit is used up",
                "  p_z9y8x7w6v5  ~/work/mono  not watched: the folder is not there",
                "`devtab history watch server` goes back to the server's own history; that way is kept for one \
                 release.",
            ]
        );
        let back = HistoryWatchShown {
            setting: HistoryWatch::Server,
            default: HistoryWatch::Own,
            changed: true,
            projects: projects.clone(),
        };
        assert_eq!(
            history_watch_lines(&back),
            [
                "The server's own history records changes made outside the page again, as before this version. The \
                 companion's own watching is stopped. Changes both recorded meanwhile show twice in the history; \
                 nothing is lost.",
                "To go back: devtab history watch own",
            ]
        );
        // The default of this version, and the variants of a project's line.
        let server = HistoryWatchShown {
            setting: HistoryWatch::Server,
            default: HistoryWatch::Server,
            changed: false,
            projects: vec![
                project("p_abcdefgh23", "~/code/app", ProjectWatching::Server),
                project(
                    "p_k2m4n6p8q0",
                    "~/net/share",
                    ProjectWatching::NotWatched {
                        reason: NotWatchedReason::NetworkVolume,
                    },
                ),
            ],
        };
        assert_eq!(
            history_watch_lines(&server),
            [
                "Changes made outside the page are recorded by the server's own history, as before (the default).",
                "  p_abcdefgh23  ~/code/app   the server's own history",
                "  p_k2m4n6p8q0  ~/net/share  not watched: the folder is on a network volume",
                "`devtab history watch own` turns the companion's own watching on.",
            ]
        );
        let switched = HistoryWatchShown {
            setting: HistoryWatch::Own,
            default: HistoryWatch::Server,
            changed: true,
            projects: vec![
                project("p_abcdefgh23", "~/code/app", ProjectWatching::Starting),
                project(
                    "p_k2m4n6p8q0",
                    "~/big",
                    ProjectWatching::Events {
                        since_ms,
                        files: 200_000,
                        full: true,
                    },
                ),
            ],
        };
        assert_eq!(
            history_watch_lines(&switched),
            [
                "Changes made outside the page are recorded by the companion's own watching from now on; the server's \
                 own history keeps the versions from before.",
                "  p_abcdefgh23  ~/code/app  not watched yet: its watching is starting",
                "  p_k2m4n6p8q0  ~/big       watched since 2026-12-13 09:02 (UTC), 200,000 files known; more than \
                 200,000 files: changes are recorded, a check of the whole project looks only at the files it knows",
                "To go back: devtab history watch server",
            ]
        );
        let none = HistoryWatchShown {
            setting: HistoryWatch::Server,
            default: HistoryWatch::Server,
            changed: false,
            projects: Vec::new(),
        };
        assert_eq!(
            history_watch_lines(&none)[1],
            "  No projects. Add one: cd <project> && devtab add"
        );
    }
}

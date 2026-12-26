//! Every change of what the supervisor knows: projects added and removed, classes raised and lowered, trusted
//! folders created, changed and removed, the environment captured. The command line (`admin.rs`) and the page
//! (`api/classes.rs`) both come here; the rules are `policy::classes`, `policy::roots` and `policy::locations`.
//!
//! A change is written to `config.toml` first, then told: `project.changed` to the connections subscribed to a
//! project whose class changed, `projects.changed` to every connection whose list it changes, and a journal line for
//! each project whose class changed (before, after, how it was confirmed — never a path).
//!
//! A project added goes to the browser profiles of the request ([`Ctx::profiles`]); one the companion knows already
//! joins them with its id, its class and its history as they are. Which profile holds what is `crate::profiles`.

use crate::config::{
    Config, LocationEntry, ProjectEntry, RemovedEntry, new_location_id, new_project_id,
};
use crate::confirm::render::{self, Subject};
use crate::confirm::{Asked, Confirmer, Origin, Outcome, Request};
use crate::env::{capture, compose};
use crate::policy::classes::{self, Channel, Need, RootFacts};
use crate::policy::locations::{self, FolderRules};
use crate::policy::roots::{self, RootRules};
use crate::profiles::Thing;
use crate::state::{Supervisor, lock};
use devtab_companion_api::admin::{
    EnvShown, HistoryPatterns, LocationLine, ProjectEnvLine, Purged, Removed, Trusted,
};
use devtab_companion_api::command::Arg;
use devtab_companion_api::errors::{ErrorBody, ErrorCode};
use devtab_companion_api::events::ProjectChanged;
use devtab_companion_api::folder_window::FolderRefusal;
use devtab_companion_api::methods::{CreatedVia, LocationMode, ProjectClass, Via};
use serde_json::json;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;

/// Why a change was not made.
#[derive(Debug, Clone, PartialEq)]
pub enum ChangeError {
    /// The folder cannot be a project or a trusted folder, in words for the terminal. The page is told only
    /// `not-found`, whatever the reason (S7).
    Refused(String),
    /// Something failed (a capture, writing the configuration), in words.
    Failed(String),
    /// An answer of the API as it is (confirmations, limits).
    Api(ErrorBody),
}

impl From<ErrorBody> for ChangeError {
    fn from(e: ErrorBody) -> Self {
        ChangeError::Api(e)
    }
}

impl ChangeError {
    /// The page's error: every refusal of a folder is the same `not-found`.
    pub fn for_page(self) -> ErrorBody {
        match self {
            ChangeError::Refused(_) => ErrorBody::new(ErrorCode::NotFound, "not found"),
            ChangeError::Failed(m) => ErrorBody::new(ErrorCode::Internal, m),
            ChangeError::Api(e) => e,
        }
    }

    /// The command line's error: a code and a message that says why.
    pub fn for_terminal(self) -> (String, String) {
        match self {
            ChangeError::Refused(m) => ("refused".into(), m),
            ChangeError::Failed(m) => ("failed".into(), m),
            ChangeError::Api(e) => (e.code.as_str().to_owned(), e.message),
        }
    }
}

type Result<T> = std::result::Result<T, ChangeError>;

/// Who asks.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Caller {
    Browser,
    /// `devtab`; its current folder as the system reports it.
    Terminal {
        cwd: Option<PathBuf>,
    },
}

/// A request's context: who asks, who confirms, the page's cancellation.
pub struct Ctx<'a> {
    pub caller: Caller,
    pub confirmer: &'a dyn Confirmer,
    pub cancel: &'a AtomicBool,
    /// The browser profiles (ids) a project added by this request goes to; empty while the companion knows none.
    pub profiles: Vec<String>,
}

impl Ctx<'_> {
    fn browser(&self) -> bool {
        self.caller == Caller::Browser
    }

    fn journal_channel(&self) -> &'static str {
        if self.browser() { "browser" } else { "devtab" }
    }

    fn origin(&self) -> Origin {
        if self.browser() {
            Origin::Browser
        } else {
            Origin::Terminal
        }
    }

    fn channel_for(&self, target: &Path, home: &Path) -> Channel {
        match &self.caller {
            Caller::Browser => Channel::Browser,
            Caller::Terminal { cwd } => {
                let cwd = cwd
                    .as_deref()
                    .and_then(|c| devtab_companion_api::platform::canonicalize(c).ok());
                let home = devtab_companion_api::platform::canonicalize(home)
                    .unwrap_or_else(|_| home.to_path_buf());
                Channel::terminal_for(target, cwd.as_deref(), &home)
            }
        }
    }
}

/// A project's class as an answer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectOutcome {
    pub id: String,
    pub class: ProjectClass,
    pub via: Via,
    pub new: bool,
    pub changed: bool,
    pub root: PathBuf,
    pub location: Option<String>,
    /// The browser profiles (ids) that hold it only since this request.
    pub joined: Vec<String>,
}

/// `add` for a terminal, with `--profile` when one is given: a page's folder goes to the page's profile, also when it
/// is added in a terminal instead.
pub fn add_words(profile: Option<&str>) -> Vec<Arg<'_>> {
    let mut words = vec![Arg::Word("add")];
    if let Some(profile) = profile {
        words.extend([Arg::Word("--profile"), Arg::Value(profile)]);
    }
    words
}

type Snapshot = HashMap<String, (ProjectClass, Via, Option<String>)>;

fn snapshot(config: &Config) -> Snapshot {
    config
        .projects
        .iter()
        .map(|p| {
            let e = classes::effective(p, &config.locations);
            (
                p.id.clone(),
                (e.class, e.via, e.location.map(|l| l.id.clone())),
            )
        })
        .collect()
}

impl Supervisor {
    fn root_check(&self, path: &Path, config: &Config) -> Result<PathBuf> {
        self.root_judged(path, config)
            .map_err(|e| ChangeError::Refused(e.text))
    }

    fn root_judged(
        &self,
        path: &Path,
        config: &Config,
    ) -> std::result::Result<PathBuf, roots::RootRefused> {
        let added: Vec<PathBuf> = config.projects.iter().map(|p| p.root.clone()).collect();
        roots::check(
            path,
            &RootRules {
                home: &self.layout.home,
                state_dir: &self.layout.root,
                added: &added,
            },
        )
    }

    fn folder_rules(&self) -> FolderRules<'_> {
        FolderRules {
            home: &self.layout.home,
            state_dir: &self.layout.root,
        }
    }

    /// The effective class of every project, for answers.
    pub fn project_outcome(&self, id: &str, new: bool, changed: bool) -> Option<ProjectOutcome> {
        let config = lock(&self.config);
        let entry = config.project(id)?;
        let e = classes::effective(entry, &config.locations);
        Some(ProjectOutcome {
            id: entry.id.clone(),
            class: e.class,
            via: e.via,
            new,
            changed,
            root: entry.root.clone(),
            location: e.location.map(|l| l.name.clone()),
            joined: Vec::new(),
        })
    }

    /// Applies a change to the configuration, saves it, and tells about it (see the module's text).
    pub(crate) fn change<T>(
        &self,
        ctx: &Ctx<'_>,
        method: &str,
        by: &str,
        f: impl FnOnce(&mut Config) -> Result<T>,
    ) -> Result<T> {
        let mut config = lock(&self.config);
        let before = snapshot(&config);
        let mut next = config.clone();
        let out = f(&mut next)?;
        // A project that is no longer writable (or no longer added) loses its permissions to push (§6.9).
        crate::git::allow::forget_unwritable(&mut next);
        next.forget_unknown_history();
        next.forget_unread();
        if next == *config {
            return Ok(out);
        }
        next.save(&self.layout)
            .map_err(|e| ChangeError::Failed(format!("config.toml cannot be written: {e}")))?;
        let locations_changed = next.locations != config.locations;
        let lists_changed = next.projects != config.projects || locations_changed;
        for entry in next.projects.iter().filter(|p| !before.contains_key(&p.id)) {
            self.profiles.hold(&ctx.profiles, Thing::Project, &entry.id);
        }
        let entries: Vec<ProjectEntry> = next.projects.clone();
        *config = next;
        let after = snapshot(&config);
        drop(config);
        if lists_changed {
            // A project added is watched from now on, one removed no longer (`[history] watch = "own"`); before the
            // opening, whose reconciliation asks what the start of the watching found.
            self.history.sync_watching(self);
        }
        for entry in &entries {
            if !before.contains_key(&entry.id) {
                self.open_project_as(entry, Some(crate::snapshots::Opened::Added));
            }
        }
        let channel = ctx.journal_channel();
        for (id, (class, ..)) in &before {
            if !after.contains_key(id) {
                self.close_project(id);
                self.journal.record_detail(
                    channel,
                    method,
                    Some(id),
                    "ok",
                    0,
                    Some(json!({"class": [classes::class_name(*class), null], "by": by})),
                );
            }
        }
        for (id, (class, via, location)) in &after {
            let was = before.get(id);
            if was.is_some_and(|(c, v, _)| c == class && v == via) {
                continue;
            }
            let by = match (via, location) {
                (Via::Location, Some(l)) => format!("location:{l}"),
                _ => by.to_owned(),
            };
            self.journal.record_detail(
                channel,
                method,
                Some(id),
                "ok",
                0,
                Some(json!({
                    "class": [was.map(|w| classes::class_name(w.0)), classes::class_name(*class)],
                    "via": classes::via_name(*via),
                    "by": by,
                })),
            );
            if was.is_some_and(|w| w.0 != ProjectClass::Mine) && *class == ProjectClass::Mine {
                // Made writable: a baseline of what is uncommitted (§7.2).
                self.queue_history(crate::snapshots::worker::Job::Opened(
                    id.clone(),
                    crate::snapshots::Opened::MadeWritable,
                    None,
                ));
            }
            if was.is_some()
                && let Ok(data) = serde_json::to_value(ProjectChanged {
                    class: Some(*class),
                    via: Some(*via),
                    state: None,
                })
            {
                self.hub.publish(id, "project.changed", data);
            }
        }
        if locations_changed {
            self.hub.broadcast("projects.changed", json!({}));
        } else if lists_changed || before != after {
            self.tell_projects_touched(&before, &after);
        }
        for id in before.keys().filter(|id| !after.contains_key(*id)) {
            self.profiles.forget(Thing::Project, id);
        }
        Ok(out)
    }

    /// `projects.changed` to the pages that see a project whose place or class changed between the two.
    fn tell_projects_touched(&self, before: &Snapshot, after: &Snapshot) {
        let touched: Vec<&String> = before
            .iter()
            .filter(|(id, was)| after.get(*id) != Some(*was))
            .map(|(id, _)| id)
            .chain(after.keys().filter(|id| !before.contains_key(*id)))
            .collect();
        self.hub
            .broadcast_to("projects.changed", json!({}), |conn| {
                let holder = self.holder(conn);
                // A change of the list that is none of these (its order, a setting of a project) is told to all.
                touched.is_empty()
                    || touched
                        .iter()
                        .any(|id| self.sees(&holder, Thing::Project, id))
            });
    }

    /// Puts a project the companion knows into browser profiles; the ones that did not hold it, whose pages are told
    /// at once.
    pub fn join_profiles(&self, profiles: &[String], id: &str) -> Vec<String> {
        let joined = self.profiles.hold(profiles, Thing::Project, id);
        if !joined.is_empty() {
            self.tell_projects(&joined);
        }
        joined
    }

    /// The outcome of an addition: the profiles of the request that hold the project only since it.
    fn added_to(&self, outcome: ProjectOutcome, ctx: &Ctx<'_>) -> ProjectOutcome {
        let joined = if outcome.new {
            ctx.profiles.clone()
        } else {
            self.join_profiles(&ctx.profiles, &outcome.id)
        };
        ProjectOutcome { joined, ..outcome }
    }

    /// Asks the person, after the gate (see [`Self::gate`]) was passed.
    fn ask(
        &self,
        ctx: &Ctx<'_>,
        asked: Asked,
        subject: &Subject,
        key: &str,
        command: Option<&str>,
    ) -> Result<(bool, bool)> {
        if ctx.browser() {
            self.requests.page_may_ask(key)?;
        }
        let prompt = render::prompt(ctx.origin(), asked, subject).map_err(|e| {
            ChangeError::Refused(format!("the folder cannot be shown to you: {}", e.0))
        })?;
        let request = Request {
            origin: ctx.origin(),
            asked,
            prompt,
        };
        self.confirm_prompt(ctx, &request, key, command)
    }

    /// Asks the person `request` and turns the answer into the call's: declined, cancelled, nobody to ask.
    pub(crate) fn confirm_prompt(
        &self,
        ctx: &Ctx<'_>,
        request: &Request,
        key: &str,
        command: Option<&str>,
    ) -> Result<(bool, bool)> {
        match ctx.confirmer.confirm(request, ctx.cancel) {
            Outcome::Yes {
                trust_parent,
                capture_env,
            } => Ok((trust_parent, capture_env)),
            Outcome::No | Outcome::TimedOut => {
                if ctx.browser() {
                    self.requests.page_declined(key);
                }
                Err(ErrorBody::new(
                    ErrorCode::ConfirmationDeclined,
                    "not confirmed; nothing changed",
                )
                .into())
            }
            Outcome::Cancelled => {
                Err(ErrorBody::new(ErrorCode::Cancelled, "the request was cancelled").into())
            }
            Outcome::Unavailable => Err(unavailable(ctx, command).into()),
        }
    }

    /// Before anything about the folder is looked at: a window or terminal to ask on, the page's requests not
    /// turned off, no other confirmation waiting. The answer does not depend on the folder (S7).
    /// `command`: what the person can run in a terminal instead; `None` when it cannot be written for this system's
    /// shells.
    pub(crate) fn gate(
        &self,
        ctx: &Ctx<'_>,
        command: Option<&str>,
    ) -> Result<crate::confirm::limits::Busy<'_>> {
        if !ctx.confirmer.available() {
            return Err(unavailable(ctx, command).into());
        }
        if ctx.browser() {
            self.requests.page_allowed()?;
        }
        Ok(self.requests.begin()?)
    }

    fn subject(&self, root: &Path, config_root_facts: (Option<String>, Option<String>)) -> Subject {
        let (location_name, nested_in) = config_root_facts;
        Subject {
            display_path: self.display(root),
            location_name,
            nested_in,
            git: render::git_facts(root),
            offer_trust_parent: None,
            shell: None,
        }
    }

    /// The trusted folder's name and the outer project of a root, for a confirmation.
    fn root_context(
        &self,
        root: &Path,
    ) -> (
        Option<String>,
        Option<String>,
        RootFacts,
        Option<LocationMode>,
    ) {
        let config = lock(&self.config);
        let location = locations::containing(&config.locations, root);
        let outer = config
            .projects
            .iter()
            .filter(|p| p.root.as_path() != root && root.starts_with(&p.root))
            .max_by_key(|p| p.root.components().count());
        let facts = RootFacts {
            nested: outer.is_some(),
            git_file: std::fs::symlink_metadata(root.join(".git")).is_ok_and(|m| m.is_file()),
        };
        (
            location.map(|l| l.name.clone()),
            outer.map(|p| self.display(&p.root)),
            facts,
            location.map(|l| l.mode),
        )
    }

    /// The parent folder offered as "trust all projects in …", when it could be trusted and is not yet.
    fn parent_to_offer(&self, root: &Path) -> Option<PathBuf> {
        let parent = root.parent()?;
        let folder = locations::check_folder(parent, &self.folder_rules()).ok()?;
        let config = lock(&self.config);
        let already = config.locations.iter().any(|l| folder.starts_with(&l.path));
        (!already).then_some(folder)
    }

    /// A worktree is writable only when its main repository is (§5.2).
    fn worktree_allowed(&self, root: &Path) -> Result<()> {
        let Some(main) = roots::worktree_main(root) else {
            return Ok(());
        };
        let config = lock(&self.config);
        let writable = config
            .project_by_root(&main)
            .is_some_and(|p| classes::effective(p, &config.locations).class == ProjectClass::Mine);
        if writable {
            Ok(())
        } else {
            Err(ChangeError::Refused(
                "a worktree becomes writable only after its main repository: make that writable first".into(),
            ))
        }
    }

    // -----------------------------------------------------------------------------------------------------------
    // Projects

    /// `devtab add [--write] [--profile …]`.
    pub fn terminal_add(&self, path: &Path, write: bool, ctx: &Ctx<'_>) -> Result<ProjectOutcome> {
        self.terminal_class(path, write, ctx)
            .map(|o| self.added_to(o, ctx))
    }

    fn terminal_class(&self, path: &Path, write: bool, ctx: &Ctx<'_>) -> Result<ProjectOutcome> {
        let (root, existing) = {
            let config = lock(&self.config);
            let root = self.root_check(path, &config)?;
            let existing = config.project_by_root(&root).cloned();
            (root, existing)
        };
        let (location_name, nested_in, _, mode) = self.root_context(&root);
        let channel = ctx.channel_for(&root, &self.layout.home);
        if !write {
            return self.add_read_only(&root, ("add", channel.as_str(), Via::Terminal), ctx);
        }
        if let Some(e) = &existing
            && e.class == ProjectClass::Mine
        {
            return self.outcome(&e.id, false, false);
        }
        let person = existing.as_ref().is_some_and(|e| e.via == Via::Person);
        let need = classes::write_needs(channel, mode, person, RootFacts::default());
        let mut by = channel.as_str();
        if need == Need::Confirm {
            let command = self
                .in_folder(&root)
                .devtab(&[Arg::Word("add"), Arg::Word("--write")]);
            let _busy = self.gate(ctx, command.as_deref())?;
            let subject = self.subject(&root, (location_name, nested_in));
            self.ask(
                ctx,
                Asked::MakeWritable,
                &subject,
                &root.to_string_lossy(),
                command.as_deref(),
            )?;
            by = "tty";
        }
        self.worktree_allowed(&root)?;
        let new = existing.is_none();
        let id = self.change(ctx, "add", by, |c| {
            if let Some(p) = c.projects.iter_mut().find(|p| p.root == root) {
                p.class = ProjectClass::Mine;
                p.via = Via::Terminal;
                Ok(p.id.clone())
            } else {
                insert(
                    c,
                    &root,
                    ProjectClass::Mine,
                    Via::Terminal,
                    self.clock.now_ms(),
                )
            }
        })?;
        self.outcome(&id, new, true)
    }

    /// A root that passed the rules, added read-only (a trusted folder still gives it its class); one the companion
    /// knows stays as it is. `how`: the method and the journal's word for who confirmed, and how it was added.
    fn add_read_only(
        &self,
        root: &Path,
        (method, by, via): (&str, &str, Via),
        ctx: &Ctx<'_>,
    ) -> Result<ProjectOutcome> {
        let existing = lock(&self.config)
            .project_by_root(root)
            .map(|p| p.id.clone());
        if let Some(id) = existing {
            return self.outcome(&id, false, false);
        }
        let id = self.change(ctx, method, by, |c| {
            insert(c, root, ProjectClass::View, via, self.clock.now_ms())
        })?;
        self.outcome(&id, true, true)
    }

    /// The folder the person chose in the companion's window after a page asked (`project.chooseFolder`): with the
    /// rights of `devtab add`. The choice is the confirmation. Refused: which kind of folder it is, and in words.
    pub fn add_chosen(
        &self,
        path: &Path,
        ctx: &Ctx<'_>,
    ) -> std::result::Result<ProjectOutcome, roots::RootRefused> {
        if !path.is_absolute() {
            return Err(roots::RootRefused {
                why: FolderRefusal::NotFound,
                text: "no such folder".into(),
            });
        }
        let root = {
            let config = lock(&self.config);
            self.root_judged(path, &config)?
        };
        self.add_read_only(&root, ("project.chooseFolder", "dialog", Via::Dialog), ctx)
            .map(|o| self.added_to(o, ctx))
            .map_err(|e| roots::RootRefused {
                why: FolderRefusal::Failed,
                text: e.for_terminal().1,
            })
    }

    fn outcome(&self, id: &str, new: bool, changed: bool) -> Result<ProjectOutcome> {
        self.project_outcome(id, new, changed)
            .ok_or_else(|| ChangeError::Failed("the project went away meanwhile".into()))
    }

    /// `project.requestAdd`: an absolute path from the page.
    pub fn request_add(&self, raw: &str, ctx: &Ctx<'_>) -> Result<ProjectOutcome> {
        self.request_class(raw, ctx).map(|o| self.added_to(o, ctx))
    }

    fn request_class(&self, raw: &str, ctx: &Ctx<'_>) -> Result<ProjectOutcome> {
        let lexical = absolute_text(raw)?;
        let canonical = devtab_companion_api::platform::canonicalize(&lexical).ok();
        if let Some(c) = &canonical {
            let existing = lock(&self.config).project_by_root(c).map(|p| p.id.clone());
            if let Some(id) = existing {
                return self.outcome(&id, false, false);
            }
        }
        let in_location = canonical.as_ref().and_then(|c| {
            let config = lock(&self.config);
            locations::containing(&config.locations, c).map(|l| l.mode)
        });
        if let (Some(c), Some(mode)) = (&canonical, in_location) {
            let root = {
                let config = lock(&self.config);
                self.root_check(c, &config)?
            };
            let (_, _, facts, _) = self.root_context(&root);
            if classes::add_needs(Channel::Browser, Some(mode), facts) == Need::Direct {
                let id = self.change(ctx, "project.requestAdd", "location", |cfg| {
                    insert(
                        cfg,
                        &root,
                        ProjectClass::View,
                        Via::Location,
                        self.clock.now_ms(),
                    )
                })?;
                return self.outcome(&id, true, true);
            }
        } else if canonical.is_none()
            && locations::lexically_inside(&lock(&self.config).locations, &lexical)
        {
            return Err(ChangeError::Refused("no such folder".into()));
        }
        // The window. Until the gate, nothing depends on whether the folder exists.
        let missed = self.missed_by_terminal(&ctx.profiles);
        let command = self
            .in_folder(&lexical)
            .devtab(&add_words(missed.as_deref()));
        let _busy = self.gate(ctx, command.as_deref())?;
        let c = canonical.ok_or_else(|| ChangeError::Refused("no such folder".into()))?;
        let root = {
            let config = lock(&self.config);
            self.root_check(&c, &config)?
        };
        let (location_name, nested_in, ..) = self.root_context(&root);
        let mut subject = self.subject(&root, (location_name, nested_in));
        let offer = self.parent_to_offer(&root);
        subject.offer_trust_parent = offer.as_ref().map(|p| self.display(p));
        let (trust_parent, _) = self.ask(
            ctx,
            Asked::AddProject,
            &subject,
            &root.to_string_lossy(),
            command.as_deref(),
        )?;
        let now = self.clock.now_ms();
        let id = self.change(ctx, "project.requestAdd", "dialog", |cfg| {
            let id = insert(cfg, &root, ProjectClass::View, Via::Dialog, now)?;
            if trust_parent && let Some(parent) = &offer {
                add_location(
                    cfg,
                    parent,
                    None,
                    LocationMode::Write,
                    CreatedVia::Dialog,
                    now,
                )?;
            }
            Ok(id)
        })?;
        if trust_parent && offer.is_some() {
            self.journal_location(ctx, "project.requestAdd", &root, "created", "dialog");
        }
        self.outcome(&id, true, true)
    }

    /// `project.requestMine`.
    pub fn request_mine(&self, id: &str, ctx: &Ctx<'_>) -> Result<ProjectOutcome> {
        let (entry, class) = {
            let config = lock(&self.config);
            let entry = config.project(id).cloned().ok_or_else(|| {
                ChangeError::Api(ErrorBody::new(ErrorCode::NotFound, "no such project"))
            })?;
            let class = classes::effective(&entry, &config.locations).class;
            (entry, class)
        };
        if class == ProjectClass::Mine {
            return self.outcome(id, false, false);
        }
        let root = entry.root.clone();
        let (location_name, nested_in, facts, mode) = self.root_context(&root);
        let person = entry.via == Via::Person;
        if classes::write_needs(Channel::Browser, mode, person, facts) == Need::Direct {
            return self.outcome(id, false, false);
        }
        let command = self
            .in_folder(&root)
            .devtab(&[Arg::Word("add"), Arg::Word("--write")]);
        let _busy = self.gate(ctx, command.as_deref())?;
        let mut subject = self.subject(&root, (location_name, nested_in));
        let offer = self.parent_to_offer(&root);
        subject.offer_trust_parent = offer.as_ref().map(|p| self.display(p));
        let (trust_parent, capture_env) = self.ask(
            ctx,
            Asked::MakeWritable,
            &subject,
            &root.to_string_lossy(),
            command.as_deref(),
        )?;
        self.worktree_allowed(&root)?;
        let now = self.clock.now_ms();
        self.change(ctx, "project.requestMine", "dialog", |cfg| {
            let p = cfg
                .projects
                .iter_mut()
                .find(|p| p.id == id)
                .ok_or_else(|| ChangeError::Failed("the project went away meanwhile".into()))?;
            p.class = ProjectClass::Mine;
            p.via = Via::Dialog;
            if trust_parent && let Some(parent) = &offer {
                add_location(
                    cfg,
                    parent,
                    None,
                    LocationMode::Write,
                    CreatedVia::Dialog,
                    now,
                )?;
            }
            Ok(())
        })?;
        if capture_env && let Err(e) = self.capture_now(ctx) {
            tracing::warn!("capture after the window failed: {:?}", e.for_terminal().0);
        }
        self.outcome(id, false, true)
    }

    /// `project.setView`, `devtab read-only`: the person's read-only, which a trusted folder does not undo.
    pub fn lower(&self, key: &str, method: &str, ctx: &Ctx<'_>) -> Result<ProjectOutcome> {
        let id = self.find_project(key)?;
        let before = self.outcome(&id, false, false)?;
        self.change(ctx, method, "person", |cfg| {
            if let Some(p) = cfg.projects.iter_mut().find(|p| p.id == id) {
                p.class = ProjectClass::View;
                p.via = Via::Person;
            }
            Ok(())
        })?;
        let after = self.outcome(&id, false, false)?;
        let changed = before.class != after.class || before.via != after.via;
        Ok(ProjectOutcome { changed, ..after })
    }

    /// `devtab remove`, `project.remove`: by id or root, out of every browser profile, or out of one (`from`, its id):
    /// the project stays as it is while another profile holds it. Else it leaves the companion; the id is remembered
    /// for the root. The project is closed in the server (`change`), then the server's index of it is deleted
    /// (`server_index`) and the snapshots of its history's graph are dropped (`graph`); its history stays.
    pub fn remove(
        &self,
        key: &str,
        from: Option<&str>,
        method: &str,
        ctx: &Ctx<'_>,
    ) -> Result<Removed> {
        let id = self.find_project(key)?;
        let holders = self.profiles.holders(Thing::Project, &id);
        if let Some(profile) = from {
            let name = self.profiles.names(&[profile.to_owned()]);
            if !holders.iter().any(|h| h == profile) {
                return Err(ChangeError::Refused(format!(
                    "the browser profile {} does not hold this project: nothing changed",
                    name.first().map_or(profile, String::as_str)
                )));
            }
            let still = self.profiles.let_go(profile, Thing::Project, &id)?;
            if !still.is_empty() {
                self.unsubscribe_profile(profile, &id);
                self.tell_projects(&[profile.to_owned()]);
                self.journal.record_detail(
                    ctx.journal_channel(),
                    method,
                    Some(&id),
                    "ok",
                    0,
                    Some(json!({"profile": profile, "stillIn": still.len()})),
                );
                return Ok(Removed {
                    id,
                    profiles: name,
                    still_in: self.profiles.names(&still),
                });
            }
        }
        let names = self.profiles.names(&holders);
        let mut root = None;
        self.change(ctx, method, ctx.journal_channel(), |cfg| {
            if let Some(i) = cfg.projects.iter().position(|p| p.id == id) {
                let entry = cfg.projects.remove(i);
                root = Some(entry.root.clone());
                cfg.removed.retain(|r| r.root != entry.root);
                cfg.removed.push(RemovedEntry {
                    id: entry.id,
                    root: entry.root,
                });
            }
            Ok(())
        })?;
        self.graphs.forget(&id);
        // The project is removed even when its index cannot be deleted: `devtab history purge` deletes it later.
        if let Some(root) = root
            && let Err(e) = crate::server_index::remove(&self.layout.server_home(), &root)
        {
            tracing::warn!("remove {id}: the server's index could not be deleted: {e}");
        }
        Ok(Removed {
            id,
            profiles: names,
            still_in: Vec::new(),
        })
    }

    pub fn find_project(&self, key: &str) -> Result<String> {
        let config = lock(&self.config);
        let root = devtab_companion_api::platform::canonicalize(key).ok();
        config
            .projects
            .iter()
            .find(|p| {
                p.id == key
                    || root.as_ref().is_some_and(|r| *r == p.root)
                    || p.root == Path::new(key)
            })
            .map(|p| p.id.clone())
            .ok_or_else(|| ChangeError::Api(ErrorBody::new(ErrorCode::NotFound, "no such project")))
    }

    // -----------------------------------------------------------------------------------------------------------
    // Trusted folders

    fn location_line(&self, l: &LocationEntry, config: &Config) -> LocationLine {
        let inside: Vec<&ProjectEntry> = config
            .projects
            .iter()
            .filter(|p| {
                locations::containing(&config.locations, &p.root).is_some_and(|c| c.id == l.id)
            })
            .collect();
        LocationLine {
            id: l.id.clone(),
            name: l.name.clone(),
            display_path: self.display(&l.path),
            mode: l.mode,
            created_via: l.created_via,
            created_ms: l.created_ms,
            projects: u32::try_from(inside.len()).unwrap_or(u32::MAX),
            mine_through_it: u32::try_from(
                inside
                    .iter()
                    .filter(|p| classes::mine_through(p, &config.locations, &l.id))
                    .count(),
            )
            .unwrap_or(u32::MAX),
            lost: locations::is_lost(l),
        }
    }

    /// `devtab trust --list`.
    pub fn trust_list(&self) -> Vec<LocationLine> {
        let config = lock(&self.config);
        config
            .locations
            .iter()
            .map(|l| self.location_line(l, &config))
            .collect()
    }

    fn journal_location(&self, ctx: &Ctx<'_>, method: &str, path: &Path, action: &str, by: &str) {
        let config = lock(&self.config);
        let id = config
            .locations
            .iter()
            .filter(|l| path.starts_with(&l.path))
            .max_by_key(|l| l.path.components().count())
            .map(|l| (l.id.clone(), locations::mode_name(l.mode)));
        drop(config);
        if let Some((id, mode)) = id {
            self.journal.record_detail(
                ctx.journal_channel(),
                method,
                None,
                "ok",
                0,
                Some(json!({"location": id, "action": action, "mode": mode, "by": by})),
            );
        }
    }

    fn counts(before: &Snapshot, after: &Snapshot) -> (u32, u32) {
        let mut raised = 0;
        let mut lowered = 0;
        for (id, (class, ..)) in after {
            match (before.get(id).map(|b| b.0), class) {
                (Some(ProjectClass::View), ProjectClass::Mine) => raised += 1,
                (Some(ProjectClass::Mine), ProjectClass::View) => lowered += 1,
                _ => {}
            }
        }
        (raised, lowered)
    }

    /// `devtab trust <folder> [--name] [--read-only | --writable]`.
    pub fn trust(
        &self,
        path: &Path,
        name: Option<&str>,
        mode: Option<LocationMode>,
        origin: CreatedVia,
        ctx: &Ctx<'_>,
    ) -> Result<Trusted> {
        if origin == CreatedVia::Dialog || ctx.browser() {
            return Err(ChangeError::Refused(
                "only the companion's window creates trusted folders that way".into(),
            ));
        }
        let folder = locations::check_folder(path, &self.folder_rules())
            .map_err(|e| ChangeError::Refused(e.0))?;
        let existing = lock(&self.config)
            .locations
            .iter()
            .find(|l| l.path == folder)
            .cloned();
        let name = match (name, &existing) {
            (Some(n), _) => locations::check_name(n).map_err(|e| ChangeError::Refused(e.0))?,
            (None, Some(e)) => e.name.clone(),
            (None, None) => {
                let base = folder
                    .file_name()
                    .map_or_default(|n| n.to_string_lossy().into_owned());
                locations::check_name(&base)
                    .map_err(|e| ChangeError::Refused(format!("{e}; give one with --name")))?
            }
        };
        let mode_after = mode
            .or(existing.as_ref().map(|e| e.mode))
            .unwrap_or(LocationMode::Write);
        let is_raise = mode_after == LocationMode::Write
            && existing
                .as_ref()
                .is_none_or(|e| e.mode == LocationMode::ReadOnly);
        let channel = ctx.channel_for(&folder, &self.layout.home);
        let mut by = channel.as_str();
        if classes::trust_needs(channel, is_raise) == Some(Need::Confirm) {
            let command = self
                .in_folder(&folder)
                .devtab(&[Arg::Word("trust"), Arg::Word(".")]);
            let _busy = self.gate(ctx, command.as_deref())?;
            let subject = Subject {
                display_path: self.display(&folder),
                location_name: Some(name.clone()),
                ..Subject::default()
            };
            self.ask(
                ctx,
                Asked::TrustFolder,
                &subject,
                &folder.to_string_lossy(),
                command.as_deref(),
            )?;
            by = "tty";
        }
        let before = snapshot(&lock(&self.config));
        let now = self.clock.now_ms();
        let what = self.change(ctx, "trust", by, |cfg| {
            if cfg
                .locations
                .iter()
                .any(|l| l.path != folder && locations::same_name(&l.name, &name))
            {
                return Err(ChangeError::Refused(format!(
                    "another trusted folder is named {name}; choose another with --name"
                )));
            }
            if let Some(l) = cfg.locations.iter_mut().find(|l| l.path == folder) {
                let changed = l.name != name || l.mode != mode_after;
                l.name.clone_from(&name);
                l.mode = mode_after;
                Ok(if changed { "changed" } else { "unchanged" })
            } else {
                add_location(cfg, &folder, Some(&name), mode_after, origin, now)?;
                Ok("created")
            }
        })?;
        let classes_now = snapshot(&lock(&self.config));
        let (raised, lowered) = Self::counts(&before, &classes_now);
        if what != "unchanged" {
            self.journal_location(ctx, "trust", &folder, what, by);
        }
        let config = lock(&self.config);
        let entry = config
            .locations
            .iter()
            .find(|l| l.path == folder)
            .ok_or_else(|| ChangeError::Failed("the folder went away meanwhile".into()))?;
        Ok(Trusted {
            location: self.location_line(entry, &config),
            action: what.into(),
            raised,
            lowered,
            warnings: locations::warnings(&folder),
        })
    }

    /// `devtab untrust <folder | name>`: the projects writable only through it become read-only.
    pub fn untrust(&self, key: &str, ctx: &Ctx<'_>) -> Result<Trusted> {
        let canonical = devtab_companion_api::platform::canonicalize(key).ok();
        let (entry, line) = {
            let config = lock(&self.config);
            let entry = config
                .locations
                .iter()
                .find(|l| {
                    canonical.as_ref().is_some_and(|c| *c == l.path)
                        || l.path == Path::new(key)
                        || locations::same_name(&l.name, key)
                })
                .cloned()
                .ok_or_else(|| {
                    ChangeError::Api(ErrorBody::new(
                        ErrorCode::NotFound,
                        "no such trusted folder",
                    ))
                })?;
            let line = self.location_line(&entry, &config);
            (entry, line)
        };
        let before = snapshot(&lock(&self.config));
        self.change(
            ctx,
            "untrust",
            &format!("location-removed:{}", entry.id),
            |cfg| {
                cfg.locations.retain(|l| l.id != entry.id);
                Ok(())
            },
        )?;
        let after = snapshot(&lock(&self.config));
        let (raised, lowered) = Self::counts(&before, &after);
        self.journal.record_detail(
            ctx.journal_channel(),
            "untrust",
            None,
            "ok",
            0,
            Some(json!({"location": entry.id, "action": "removed", "lowered": lowered})),
        );
        Ok(Trusted {
            location: line,
            action: "removed".into(),
            raised,
            lowered,
            warnings: Vec::new(),
        })
    }

    // -----------------------------------------------------------------------------------------------------------
    // The environment

    /// The captured environment and what was added to it.
    pub fn env_shown(&self) -> EnvShown {
        let config = lock(&self.config);
        let env = config.env.as_ref();
        EnvShown {
            captured_at: env.map(|e| e.captured_ms),
            path: env.map_or_default(|e| e.path.clone()),
            vars: env
                .map_or_default(|e| e.vars.iter().map(|(k, v)| (k.clone(), v.clone())).collect()),
            git: env
                .and_then(|e| e.git.as_ref())
                .map(|g| g.to_string_lossy().into_owned()),
            shell: self.login_shell().map(|s| s.to_string_lossy().into_owned()),
            path_add: config.env_add.path_add.clone(),
            keep: config.env_add.keep.clone(),
            projects: config
                .projects
                .iter()
                .filter(|p| !p.env.is_empty())
                .map(|p| ProjectEnvLine {
                    id: p.id.clone(),
                    display_path: self.display(&p.root),
                    path_add: p.env.path_add.clone(),
                    keep: p
                        .env
                        .keep
                        .iter()
                        .map(|(k, v)| (k.clone(), v.clone()))
                        .collect(),
                })
                .collect(),
        }
    }

    /// The project an environment command names, confirmed on the terminal when it is not the caller's current
    /// project (§3.3, S2). Returns its id and how it was confirmed.
    fn env_project(
        &self,
        key: &str,
        ctx: &Ctx<'_>,
        command: &str,
    ) -> Result<(String, &'static str)> {
        let id = self.find_project(key)?;
        let root = lock(&self.config)
            .project(&id)
            .map(|p| p.root.clone())
            .ok_or_else(|| ChangeError::Failed("the project went away meanwhile".into()))?;
        let current = match &ctx.caller {
            Caller::Terminal { cwd: Some(cwd) } => {
                let cwd = devtab_companion_api::platform::canonicalize(cwd)
                    .unwrap_or_else(|_| cwd.clone());
                cwd.starts_with(&root)
                    || ctx.channel_for(&root, &self.layout.home) == Channel::TerminalCwd
            }
            _ => false,
        };
        if current {
            return Ok((id, "terminal-cwd"));
        }
        let command = self
            .in_folder(&root)
            .devtab(&[Arg::Word("env"), Arg::Word(command)]);
        let _busy = self.gate(ctx, command.as_deref())?;
        let (location_name, nested_in, _, _) = self.root_context(&root);
        let subject = self.subject(&root, (location_name, nested_in));
        self.ask(
            ctx,
            Asked::ChangeEnv,
            &subject,
            &root.to_string_lossy(),
            command.as_deref(),
        )?;
        Ok((id, "tty"))
    }

    /// `devtab env path-add [--project] [--inside-project] [--remove] <folder>`.
    pub fn env_path_add(
        &self,
        folder: &str,
        project: Option<&str>,
        inside_project: bool,
        remove: bool,
        ctx: &Ctx<'_>,
    ) -> Result<EnvShown> {
        let trimmed = folder.trim_end_matches('/');
        let folder = if trimmed.is_empty() && !folder.is_empty() {
            "/"
        } else {
            trimmed
        };
        if !remove {
            let roots: Vec<PathBuf> = lock(&self.config)
                .projects
                .iter()
                .map(|p| p.root.clone())
                .collect();
            compose::check_folder(folder, &roots, inside_project)
                .map_err(|e| ChangeError::Refused(e.0))?;
        }
        let (id, by) = match project {
            Some(key) => {
                let (id, by) = self.env_project(key, ctx, "path-add …")?;
                (Some(id), by)
            }
            None => (None, "terminal"),
        };
        self.change(ctx, "env.path-add", by, |cfg| {
            let list = match &id {
                Some(id) => {
                    &mut cfg
                        .projects
                        .iter_mut()
                        .find(|p| &p.id == id)
                        .ok_or_else(|| {
                            ChangeError::Failed("the project went away meanwhile".into())
                        })?
                        .env
                        .path_add
                }
                None => &mut cfg.env_add.path_add,
            };
            if remove {
                list.retain(|e| e != folder);
            } else if !list.iter().any(|e| e == folder) {
                list.insert(0, folder.to_owned());
            }
            Ok(())
        })?;
        self.journal.record_detail(
            ctx.journal_channel(),
            "env.path-add",
            id.as_deref(),
            "ok",
            0,
            Some(json!({"remove": remove, "by": by})),
        );
        Ok(self.env_shown())
    }

    /// `devtab env keep [--project] [--remove] NAME[=VALUE]`.
    pub fn env_keep(
        &self,
        name: &str,
        value: Option<&str>,
        project: Option<&str>,
        remove: bool,
        ctx: &Ctx<'_>,
    ) -> Result<EnvShown> {
        compose::check_name(name).map_err(|e| ChangeError::Refused(e.0))?;
        if let Some(v) = value {
            compose::check_value(v).map_err(|e| ChangeError::Refused(e.0))?;
        }
        match (project, value, remove) {
            (None, Some(_), false) => {
                return Err(ChangeError::Refused(
                    "for every project only a name is kept, its value taken from your login shell at the next \
                     capture; a value is given for one project: --project <PATH|ID> NAME=VALUE"
                        .into(),
                ));
            }
            (Some(_), None, false) => {
                return Err(ChangeError::Refused(
                    "for one project give the value too: NAME=VALUE".into(),
                ));
            }
            _ => {}
        }
        let (id, by) = match project {
            Some(key) => {
                let (id, by) = self.env_project(key, ctx, "keep …")?;
                (Some(id), by)
            }
            None => (None, "terminal"),
        };
        self.change(ctx, "env.keep", by, |cfg| {
            match &id {
                Some(id) => {
                    let env = &mut cfg
                        .projects
                        .iter_mut()
                        .find(|p| &p.id == id)
                        .ok_or_else(|| {
                            ChangeError::Failed("the project went away meanwhile".into())
                        })?
                        .env;
                    if remove {
                        env.keep.remove(name);
                    } else if let Some(v) = value {
                        env.keep.insert(name.to_owned(), v.to_owned());
                    }
                }
                None => {
                    if remove {
                        cfg.env_add.keep.retain(|k| k != name);
                        if let Some(env) = cfg.env.as_mut() {
                            env.vars.remove(name);
                        }
                    } else if !cfg.env_add.keep.iter().any(|k| k == name) {
                        cfg.env_add.keep.push(name.to_owned());
                    }
                }
            }
            Ok(())
        })?;
        self.journal.record_detail(
            ctx.journal_channel(),
            "env.keep",
            id.as_deref(),
            "ok",
            0,
            Some(json!({"name": name, "remove": remove, "by": by})),
        );
        Ok(self.env_shown())
    }

    /// `devtab env capture` (no window: the person typed it) and `env.requestCapture` (after the window).
    pub fn capture_env(&self, ctx: &Ctx<'_>) -> Result<EnvShown> {
        if ctx.browser() {
            let command = Some("devtab env capture");
            let _busy = self.gate(ctx, command)?;
            let subject = Subject {
                display_path: "~".into(),
                shell: self.login_shell().map(|s| s.to_string_lossy().into_owned()),
                ..Subject::default()
            };
            self.ask(ctx, Asked::CaptureEnv, &subject, "env", command)?;
        }
        self.capture_now(ctx)
    }

    fn capture_now(&self, ctx: &Ctx<'_>) -> Result<EnvShown> {
        let limit = *lock(&self.capture_limit);
        let started = self.clock.now_ms();
        let extra = lock(&self.config).env_add.keep.clone();
        let captured = match self.login_shell() {
            Some(shell) => capture::capture(
                &shell,
                &self.layout.home,
                limit,
                self.clock.as_ref(),
                &extra,
            )
            .map_err(|e| ChangeError::Failed(e.to_string()))?,
            // Windows has no login shell to ask: the environment Windows gave the companion at login.
            None if cfg!(windows) => capture::from_inherited(&extra),
            None => {
                return Err(ChangeError::Failed(
                    capture::CaptureError::NoShell.to_string(),
                ));
            }
        };
        let now = self.clock.now_ms();
        let names: Vec<String> = captured.vars.keys().cloned().collect();
        let entries = captured.path.len();
        self.change(ctx, "env.capture", ctx.journal_channel(), |cfg| {
            cfg.env = Some(crate::config::CapturedEnv {
                captured_ms: now,
                path: captured.path,
                vars: captured.vars,
                git: captured.git,
            });
            Ok(())
        })?;
        self.journal.record_detail(
            ctx.journal_channel(),
            "env.capture",
            None,
            "ok",
            now.saturating_sub(started),
            Some(json!({"pathEntries": entries, "vars": names})),
        );
        Ok(self.env_shown())
    }

    // -----------------------------------------------------------------------------------------------------------
    // History

    /// A project for the history's commands: added (by id or root), or removed with its id remembered. Returns the
    /// id, the canonical root and whether it is added.
    pub(crate) fn history_project(&self, key: &str) -> Result<(String, PathBuf, bool)> {
        if let Ok(id) = self.find_project(key) {
            let root = lock(&self.config)
                .project(&id)
                .map(|p| p.root.clone())
                .ok_or_else(|| ChangeError::Failed("the project went away meanwhile".into()))?;
            return Ok((id, root, true));
        }
        let config = lock(&self.config);
        let root = devtab_companion_api::platform::canonicalize(key).ok();
        config
            .removed
            .iter()
            .find(|r| {
                r.id == key
                    || root.as_ref().is_some_and(|c| *c == r.root)
                    || r.root == Path::new(key)
            })
            .map(|r| (r.id.clone(), r.root.clone(), false))
            .ok_or_else(|| ChangeError::Api(ErrorBody::new(ErrorCode::NotFound, "no such project")))
    }

    /// `history.requestPurge` (after the person's confirmation) and `devtab history purge` (asked on the terminal
    /// unless `yes`): closes the project in the server, removes the server's history folder of the project, the
    /// server's index of it and the companion's copies, and opens the project again (the server builds the index
    /// anew). Nothing outside those three folders is touched (`snapshots::purge`, `server_index`). A removed
    /// project's remembered id is forgotten with its history.
    pub fn purge_history(&self, key: &str, ctx: &Ctx<'_>, yes: bool) -> Result<Purged> {
        let (id, root, added) = self.history_project(key)?;
        let display = self.display(&root);
        if !yes || ctx.browser() {
            let word = self.path_word(&root);
            let command = word.map(|word| {
                if ctx.browser() {
                    format!("devtab history purge {word}")
                } else {
                    format!("devtab history purge {word} --yes")
                }
            });
            let _busy = self.gate(ctx, command.as_deref())?;
            let subject = Subject {
                display_path: display.clone(),
                ..Subject::default()
            };
            self.ask(
                ctx,
                Asked::PurgeHistory,
                &subject,
                &root.to_string_lossy(),
                command.as_deref(),
            )?;
        }
        let _turn = lock(&self.history_turn);
        self.history_jobs.forget_project(&id);
        let window = devtab_server_client::Window::for_project(&id);
        if added && let Some(window) = &window {
            let _ = self
                .server
                .invoke(window, &devtab_server_client::Command::CloseProject);
            // Not watched while its history is removed: the minute's note must not write into it.
            lock(&self.runtime).remove(&id);
        }
        let removed =
            crate::snapshots::purge::remove_server_history(&self.layout.server_home(), &root);
        // The server's index of the project too (a removed project's, if its removal could not delete it).
        let index = crate::server_index::remove(&self.layout.server_home(), &root);
        let own = self.history.purge(self, &id);
        let reopen = if added {
            lock(&self.config).project(&id).cloned()
        } else {
            None
        };
        if let Some(entry) = &reopen {
            self.open_project_as(entry, None);
        }
        let (Ok(server_folders), Ok(server_index), Ok(())) = (removed, index, own) else {
            tracing::warn!("history purge {id}: a folder could not be removed");
            return Err(ChangeError::Failed(
                "the history could not be removed completely; see `devtab doctor`".into(),
            ));
        };
        if !added {
            self.change(ctx, "history.purge", ctx.journal_channel(), |cfg| {
                cfg.removed.retain(|r| r.id != id);
                cfg.history_exclude.remove(&id);
                cfg.history.projects.remove(&id);
                Ok(())
            })?;
        }
        self.journal.record_detail(
            ctx.journal_channel(),
            "history.purge",
            Some(&id),
            "ok",
            0,
            Some(json!({"serverFolders": server_folders, "serverIndex": server_index, "by": if yes && !ctx.browser() { "yes" } else { "confirmed" }})),
        );
        Ok(Purged {
            id,
            display_path: display,
            server_folders,
            server_index,
            added,
        })
    }

    /// `devtab history exclude|include`: a pattern the project's automatic copies leave out, or take it back.
    pub fn history_exclude(
        &self,
        key: &str,
        raw: &str,
        include: bool,
        ctx: &Ctx<'_>,
    ) -> Result<HistoryPatterns> {
        use crate::snapshots::exclude::{MAX_PATTERNS, check_pattern};
        let (id, root, _) = self.history_project(key)?;
        let pattern = check_pattern(raw).map_err(|e| ChangeError::Refused(e.0.to_owned()))?;
        let method = if include {
            "history.include"
        } else {
            "history.exclude"
        };
        self.change(ctx, method, ctx.journal_channel(), |cfg| {
            let list = cfg.history_exclude.entry(id.clone()).or_default();
            if include {
                if !list.contains(&pattern) {
                    let now = if list.is_empty() {
                        "nothing is excluded".to_owned()
                    } else {
                        format!("excluded now: {}", list.join(", "))
                    };
                    return Err(ChangeError::Refused(format!(
                        "`{pattern}` is not excluded ({now}); the default exclusions (.git, ignored files, secrets, \
                         binary and large files) cannot be taken back"
                    )));
                }
                list.retain(|p| *p != pattern);
            } else if !list.contains(&pattern) {
                if list.len() >= MAX_PATTERNS {
                    return Err(ChangeError::Refused(format!(
                        "a project has at most {MAX_PATTERNS} patterns; take one back first"
                    )));
                }
                list.push(pattern.clone());
            }
            if list.is_empty() {
                cfg.history_exclude.remove(&id);
            }
            Ok(())
        })?;
        let exclude = lock(&self.config)
            .history_exclude
            .get(&id)
            .cloned()
            .unwrap_or_default();
        self.journal.record_detail(
            ctx.journal_channel(),
            method,
            Some(&id),
            "ok",
            0,
            Some(json!({"patterns": exclude.len()})),
        );
        Ok(HistoryPatterns {
            id,
            display_path: self.display(&root),
            exclude,
        })
    }
}

/// `confirmation-unavailable`: for the page with the command, for the terminal in words.
fn unavailable(ctx: &Ctx<'_>, command: Option<&str>) -> ErrorBody {
    if ctx.browser() {
        crate::confirm::limits::unavailable("no-window", command)
    } else {
        let message = match command {
            Some(command) => format!(
                "this needs your confirmation and there is no terminal to ask on; run it in your terminal: {command}"
            ),
            None => "this needs your confirmation and there is no terminal to ask on; run it in your terminal"
                .to_owned(),
        };
        ErrorBody::new(ErrorCode::ConfirmationUnavailable, message)
            .with_data(json!({"reason": "no-window", "command": command}))
    }
}

/// The page's absolute path: text rules only (absolute, no `.`/`..`/empty segments, no control or invisible
/// characters, at most 4096 bytes). Every refusal is the page's `not-found`.
#[cfg(unix)]
fn absolute_text(raw: &str) -> Result<PathBuf> {
    let refused = || ChangeError::Refused("not an absolute path the companion accepts".into());
    if !raw.starts_with('/')
        || raw.len() > 4096
        || raw.chars().any(crate::policy::fold::is_deceptive)
    {
        return Err(refused());
    }
    let rest = raw.trim_end_matches('/');
    for segment in rest.split('/').skip(1) {
        if segment.is_empty() || segment == "." || segment == ".." || segment.len() > 255 {
            return Err(refused());
        }
    }
    Ok(PathBuf::from(if rest.is_empty() { "/" } else { rest }))
}

/// Windows: the page's absolute path, a drive's (`devtab_companion_api::platform::check_absolute`: no device
/// namespace, no device names, no streams), with no `.`/`..`/empty segments, no control or invisible characters, at
/// most 4096 bytes. Every refusal is the page's `not-found`.
#[cfg(windows)]
fn absolute_text(raw: &str) -> Result<PathBuf> {
    let refused = || ChangeError::Refused("not an absolute path the companion accepts".into());
    if devtab_companion_api::platform::check_absolute(raw).is_err()
        || raw.as_bytes().get(1) != Some(&b':')
        || raw.len() > 4096
        || raw.chars().any(char::is_control)
        || raw.chars().any(crate::policy::fold::is_deceptive)
    {
        return Err(refused());
    }
    let rest = raw.trim_end_matches(['\\', '/']);
    let rest = if rest.len() < 3 { &raw[..3] } else { rest };
    for segment in rest[3..].split(['\\', '/']).filter(|_| rest.len() > 3) {
        if segment.is_empty() || segment == "." || segment == ".." || segment.len() > 255 {
            return Err(refused());
        }
    }
    Ok(PathBuf::from(rest.replace('/', "\\")))
}

/// A new project entry (its old id back if the root was removed before).
fn insert(
    cfg: &mut Config,
    root: &Path,
    class: ProjectClass,
    via: Via,
    now: u64,
) -> Result<String> {
    if let Some(p) = cfg.project_by_root(root) {
        return Ok(p.id.clone());
    }
    let id = if let Some(id) = cfg.removed_id(root) {
        id
    } else {
        let taken: Vec<String> = cfg
            .projects
            .iter()
            .map(|p| p.id.clone())
            .chain(cfg.removed.iter().map(|r| r.id.clone()))
            .collect();
        new_project_id(&|id| taken.iter().any(|t| t == id))
            .map_err(|e| ChangeError::Failed(format!("no random source: {e}")))?
    };
    cfg.removed.retain(|r| r.root != root);
    cfg.projects.push(ProjectEntry {
        id: id.clone(),
        root: root.to_path_buf(),
        class,
        via,
        added_ms: now,
        env: crate::config::ProjectEnv::default(),
    });
    Ok(id)
}

/// A new trusted folder; without a name, the folder's own (made unique with a number when taken).
fn add_location(
    cfg: &mut Config,
    folder: &Path,
    name: Option<&str>,
    mode: LocationMode,
    created_via: CreatedVia,
    now: u64,
) -> Result<()> {
    let base = name.map_or_else(
        || {
            folder
                .file_name()
                .map_or_default(|n| n.to_string_lossy().chars().take(36).collect::<String>())
        },
        str::to_owned,
    );
    let taken = |n: &str| {
        cfg.locations
            .iter()
            .any(|l| locations::same_name(&l.name, n))
    };
    let name = if name.is_some() || !taken(&base) {
        base
    } else {
        (2..100)
            .map(|i| format!("{base} {i}"))
            .find(|n| !taken(n))
            .ok_or_else(|| ChangeError::Refused("no free name for the folder".into()))?
    };
    let name = locations::check_name(&name).map_err(|e| ChangeError::Refused(e.0))?;
    let ids: Vec<String> = cfg.locations.iter().map(|l| l.id.clone()).collect();
    let id = new_location_id(&|id| ids.iter().any(|t| t == id))
        .map_err(|e| ChangeError::Failed(format!("no random source: {e}")))?;
    cfg.locations.push(LocationEntry {
        id,
        path: folder.to_path_buf(),
        name,
        mode,
        created_ms: now,
        created_via,
        unread: false,
    });
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[cfg(unix)] // unix paths; Windows has its own test below
    fn the_page_s_paths_follow_the_text_rules() {
        assert_eq!(absolute_text("/w/app/").unwrap(), PathBuf::from("/w/app"));
        for bad in [
            "w/app",
            "~/app",
            "/w/../etc",
            "/w/./a",
            "/w//a",
            "/w/a\u{202E}b",
            "/w/\n",
        ] {
            assert!(absolute_text(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    #[cfg(windows)]
    fn the_page_s_paths_follow_the_text_rules_of_windows() {
        assert_eq!(
            absolute_text(r"C:\w\app\").unwrap(),
            PathBuf::from(r"C:\w\app")
        );
        assert_eq!(
            absolute_text("C:/w/app").unwrap(),
            PathBuf::from(r"C:\w\app")
        );
        assert_eq!(absolute_text(r"C:\").unwrap(), PathBuf::from(r"C:\"));
        for bad in [
            r"w\app",
            "/w/app",
            r"\\?\C:\w",
            r"\\server\share\w",
            r"C:w",
            r"C:\w\..\etc",
            r"C:\w\.\a",
            r"C:\w\\a",
            r"C:\w\NUL",
            r"C:\w\a:b",
            "C:\\w\\a\u{202E}b",
            "C:\\w\\\n",
        ] {
            assert!(absolute_text(bad).is_err(), "{bad:?}");
        }
    }
}

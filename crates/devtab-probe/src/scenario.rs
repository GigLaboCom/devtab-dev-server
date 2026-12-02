//! Scenarios: named sequences of calls with expectations, and the context they run in.
//!
//! **Adding a scenario** is one of two things:
//!
//! - a file `scenarios/<id>.toml` (see `declarative.rs` and `docs/probe.md`): projects to make, calls with
//!   expected answers, values saved for later steps, `devtab` commands, questions — no Rust, no rebuild;
//! - a Rust type implementing [`Scenario`] in `src/scenarios/`, one line in `src/scenarios/mod.rs`, for what needs
//!   logic (loops over tools found in the system, several ports, timing).
//!
//! Either way the scenario declares what it needs: methods (`methods`: missing from `welcome` → skipped with one
//! sentence, and it starts working by itself once a companion offers them), the pinned server, programs of the
//! system. Every call is recorded as a step — what was sent, what came, how long it took — and checked against the
//! contract, whatever the scenario expects.

use crate::ask::{Answer, Ask, Verdict};
use crate::contract::Contract;
use crate::fixture::Repo;
use crate::port::{CallOpts, Exchange, Hello, Outcome, Port};
use crate::redact::Redactor;
use crate::target::{CmdOut, Target};
use devtab_companion_api::envelope::{ServerFrame, Welcome};
use devtab_companion_api::errors::ErrorBody;
use serde::Serialize;
use serde_json::{Value, json};
use std::fmt::Display;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// How a scenario runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, serde::Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Kind {
    /// Runs by itself.
    Auto,
    /// Prepares steps and asks a person what they see.
    Asks,
    /// Written ahead for what the companion does not offer yet; skipped until it does.
    Later,
}

impl Kind {
    pub fn label(self) -> &'static str {
        match self {
            Self::Auto => "automatic",
            Self::Asks => "asks a person",
            Self::Later => "written ahead",
        }
    }
}

/// What a scenario is, for `list`, selection and the report.
#[derive(Debug, Clone, Serialize)]
pub struct Meta {
    pub id: String,
    /// The owner's probe it answers (`Д4`, `Н1`, `O5`), if any.
    pub probe: Option<String>,
    /// One line: what it checks.
    pub summary: String,
    pub kind: Kind,
    /// Methods it calls: one missing from `welcome` skips it.
    pub methods: Vec<String>,
    /// What else it needs, in words (`server`, `git`, `gpg`, `--remote`); `server` is checked by the runner.
    pub needs: Vec<String>,
    pub tags: Vec<String>,
    /// Whether it changes anything in the companion or on disk (asked first in `--installed`).
    pub changes: bool,
    /// Where it is defined: `built-in` or the file.
    pub source: String,
}

impl Meta {
    /// A built-in scenario's description.
    pub fn new(id: &str, probe: Option<&str>, kind: Kind, summary: &str) -> Self {
        Self {
            id: id.to_owned(),
            probe: probe.map(str::to_owned),
            summary: summary.to_owned(),
            kind,
            methods: Vec::new(),
            needs: Vec::new(),
            tags: Vec::new(),
            changes: false,
            source: "built-in".to_owned(),
        }
    }

    #[must_use]
    pub fn methods(mut self, methods: &[&str]) -> Self {
        self.methods = methods.iter().map(|m| (*m).to_owned()).collect();
        self
    }

    #[must_use]
    pub fn needs(mut self, needs: &[&str]) -> Self {
        self.needs = needs.iter().map(|m| (*m).to_owned()).collect();
        self
    }

    #[must_use]
    pub fn tags(mut self, tags: &[&str]) -> Self {
        self.tags = tags.iter().map(|m| (*m).to_owned()).collect();
        self
    }

    #[must_use]
    pub fn changes(mut self) -> Self {
        self.changes = true;
        self
    }

    pub fn needs_server(&self) -> bool {
        self.needs.iter().any(|n| n == "server")
    }
}

/// Why a scenario stopped early.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Stop {
    Fail(String),
    Skip(String),
}

/// A step's or a scenario's flow: `?` stops it.
pub type Flow<T> = Result<T, Stop>;

/// Turns any error into a failure: `repo.write(..).or_fail()?`.
pub trait OrFail<T> {
    fn or_fail(self) -> Flow<T>;
}

impl<T, E: Display> OrFail<T> for Result<T, E> {
    fn or_fail(self) -> Flow<T> {
        self.map_err(|e| Stop::Fail(e.to_string()))
    }
}

impl<T> OrFail<T> for Option<T> {
    fn or_fail(self) -> Flow<T> {
        self.ok_or_else(|| Stop::Fail("a value the scenario needs is missing".to_owned()))
    }
}

/// A scenario.
pub trait Scenario {
    fn meta(&self) -> Meta;
    fn run(&self, cx: &mut Cx) -> Flow<()>;
}

/// A step's outcome.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum StepStatus {
    /// An expectation held.
    Pass,
    /// An expectation did not hold.
    Fail,
    /// Recorded, nothing expected.
    Info,
    /// A person (or the answer file) answered.
    Answer,
}

/// One recorded step, already redacted.
#[derive(Debug, Clone, Serialize)]
pub struct Step {
    pub title: String,
    pub status: StepStatus,
    pub ms: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sent: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub got: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub answer: Option<Answer>,
}

/// Options of a run every scenario sees.
#[derive(Debug, Clone, Default)]
pub struct RunOpts {
    /// `--yes`: no question before a scenario that changes something (`--installed`).
    pub yes: bool,
    /// `--remote`: a throwaway remote repository for the push scenarios.
    pub remote: Option<String>,
    /// The default timeout of a call.
    pub timeout: Option<Duration>,
    /// `--network`: scenarios may install packages from the public registries into throwaway projects.
    pub network: bool,
}

/// What a call is expected to end with.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Expect {
    Result,
    Error(String),
    /// A result, or one of these errors (what the companion may answer either way).
    Either(Vec<String>),
    /// One of these errors (a refusal, whichever check comes first).
    OneOf(Vec<String>),
}

impl Expect {
    pub fn error(code: &str) -> Self {
        Self::Error(code.to_owned())
    }
}

/// What a scenario runs in.
pub struct Cx<'a> {
    pub target: &'a Target,
    pub contract: Option<&'a Contract>,
    pub opts: &'a RunOpts,
    asker: &'a mut dyn Ask,
    redactor: Redactor,
    id: String,
    port: Option<Port>,
    welcome: Option<Welcome>,
    steps: Vec<Step>,
    soft_failures: usize,
    undo: Vec<String>,
    repos: usize,
    coverage: Coverage,
}

/// What a run touched of the contract: methods called, error codes received.
#[derive(Debug, Clone, Default)]
pub struct Coverage {
    pub methods: std::collections::BTreeSet<String>,
    pub errors: std::collections::BTreeSet<String>,
}

impl Coverage {
    pub fn merge(&mut self, other: &Self) {
        self.methods.extend(other.methods.iter().cloned());
        self.errors.extend(other.errors.iter().cloned());
    }
}

/// What a scenario leaves for the report.
pub struct Record {
    pub steps: Vec<Step>,
    /// Failed soft checks.
    pub failures: usize,
    /// Commands to undo what a person was asked to do.
    pub undo: Vec<String>,
    pub coverage: Coverage,
}

fn ms(d: Duration) -> u64 {
    u64::try_from(d.as_millis()).unwrap_or(u64::MAX)
}

fn error_json(e: &ErrorBody) -> Value {
    serde_json::to_value(e).unwrap_or(Value::Null)
}

impl<'a> Cx<'a> {
    pub fn new(
        target: &'a Target,
        contract: Option<&'a Contract>,
        opts: &'a RunOpts,
        asker: &'a mut dyn Ask,
        id: &str,
    ) -> Self {
        Self {
            target,
            contract,
            opts,
            asker,
            redactor: target.redactor(),
            id: id.to_owned(),
            port: None,
            welcome: None,
            steps: Vec::new(),
            soft_failures: 0,
            undo: Vec::new(),
            repos: 0,
            coverage: Coverage::default(),
        }
    }

    /// The scenario's id.
    pub fn id(&self) -> &str {
        &self.id
    }

    pub fn redactor(&self) -> &Redactor {
        &self.redactor
    }

    /// What the scenario leaves for the report.
    pub fn into_record(self) -> Record {
        Record {
            steps: self.steps,
            failures: self.soft_failures,
            undo: self.undo,
            coverage: self.coverage,
        }
    }

    fn timeout(&self) -> Duration {
        self.opts.timeout.unwrap_or(crate::port::PATIENCE)
    }

    /// Records a step.
    pub fn record(&mut self, step: Step) {
        let mark = match step.status {
            StepStatus::Pass => "ok  ",
            StepStatus::Fail => "FAIL",
            StepStatus::Info => "    ",
            StepStatus::Answer => "ans ",
        };
        let detail = step
            .detail
            .as_deref()
            .map(|d| format!(" — {d}"))
            .unwrap_or_default();
        println!("    {mark} {}{detail}", step.title);
        if step.status == StepStatus::Fail {
            self.soft_failures += 1;
        }
        self.steps.push(step);
    }

    fn step(&mut self, title: impl Into<String>, status: StepStatus, detail: Option<String>) {
        let detail = detail.map(|d| self.redactor.text(&d));
        self.record(Step {
            title: self.redactor.text(&title.into()),
            status,
            ms: 0,
            sent: None,
            got: None,
            detail,
            answer: None,
        });
    }

    /// A line for the report.
    pub fn note(&mut self, text: impl Into<String>) {
        self.step(text, StepStatus::Info, None);
    }

    /// A soft check: recorded; a failed one fails the scenario at its end but lets it go on.
    pub fn check(&mut self, what: impl Into<String>, ok: bool, detail: impl Display) -> bool {
        let detail = detail.to_string();
        self.step(
            what,
            if ok {
                StepStatus::Pass
            } else {
                StepStatus::Fail
            },
            (!detail.is_empty()).then_some(detail),
        );
        ok
    }

    /// A hard check: a failed one stops the scenario.
    pub fn ensure(&mut self, what: impl Into<String>, ok: bool, detail: impl Display) -> Flow<()> {
        let what = what.into();
        if self.check(what.clone(), ok, detail) {
            Ok(())
        } else {
            Err(Stop::Fail(self.redactor.text(&what)))
        }
    }

    /// Stops the scenario as skipped.
    pub fn skip<T>(&self, why: impl Into<String>) -> Flow<T> {
        Err(Stop::Skip(why.into()))
    }

    /// Stops the scenario as failed.
    pub fn fail<T>(&self, why: impl Into<String>) -> Flow<T> {
        Err(Stop::Fail(self.redactor.text(&why.into())))
    }

    // ----- ports -----

    /// The scenario's own connection, opened and greeted on first use.
    pub fn port(&mut self) -> Flow<&mut Port> {
        if self.port.is_none() {
            let mut port = self.new_port()?;
            let w = self.hello_on(&mut port)?;
            self.welcome = Some(w);
            self.port = Some(port);
        }
        self.port
            .as_mut()
            .ok_or_else(|| Stop::Fail("no port".to_owned()))
    }

    /// Closes the scenario's connection (the next call opens a new one).
    pub fn close_port(&mut self) -> Option<i32> {
        self.port.take().and_then(Port::close)
    }

    /// The companion's `welcome` (greeting on first use).
    pub fn welcome(&mut self) -> Flow<&Welcome> {
        self.port()?;
        self.welcome
            .as_ref()
            .ok_or_else(|| Stop::Fail("no welcome".to_owned()))
    }

    /// Whether the companion offers `method`.
    pub fn offers(&mut self, method: &str) -> Flow<bool> {
        Ok(self.welcome()?.methods.iter().any(|m| m == method))
    }

    /// A limit from `welcome.limits`, by its name in the contract (`maxOpenFiles`).
    pub fn limit(&mut self, name: &str) -> Flow<u64> {
        let limits = serde_json::to_value(&self.welcome()?.limits).or_fail()?;
        match limits.get(name).and_then(Value::as_u64) {
            Some(v) => Ok(v),
            None => self.skip(format!("this companion does not announce the limit {name}")),
        }
    }

    /// Another connection, not greeted.
    pub fn new_port(&mut self) -> Flow<Port> {
        self.new_port_as(&self.target.origin.clone())
    }

    /// A connection as another extension would open one.
    pub fn new_port_as(&mut self, origin: &str) -> Flow<Port> {
        Port::open(&self.target.launch_as(origin))
            .map_err(|e| Stop::Fail(format!("cannot start the relay: {e}")))
    }

    /// Greets on `port`; a refusal stops the scenario.
    pub fn hello_on(&mut self, port: &mut Port) -> Flow<Welcome> {
        let started = Instant::now();
        let hello = port.hello(
            "probe",
            &[devtab_companion_api::API_VERSION],
            None,
            self.timeout(),
        );
        let elapsed = ms(started.elapsed());
        match hello {
            Hello::Welcome(w) => {
                self.record(Step {
                    title: "hello".to_owned(),
                    status: StepStatus::Info,
                    ms: elapsed,
                    sent: None,
                    got: None,
                    detail: Some(format!(
                        "companion {}, api {}, server {}, {} methods",
                        w.companion,
                        w.api,
                        w.server,
                        w.methods.len()
                    )),
                    answer: None,
                });
                Ok(*w)
            }
            Hello::Error(e) => self.fail(format!(
                "hello refused: {} ({})",
                e.code.as_str(),
                e.message
            )),
            Hello::Timeout => self.fail("no answer to hello"),
            Hello::Closed => self.fail("the port closed before welcome"),
            Hello::Other(f) => self.fail(format!("not welcome: {f}")),
        }
    }

    // ----- calls -----

    fn call_opts(&self) -> CallOpts {
        CallOpts {
            timeout: self.timeout(),
            cancel_after: None,
        }
    }

    /// A call on the scenario's port, not recorded yet: pass it to [`Cx::judge`] (or record it otherwise).
    pub fn exchange(&mut self, method: &str, params: Value, opts: CallOpts) -> Flow<Exchange> {
        Ok(self.port()?.call(method, params, opts))
    }

    /// A call on the scenario's port, recorded and checked against the contract.
    pub fn call(&mut self, method: &str, params: Value) -> Flow<Exchange> {
        let opts = self.call_opts();
        self.call_with(method, params, opts)
    }

    /// A call with options (a timeout, a cancel after n stream frames), recorded.
    pub fn call_with(&mut self, method: &str, params: Value, opts: CallOpts) -> Flow<Exchange> {
        let ex = self.exchange(method, params, opts)?;
        self.record_exchange(&ex, StepStatus::Info, None);
        Ok(ex)
    }

    /// A call on another port, recorded the same way.
    pub fn call_on(&mut self, port: &mut Port, method: &str, params: Value) -> Exchange {
        let ex = port.call(method, params, self.call_opts());
        self.record_exchange(&ex, StepStatus::Info, None);
        ex
    }

    /// A call on another port expected to end with `expect`.
    pub fn expect_on(
        &mut self,
        port: &mut Port,
        method: &str,
        params: Value,
        expect: &Expect,
    ) -> Exchange {
        let ex = port.call(method, params, self.call_opts());
        self.judge(&ex, expect);
        ex
    }

    /// Records an exchange with a verdict on what was expected; whether it held.
    pub fn judge(&mut self, ex: &Exchange, expect: &Expect) -> bool {
        let ok = match expect {
            Expect::Result => ex.result().is_some(),
            Expect::Error(code) => ex.error_code() == Some(code.as_str()),
            Expect::Either(codes) => {
                ex.result().is_some()
                    || ex
                        .error_code()
                        .is_some_and(|c| codes.iter().any(|x| x == c))
            }
            Expect::OneOf(codes) => ex
                .error_code()
                .is_some_and(|c| codes.iter().any(|x| x == c)),
        };
        let what = match expect {
            Expect::Result => "expected a result".to_owned(),
            Expect::Error(code) => format!("expected error {code}"),
            Expect::Either(codes) => format!("expected a result or error {}", codes.join(" / ")),
            Expect::OneOf(codes) => format!("expected error {}", codes.join(" or ")),
        };
        self.record_exchange(
            ex,
            if ok {
                StepStatus::Pass
            } else {
                StepStatus::Fail
            },
            Some(what),
        );
        ok
    }

    /// Counts an error code received outside a recorded call (a refused `hello`, a burst of raw calls).
    pub fn cover_error(&mut self, code: &str) {
        self.coverage.errors.insert(code.to_owned());
    }

    /// Counts the error of a refused handshake.
    pub fn cover_hello(&mut self, hello: &crate::port::Hello) {
        if let crate::port::Hello::Error(e) = hello {
            self.cover_error(e.code.as_str());
        }
    }

    /// Checks an exchange against `expect`, the contract and the invariants, and records it only when something
    /// does not hold (for scenarios that make hundreds of calls); it counts for the coverage either way.
    pub fn quiet_judge(&mut self, ex: &Exchange, expect: &Expect) -> bool {
        let ok = match expect {
            Expect::Result => ex.result().is_some(),
            Expect::Error(code) => ex.error_code() == Some(code.as_str()),
            Expect::Either(codes) => {
                ex.result().is_some()
                    || ex
                        .error_code()
                        .is_some_and(|c| codes.iter().any(|x| x == c))
            }
            Expect::OneOf(codes) => ex
                .error_code()
                .is_some_and(|c| codes.iter().any(|x| x == c)),
        };
        let internal_expected = matches!(expect, Expect::Error(c) if c == "internal");
        if ok
            && self.invariants(ex, internal_expected).is_empty()
            && self.contract_differences(ex).is_empty()
        {
            self.coverage.methods.insert(ex.method.clone());
            if let Some(code) = ex.error_code() {
                self.coverage.errors.insert(code.to_owned());
            }
            return true;
        }
        self.judge(ex, expect);
        false
    }

    /// Records an exchange; differences from the contract turn the step into a failure.
    pub fn record_exchange(
        &mut self,
        ex: &Exchange,
        status: StepStatus,
        expectation: Option<String>,
    ) {
        let mut details = vec![ex.summary()];
        if let Some(e) = expectation {
            details.push(e);
        }
        if !ex.streams.is_empty() {
            details.push(format!("{} stream frame(s)", ex.streams.len()));
        }
        if !ex.events.is_empty() {
            let names: Vec<String> = ex
                .events
                .iter()
                .filter_map(|r| match &r.frame {
                    ServerFrame::Event { name, .. } => Some(name.clone()),
                    _ => None,
                })
                .collect();
            details.push(format!("events on the way: {}", names.join(", ")));
        }
        if ex.chunks() > 0 {
            details.push(format!(
                "{} chunks, largest frame {} B",
                ex.chunks(),
                ex.largest_frame()
            ));
        }
        if ex.cancelled {
            details.push("cancel sent".to_owned());
        }
        let mut status = status;
        let contract = self.contract_differences(ex);
        if !contract.is_empty() {
            status = StepStatus::Fail;
            details.push(format!("CONTRACT: {}", contract.join("; ")));
        }
        let broken = self.invariants(ex, expectation_is_internal(&details));
        if !broken.is_empty() {
            status = StepStatus::Fail;
            details.push(format!("INVARIANT: {}", broken.join("; ")));
        }
        self.coverage.methods.insert(ex.method.clone());
        let code = match &ex.outcome {
            Outcome::Error(e) | Outcome::Closed(Some(e)) => Some(e.code.as_str()),
            _ => None,
        };
        if let Some(code) = code {
            self.coverage.errors.insert(code.to_owned());
        }
        let got = match &ex.outcome {
            Outcome::Result(v) => Some(self.redactor.value(v)),
            Outcome::Error(e) | Outcome::Closed(Some(e)) => {
                Some(self.redactor.value(&error_json(e)))
            }
            _ => None,
        };
        let streams: Vec<Value> = ex
            .streams
            .iter()
            .filter_map(|r| match &r.frame {
                ServerFrame::Stream { data, .. } => Some(self.redactor.value_keep_text(data)),
                _ => None,
            })
            .collect();
        let got = if streams.is_empty() {
            got
        } else {
            Some(json!({"answer": got, "streams": streams}))
        };
        self.record(Step {
            title: format!("call {} #{}", ex.method, ex.id),
            status,
            ms: ms(ex.elapsed),
            sent: Some(self.redactor.value(&ex.params)),
            got,
            detail: Some(self.redactor.text(&details.join("; "))),
            answer: None,
        });
    }

    /// What must hold of every answer, whatever the scenario expects: no `internal` (the companion did not know
    /// what went wrong), and no absolute path of the companion's home folder in a result or a message (the page
    /// sees `~/`). The output of git and hooks (`output`, stream frames) is the person's own tools' text and is
    /// not checked.
    fn invariants(&self, ex: &Exchange, internal_expected: bool) -> Vec<String> {
        let mut broken = Vec::new();
        let error = match &ex.outcome {
            Outcome::Error(e) | Outcome::Closed(Some(e)) => Some(e),
            _ => None,
        };
        if let Some(e) = error
            && e.code.as_str() == "internal"
            && !internal_expected
        {
            broken.push(format!("the companion answered internal: {}", e.message));
        }
        if self.target.home != self.target.work {
            let home = format!("{}/", self.target.home.display());
            let mut subject = ex.result().cloned().unwrap_or(Value::Null);
            if let Some(e) = error {
                subject = json!({"message": e.message, "data": e.data});
            }
            let mut hits = Vec::new();
            find_strings(&subject, None, &mut |key, s| {
                if key != Some("output") && s.contains(&home) {
                    hits.push(key.unwrap_or("?").to_owned());
                }
            });
            if !hits.is_empty() {
                broken.push(format!(
                    "the home folder's absolute path in {}",
                    hits.join(", ")
                ));
            }
        }
        broken
    }

    fn contract_differences(&self, ex: &Exchange) -> Vec<String> {
        let Some(contract) = self.contract else {
            return Vec::new();
        };
        let mut out = Vec::new();
        if let Some(v) = ex.result()
            && let Some(errors) = contract.check_result(&ex.method, v)
        {
            out.extend(errors);
        }
        for r in &ex.streams {
            if let ServerFrame::Stream { data, .. } = &r.frame
                && let Some(errors) = contract.check_stream(&ex.method, data)
            {
                out.extend(errors.into_iter().map(|e| format!("stream {e}")));
            }
        }
        out
    }

    /// A call expected to succeed; its result. Anything else stops the scenario as failed.
    pub fn ok(&mut self, method: &str, params: Value) -> Flow<Value> {
        let opts = self.call_opts();
        let ex = self.exchange(method, params, opts)?;
        self.judge(&ex, &Expect::Result);
        match ex.outcome {
            Outcome::Result(v) => Ok(v),
            _ => self.fail(format!("{method}: {}", ex.summary())),
        }
    }

    /// A call expected to fail with `code`; its error. Anything else is a failed check (the scenario goes on).
    pub fn err(&mut self, method: &str, params: Value, code: &str) -> Flow<Option<ErrorBody>> {
        let opts = self.call_opts();
        let ex = self.exchange(method, params, opts)?;
        self.judge(&ex, &Expect::Error(code.to_owned()));
        Ok(ex.error().cloned())
    }

    // ----- commands and people -----

    /// `devtab <args>` in `cwd`, recorded.
    pub fn devtab(&mut self, args: &[&str], cwd: &Path) -> CmdOut {
        let out = self.target.devtab(args, cwd);
        self.record_command(
            &format!("devtab {}", args.join(" ")),
            &out,
            StepStatus::Info,
        );
        out
    }

    /// `devtab-open <args>`, recorded.
    pub fn helper(&mut self, args: &[&str]) -> CmdOut {
        let out = self.target.helper(args);
        self.record_command(
            &format!("devtab-open {}", args.join(" ")),
            &out,
            StepStatus::Info,
        );
        out
    }

    /// Records a program's run.
    pub fn record_command(&mut self, line: &str, out: &CmdOut, status: StepStatus) {
        let text = out.text();
        let text = text.trim();
        self.record(Step {
            title: self.redactor.text(&format!("$ {line}")),
            status,
            ms: ms(out.elapsed),
            sent: None,
            got: Some(json!({"exit": out.code, "output": self.redactor.text(text)})),
            detail: Some(format!("exit {}", out.code)),
            answer: None,
        });
    }

    /// What a person does in a terminal: run by the tool in an isolated home; printed for the person to run (and
    /// waited for) with the installed companion, its undo kept for the end of the report.
    pub fn person(&mut self, args: &[&str], cwd: &Path, undo: Option<String>) -> Flow<CmdOut> {
        if self.target.is_isolated() {
            let out = self.devtab(args, cwd);
            return Ok(out);
        }
        let line = format!(
            "cd {} && devtab {}",
            shell_quote(&cwd.to_string_lossy()),
            args.join(" ")
        );
        println!("    run this in a terminal, then answer:\n      {line}");
        let answer = self.asker.ask(
            &format!("{}/run: devtab {}", self.id, args.join(" ")),
            "Did it succeed?",
        );
        if let Some(u) = undo {
            self.undo.push(u);
        }
        let verdict = answer.verdict;
        self.record(Step {
            title: self.redactor.text(&format!("person runs: {line}")),
            status: StepStatus::Answer,
            ms: 0,
            sent: None,
            got: None,
            detail: None,
            answer: Some(answer),
        });
        match verdict {
            Verdict::Yes => Ok(CmdOut::default()),
            Verdict::No => self.fail(format!(
                "the person's command failed: devtab {}",
                args.join(" ")
            )),
            Verdict::Skip => self.skip("the person did not run the command"),
        }
    }

    /// Asks a person (or the answer file) a question about what they see; `key` is unique within the scenario.
    pub fn ask(&mut self, key: &str, question: &str) -> Answer {
        let full = format!("{}/{key}", self.id);
        let answer = self.asker.ask(&full, question);
        self.record(Step {
            title: question.to_owned(),
            status: StepStatus::Answer,
            ms: 0,
            sent: None,
            got: None,
            detail: Some(format!("{full}: {:?}", answer.verdict)),
            answer: Some(answer.clone()),
        });
        answer
    }

    /// A question whose "no" is a failed check (phrased so that "yes" is what should be).
    pub fn confirm(&mut self, key: &str, question: &str) -> Answer {
        let answer = self.ask(key, question);
        if answer.verdict == Verdict::No {
            self.soft_failures += 1;
            if let Some(last) = self.steps.last_mut() {
                last.status = StepStatus::Fail;
            }
        }
        answer
    }

    /// Whether every question of the scenario was skipped (and there was at least one).
    pub fn all_answers_skipped(&self) -> bool {
        let answers: Vec<&Answer> = self
            .steps
            .iter()
            .filter_map(|s| s.answer.as_ref())
            .collect();
        !answers.is_empty() && answers.iter().all(|a| a.verdict == Verdict::Skip)
    }

    /// Prints what a person should do now (a command, where to look); nothing is recorded but the line.
    pub fn tell(&mut self, text: &str) {
        println!("    → {text}");
        self.note(format!("told the person: {text}"));
    }

    /// Whether a person is there.
    pub fn interactive(&self) -> bool {
        self.asker.interactive()
    }

    /// Keeps a command for the person to undo what the scenario asked of them.
    pub fn undo(&mut self, command: impl Into<String>) {
        self.undo.push(command.into());
    }

    // ----- projects -----

    /// A new throwaway repository in the run's folder, named after the scenario.
    pub fn repo(&mut self, label: &str) -> Flow<Repo> {
        self.repos += 1;
        let name = format!("{}-{label}-{}", self.id, self.repos);
        Repo::init(&self.target.work, &name).or_fail()
    }

    /// A throwaway folder (not a repository) in the run's folder.
    pub fn folder(&mut self, label: &str) -> Flow<PathBuf> {
        self.repos += 1;
        let dir = self
            .target
            .work
            .join(format!("{}-{label}-{}", self.id, self.repos));
        std::fs::create_dir_all(&dir).or_fail()?;
        dir.canonicalize().or_fail()
    }

    /// Adds a repository to the companion (`devtab add [--write]` in its folder, as the person would) and finds
    /// its id in `projects.list`.
    pub fn add(&mut self, repo: &Repo, write: bool) -> Flow<String> {
        let args: &[&str] = if write { &["add", "--write"] } else { &["add"] };
        let undo = format!(
            "devtab remove {}",
            shell_quote(&repo.root.to_string_lossy())
        );
        let out = self.person(args, &repo.root, Some(undo))?;
        if self.target.is_isolated() {
            self.ensure("the project is added", out.code == 0, out.text().trim())?;
        }
        self.project_id(&repo.name)
    }

    /// The id of the added project whose folder is named `name`.
    pub fn project_id(&mut self, name: &str) -> Flow<String> {
        let list = self.ok("projects.list", json!({}))?;
        let suffix = format!("/{name}");
        let found = list
            .as_array()
            .into_iter()
            .flatten()
            .find(|p| {
                p["displayPath"]
                    .as_str()
                    .is_some_and(|d| d.ends_with(&suffix))
            })
            .and_then(|p| p["id"].as_str().map(str::to_owned));
        match found {
            Some(id) => Ok(id),
            None => self.fail(format!("the project {name} is not in projects.list")),
        }
    }

    /// `git.status` of a project and the `expect` a commit or rollback of `paths` needs: each file's version as
    /// `git.status` shows it, or, for a file it does not list (no change), as `file.read` gives it.
    pub fn expect_for(&mut self, project: &str, paths: &[&str]) -> Flow<(Value, Value)> {
        let status = self.ok("git.status", json!({"project": project}))?;
        let mut files: Vec<Value> = Vec::new();
        for p in paths {
            let entry = status["files"]
                .as_array()
                .into_iter()
                .flatten()
                .find(|f| f["path"] == *p)
                .cloned();
            let file = if let Some(e) = entry {
                json!({"path": p, "diskHash": e["diskHash"], "diskBytesHash": e["diskBytesHash"]})
            } else {
                let ex = self.call("file.read", json!({"project": project, "path": p}))?;
                json!({"path": p, "diskHash": ex.result().map_or(Value::Null, |r| r["hash"].clone()), "diskBytesHash": null})
            };
            files.push(file);
        }
        let expect = json!({"headSha": status["headSha"], "files": files});
        Ok((status, expect))
    }
}

/// Keeps to a rate the companion enforces (`opensPerTenSeconds`, links counted apart): waits before an action
/// that would go over it. An action counts from when the next one is asked for — it had been answered by then, so
/// the companion counted it no later — not from when it was sent: a slow answer cannot bring two actions closer
/// than the window on the companion's side.
pub struct Pacer {
    per: usize,
    window: Duration,
    times: std::collections::VecDeque<Instant>,
    /// An action allowed by the last wait, not counted yet.
    pending: bool,
}

impl Pacer {
    pub fn new(per: usize, window: Duration) -> Self {
        Self {
            per: per.max(1),
            window,
            times: std::collections::VecDeque::new(),
            pending: false,
        }
    }

    /// Waits until one more action keeps within the rate.
    pub fn wait(&mut self) {
        if std::mem::take(&mut self.pending) {
            self.times.push_back(Instant::now());
        }
        while let Some(first) = self.times.front() {
            if first.elapsed() >= self.window {
                self.times.pop_front();
            } else if self.times.len() >= self.per {
                std::thread::sleep(self.window.saturating_sub(first.elapsed()));
            } else {
                break;
            }
        }
        self.pending = true;
    }
}

fn expectation_is_internal(details: &[String]) -> bool {
    details.iter().any(|d| d == "expected error internal")
}

/// Calls `f` with every string of `v` and the key it is under.
fn find_strings(v: &Value, key: Option<&str>, f: &mut dyn FnMut(Option<&str>, &str)) {
    match v {
        Value::String(s) => f(key, s),
        Value::Array(items) => items.iter().for_each(|i| find_strings(i, key, f)),
        Value::Object(map) => map.iter().for_each(|(k, i)| find_strings(i, Some(k), f)),
        _ => {}
    }
}

/// Quotes a word for a POSIX shell when it needs it.
pub fn shell_quote(s: &str) -> String {
    if !s.is_empty()
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || "/._-~:=@".contains(c))
    {
        s.to_owned()
    } else {
        format!("'{}'", s.replace('\'', "'\\''"))
    }
}

/// The scenarios a run knows: the built-in ones and those loaded from files.
#[derive(Default)]
pub struct Registry {
    items: Vec<Box<dyn Scenario>>,
}

impl Registry {
    pub fn add(&mut self, scenario: Box<dyn Scenario>) -> Result<(), String> {
        let id = scenario.meta().id;
        if self.find(&id).is_some() {
            return Err(format!("two scenarios are named {id}"));
        }
        self.items.push(scenario);
        Ok(())
    }

    pub fn find(&self, id: &str) -> Option<&dyn Scenario> {
        self.items
            .iter()
            .find(|s| s.meta().id == id)
            .map(AsRef::as_ref)
    }

    pub fn all(&self) -> impl Iterator<Item = &dyn Scenario> {
        self.items.iter().map(AsRef::as_ref)
    }

    /// The scenarios to run: by id, by the owner's probe (`Д4`), by tag (`tag:git`), or every one.
    pub fn select(&self, names: &[String], all: bool) -> Result<Vec<&dyn Scenario>, String> {
        if all || names.is_empty() {
            return Ok(self.all().collect());
        }
        let mut out: Vec<&dyn Scenario> = Vec::new();
        for name in names {
            let matched: Vec<&dyn Scenario> = self
                .all()
                .filter(|s| {
                    let m = s.meta();
                    m.id == *name
                        || m.probe
                            .as_deref()
                            .is_some_and(|p| p.split(',').any(|x| x.trim() == name))
                        || name
                            .strip_prefix("tag:")
                            .is_some_and(|t| m.tags.iter().any(|x| x == t))
                })
                .collect();
            if matched.is_empty() {
                return Err(format!("no scenario {name}; see `devtab-probe list`"));
            }
            for s in matched {
                if !out.iter().any(|o| o.meta().id == s.meta().id) {
                    out.push(s);
                }
            }
        }
        Ok(out)
    }
}

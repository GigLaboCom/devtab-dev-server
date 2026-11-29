//! The report of a run: a readable `.md` and a `.json` with the same data. At the top: the system, the versions
//! of the companion, its server and this tool, the mode. Per scenario: its steps, its verdict (passed, failed,
//! skipped and why), its time. Everything in it went through the redactor when it was recorded.

use crate::scenario::{Kind, Step, StepStatus};
use serde::Serialize;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

/// A scenario's verdict.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Verdict {
    Passed,
    Failed,
    Skipped,
}

impl Verdict {
    pub fn label(self) -> &'static str {
        match self {
            Self::Passed => "passed",
            Self::Failed => "FAILED",
            Self::Skipped => "skipped",
        }
    }
}

/// One scenario's record.
#[derive(Debug, Clone, Serialize)]
pub struct ScenarioReport {
    pub id: String,
    pub probe: Option<String>,
    pub summary: String,
    pub kind: Kind,
    pub source: String,
    pub verdict: Verdict,
    /// Why it failed or was skipped.
    pub reason: Option<String>,
    pub ms: u64,
    pub steps: Vec<Step>,
    /// Commands for the person to undo what the scenario asked of them.
    pub undo: Vec<String>,
}

/// A probe of the owner's this tool cannot run, and what it would take.
#[derive(Debug, Clone, Serialize)]
pub struct Outside {
    pub probe: String,
    pub what: String,
    pub needs: String,
}

/// What the run touched of the contract, and what it never did.
#[derive(Debug, Clone, Default, Serialize)]
pub struct CoverageReport {
    /// Methods the scenarios called.
    pub methods_called: Vec<String>,
    /// Methods the companion offers that no scenario called.
    pub methods_not_called: Vec<String>,
    /// Methods of the contract the companion does not offer.
    pub methods_not_offered: Vec<String>,
    /// Error codes received.
    pub errors_seen: Vec<String>,
    /// Error codes this companion may send that no scenario received.
    pub errors_not_seen: Vec<String>,
}

impl CoverageReport {
    pub fn new(
        seen: &crate::scenario::Coverage,
        offered: &[String],
        contract: Option<&crate::contract::Contract>,
    ) -> Self {
        let known =
            |m: &str| offered.iter().any(|o| o == m) || contract.is_some_and(|c| c.knows(m));
        let called: Vec<String> = seen.methods.iter().filter(|m| known(m)).cloned().collect();
        let not_called = offered
            .iter()
            .filter(|m| !seen.methods.contains(*m))
            .cloned()
            .collect();
        let not_offered = contract
            .map(|c| {
                c.methods()
                    .filter(|m| !offered.iter().any(|o| o == m))
                    .map(str::to_owned)
                    .collect()
            })
            .unwrap_or_default();
        let errors_not_seen = devtab_companion_api::errors::ErrorCode::ALL
            .iter()
            .filter(|c| c.since() != "write" && !seen.errors.contains(c.as_str()))
            .map(|c| c.as_str().to_owned())
            .collect();
        Self {
            methods_called: called,
            methods_not_called: not_called,
            methods_not_offered: not_offered,
            errors_seen: seen.errors.iter().cloned().collect(),
            errors_not_seen,
        }
    }
}

/// The whole run.
#[derive(Debug, Clone, Serialize)]
pub struct Report {
    pub tool: String,
    pub os: String,
    pub arch: String,
    pub mode: crate::target::Mode,
    pub companion: Option<String>,
    pub server: Option<String>,
    pub api: Option<u32>,
    pub methods: Vec<String>,
    /// Unix time of the start, in seconds.
    pub started: u64,
    pub ms: u64,
    pub scenarios: Vec<ScenarioReport>,
    pub coverage: CoverageReport,
    pub outside: Vec<Outside>,
    pub notes: Vec<String>,
}

impl Report {
    pub fn count(&self, v: Verdict) -> usize {
        self.scenarios.iter().filter(|s| s.verdict == v).count()
    }

    /// Whether every scenario that ran passed.
    pub fn passed(&self) -> bool {
        self.count(Verdict::Failed) == 0
    }

    /// The `.json` and `.md` files: `path` names the `.md`; the `.json` goes beside it.
    pub fn write(&self, path: &Path) -> Result<(PathBuf, PathBuf), String> {
        let md = if path.extension().is_some_and(|e| e == "md") {
            path.to_path_buf()
        } else {
            path.with_extension("md")
        };
        let json = md.with_extension("json");
        if let Some(parent) = md.parent().filter(|p| !p.as_os_str().is_empty()) {
            std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        std::fs::write(&md, self.markdown()).map_err(|e| format!("{}: {e}", md.display()))?;
        let text = serde_json::to_string_pretty(self).map_err(|e| e.to_string())?;
        std::fs::write(&json, text + "\n").map_err(|e| format!("{}: {e}", json.display()))?;
        Ok((md, json))
    }

    /// The readable report.
    #[allow(clippy::too_many_lines)] // the sections, in their order
    pub fn markdown(&self) -> String {
        let mut o = String::new();
        let _ = writeln!(o, "# devtab-probe report\n");
        let _ = writeln!(o, "| | |\n|---|---|");
        let _ = writeln!(o, "| tool | {} |", self.tool);
        let _ = writeln!(o, "| system | {} {} |", self.os, self.arch);
        let _ = writeln!(
            o,
            "| mode | {} |",
            serde_json::to_value(self.mode)
                .ok()
                .and_then(|v| v.as_str().map(str::to_owned))
                .unwrap_or_default()
        );
        let _ = writeln!(
            o,
            "| companion | {} |",
            self.companion.as_deref().unwrap_or("—")
        );
        let _ = writeln!(o, "| server | {} |", self.server.as_deref().unwrap_or("—"));
        let _ = writeln!(
            o,
            "| API | {} |",
            self.api.map_or_else(|| "—".to_owned(), |a| a.to_string())
        );
        let _ = writeln!(o, "| started | {} (Unix time) |", self.started);
        let _ = writeln!(o, "| took | {:.1} s |", secs(self.ms));
        let _ = writeln!(
            o,
            "| result | {} passed, {} failed, {} skipped |\n",
            self.count(Verdict::Passed),
            self.count(Verdict::Failed),
            self.count(Verdict::Skipped)
        );
        let _ = writeln!(
            o,
            "## Summary\n\n| Scenario | Probe | Kind | Result | Time | Why |\n|---|---|---|---|---|---|"
        );
        for s in &self.scenarios {
            let _ = writeln!(
                o,
                "| `{}` | {} | {} | {} | {:.1} s | {} |",
                s.id,
                s.probe.as_deref().unwrap_or("—"),
                s.kind.label(),
                s.verdict.label(),
                secs(s.ms),
                cell(s.reason.as_deref().unwrap_or(""))
            );
        }
        let undo: Vec<&String> = self.scenarios.iter().flat_map(|s| &s.undo).collect();
        if !undo.is_empty() {
            let _ = writeln!(o, "\n## To undo what was asked of you\n\n```sh");
            for u in undo {
                let _ = writeln!(o, "{u}");
            }
            let _ = writeln!(o, "```");
        }
        let c = &self.coverage;
        if !c.methods_called.is_empty() {
            let _ = writeln!(
                o,
                "\n## Coverage of the contract\n\n- methods called ({}): {}\n- offered, never called ({}): {}\n- in the contract, not offered ({}): {}\n- errors received ({}): {}\n- errors never received ({}): {}",
                c.methods_called.len(),
                list(&c.methods_called),
                c.methods_not_called.len(),
                list(&c.methods_not_called),
                c.methods_not_offered.len(),
                list(&c.methods_not_offered),
                c.errors_seen.len(),
                list(&c.errors_seen),
                c.errors_not_seen.len(),
                list(&c.errors_not_seen)
            );
        }
        if !self.outside.is_empty() {
            let _ = writeln!(
                o,
                "\n## Outside this tool\n\n| Probe | What | What it would take |\n|---|---|---|"
            );
            for x in &self.outside {
                let _ = writeln!(
                    o,
                    "| {} | {} | {} |",
                    x.probe,
                    cell(&x.what),
                    cell(&x.needs)
                );
            }
        }
        if !self.notes.is_empty() {
            let _ = writeln!(o, "\n## Notes\n");
            for n in &self.notes {
                let _ = writeln!(o, "- {n}");
            }
        }
        let _ = writeln!(o, "\n## Steps");
        for s in &self.scenarios {
            let _ = writeln!(
                o,
                "\n### `{}` — {}\n\n{} ({}, {}). {:.1} s.{}\n",
                s.id,
                s.summary,
                s.verdict.label(),
                s.kind.label(),
                s.source,
                secs(s.ms),
                s.reason
                    .as_deref()
                    .map(|r| format!(" {r}"))
                    .unwrap_or_default()
            );
            for (i, step) in s.steps.iter().enumerate() {
                let mark = match step.status {
                    StepStatus::Pass => "ok",
                    StepStatus::Fail => "**FAIL**",
                    StepStatus::Info => "·",
                    StepStatus::Answer => "answer",
                };
                let _ = write!(o, "{}. {mark} {} ({} ms)", i + 1, step.title, step.ms);
                if let Some(d) = &step.detail {
                    let _ = write!(o, " — {d}");
                }
                if let Some(a) = &step.answer {
                    let _ = write!(
                        o,
                        " — {:?} from {}{}",
                        a.verdict,
                        a.from,
                        if a.note.is_empty() {
                            String::new()
                        } else {
                            format!(": {}", a.note)
                        }
                    );
                }
                let _ = writeln!(o);
                if let Some(sent) = &step.sent {
                    let _ = writeln!(o, "   - sent: `{}`", short_json(sent));
                }
                if let Some(got) = &step.got {
                    let _ = writeln!(o, "   - got: `{}`", short_json(got));
                }
            }
        }
        o
    }
}

#[allow(clippy::cast_precision_loss)] // milliseconds of a run
fn secs(ms: u64) -> f64 {
    ms as f64 / 1000.0
}

fn list(items: &[String]) -> String {
    if items.is_empty() {
        "—".to_owned()
    } else {
        items
            .iter()
            .map(|i| format!("`{i}`"))
            .collect::<Vec<_>>()
            .join(", ")
    }
}

fn cell(s: &str) -> String {
    s.replace('|', "\\|").replace('\n', " ")
}

/// JSON on one line, at most 600 characters, with backticks escaped for Markdown.
fn short_json(v: &serde_json::Value) -> String {
    let text = v.to_string().replace('`', "'");
    if text.chars().count() > 600 {
        let head: String = text.chars().take(600).collect();
        format!("{head}… ({} characters)", text.chars().count())
    } else {
        text
    }
}

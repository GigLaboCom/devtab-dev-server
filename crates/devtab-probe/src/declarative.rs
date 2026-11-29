//! Scenarios written as files: `scenarios/<id>.toml` next to this crate (or any folder given with
//! `--scenarios`). A file declares what the scenario needs, the throwaway projects to make, and its steps:
//!
//! ```toml
//! id = "read-a-file"
//! summary = "A file of a read-only project reads back as written"
//! kind = "auto"                 # auto | asks | later
//! methods = ["file.read"]       # missing from `welcome` → skipped
//! needs = ["server"]
//! tags = ["read"]
//!
//! [[project]]
//! name = "app"                  # ${app} is its id, ${app.root} its folder
//! write = false
//! files = { "src/a.txt" = "one\n" }
//! commit = true                 # commit the files before the changes
//! changes = { "src/a.txt" = "two\n" }
//!
//! [[step]]
//! call = "file.read"
//! params = { project = "${app}", path = "src/a.txt" }
//! expect = "result"             # or "error:<code>", or "any"
//! save = { hash = "/hash" }     # JSON pointers into the result → ${hash}
//! check = [{ at = "/text", equals = "two\n" }, { at = "/encoding", equals = "utf-8" }]
//!
//! [[step]]
//! remove = "app/src/a.txt"      # a file removed on disk
//!
//! [[step]]
//! call = "history.project"
//! params = { project = "${app}" }
//! retry = 15                    # repeated for up to 15 s until the expectation and the checks hold
//! check = [{ at = "/deleted", contains = "src/a.txt" }]
//!
//! [[step]]
//! devtab = ["status"]           # also: cwd = "${app.root}", code = 0, contains = "running"
//!
//! [[step]]
//! ask = "Did the page show the file?"
//! key = "shown"
//! ```

use crate::scenario::{Cx, Expect, Flow, Kind, Meta, OrFail, Scenario, StepStatus};
use serde::Deserialize;
use serde_json::Value;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FileScenario {
    pub id: String,
    pub summary: String,
    #[serde(default)]
    pub probe: Option<String>,
    #[serde(default = "auto")]
    pub kind: Kind,
    #[serde(default)]
    pub methods: Vec<String>,
    #[serde(default)]
    pub needs: Vec<String>,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default, rename = "project")]
    pub projects: Vec<ProjectSpec>,
    #[serde(default, rename = "step")]
    pub steps: Vec<StepSpec>,
    #[serde(skip)]
    pub file: PathBuf,
}

fn auto() -> Kind {
    Kind::Auto
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProjectSpec {
    pub name: String,
    #[serde(default)]
    pub write: bool,
    #[serde(default)]
    pub files: BTreeMap<String, String>,
    #[serde(default = "yes")]
    pub commit: bool,
    #[serde(default)]
    pub changes: BTreeMap<String, String>,
    /// Hooks in `.git/hooks/`: name → script.
    #[serde(default)]
    pub hooks: BTreeMap<String, String>,
    /// Whether to add it to the companion (default yes).
    #[serde(default = "yes")]
    pub add: bool,
}

fn yes() -> bool {
    true
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StepSpec {
    /// A method call.
    #[serde(default)]
    pub call: Option<String>,
    #[serde(default)]
    pub params: Option<toml::Value>,
    /// `result` (default for a call), `error:<code>`, `any`.
    #[serde(default)]
    pub expect: Option<String>,
    #[serde(default)]
    pub save: BTreeMap<String, String>,
    #[serde(default)]
    pub check: Vec<CheckSpec>,
    /// A `devtab` command.
    #[serde(default)]
    pub devtab: Option<Vec<String>>,
    #[serde(default)]
    pub cwd: Option<String>,
    #[serde(default)]
    pub code: Option<i32>,
    #[serde(default)]
    pub contains: Option<String>,
    /// A question to a person.
    #[serde(default)]
    pub ask: Option<String>,
    #[serde(default)]
    pub key: Option<String>,
    /// A line for the report (or, with `ask`, what to do first).
    #[serde(default)]
    pub note: Option<String>,
    /// Writes a file of a project (`"<project>/<path>"`) before the next step.
    #[serde(default)]
    pub write: Option<String>,
    #[serde(default)]
    pub text: Option<String>,
    /// Removes a file of a project (`"<project>/<path>"`) from disk.
    #[serde(default)]
    pub remove: Option<String>,
    /// For a call: repeat it for up to this many seconds until the expectation and every check hold (what the
    /// companion learns from the disk a moment later).
    #[serde(default)]
    pub retry: Option<u64>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CheckSpec {
    /// A JSON pointer into the result (or the error: `/code`, `/data/...`).
    pub at: String,
    #[serde(default)]
    pub equals: Option<toml::Value>,
    #[serde(default)]
    pub contains: Option<toml::Value>,
    #[serde(default)]
    pub exists: Option<bool>,
    /// The length of an array or a string.
    #[serde(default)]
    pub len: Option<usize>,
}

impl FileScenario {
    pub fn parse(text: &str, file: &Path) -> Result<Self, String> {
        let mut s: Self = toml::from_str(text).map_err(|e| format!("{}: {e}", file.display()))?;
        s.file = file.to_path_buf();
        for (i, step) in s.steps.iter().enumerate() {
            let kinds = [
                step.call.is_some(),
                step.devtab.is_some(),
                step.ask.is_some(),
                step.write.is_some(),
                step.remove.is_some(),
            ]
            .iter()
            .filter(|k| **k)
            .count();
            if kinds > 1 || (kinds == 0 && step.note.is_none()) {
                return Err(format!(
                    "{}: step {} must be one of call, devtab, ask, write, remove or note",
                    file.display(),
                    i + 1
                ));
            }
            if let Some(e) = &step.expect
                && !(e == "result" || e == "any" || e.starts_with("error:"))
            {
                return Err(format!(
                    "{}: step {}: expect is result, any or error:<code>",
                    file.display(),
                    i + 1
                ));
            }
        }
        Ok(s)
    }
}

/// Every `*.toml` in `dir`, sorted by name.
pub fn load_dir(dir: &Path) -> Result<Vec<FileScenario>, String> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Ok(Vec::new());
    };
    let mut files: Vec<PathBuf> = entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|e| e == "toml"))
        .collect();
    files.sort();
    files
        .iter()
        .map(|f| {
            let text = std::fs::read_to_string(f).map_err(|e| format!("{}: {e}", f.display()))?;
            FileScenario::parse(&text, f)
        })
        .collect()
}

/// The folder of the files that come with this crate.
pub fn default_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("scenarios")
}

fn to_json(v: &toml::Value) -> Value {
    serde_json::to_value(v).unwrap_or(Value::Null)
}

/// `${name}` replaced in every string; a string that is only `${name}` takes the value's own type.
pub fn substitute(v: &Value, vars: &BTreeMap<String, Value>) -> Value {
    match v {
        Value::String(s) => {
            if let Some(name) = s.strip_prefix("${").and_then(|r| r.strip_suffix('}'))
                && !name.contains("${")
                && let Some(value) = vars.get(name)
            {
                return value.clone();
            }
            let mut out = s.clone();
            for (name, value) in vars {
                let pattern = format!("${{{name}}}");
                if out.contains(&pattern) {
                    let text = value
                        .as_str()
                        .map_or_else(|| value.to_string(), str::to_owned);
                    out = out.replace(&pattern, &text);
                }
            }
            Value::String(out)
        }
        Value::Array(items) => Value::Array(items.iter().map(|i| substitute(i, vars)).collect()),
        Value::Object(map) => Value::Object(
            map.iter()
                .map(|(k, i)| (k.clone(), substitute(i, vars)))
                .collect(),
        ),
        other => other.clone(),
    }
}

/// Whether one check holds; the reason when not.
pub fn check(
    value: &Value,
    spec: &CheckSpec,
    vars: &BTreeMap<String, Value>,
) -> Result<(), String> {
    let found = value.pointer(&spec.at);
    if let Some(should) = spec.exists
        && found.is_some() != should
    {
        return Err(format!(
            "{} {}",
            spec.at,
            if should { "is missing" } else { "is there" }
        ));
    }
    if let Some(expected) = &spec.equals {
        let expected = substitute(&to_json(expected), vars);
        if found != Some(&expected) {
            return Err(format!(
                "{} is {} where {expected} was expected",
                spec.at,
                found.map_or("missing".to_owned(), Value::to_string)
            ));
        }
    }
    if let Some(part) = &spec.contains {
        let part = substitute(&to_json(part), vars);
        let ok = match (found, &part) {
            (Some(Value::String(s)), Value::String(p)) => s.contains(p.as_str()),
            (Some(Value::Array(items)), p) => items.contains(p),
            _ => false,
        };
        if !ok {
            return Err(format!("{} does not contain {part}", spec.at));
        }
    }
    if let Some(n) = spec.len {
        let len = match found {
            Some(Value::Array(a)) => Some(a.len()),
            Some(Value::String(s)) => Some(s.chars().count()),
            _ => None,
        };
        if len != Some(n) {
            return Err(format!(
                "{} has length {len:?} where {n} was expected",
                spec.at
            ));
        }
    }
    Ok(())
}

/// Whether an exchange meets the step's expectation and checks (for `retry`).
fn holds(
    ex: &crate::port::Exchange,
    expect: Option<&Expect>,
    checks: &[CheckSpec],
    vars: &BTreeMap<String, Value>,
) -> bool {
    let expected = match expect {
        None => true,
        Some(Expect::Result) => ex.result().is_some(),
        Some(Expect::Error(code)) => ex.error_code() == Some(code.as_str()),
        Some(Expect::Either(codes)) => {
            ex.result().is_some()
                || ex
                    .error_code()
                    .is_some_and(|c| codes.iter().any(|x| x == c))
        }
        Some(Expect::OneOf(codes)) => ex
            .error_code()
            .is_some_and(|c| codes.iter().any(|x| x == c)),
    };
    let subject = ex
        .result()
        .cloned()
        .or_else(|| ex.error().and_then(|e| serde_json::to_value(e).ok()))
        .unwrap_or(Value::Null);
    expected && checks.iter().all(|c| check(&subject, c, vars).is_ok())
}

impl Scenario for FileScenario {
    fn meta(&self) -> Meta {
        Meta {
            id: self.id.clone(),
            probe: self.probe.clone(),
            summary: self.summary.clone(),
            kind: self.kind,
            methods: self.methods.clone(),
            needs: self.needs.clone(),
            tags: self.tags.clone(),
            changes: !self.projects.is_empty(),
            source: self
                .file
                .file_name()
                .map_or_else(|| "file".to_owned(), |n| n.to_string_lossy().into_owned()),
        }
    }

    #[allow(clippy::too_many_lines)] // a scenario's steps, in their order
    fn run(&self, cx: &mut Cx) -> Flow<()> {
        let mut vars: BTreeMap<String, Value> = BTreeMap::new();
        let mut repos = BTreeMap::new();
        for p in &self.projects {
            let repo = cx.repo(&p.name)?;
            for (path, text) in &p.files {
                repo.write(path, text).or_fail()?;
            }
            for (name, body) in &p.hooks {
                repo.hook(name, body).or_fail()?;
            }
            if p.commit && !p.files.is_empty() {
                repo.commit_all("Files of the scenario").or_fail()?;
            }
            for (path, text) in &p.changes {
                repo.write(path, text).or_fail()?;
            }
            vars.insert(
                format!("{}.root", p.name),
                Value::String(repo.root.to_string_lossy().into_owned()),
            );
            if p.add {
                let id = cx.add(&repo, p.write)?;
                vars.insert(p.name.clone(), Value::String(id));
            }
            repos.insert(p.name.clone(), repo);
        }
        for step in &self.steps {
            if let Some(method) = &step.call {
                let params = step
                    .params
                    .as_ref()
                    .map_or(Value::Object(serde_json::Map::new()), |p| {
                        substitute(&to_json(p), &vars)
                    });
                let expect = match step.expect.as_deref() {
                    None | Some("result") => Some(Expect::Result),
                    Some("any") => None,
                    Some(e) => e.strip_prefix("error:").map(Expect::error),
                };
                let opts = crate::port::CallOpts {
                    timeout: cx
                        .opts
                        .timeout
                        .unwrap_or(std::time::Duration::from_secs(30)),
                    cancel_after: None,
                };
                let deadline = std::time::Instant::now()
                    + std::time::Duration::from_secs(step.retry.unwrap_or(0));
                let mut tries = 0;
                let ex = loop {
                    tries += 1;
                    let ex = cx.exchange(method, params.clone(), opts)?;
                    if std::time::Instant::now() >= deadline
                        || holds(&ex, expect.as_ref(), &step.check, &vars)
                    {
                        break ex;
                    }
                    std::thread::sleep(std::time::Duration::from_millis(500));
                };
                if tries > 1 {
                    cx.note(format!("{method}: {tries} tries"));
                }
                match &expect {
                    Some(e) => {
                        cx.judge(&ex, e);
                    }
                    None => cx.record_exchange(&ex, StepStatus::Info, None),
                }
                let subject = ex
                    .result()
                    .cloned()
                    .or_else(|| ex.error().and_then(|e| serde_json::to_value(e).ok()))
                    .unwrap_or(Value::Null);
                for c in &step.check {
                    match check(&subject, c, &vars) {
                        Ok(()) => cx.check(format!("{method} {}", c.at), true, ""),
                        Err(why) => cx.check(format!("{method} {}", c.at), false, why),
                    };
                }
                for (name, pointer) in &step.save {
                    match subject.pointer(pointer) {
                        Some(v) => {
                            vars.insert(name.clone(), v.clone());
                        }
                        None => {
                            return cx
                                .fail(format!("{method}: nothing at {pointer} to save as {name}"));
                        }
                    }
                }
            } else if let Some(args) = &step.devtab {
                let args: Vec<String> = args
                    .iter()
                    .map(|a| {
                        substitute(&Value::String(a.clone()), &vars)
                            .as_str()
                            .unwrap_or_default()
                            .to_owned()
                    })
                    .collect();
                let refs: Vec<&str> = args.iter().map(String::as_str).collect();
                let cwd = step.cwd.as_ref().map_or_else(
                    || cx.target.work.clone(),
                    |c| {
                        PathBuf::from(
                            substitute(&Value::String(c.clone()), &vars)
                                .as_str()
                                .unwrap_or_default(),
                        )
                    },
                );
                let out = cx.devtab(&refs, &cwd);
                if let Some(code) = step.code {
                    cx.check(
                        format!("devtab {} exits {code}", args.join(" ")),
                        out.code == code,
                        format!("exit {}", out.code),
                    );
                }
                if let Some(part) = &step.contains {
                    let part = substitute(&Value::String(part.clone()), &vars);
                    let part = part.as_str().unwrap_or_default();
                    cx.check(
                        format!("devtab {} says “{part}”", args.join(" ")),
                        out.text().contains(part),
                        "",
                    );
                }
            } else if let Some(question) = &step.ask {
                if let Some(n) = &step.note {
                    cx.tell(n);
                }
                let key = step
                    .key
                    .clone()
                    .unwrap_or_else(|| format!("q{}", question.len()));
                cx.ask(&key, question);
            } else if let Some(target) = &step.write {
                let (name, path) = target.split_once('/').or_fail()?;
                let repo = repos.get(name).or_fail()?;
                repo.write(path, step.text.as_deref().unwrap_or_default())
                    .or_fail()?;
                cx.note(format!("wrote {path} in {name}"));
            } else if let Some(target) = &step.remove {
                let (name, path) = target.split_once('/').or_fail()?;
                let repo = repos.get(name).or_fail()?;
                repo.remove(path).or_fail()?;
                cx.note(format!("removed {path} in {name}"));
            } else if let Some(n) = &step.note {
                cx.note(n.clone());
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn variables_keep_their_type_when_alone() {
        let vars = BTreeMap::from([("p".to_owned(), json!("p_1")), ("n".to_owned(), json!(3))]);
        let v = substitute(
            &json!({"project": "${p}", "line": "${n}", "label": "n=${n} in ${p}"}),
            &vars,
        );
        assert_eq!(
            v,
            json!({"project": "p_1", "line": 3, "label": "n=3 in p_1"})
        );
    }

    #[test]
    fn checks_report_what_differs() {
        let vars = BTreeMap::new();
        let value = json!({"text": "two\n", "items": ["a", "b"]});
        let spec = |s: &str| -> CheckSpec { toml::from_str(s).unwrap() };
        assert!(check(&value, &spec("at = \"/text\"\nequals = \"two\\n\""), &vars).is_ok());
        assert!(check(&value, &spec("at = \"/text\"\nequals = \"one\""), &vars).is_err());
        assert!(
            check(
                &value,
                &spec("at = \"/items\"\ncontains = \"b\"\nlen = 2"),
                &vars
            )
            .is_ok()
        );
        assert!(check(&value, &spec("at = \"/gone\"\nexists = false"), &vars).is_ok());
    }

    #[test]
    fn a_step_is_exactly_one_thing() {
        let bad = "id = \"x\"\nsummary = \"x\"\n[[step]]\ncall = \"a\"\ndevtab = [\"b\"]\n";
        assert!(FileScenario::parse(bad, Path::new("x.toml")).is_err());
        let bad = "id = \"x\"\nsummary = \"x\"\n[[step]]\ncall = \"a\"\nexpect = \"maybe\"\n";
        assert!(FileScenario::parse(bad, Path::new("x.toml")).is_err());
    }

    #[test]
    fn the_crate_s_scenario_files_parse() {
        let all = load_dir(&default_dir()).unwrap();
        assert!(!all.is_empty());
    }
}

//! `contract-params`: parameters the contract does not allow, made from its schemas, for every method the companion
//! offers — an unknown field, each required field missing, each required field of the wrong type, and paths the
//! path rules refuse. Each must be refused (`invalid-params`, `invalid-path`; for the terminal's methods also the
//! refusal of its position or of the peer, which come first), never answered with `internal` and never carried out. Only the calls that do not hold are recorded; the summary counts them all.

use crate::port::PATIENCE;
use crate::scenario::{Cx, Expect, Flow, Kind, Meta, OrFail, Scenario};
use serde_json::{Map, Value, json};
use std::time::Duration;

pub struct ContractParams;

/// Paths every rule of `docs/api.md` refuses as `invalid-path`.
const BAD_PATHS: &[&str] = &[
    "../x",
    "/etc/hosts",
    "a\\b",
    "a//b",
    "./a",
    "a/../b",
    "a\u{1}b",
];

/// Methods that change the project's place in the companion: last, so that a wrongly accepted call does not spoil
/// the rest.
const LAST: &[&str] = &["project.setView", "project.remove"];

fn resolve<'a>(root: &'a Value, schema: &'a Value) -> &'a Value {
    match schema
        .get("$ref")
        .and_then(Value::as_str)
        .and_then(|r| r.strip_prefix('#'))
    {
        Some(pointer) => root.pointer(pointer).unwrap_or(schema),
        None => schema,
    }
}

fn first_type(schema: &Value) -> Option<&str> {
    match schema.get("type") {
        Some(Value::String(t)) => Some(t.as_str()),
        Some(Value::Array(ts)) => ts.iter().filter_map(Value::as_str).find(|t| *t != "null"),
        _ => None,
    }
}

/// A value the schema accepts, plausible for the field's name.
fn sample(root: &Value, name: &str, schema: &Value, ids: &Ids) -> Value {
    let schema = resolve(root, schema);
    match name {
        "project" => return json!(ids.project),
        "path" | "from" => return json!("a.txt"),
        "to" => return json!("b.txt"),
        "file" => return json!(ids.file),
        "token" => return json!("0".repeat(32)),
        _ => {}
    }
    if let Some(c) = schema.get("const") {
        return c.clone();
    }
    if let Some(Value::Array(options)) = schema.get("enum") {
        return options.first().cloned().unwrap_or(Value::Null);
    }
    if let Some(Value::Array(options)) = schema.get("oneOf").or_else(|| schema.get("anyOf")) {
        return options
            .first()
            .map_or(Value::Null, |o| sample(root, name, o, ids));
    }
    match first_type(schema) {
        Some("string") => json!("x"),
        Some("integer" | "number") => json!(1),
        Some("boolean") => json!(false),
        Some("array") => json!([]),
        Some("object") => object(root, schema, ids),
        _ => Value::Null,
    }
}

/// The required fields of an object schema, each with a sample.
fn object(root: &Value, schema: &Value, ids: &Ids) -> Value {
    let mut out = Map::new();
    let props = schema.get("properties").and_then(Value::as_object);
    for name in schema
        .get("required")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
    {
        let field = props.and_then(|p| p.get(name)).unwrap_or(&Value::Null);
        out.insert(name.to_owned(), sample(root, name, field, ids));
    }
    Value::Object(out)
}

/// The ids a call's params name: a real project and, when one could be opened, a real open file.
struct Ids {
    project: String,
    file: String,
}

/// A real open file of the run (`devtab open` and a claim), so that refusals are not answered by a lookup.
fn open_a_file(cx: &mut Cx) -> Flow<Option<String>> {
    if !cx.offers("openFile.claim")? {
        return Ok(None);
    }
    let dir = cx.folder("open")?;
    std::fs::write(dir.join("note.txt"), "a note\n").or_fail()?;
    super::open::focus(cx)?;
    let out = cx.person(
        &["open", "note.txt"],
        &dir,
        Some("devtab files forget <the note>".to_owned()),
    )?;
    if cx.target.is_isolated() && out.code != 0 {
        return Ok(None);
    }
    let Some(token) = super::open::next_token(cx)? else {
        return Ok(None);
    };
    let claimed = cx.ok("openFile.claim", json!({"token": token}))?;
    Ok(claimed["file"].as_str().map(str::to_owned))
}

/// A value of another type than the field's.
fn wrong(root: &Value, schema: &Value) -> Value {
    match first_type(resolve(root, schema)) {
        Some("string") => json!(12345),
        _ => json!("wrong type"),
    }
}

impl Scenario for ContractParams {
    fn meta(&self) -> Meta {
        Meta::new(
            "contract-params",
            None,
            Kind::Auto,
            "for every method offered: an unknown field, each required field missing or of the wrong type, refused paths — refused, never internal, never carried out",
        )
        .needs(&["server"])
        .tags(&["contract", "security"])
        .changes()
    }

    #[allow(clippy::too_many_lines)] // a scenario's steps, in their order
    fn run(&self, cx: &mut Cx) -> Flow<()> {
        let Some(contract) = cx.contract else {
            return cx.skip("the contract was not found (--contract)");
        };
        let repo = cx.repo("params")?;
        repo.write("a.txt", "a\n").or_fail()?;
        repo.commit_all("First").or_fail()?;
        let p = cx.add(&repo, true)?;
        let file = open_a_file(cx)?;
        cx.note(format!(
            "open file for the openFile methods: {}",
            if file.is_some() {
                "a real one"
            } else {
                "none (an unknown id)"
            }
        ));
        let ids = Ids {
            project: p.clone(),
            file: file.unwrap_or_else(|| "f_nosuchfile".to_owned()),
        };
        let mut methods: Vec<String> = cx.welcome()?.methods.clone();
        methods.sort_by_key(|m| LAST.contains(&m.as_str()));
        let opts = crate::port::CallOpts {
            timeout: PATIENCE,
            cancel_after: None,
        };
        let (mut calls, mut refused) = (0, 0);
        for method in &methods {
            let Some(schema) = contract.params_schema(method) else {
                cx.check(
                    format!("{method} is in the contract"),
                    false,
                    "offered in welcome, missing from the contract",
                );
                continue;
            };
            let base = object(schema, schema, &ids);
            let required: Vec<String> = schema
                .get("required")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(|v| v.as_str().map(str::to_owned))
                .collect();
            let props = schema
                .get("properties")
                .and_then(Value::as_object)
                .cloned()
                .unwrap_or_default();
            let mut cases: Vec<(Value, Expect)> = Vec::new();
            if schema.get("additionalProperties") == Some(&Value::Bool(false)) {
                let mut extra = base.clone();
                extra["probeUnknownField"] = json!(1);
                cases.push((extra, Expect::error("invalid-params")));
            }
            for name in &required {
                let mut missing = base.clone();
                if let Some(m) = missing.as_object_mut() {
                    m.remove(name);
                }
                cases.push((missing, Expect::error("invalid-params")));
                let mut typed = base.clone();
                typed[name.as_str()] = wrong(schema, props.get(name).unwrap_or(&Value::Null));
                cases.push((typed, Expect::error("invalid-params")));
            }
            if required.iter().any(|r| r == "path") && required.iter().any(|r| r == "project") {
                for bad in BAD_PATHS {
                    let mut params = base.clone();
                    params["path"] = json!(bad);
                    // Refused either way: other fields of the sample may be refused before the path is looked at.
                    cases.push((
                        params,
                        Expect::OneOf(vec!["invalid-path".into(), "invalid-params".into()]),
                    ));
                }
            }
            // The terminal's position is looked at before the params (D79): a companion whose terminal is not
            // allowed refuses with that, one that is with the params; a peer of unknown sandboxing is refused first.
            if matches!(
                contract.scope(method),
                Some("terminal-watch" | "terminal-input")
            ) {
                for (_, expect) in &mut cases {
                    *expect = Expect::OneOf(vec![
                        "invalid-params".into(),
                        "terminal-not-allowed".into(),
                        "terminal-unsafe-peer".into(),
                    ]);
                }
            }
            for (params, expect) in cases {
                std::thread::sleep(Duration::from_millis(110));
                let ex = cx.exchange(method, params, opts)?;
                calls += 1;
                if ex.error_code() == Some("rate-limited") {
                    std::thread::sleep(Duration::from_millis(1100));
                    continue;
                }
                if cx.quiet_judge(&ex, &expect) {
                    refused += 1;
                }
                if ex.outcome_closed() {
                    cx.close_port();
                }
            }
        }
        // The project or the open file a call names is looked up before its other params: an unknown one is
        // not-found whatever else the call carries.
        let unknown = [
            (
                "tree.list",
                json!({"project": "p_nosuchproj", "path": "", "probeUnknownField": 1}),
            ),
            (
                "openFile.read",
                json!({"file": "f_nosuchfile", "probeUnknownField": 1}),
            ),
        ];
        for (method, params) in unknown {
            if cx.offers(method)? {
                let ex = cx.exchange(method, params, opts)?;
                cx.judge(&ex, &Expect::error("not-found"));
            }
        }
        cx.note(format!(
            "{refused} of {calls} calls refused as expected, over {} methods",
            methods.len()
        ));
        let head = repo.head().or_fail()?;
        cx.check(
            "nothing was committed",
            repo.commit_count().or_fail()? == 1,
            head,
        );
        cx.check(
            "a.txt is untouched",
            repo.read("a.txt").or_fail()? == b"a\n",
            "",
        );
        Ok(())
    }
}

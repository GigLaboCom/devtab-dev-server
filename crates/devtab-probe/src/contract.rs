//! Every answer checked against the contract (`contract/companion-api-v1/methods/<method>.schema.json`): the
//! result of a call and each of its `stream` frames. A difference is a finding in the report, whatever the scenario
//! expected. The schemas use a small part of JSON Schema (types, properties, required, additionalProperties, items,
//! enum, const, oneOf, anyOf, allOf, local `$ref`, minimum, lengths); that part is checked here, the rest
//! (`format`, `pattern`) is not.

use serde_json::Value;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// The schemas of the methods.
#[derive(Debug, Clone, Default)]
pub struct Contract {
    methods: BTreeMap<String, Value>,
    pub dir: PathBuf,
}

/// At most this many differences are reported for one answer.
const MAX_ERRORS: usize = 8;

impl Contract {
    /// The contract next to the sources this tool was built from.
    pub fn default_dir() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../contract/companion-api-v1")
    }

    /// Reads every method's schema in `dir/methods/`.
    pub fn load(dir: &Path) -> Result<Self, String> {
        let methods_dir = dir.join("methods");
        let entries = std::fs::read_dir(&methods_dir)
            .map_err(|e| format!("cannot read the contract in {}: {e}", methods_dir.display()))?;
        let mut methods = BTreeMap::new();
        for entry in entries.flatten() {
            let path = entry.path();
            let Some(name) = path
                .file_name()
                .and_then(|n| n.to_str())
                .and_then(|n| n.strip_suffix(".schema.json"))
            else {
                continue;
            };
            let text =
                std::fs::read_to_string(&path).map_err(|e| format!("{}: {e}", path.display()))?;
            let value: Value =
                serde_json::from_str(&text).map_err(|e| format!("{}: {e}", path.display()))?;
            methods.insert(name.to_owned(), value);
        }
        if methods.is_empty() {
            return Err(format!("no method schemas in {}", methods_dir.display()));
        }
        Ok(Self {
            methods,
            dir: dir.to_path_buf(),
        })
    }

    /// Whether the contract describes `method`.
    pub fn knows(&self, method: &str) -> bool {
        self.methods.contains_key(method)
    }

    /// The methods the contract describes.
    pub fn methods(&self) -> impl Iterator<Item = &str> {
        self.methods.keys().map(String::as_str)
    }

    /// The schema of a method's params (and the schema its references resolve against: the same value).
    pub fn params_schema(&self, method: &str) -> Option<&Value> {
        self.methods.get(method)?.get("params")
    }

    /// Who may call a method, as the contract names it (`project`, `mine`, `terminal-input`, …).
    pub fn scope(&self, method: &str) -> Option<&str> {
        self.methods.get(method)?.get("scope")?.as_str()
    }

    /// Differences of a call's result from its schema; `None` when the contract has no such method.
    pub fn check_result(&self, method: &str, value: &Value) -> Option<Vec<String>> {
        self.check_part(method, "result", value)
    }

    /// Differences of a call's params from its schema.
    pub fn check_params(&self, method: &str, value: &Value) -> Option<Vec<String>> {
        self.check_part(method, "params", value)
    }

    /// Differences of one `stream` frame's `data` from its schema (a method without one: `None`).
    pub fn check_stream(&self, method: &str, value: &Value) -> Option<Vec<String>> {
        self.check_part(method, "stream", value)
    }

    fn check_part(&self, method: &str, part: &str, value: &Value) -> Option<Vec<String>> {
        let schema = self.methods.get(method)?.get(part)?;
        let mut errors = Vec::new();
        validate(schema, schema, value, "$", &mut errors);
        errors.truncate(MAX_ERRORS);
        Some(errors)
    }
}

fn type_name(v: &Value) -> &'static str {
    match v {
        Value::Null => "null",
        Value::Bool(_) => "boolean",
        Value::Number(n) if n.is_i64() || n.is_u64() => "integer",
        Value::Number(_) => "number",
        Value::String(_) => "string",
        Value::Array(_) => "array",
        Value::Object(_) => "object",
    }
}

fn type_matches(expected: &str, v: &Value) -> bool {
    let actual = type_name(v);
    actual == expected || (expected == "number" && actual == "integer")
}

fn resolve<'a>(root: &'a Value, reference: &str) -> Option<&'a Value> {
    let pointer = reference.strip_prefix('#')?;
    root.pointer(pointer)
}

fn matches(schema: &Value, root: &Value, v: &Value) -> bool {
    let mut errors = Vec::new();
    validate(schema, root, v, "$", &mut errors);
    errors.is_empty()
}

#[allow(clippy::too_many_lines)] // one keyword after another
/// Checks `v` against `schema` (a part of `root`, against which local references resolve).
pub fn validate(schema: &Value, root: &Value, v: &Value, at: &str, errors: &mut Vec<String>) {
    if errors.len() >= MAX_ERRORS {
        return;
    }
    let Some(s) = schema.as_object() else {
        // `true` accepts everything; `false` nothing.
        if schema == &Value::Bool(false) {
            errors.push(format!("{at}: nothing is allowed here"));
        }
        return;
    };
    if let Some(reference) = s.get("$ref").and_then(Value::as_str) {
        match resolve(root, reference) {
            Some(target) => validate(target, root, v, at, errors),
            None => errors.push(format!(
                "{at}: the schema's reference {reference} does not resolve"
            )),
        }
    }
    if let Some(t) = s.get("type") {
        let ok = match t {
            Value::String(name) => type_matches(name, v),
            Value::Array(names) => names
                .iter()
                .filter_map(Value::as_str)
                .any(|n| type_matches(n, v)),
            _ => true,
        };
        if !ok {
            errors.push(format!("{at}: {} where the contract has {t}", type_name(v)));
            return;
        }
    }
    if let Some(c) = s.get("const")
        && c != v
    {
        errors.push(format!("{at}: {v} where the contract has {c}"));
    }
    if let Some(Value::Array(options)) = s.get("enum")
        && !options.contains(v)
    {
        errors.push(format!(
            "{at}: {v} is not one of {}",
            Value::Array(options.clone())
        ));
    }
    if let Some(Value::Array(options)) = s.get("oneOf") {
        let n = options.iter().filter(|o| matches(o, root, v)).count();
        if n != 1 {
            errors.push(format!(
                "{at}: matches {n} of the contract's {} alternatives (oneOf)",
                options.len()
            ));
        }
    }
    if let Some(Value::Array(options)) = s.get("anyOf")
        && !options.iter().any(|o| matches(o, root, v))
    {
        errors.push(format!(
            "{at}: matches none of the contract's alternatives (anyOf)"
        ));
    }
    if let Some(Value::Array(all)) = s.get("allOf") {
        for o in all {
            validate(o, root, v, at, errors);
        }
    }
    if let (Some(min), Some(n)) = (s.get("minimum").and_then(Value::as_f64), v.as_f64())
        && n < min
    {
        errors.push(format!("{at}: {n} is below the minimum {min}"));
    }
    if let Some(text) = v.as_str() {
        let len = text.chars().count();
        if s.get("minLength")
            .and_then(Value::as_u64)
            .is_some_and(|m| (len as u64) < m)
        {
            errors.push(format!("{at}: shorter than the contract allows"));
        }
        if s.get("maxLength")
            .and_then(Value::as_u64)
            .is_some_and(|m| (len as u64) > m)
        {
            errors.push(format!("{at}: longer than the contract allows"));
        }
    }
    if let Value::Array(items) = v {
        if let Some(item_schema) = s.get("items") {
            for (i, item) in items.iter().enumerate() {
                validate(item_schema, root, item, &format!("{at}[{i}]"), errors);
            }
        }
        if s.get("minItems")
            .and_then(Value::as_u64)
            .is_some_and(|m| (items.len() as u64) < m)
        {
            errors.push(format!("{at}: fewer items than the contract allows"));
        }
        if s.get("maxItems")
            .and_then(Value::as_u64)
            .is_some_and(|m| (items.len() as u64) > m)
        {
            errors.push(format!("{at}: more items than the contract allows"));
        }
    }
    if let Value::Object(fields) = v {
        let props = s.get("properties").and_then(Value::as_object);
        if let Some(Value::Array(required)) = s.get("required") {
            for name in required.iter().filter_map(Value::as_str) {
                if !fields.contains_key(name) {
                    errors.push(format!(
                        "{at}: the field `{name}` the contract requires is missing"
                    ));
                }
            }
        }
        for (name, item) in fields {
            let here = format!("{at}.{name}");
            match props.and_then(|p| p.get(name)) {
                Some(item_schema) => validate(item_schema, root, item, &here, errors),
                None => match s.get("additionalProperties") {
                    Some(Value::Bool(false)) => {
                        errors.push(format!("{here}: a field the contract does not have"));
                    }
                    Some(extra @ Value::Object(_)) => validate(extra, root, item, &here, errors),
                    _ => {}
                },
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn the_subset_of_json_schema_is_checked() {
        let schema = json!({
            "$defs": {"Mode": {"oneOf": [{"const": "edit"}, {"const": "read"}]}},
            "type": "object",
            "additionalProperties": false,
            "required": ["mode", "n"],
            "properties": {
                "mode": {"$ref": "#/$defs/Mode"},
                "n": {"type": "integer", "minimum": 0},
                "tags": {"type": ["array", "null"], "items": {"type": "string"}}
            }
        });
        let check = |v: Value| {
            let mut e = Vec::new();
            validate(&schema, &schema, &v, "$", &mut e);
            e
        };
        assert!(check(json!({"mode": "edit", "n": 1, "tags": ["a"]})).is_empty());
        assert!(check(json!({"mode": "edit", "n": 1, "tags": null})).is_empty());
        assert_eq!(check(json!({"mode": "write", "n": 1})).len(), 1);
        assert_eq!(check(json!({"mode": "read", "n": -1})).len(), 1);
        assert_eq!(check(json!({"mode": "read"})).len(), 1);
        assert_eq!(check(json!({"mode": "read", "n": 0, "extra": 1})).len(), 1);
        assert_eq!(check(json!({"mode": "read", "n": 0, "tags": [1]})).len(), 1);
    }

    #[test]
    fn the_repository_s_contract_loads() {
        let c = Contract::load(&Contract::default_dir()).unwrap();
        assert!(c.knows("file.read") && c.knows("git.commit"));
        assert_eq!(
            c.check_params("file.read", &json!({"project": "p_x", "path": "a"})),
            Some(vec![])
        );
        assert_eq!(
            c.check_params("file.read", &json!({"project": "p_x"}))
                .unwrap()
                .len(),
            1
        );
        assert!(c.check_result("no.such", &json!({})).is_none());
    }
}

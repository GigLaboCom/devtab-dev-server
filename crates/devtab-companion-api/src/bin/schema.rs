//! Writes the contract (`contract/companion-api-v1/`, vectors excepted) and the API reference (`docs/api.md`)
//! from the types; `--check` fails when the committed files differ.
//!
//!   cargo run -p devtab-companion-api --bin schema [-- --check]

use std::path::{Path, PathBuf};
use std::process::ExitCode;

fn main() -> ExitCode {
    let check = std::env::args().any(|a| a == "--check");
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    match devtab_companion_api_schema::run(&root, check) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("schema: {e}");
            ExitCode::FAILURE
        }
    }
}

mod devtab_companion_api_schema {
    use super::{Path, PathBuf};
    use devtab_companion_api::schema::{api_markdown, contract_files};
    use std::collections::BTreeMap;

    pub fn run(root: &Path, check: bool) -> Result<(), String> {
        let mut files: BTreeMap<PathBuf, String> = contract_files()
            .into_iter()
            .map(|(rel, body)| (PathBuf::from("contract/companion-api-v1").join(rel), body))
            .collect();
        files.insert(PathBuf::from("docs/api.md"), api_markdown());
        let methods_dir = root.join("contract/companion-api-v1/methods");
        let mut stale = Vec::new();
        for (rel, body) in &files {
            let path = root.join(rel);
            let current = std::fs::read_to_string(&path).ok();
            if current.as_deref() == Some(body.as_str()) {
                continue;
            }
            if check {
                stale.push(rel.display().to_string());
            } else {
                if let Some(parent) = path.parent() {
                    std::fs::create_dir_all(parent)
                        .map_err(|e| format!("{}: {e}", parent.display()))?;
                }
                std::fs::write(&path, body).map_err(|e| format!("{}: {e}", path.display()))?;
                println!("wrote {}", rel.display());
            }
        }
        // A schema of a method that no longer exists is stale too.
        if let Ok(entries) = std::fs::read_dir(&methods_dir) {
            for entry in entries.flatten() {
                let rel =
                    PathBuf::from("contract/companion-api-v1/methods").join(entry.file_name());
                if !files.contains_key(&rel) {
                    if check {
                        stale.push(format!("{} (no such method)", rel.display()));
                    } else {
                        std::fs::remove_file(entry.path())
                            .map_err(|e| format!("{}: {e}", rel.display()))?;
                        println!("removed {}", rel.display());
                    }
                }
            }
        }
        if stale.is_empty() {
            if check {
                println!("schema: the contract and docs/api.md are current");
            }
            Ok(())
        } else {
            Err(format!(
                "out of date: {}; run `cargo run -p devtab-companion-api --bin schema`",
                stale.join(", ")
            ))
        }
    }
}

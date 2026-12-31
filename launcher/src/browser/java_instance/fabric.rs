//! Catch definite conflicts between enabled Fabric jars before committing an install.
//! Missing IDs can be provided by nested jars or aliases. Leave those, loader overrides
//! and versions we cannot compare to Fabric Loader.
use super::installed::{checked, FileChange};
use crate::i18n::trf;
use semver::Version;
use serde::Deserialize;
use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

#[derive(Deserialize)]
struct Metadata {
    id: String,
    version: String,
    #[serde(default)]
    depends: BTreeMap<String, Requirement>,
    environment: Option<String>,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum Requirement {
    One(String),
    Any(Vec<String>),
}

fn metadata(path: &Path) -> Option<Metadata> {
    let mut jar = horizon_port_pack::zip_intake::open(fs::File::open(path).ok()?).ok()?;
    let entry = jar.by_name("fabric.mod.json").ok()?;
    let size = entry.size();
    let text = horizon_port_pack::entry::read_text(entry, size, 1 << 20).ok()?;
    let info: Metadata = serde_json::from_str(text.trim_start_matches('\u{feff}')).ok()?;
    (info.environment.as_deref() != Some("server")).then_some(info)
}

// Fabric fills missing numeric components with zero. Its comparison ignores
// build metadata (such as +mc1.21.1) and a bare version means equality.
fn version(text: &str) -> Option<Version> {
    let end = text.find(['-', '+']).unwrap_or(text.len());
    let suffix = match text[..end].matches('.').count() {
        0 => ".0.0",
        1 => ".0",
        _ => "",
    };
    Version::parse(&format!("{}{suffix}{}", &text[..end], &text[end..])).ok()
}

fn matches_term(actual: &Version, term: &str) -> Option<bool> {
    if term == "*" {
        return Some(true);
    }
    let op = [">=", "<=", ">", "<", "=", "^", "~", ""]
        .into_iter()
        .find(|op| term.starts_with(op))?;
    let value = &term[op.len()..];
    if let Some((prefix, "x" | "X" | "*")) = value.rsplit_once('.') {
        return match (op, prefix.split_once('.')) {
            ("" | "=", None) => Some(actual.major == prefix.parse::<u64>().ok()?),
            ("" | "=", Some((major, minor))) => Some(
                actual.major == major.parse::<u64>().ok()?
                    && actual.minor == minor.parse::<u64>().ok()?,
            ),
            _ => None,
        };
    }
    let required = version(value)?;
    let order = actual.cmp_precedence(&required);
    Some(match op {
        ">=" => order.is_ge(),
        "<=" => order.is_le(),
        ">" => order.is_gt(),
        "<" => order.is_lt(),
        "^" => order.is_ge() && actual.major == required.major,
        "~" => order.is_ge() && actual.major == required.major && actual.minor == required.minor,
        _ => order.is_eq(),
    })
}

impl Requirement {
    fn conflict(&self, installed: &str) -> Option<String> {
        let actual = version(installed)?;
        let alternatives = match self {
            Self::One(text) => std::slice::from_ref(text),
            Self::Any(texts) => texts.as_slice(),
        };
        // Array entries are alternatives, terms within an entry all apply.
        let rejected = alternatives.iter().all(|range| {
            range
                .split_ascii_whitespace()
                .any(|term| matches_term(&actual, term) == Some(false))
        });
        (rejected && !alternatives.is_empty()).then(|| alternatives.join(" | "))
    }
}

pub(in crate::browser) fn check_dependencies(
    home: &Path,
    changes: &[FileChange<'_>],
) -> Result<(), String> {
    let mut jars = Vec::new();
    for change in changes {
        if let Some((name, path)) = change.new {
            if name.starts_with("mods/") && name.ends_with(".jar") {
                checked(home, name).map_err(|e| e.to_string())?;
                if let Some(info) = metadata(path) {
                    jars.push(info);
                }
            }
        }
    }
    let incoming = jars.len();
    if incoming == 0 {
        return Ok(());
    }
    if let Ok(files) = fs::read_dir(home.join("mods")) {
        for file in files.flatten() {
            let path = file.path();
            if path.extension().is_some_and(|ext| ext == "jar")
                && file.file_type().is_ok_and(|t| t.is_file())
                && !file.file_name().to_string_lossy().starts_with('.')
                && !changes
                    .iter()
                    .any(|change| change.old.is_some_and(|old| home.join(old) == path))
            {
                if let Some(info) = metadata(&path) {
                    jars.push(info);
                }
            }
        }
    }
    // Fabric chooses among duplicate providers. Only compare unique IDs.
    let mut providers = BTreeMap::new();
    for (index, jar) in jars.iter().enumerate() {
        providers
            .entry(&jar.id)
            .and_modify(|slot| *slot = None)
            .or_insert(Some(index));
    }
    for (index, jar) in jars.iter().enumerate() {
        for (id, requirement) in &jar.depends {
            let Some(&Some(other_index)) = providers.get(id) else {
                continue;
            };
            if index >= incoming && other_index >= incoming {
                continue;
            }
            let other = &jars[other_index];
            if let Some(required) = requirement.conflict(&other.version) {
                return Err(trf(
                    "{addon} requires {dependency} {required}, but this install would use {actual}.",
                    &[("addon", &jar.id), ("dependency", id), ("required", &required), ("actual", &other.version)],
                ));
            }
        }
    }
    Ok(())
}

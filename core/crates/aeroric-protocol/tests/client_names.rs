//! The method names written in the CLI and in the scripts are methods the host
//! has. The compiler cannot see a misspelt name, and the call only fails when it
//! is made. The Mac app's half is `ClientMethodNamesTests` in AeroricKit.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use aeroric_protocol::methods::{offer, METHODS};

/// Written where a method would be, and not one.
const NOT_METHODS: &[&str] = &["settings.json", "settings.yaml"];

/// What comes right before the name in a call; such a name must be listed
/// whatever its first word is.
const CALLS: &[&str] = &[
    ".call(",
    "call_print(data_dir,",
    "settle_verdict(data_dir,",
    "Rpc(",
    "rpc(opts, data,",
    "[\"rpc\",",
];

/// Quoted runs of name characters, each with the text before it.
fn literals(text: &str) -> Vec<(&str, &str)> {
    let mut found = Vec::new();
    for (open, quote) in text.match_indices(['"', '\'', '`']) {
        let rest = &text[open + 1..];
        let end = rest
            .find(|c: char| !(c.is_ascii_alphanumeric() || c == '_' || c == '.'))
            .unwrap_or(rest.len());
        if end > 0 && rest[end..].starts_with(quote) {
            found.push((&rest[..end], text[..open].trim_end()));
        }
    }
    found
}

/// The names in `text` that should be methods: `(name, is one)`.
fn method_names(text: &str) -> Vec<(&str, bool)> {
    let services: BTreeSet<&str> = METHODS
        .iter()
        .filter_map(|(name, _)| name.split_once('.').map(|(service, _)| service))
        .collect();
    literals(text)
        .into_iter()
        .filter(|(name, before)| {
            !NOT_METHODS.contains(name)
                && (name
                    .split_once('.')
                    .is_some_and(|(service, _)| services.contains(service))
                    || CALLS.iter().any(|call| before.ends_with(call)))
        })
        .map(|(name, _)| (name, offer(name).is_some()))
        .collect()
}

fn files(dir: &Path, extension: &str, into: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(dir).unwrap_or_else(|e| panic!("{}: {e}", dir.display())) {
        let path = entry.unwrap().path();
        if path.is_dir() {
            files(&path, extension, into);
        } else if path.extension().is_some_and(|e| e == extension) {
            into.push(path);
        }
    }
}

/// `at_least`: fewer names than this means the scan no longer reads the calls.
fn every_name_is_listed(dir: &str, extension: &str, at_least: usize) {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../..")
        .join(dir);
    let mut paths = Vec::new();
    files(&root, extension, &mut paths);
    let mut known = BTreeSet::new();
    let mut unknown = BTreeSet::new();
    for path in paths {
        let text = std::fs::read_to_string(&path).unwrap();
        for (name, listed) in method_names(&text) {
            if listed {
                known.insert(name.to_string());
            } else {
                let file = path.file_name().unwrap().to_string_lossy().into_owned();
                unknown.insert(format!("{name} ({file})"));
            }
        }
    }
    assert!(
        unknown.is_empty(),
        "no host has these methods (src/methods.rs): {unknown:#?}"
    );
    assert!(known.len() >= at_least, "only {} names found", known.len());
}

#[test]
fn the_cli_names_only_methods_the_host_has() {
    every_name_is_listed("core/crates/aeroric-cli/src", "rs", 35);
}

#[test]
fn the_scripts_name_only_methods_the_host_has() {
    every_name_is_listed("scripts/native", "mjs", 35);
}

#[test]
fn the_scan_sees_a_wrong_name() {
    let wrong = |text: &str| {
        method_names(text)
            .into_iter()
            .filter(|(_, listed)| !listed)
            .map(|(name, _)| name.to_string())
            .collect::<Vec<_>>()
    };
    assert_eq!(wrong(r#"let m = "task.start";"#), ["task.start"]);
    assert_eq!(wrong("rpc(opts, data, 'taks.run', {})"), ["taks.run"]);
    assert_eq!(wrong("client\n.call(\n  \"list\", x)"), ["list"]);
    assert!(wrong(r#"("task.run", "host.token", "settings.json")"#).is_empty());
}

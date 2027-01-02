//! Every module that stores synced or imported transactions locks the member before them and ends in
//! `sync::after_import::run`, so that a new connector can neither deadlock with transfer pairing nor
//! leave it, or recurring detection, out unnoticed.

use std::path::{Path, PathBuf};

/// Modules that store transactions and call nothing, with the reason.
const EXEMPT: &[&str] = &[
    // Its writer is called by what commits: `mcp/snapshot_hook.rs` and `connectors/external/sync.rs`.
    "src/connectors/snapshot",
    // Its sync does not exist yet: only the writer has landed (#1134).
    "src/connectors/linxea",
    // It stores trades only, all budget-neutral: neither pairing nor detection reads them.
    "src/sync/ibkr",
];

fn source(path: &Path) -> String {
    if path.is_dir() {
        let entries = std::fs::read_dir(path).unwrap();
        return entries.map(|e| source(&e.unwrap().path())).collect();
    }
    if path.extension().is_some_and(|e| e == "rs") {
        return std::fs::read_to_string(path).unwrap();
    }
    String::new()
}

/// The modules that store transactions without a match of `wanted`.
fn storing_without(wanted: &str) -> Vec<String> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let stores = regex::Regex::new(
        r"\b(transactions::insert\w*|insert_batch|replace_synced|(bank|sidecar)_import::import\w*|snapshot::write)\(",
    )
    .unwrap();
    let wanted = regex::Regex::new(wanted).unwrap();
    let modules: Vec<PathBuf> = ["src/connectors", "src/sync", "src/transfer"]
        .iter()
        .flat_map(|dir| std::fs::read_dir(root.join(dir)).unwrap())
        .map(|entry| entry.unwrap().path())
        .collect();
    let mut silent: Vec<String> = modules
        .iter()
        .filter(|path| {
            let text = source(path);
            stores.is_match(&text) && !wanted.is_match(&text)
        })
        .map(|path| {
            let relative = path.strip_prefix(root).unwrap();
            relative.to_string_lossy().replace('\\', "/")
        })
        .collect();
    silent.sort();
    silent
}

#[test]
fn every_module_that_stores_transactions_runs_what_follows_an_import() {
    // A sync strategy is run by `SyncTemplate::execute`, which calls it for every bank.
    let silent = storing_without(r"\bafter_import::run\(|\bimpl SyncStrategy for ");
    let mut exempt = EXEMPT.to_vec();
    exempt.sort_unstable();
    assert_eq!(
        silent, exempt,
        "left: the modules that store transactions without calling sync::after_import::run; \
         right: the exceptions"
    );
}

#[test]
fn every_module_that_stores_transactions_locks_the_member() {
    // `SyncTemplate::commit` locks it for every strategy, and loading the categories in the
    // transaction of the sync does too.
    let silent = storing_without(
        r"\bmembers::lock(_or_throw|_no_key)?\(|\bimpl SyncStrategy for |\bcategorize::(load_context_on|categories_by_slug_on)\(",
    );
    // Its sync does not exist yet: only the writer has landed (#1134).
    assert_eq!(silent, ["src/connectors/linxea"]);
}

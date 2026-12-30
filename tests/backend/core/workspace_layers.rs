//! Executable dependency policy for the production Rust workspace.
use serde::Deserialize;
use std::{collections::BTreeMap, path::Path, process::Command};

#[derive(Deserialize)]
struct Metadata {
    workspace_members: Vec<String>,
    packages: Vec<Package>,
}

#[derive(Deserialize)]
struct Package {
    id: String,
    name: String,
    manifest_path: String,
    dependencies: Vec<Dependency>,
}

#[derive(Deserialize)]
struct Dependency {
    name: String,
    kind: Option<String>,
    path: Option<String>,
}

// Each layer states the workspace dependencies it may use, not that it must use them.
fn allowed_workspace_dependencies(package: &str) -> Option<&'static [&'static str]> {
    match package {
        "bill-analyser-core" | "sqlx" => Some(&[]),
        "bill-analyser-parsers" => Some(&["bill-analyser-core"]),
        "bill-analyser-db" => Some(&["bill-analyser-core", "bill-analyser-parsers", "sqlx"]),
        "bill-analyser-http" => Some(&[
            "bill-analyser-core",
            "bill-analyser-parsers",
            "bill-analyser-db",
            "sqlx",
        ]),
        _ => None,
    }
}

fn forbidden_direct_io(package: &str, dependency: &str) -> bool {
    matches!(package, "bill-analyser-core" | "bill-analyser-parsers")
        && matches!(
            dependency,
            "axum"
                | "reqwest"
                | "sqlx"
                | "sqlx-core"
                | "sqlx-postgres"
                | "postgres"
                | "tokio-postgres"
        )
}

fn layering_violations(metadata: &Metadata) -> Vec<String> {
    let mut violations = Vec::new();
    let members: BTreeMap<_, _> = metadata
        .packages
        .iter()
        .filter(|package| metadata.workspace_members.contains(&package.id))
        .map(|package| (package.name.as_str(), package))
        .collect();
    assert_eq!(
        members.len(),
        metadata.workspace_members.len(),
        "Cargo must resolve every workspace member exactly once"
    );

    for (&name, &package) in &members {
        let Some(allowed) = allowed_workspace_dependencies(name) else {
            violations.push(format!("{name} has no approved workspace layer"));
            continue;
        };
        for dependency in package
            .dependencies
            .iter()
            .filter(|dep| dep.kind.as_deref() != Some("dev"))
        {
            let target = dependency.name.as_str();
            let workspace_edge = match (dependency.path.as_deref(), members.get(target)) {
                (None, None) => true, // External dependency, checked by the I/O policy below.
                (Some(path), Some(member)) => {
                    allowed.contains(&target)
                        && Path::new(&member.manifest_path).parent() == Some(Path::new(path))
                }
                _ => false, // Unapproved local crate or external copy of a workspace package.
            };
            if !workspace_edge || forbidden_direct_io(name, target) {
                violations.push(format!("{name} must not depend on {target} in production"));
            }
        }
    }
    violations
}

#[test]
fn rust_workspace_layering_uses_the_actual_cargo_graph() {
    let workspace = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..");
    let output = Command::new(env!("CARGO"))
        .current_dir(workspace)
        .args([
            "metadata",
            "--format-version=1",
            "--no-deps",
            "--offline",
            "--locked",
        ])
        .output()
        .expect("could not run Cargo metadata");
    assert!(
        output.status.success(),
        "Cargo metadata failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let metadata = serde_json::from_slice(&output.stdout).expect("invalid Cargo metadata");
    let violations = layering_violations(&metadata);
    assert!(
        violations.is_empty(),
        "Rust dependency policy violated:\n{}",
        violations.join("\n")
    );
}

#[test]
fn rust_workspace_layering_ignores_dev_edges_but_rejects_reverse_and_io_edges() {
    let metadata: Metadata = serde_json::from_value(serde_json::json!({
        "workspace_members": ["core", "db", "parser", "unclassified"],
        "packages": [
            {"id":"core", "name":"bill-analyser-core", "manifest_path":"/repo/core/Cargo.toml",
             "dependencies":[
                 {"name":"bill-analyser-db", "kind":null,"path":"/repo/db"},
                 {"name":"bill-analyser-parsers", "kind":null,"path":null},
                 {"name":"reqwest", "kind":"build", "path":null},
                 {"name":"axum", "kind":"dev", "path":null}
             ]},
            {"id":"db", "name":"bill-analyser-db", "manifest_path":"/repo/db/Cargo.toml",
             "dependencies":[{"name":"bill-analyser-core", "kind":null, "path":"/repo/core"}]},
            {"id":"parser", "name":"bill-analyser-parsers", "manifest_path":"/repo/parsers/Cargo.toml",
             "dependencies":[{"name":"bill-analyser-core", "kind":null, "path":null}]},
            {"id":"unclassified", "name":"unclassified", "manifest_path":"/repo/unknown/Cargo.toml", "dependencies":[]}
        ]
    })).unwrap();
    assert_eq!(
        layering_violations(&metadata),
        vec![
            "bill-analyser-core must not depend on bill-analyser-db in production",
            "bill-analyser-core must not depend on bill-analyser-parsers in production",
            "bill-analyser-core must not depend on reqwest in production",
            "bill-analyser-parsers must not depend on bill-analyser-core in production",
            "unclassified has no approved workspace layer",
        ]
    );
}

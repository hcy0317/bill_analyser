//! Read-only inventory of private statement files using the production dedicated parser.
//! Reports contain ordinal file IDs, never paths, descriptions, account details or transaction IDs.
use std::{
    env, fs, io,
    path::{Path, PathBuf},
};

use bill_analyser_parsers::{
    parse_dedicated_import_bytes_with_decision, DedicatedParseSelectionResult,
};
use serde_json::{json, Value};

fn statement_files(path: &Path, files: &mut Vec<PathBuf>) -> io::Result<()> {
    for entry in fs::read_dir(path)? {
        let entry = entry?;
        let kind = entry.file_type()?;
        if kind.is_dir() {
            statement_files(&entry.path(), files)?;
        } else if kind.is_file() && extension(&entry.path()).is_some() {
            files.push(entry.path());
        }
    }
    Ok(())
}

fn extension(path: &Path) -> Option<String> {
    let suffix = path.extension()?.to_str()?.to_ascii_lowercase();
    matches!(suffix.as_str(), "csv" | "txt" | "xls" | "xlsx" | "pdf").then_some(suffix)
}

fn audit_file(index: usize, path: &Path) -> io::Result<Value> {
    let suffix = extension(path).expect("only supported file extensions are enumerated");
    let file_name = path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or_default();
    let bytes = fs::read(path)?;
    let original = parse_dedicated_import_bytes_with_decision(file_name, &bytes, "auto");
    let neutral =
        parse_dedicated_import_bytes_with_decision(&format!("statement.{suffix}"), &bytes, "auto");
    let rows_changed = original.parsed.as_ref().map(|result| &result.bills)
        != neutral.parsed.as_ref().map(|result| &result.bills);
    Ok(json!({
        "id": index,
        "extension": suffix,
        "original": summarize(&original),
        "neutral": summarize(&neutral),
        "rows_changed_by_rename": rows_changed
    }))
}

fn summarize(result: &DedicatedParseSelectionResult) -> Value {
    let candidates: Vec<_> = result
        .decision
        .candidates
        .iter()
        .map(|candidate| &candidate.parser_id)
        .collect();
    let rows = result
        .parsed
        .as_ref()
        .map(|result| result.bills.as_slice())
        .unwrap_or_default();
    json!({
        "status": result.decision.status,
        "parser": result.decision.selected_parser_id,
        "error_code": result.decision.error_code(),
        "candidates": candidates,
        "rows": rows.len(),
        "zero_amount_rows": rows.iter().filter(|row| row.amount.to_cents() == 0).count(),
        "missing_date_rows": rows.iter().filter(|row| row.date.trim().is_empty()).count()
    })
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = env::args_os().skip(1);
    let root = args
        .next()
        .filter(|_| args.next().is_none())
        .ok_or("usage: audit_corpus <local-statement-directory>")?;
    let mut files = Vec::new();
    statement_files(Path::new(&root), &mut files)?;
    files.sort_unstable();
    if files.is_empty() {
        return Err("no statement files found".into());
    }
    let results = files
        .iter()
        .enumerate()
        .map(|(index, path)| audit_file(index + 1, path))
        .collect::<io::Result<Vec<_>>>()?;
    println!("{}", serde_json::to_string_pretty(&results)?);
    Ok(())
}

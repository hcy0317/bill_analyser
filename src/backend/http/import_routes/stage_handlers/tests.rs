#[cfg(test)]
mod tests {
    include!("tests/rules.rs");
    include!("tests/reclassification.rs");
    include!("tests/runtime.rs");

    mod corpus_audit {
        include!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../../tests/backend/http/import_rule_corpus_audit.rs"
        ));
    }
}

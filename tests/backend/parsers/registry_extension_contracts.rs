use super::{
    boc_credit_statement, meituan_statement, parse_dedicated_import_bytes,
    parse_dedicated_import_bytes_with_decision, parser_registry, read_import_sample,
    BOC_CREDIT_DEBIT, BOC_HEADER, BOC_ROW, BOC_TITLE, JD_EXPENSE, JD_HEADER, JD_PREAMBLE,
    MEITUAN_PAYMENT, QQ_TITLE, WALLET_HEADER, WALLET_ROW, WECHAT_TITLE,
};

const TXT_PARSERS: [&str; 8] = [
    "wechat",
    "alipay",
    "icbc",
    "cmbc",
    "abc",
    "qq",
    "cib",
    "cib_credit",
];

// Metadata changed; the behavior tests below also run on the pre-metadata baseline.
#[test]
fn metadata_lists_supported_aliases() {
    let registry = parser_registry();
    let ids: Vec<_> = registry
        .iter()
        .filter(|p| p.supported_extensions.contains(&".txt"))
        .map(|p| p.id)
        .collect();
    assert_eq!(ids, TXT_PARSERS);
    for info in registry {
        let expected: &[&str] = match info.id {
            "wechat" => &[".csv", ".xlsx", ".txt", ".xls"],
            "alipay" | "qq" => &[".csv", ".txt"],
            "abc" | "icbc" | "cmbc" => &[".csv", ".xlsx", ".xls", ".pdf", ".txt"],
            "cib" | "cib_credit" => &[".csv", ".xlsx", ".xls", ".txt"],
            "meituan" => &[".csv"],
            _ => continue,
        };
        assert_eq!(info.supported_extensions, expected, "{}", info.id);
    }
}

fn assert_no_match(filename: &str, bytes: &[u8], parser: &str) {
    for requested in ["auto", parser] {
        let result = parse_dedicated_import_bytes_with_decision(filename, bytes, requested);
        assert_eq!(result.decision.status, "no_match", "{filename}/{requested}");
        assert_eq!(result.decision.error_code(), None, "{filename}/{requested}");
        assert!(
            result.decision.candidates.is_empty() && result.parsed.is_none(),
            "{filename}/{requested}"
        );
    }
}

#[test]
fn behavior_csv_bytes_keep_rows_with_txt_but_not_html_eml_or_exe() {
    for id in TXT_PARSERS {
        let bytes = read_import_sample(&format!("{id}_statement_sample.csv"));
        let csv = parse_dedicated_import_bytes("statement.csv", &bytes, "auto")
            .unwrap_or_else(|| panic!("missing CSV control for {id}"));
        assert_eq!(csv.parser_id, id);
        assert!(!csv.bills.is_empty());
        assert!(csv
            .bills
            .iter()
            .all(|b| b.source_account_id == id && b.amount.to_cents() != 0));
        for filename in ["statement.txt", "statement.TXT"] {
            for requested in ["auto", id] {
                let alias = parse_dedicated_import_bytes(filename, &bytes, requested)
                    .unwrap_or_else(|| panic!("{id}/{filename}/{requested}"));
                assert_eq!(alias.parser_id, id);
                assert_eq!(alias.bills, csv.bills, "{id}/{filename}/{requested}");
            }
        }
        for filename in ["statement.html", "statement.eml", "statement.exe"] {
            assert_no_match(filename, &bytes, id);
        }
    }
}

#[test]
fn filename_suffix_uses_final_case_insensitive_extension() {
    let csv = format!("{QQ_TITLE}\n{WALLET_HEADER}\n{WALLET_ROW}\n");
    for requested in ["auto", "qq"] {
        let parsed = parse_dedicated_import_bytes("Wallet.Export.CSV", csv.as_bytes(), requested)
            .unwrap_or_else(|| panic!("expected a QQ wallet match for {requested}"));
        assert_eq!(parsed.parser_id, "qq");
        let [bill] = parsed.bills.as_slice() else {
            panic!("expected one QQ wallet row for {requested}");
        };
        assert_eq!(bill.transaction_id, "SYNTHETIC-1");
    }
    for filename in ["Wallet.CSV.exe", "Wallet", ".hidden", "Wallet.CSV."] {
        assert_no_match(filename, csv.as_bytes(), "qq");
    }

    let invalid = parse_dedicated_import_bytes_with_decision(
        "Wallet.Export.PDF",
        b"not a document",
        "unknown-parser",
    );
    assert_eq!(invalid.decision.error_code(), Some("invalid_pdf"));
    assert!(invalid.parsed.is_none());
}

#[test]
fn behavior_wechat_html_table_with_xls_suffix_keeps_wallet_row() {
    let mut html = String::from("<html><body><table>");
    for row in [WECHAT_TITLE, WALLET_HEADER, WALLET_ROW] {
        html.push_str("<tr><td>");
        html.push_str(&row.replace(',', "</td><td>"));
        html.push_str("</td></tr>");
    }
    html.push_str("</table></body></html>");
    for requested in ["auto", "wechat"] {
        let result =
            parse_dedicated_import_bytes("statement.xls", html.as_bytes(), requested).unwrap();
        assert_eq!(result.parser_id, "wechat");
        let [bill] = result.bills.as_slice() else {
            panic!("expected one WeChat expense")
        };
        assert_eq!(bill.source_account_id, "wechat");
        assert_eq!(bill.transaction_id, "SYNTHETIC-1");
        assert_eq!(bill.amount.to_cents(), -1234);
    }
}

#[test]
fn behavior_csv_only_sources_do_not_inherit_txt_alias() {
    for (id, csv) in [
        (
            "jd_finance",
            format!("{JD_PREAMBLE}{JD_HEADER}\n{JD_EXPENSE}\n"),
        ),
        ("boc", format!("{BOC_TITLE}\n{BOC_HEADER}\n{BOC_ROW}\n")),
        ("boc_credit", boc_credit_statement(&[BOC_CREDIT_DEBIT])),
        ("meituan", meituan_statement(&[MEITUAN_PAYMENT])),
    ] {
        assert_eq!(
            parse_dedicated_import_bytes("statement.csv", csv.as_bytes(), "auto")
                .unwrap()
                .parser_id,
            id
        );
        assert_no_match("statement.txt", csv.as_bytes(), id);
    }
}

#[test]
fn behavior_content_block_and_container_errors_precede_candidate_filtering() {
    let foreign = boc_credit_statement(&[&BOC_CREDIT_DEBIT.replace("CNY", "USD")]);
    for requested in ["auto", "boc_credit", "generic"] {
        let result = parse_dedicated_import_bytes_with_decision(
            "statement.exe",
            foreign.as_bytes(),
            requested,
        );
        assert_eq!(
            result.decision.error_code(),
            Some("statement_unsupported_currency")
        );
        assert!(result.parsed.is_none());
    }
    for (filename, code) in [
        ("statement.pdf", "invalid_pdf"),
        ("statement.xlsx", "invalid_spreadsheet"),
    ] {
        let result = parse_dedicated_import_bytes_with_decision(
            filename,
            b"not a document",
            "unknown-parser",
        );
        assert_eq!(result.decision.error_code(), Some(code));
        assert!(result.parsed.is_none());
    }
}

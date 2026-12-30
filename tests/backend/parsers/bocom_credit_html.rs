use super::bocom_credit_fixture as fixture;
use bill_analyser_parsers::{
    parse_dedicated_import_bytes_with_decision as select, parser_registry,
};

const ID: &str = "bocom_credit";

fn rejects(case: &str, filename: &str, content: &[u8]) {
    for request in ["auto", ID] {
        let result = select(filename, content, request);
        assert_eq!(result.decision.status, "no_match", "{case}: {request}");
        assert!(
            result.parsed.is_none() && result.decision.candidates.is_empty(),
            "{case}: {request}"
        );
    }
}

#[test]
fn native_sections_use_booked_amount_and_only_emit_refund_and_expense() {
    let info = parser_registry().iter().find(|p| p.id == ID).unwrap();
    assert_eq!(info.source_label, "交通银行信用卡");
    assert_eq!(info.channel_tag, "credit_card");
    assert_eq!(info.supported_extensions, [".html", ".eml"]);
    let html = fixture::mixed();
    for request in ["auto", ID] {
        let result = select("statement.html", html.as_bytes(), request);
        assert_eq!(result.decision.status, "matched");
        assert_eq!(result.decision.selected_parser_id.as_deref(), Some(ID));
        let [candidate] = result.decision.candidates.as_slice() else {
            panic!("expected one candidate");
        };
        assert_eq!(candidate.parser_label, "交通银行信用卡");
        assert_eq!(candidate.parsed_count, 2);
        let bills = result.parsed.unwrap().bills;
        assert_eq!(bills.len(), 2);
        for (date, cents, kind) in [
            ("2044-02-29 00:00:00", 1243, "退款"),
            ("2044-03-02 00:00:00", -8736, "支出"),
        ] {
            let bill = bills.iter().find(|bill| bill.date == date).unwrap();
            assert!(bill.observed_date_only);
            assert_eq!(bill.transaction_type, kind);
            assert_eq!(bill.amount.to_cents(), cents);
            assert_eq!(bill.source_account_id, ID);
            assert_eq!(
                bill.parser_tags,
                ["parser:bocom_credit", "channel:credit_card"]
            );
            assert!(bill.transaction_id.is_empty() && bill.merchant_id.is_empty());
        }
    }
    for adjacent in ["boc_credit", "cib_credit"] {
        assert!(select("statement.html", html.as_bytes(), adjacent)
            .parsed
            .is_none());
    }
}

#[test]
fn repayment_only_is_matched_zero_but_empty_headers_are_not() {
    for request in ["auto", ID] {
        let html = fixture::repayment_only();
        let result = select("statement.html", html.as_bytes(), request);
        assert_eq!(result.decision.status, "matched");
        assert_eq!(result.decision.selected_parser_id.as_deref(), Some(ID));
        let [candidate] = result.decision.candidates.as_slice() else {
            panic!("expected one zero-row source");
        };
        assert_eq!(candidate.parsed_count, 0);
        assert!(candidate
            .evidence
            .iter()
            .any(|v| v == "bocom_repayment_only"));
        assert!(result.parsed.unwrap().bills.is_empty());
    }
    rejects(
        "header only",
        "statement.html",
        fixture::statement(&[], &[]).as_bytes(),
    );
}

fn quoted_printable(html: &str) -> String {
    use std::fmt::Write as _;
    let mut encoded = String::new();
    for (index, byte) in html.bytes().enumerate() {
        if index != 0 && index % 24 == 0 {
            encoded.push_str("=\r\n");
        }
        write!(encoded, "={byte:02X}").unwrap();
    }
    encoded
}

#[test]
fn eml_transport_preserves_the_complete_native_result() {
    for html in [fixture::mixed(), fixture::repayment_only()] {
        let wrapped = html.replace("><", ">\r\n<");
        let direct = format!("MIME-Version: 1.0\r\nContent-Type: text/html; charset=utf-8\r\nContent-Transfer-Encoding: 8bit\r\n\r\n{wrapped}");
        for email in [
            direct,
            fixture::eml(&wrapped, "8bit"),
            fixture::eml(&quoted_printable(&html), "quoted-printable"),
        ] {
            for request in ["auto", ID] {
                let native = select("statement.html", html.as_bytes(), request)
                    .parsed
                    .unwrap();
                let result = select("statement.EML", email.as_bytes(), request);
                assert_eq!(result.decision.status, "matched");
                assert_eq!(result.decision.selected_parser_id.as_deref(), Some(ID));
                let [candidate] = result.decision.candidates.as_slice() else {
                    panic!("expected exactly one source");
                };
                assert_eq!(candidate.parsed_count, native.bills.len());
                assert_eq!(result.parsed.unwrap().bills, native.bills);
                if native.bills.is_empty() {
                    assert!(candidate
                        .evidence
                        .iter()
                        .any(|e| e == "bocom_repayment_only"));
                }
            }
        }
    }
}

#[test]
fn eml_alternative_accepts_html_first_but_requires_a_complete_bounded_envelope() {
    let html = fixture::mixed().replace("><", ">\r\n<");
    let valid = fixture::eml(&html, "8bit");
    let separator = "--synthetic-boundary\r\n";
    let (headers, parts) = valid.split_once(separator).unwrap();
    let (plain, rest) = parts.split_once(separator).unwrap();
    let (html_part, closing) = rest.split_once("--synthetic-boundary--").unwrap();
    let reversed =
        format!("{headers}{separator}{html_part}{separator}{plain}--synthetic-boundary--{closing}");
    let native = select("statement.html", html.as_bytes(), "auto")
        .parsed
        .unwrap();
    assert_eq!(native.bills.len(), 2);
    assert_eq!(
        select("statement.eml", reversed.as_bytes(), "auto")
            .parsed
            .unwrap()
            .bills,
        native.bills
    );

    for (case, wire) in [
        (
            "missing MIME version",
            valid.replace("MIME-Version: 1.0\r\n", ""),
        ),
        (
            "encoded multipart container",
            valid.replace(
                "MIME-Version: 1.0\r\n",
                "MIME-Version: 1.0\r\nContent-Transfer-Encoding: base64\r\n",
            ),
        ),
        (
            "data after closing delimiter",
            format!("{valid}unexpected epilogue\r\n"),
        ),
    ] {
        rejects(case, "statement.eml", wire.as_bytes());
    }
    // Pad with permitted whitespace after the final delimiter so only the wire cap is violated.
    let mut oversized = valid.into_bytes();
    oversized.resize(2 * 1024 * 1024 + 1, b' ');
    rejects("wire over two MiB", "statement.eml", &oversized);
}

#[test]
fn eml_rejects_ambiguous_incomplete_and_non_statement_bodies() {
    let html = fixture::mixed().replace("><", ">\r\n<");
    let valid = fixture::eml(&html, "8bit");
    let marker = "--synthetic-boundary--";
    let nested = format!("Content-Type: multipart/alternative; boundary=inner\r\n\r\n--inner\r\nContent-Type: text/html; charset=utf-8\r\nContent-Transfer-Encoding: 8bit\r\n\r\n{html}\r\n--inner--");
    let (before, _) = valid.rsplit_once("Content-Type: text/html").unwrap();
    for (case, email) in [
        (
            "brand and sender only",
            fixture::eml("<body>交通银行信用卡</body>", "8bit").replace("Synthetic <", "BOCOM <"),
        ),
        (
            "HTML attachment",
            valid.replace(
                "Disposition: inline",
                "Disposition: attachment; filename=statement.html",
            ),
        ),
        ("two HTML parts", valid.replace("text/plain", "text/html")),
        ("alternative with no plain part", valid.replace("--synthetic-boundary\r\nContent-Type: text/plain; charset=utf-8\r\n\r\nSynthetic\r\n", "")),
        ("nested HTML", format!("{before}{nested}\r\n{marker}\r\n")),
        ("missing closing delimiter", valid.replace(marker, "")),
        (
            "malformed quoted printable",
            fixture::eml(&(quoted_printable(&html) + "=ZZ"), "quoted-printable"),
        ),
        ("invalid base64", fixture::eml("QQ=!=", "base64")),
        (
            "non-ASCII under ASCII charset",
            valid.replace("text/html; charset=utf-8", "text/html; charset=us-ascii"),
        ),
        (
            "non-ASCII under 7bit",
            valid.replace("Encoding: 8bit", "Encoding: 7bit"),
        ),
        (
            "invalid late row",
            fixture::eml(&html.replace("CNY 87.36", "CNY 87.365"), "8bit"),
        ),
        (
            "booked currency mismatch",
            fixture::eml(&html.replace("CNY 87.36", "USD 87.36"), "8bit"),
        ),
    ] {
        rejects(case, "statement.eml", email.as_bytes());
    }
    let mut invalid = valid.into_bytes();
    let pos = invalid.windows(6).position(|w| w == b"<body>").unwrap();
    invalid.insert(pos + 6, 0xff);
    rejects("invalid UTF-8 in HTML body", "statement.eml", &invalid);
}

#[test]
fn filenames_converted_files_and_inert_dom_are_not_native_statements() {
    let issuer = "感谢您使用交通银行信用卡，以下是您2044年03月份的信用卡电子账单。";
    let html = fixture::mixed();
    for name in ["statement.htm", "statement.eml", "statement.csv"] {
        rejects("wrong extension", name, html.as_bytes());
    }
    let csv = format!(
        "{}\n{}",
        fixture::HEADERS.join(","),
        fixture::PURCHASE.join(",")
    );
    for (case, content) in [
        ("converted csv", csv),
        (
            "email envelope under html filename",
            format!("MIME-Version: 1.0\r\nContent-Type: text/html\r\n\r\n{html}"),
        ),
        (
            "short brand only",
            html.replace(issuer, "交通银行信用卡电子账单"),
        ),
        ("impossible month", html.replace("2044年03月", "2044年13月")),
        (
            "inert issuer only",
            html.replace(
                issuer,
                "<img alt='感谢您使用交通银行信用卡，以下是您2044年03月份的信用卡电子账单。'>",
            ),
        ),
        (
            "issuer outside ledger container",
            html.replace(issuer, "").replace(
                "<body>",
                &format!("<body><table><tr><td>{issuer}</td></tr></table>"),
            ),
        ),
        ("ordinary page", "<html><body>合成页面</body></html>".into()),
        (
            "description only",
            format!(
                "<table><tr><td>交通银行信用卡 {}</td></tr></table>",
                fixture::HEADERS.join(" ")
            ),
        ),
        (
            "script",
            format!("<html><body><script>{html}</script></body></html>"),
        ),
        (
            "comment",
            format!("<html><body><!--{html}--></body></html>"),
        ),
    ] {
        rejects(case, "交通银行信用卡.html", content.as_bytes());
    }
}

#[test]
fn invalid_late_row_rejects_both_sections_without_partial_postings() {
    for (case, column, bad) in [
        ("foreign original currency", 3, "USD 65.08"),
        ("foreign booked currency", 4, "USD 87.36"),
        ("bad original amount", 3, "CNY 65..08"),
        ("bad booked grouping", 4, "CNY 8,7.36"),
        ("double sign", 4, "CNY --87.36"),
        ("zero booked", 4, "CNY 0.00"),
        ("impossible transaction date", 0, "2044-02-30"),
        ("impossible booking date", 1, "2044-02-30"),
        ("withdrawal", 2, "取现 合成丁"),
        ("fee", 2, "费用返还 合成丁"),
        ("substring", 2, "合成消费 合成丁"),
        ("no boundary", 2, "消费手续费 合成丁"),
        ("credit in debit section", 2, "退货 合成丁"),
        ("repayment in debit section", 2, "信用卡还款 合成丁"),
    ] {
        let mut row = fixture::PURCHASE;
        row[column] = bad;
        let html = fixture::statement(&[fixture::REFUND], &[fixture::PURCHASE, row]);
        rejects(case, "statement.html", html.as_bytes());
    }
    let html = fixture::statement(&[fixture::REPAY, fixture::PURCHASE], &[fixture::PURCHASE]);
    rejects(
        "purchase in credit section",
        "statement.html",
        html.as_bytes(),
    );
    rejects(
        "bad late booked amount",
        "statement.html",
        fixture::bad_late().as_bytes(),
    );
}

#[test]
fn neighboring_tables_cannot_lend_a_header_or_account_group() {
    let credit = fixture::section(fixture::CREDIT, &[fixture::REFUND]);
    let debit = fixture::section(fixture::DEBIT, &[fixture::PURCHASE]);
    for (case, sections) in [
        ("duplicate credit section", format!("{credit}{credit}")),
        ("reversed sections", format!("{debit}{credit}")),
        (
            "extra heading cell text",
            format!(
                "{credit}{}",
                debit.replace("<td><font>", "<td>合成非标题文字<font>")
            ),
        ),
        (
            "missing header cell",
            format!("{credit}{}", debit.replace("<th>记账日期</th>", "")),
        ),
        (
            "missing group",
            format!(
                "{credit}{}",
                debit.replace("人民币账户明细", "合成未识别分组")
            ),
        ),
        (
            "split header",
            format!(
                "{credit}{}",
                debit.replace(
                    "<th>交易日期</th>",
                    "<th><table><thead><tr><th>交易日期</th></tr></thead></table></th>"
                )
            ),
        ),
        (
            "wrong header order",
            format!(
                "{credit}{}",
                debit.replace("交易币种/金额", "入账币种/金额")
            ),
        ),
        (
            "detached data table",
            format!(
                "{credit}{}",
                debit.replace(
                    "</table><div>",
                    "</table><table><tr><td>合成隔断</td></tr></table><div>"
                )
            ),
        ),
    ] {
        rejects(
            case,
            "statement.html",
            fixture::document(&sections).as_bytes(),
        );
    }
}

#[test]
fn oversized_or_invalid_utf8_input_is_not_partially_parsed() {
    let mut bytes = fixture::mixed().into_bytes();
    bytes.push(0xff);
    rejects("bad UTF-8", "statement.html", &bytes);
    bytes.pop();
    bytes.resize(1024 * 1024 + 1, b' ');
    rejects("over budget", "statement.html", &bytes);
}

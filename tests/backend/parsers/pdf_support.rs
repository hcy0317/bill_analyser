use lopdf::{
    content::{Content, Operation},
    dictionary, Document, Object, Stream,
};

pub type PdfRun<'a> = (f32, f32, &'a str);

/// Synthetic glyphs and transactions only; no bank documents or personal data.
pub fn pdf(pages: &[Vec<PdfRun<'_>>], rotated: bool, password: Option<&str>) -> Vec<u8> {
    let mut doc = Document::with_version("1.5");
    let pages_id = doc.new_object_id();
    let chars: std::collections::BTreeSet<u16> = pages
        .iter()
        .flatten()
        .flat_map(|(_, _, s)| s.encode_utf16())
        .collect();
    let mappings = chars
        .iter()
        .map(|c| format!("<{c:04X}> <{c:04X}>\n"))
        .collect::<String>();
    let cmap = format!("/CIDInit /ProcSet findresource begin 12 dict begin begincmap\n/CMapType 2 def\n1 begincodespacerange\n<0000> <FFFF>\nendcodespacerange\n{} beginbfchar\n{}endbfchar\nendcmap CMapName currentdict /CMap defineresource pop end end", chars.len(), mappings);
    let cmap_id = doc.add_object(Stream::new(dictionary! {}, cmap.into_bytes()));
    let font_id = doc.add_object(dictionary! {
        "Type" => "Font", "Subtype" => "Type0", "BaseFont" => "Synthetic",
        "Encoding" => "Identity-H", "ToUnicode" => cmap_id,
    });
    let resources = doc.add_object(dictionary! { "Font" => dictionary! { "F1" => font_id } });
    let mut kids = Vec::new();
    for runs in pages {
        let mut ops = Vec::new();
        if rotated {
            ops.push(Operation::new(
                "cm",
                vec![
                    0.into(),
                    1.into(),
                    (-1).into(),
                    0.into(),
                    595.into(),
                    0.into(),
                ],
            ));
        }
        for (x, y, text) in runs {
            ops.push(Operation::new("BT", vec![]));
            ops.push(Operation::new(
                "Tf",
                vec![Object::Name(b"F1".to_vec()), 7.into()],
            ));
            ops.push(Operation::new(
                "Tm",
                vec![
                    1.into(),
                    0.into(),
                    0.into(),
                    1.into(),
                    Object::Real(*x),
                    Object::Real(*y),
                ],
            ));
            let bytes = text
                .encode_utf16()
                .flat_map(u16::to_be_bytes)
                .collect::<Vec<_>>();
            ops.push(Operation::new(
                "Tj",
                vec![Object::String(bytes, lopdf::StringFormat::Hexadecimal)],
            ));
            ops.push(Operation::new("ET", vec![]));
        }
        let content = doc.add_object(Stream::new(
            dictionary! {},
            Content { operations: ops }.encode().unwrap(),
        ));
        let page = doc.add_object(dictionary! {
            "Type" => "Page", "Parent" => pages_id, "Contents" => content,
            "Resources" => resources, "MediaBox" => vec![0.into(),0.into(),842.into(),842.into()],
            "Rotate" => if rotated {90} else {0},
        });
        kids.push(Object::Reference(page));
    }
    doc.objects.insert(
        pages_id,
        Object::Dictionary(
            dictionary! { "Type" => "Pages", "Count" => kids.len() as i64, "Kids" => kids },
        ),
    );
    let root = doc.add_object(dictionary! { "Type" => "Catalog", "Pages" => pages_id });
    doc.trailer.set("Root", root);
    if let Some(password) = password {
        doc.trailer.set(
            "ID",
            vec![
                Object::string_literal("synthetic-1"),
                Object::string_literal("synthetic-2"),
            ],
        );
        let state = lopdf::EncryptionState::try_from(lopdf::EncryptionVersion::V2 {
            document: &doc,
            owner_password: password,
            user_password: password,
            key_length: 128,
            permissions: lopdf::Permissions::all(),
        })
        .unwrap();
        doc.encrypt(&state).unwrap();
    }
    let mut bytes = Vec::new();
    doc.save_to(&mut bytes).unwrap();
    bytes
}

pub fn sparse_statement() -> Vec<PdfRun<'static>> {
    vec![
        (100., 700., "交易日期"),
        (240., 700., "收入/支出金额"),
        (380., 700., "对方户名"),
        (520., 700., "对方账号"),
        (100., 680., "2026-01-01"),
        (240., 680., "-10.00"),
        (520., 680., "SYNTHETIC-A"),
        (100., 660., "2026-01-02"),
        (240., 660., "+20.00"),
        (520., 660., "SYNTHETIC-B"),
        (100., 640., "2026-01-03"),
        (240., 640., "-30.00"),
        (520., 640., "SYNTHETIC-C"),
        (100., 620., "2026-01-04"),
        (240., 620., "-40.00"),
        (380., 620., "测试商户"),
        (520., 620., "SYNTHETIC-D"),
    ]
}

/// Replace text on one page with operands referencing a missing font.
/// Keeping the header/other rows intact reproduces partial-decode data loss.
pub fn with_undecodable_text(bytes: &[u8], page_index: usize, only_first_row: bool) -> Vec<u8> {
    let mut doc = Document::load_mem(bytes).unwrap();
    let page_id = *doc.get_pages().values().nth(page_index).unwrap();
    let content_id = doc
        .get_dictionary(page_id)
        .unwrap()
        .get(b"Contents")
        .unwrap()
        .as_reference()
        .unwrap();
    let mut content = Content::decode(&doc.get_page_content(page_id)).unwrap();
    let mut text_index = 0;
    for operation in &mut content.operations {
        if operation.operator == "Tf" {
            if !only_first_row || (4..7).contains(&text_index) {
                operation.operands[0] = Object::Name(b"MissingFont".to_vec());
            }
            text_index += 1;
        }
        if operation.operator == "Tj" {
            operation.operator = "TJ".to_string();
            operation.operands = vec![Object::Array(vec![
                Object::string_literal(""),
                Object::Integer(0),
                operation.operands[0].clone(),
            ])];
        }
    }
    doc.objects.insert(
        content_id,
        Object::Stream(Stream::new(dictionary! {}, content.encode().unwrap())),
    );
    let mut result = Vec::new();
    doc.save_to(&mut result).unwrap();
    result
}

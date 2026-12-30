//! A closed wire profile, not a general-purpose mail importer. The library owns MIME
//! header interpretation and transfer decoding; only an actual HTML leaf reaches the DOM.
use mail_parser::{parsers::MessageStream, HeaderName, MessageParser, PartType};
use regex::Regex;
use std::{borrow::Cow, sync::LazyLock};

const MAX_WIRE: usize = 2 * 1024 * 1024;
const MAX_HEADER: usize = 64 * 1024;
const MAX_HEADER_LINES: usize = 128;

// Do not allow RFC2231 filenames, duplicate parameters, encoded words, or library
// recovery of unterminated quotes. Folded whitespace is allowed between tokens only.
static TEXT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?i-u)\Atext/(?:plain|html)(?:\s*;\s*charset\s*=\s*(?:utf-8|us-ascii|"utf-8"|"us-ascii"))?\z"#).unwrap()
});
static ALTERNATIVE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?i-u)\Amultipart/alternative\s*;\s*boundary\s*=\s*(?:[a-z0-9'.+_-]{1,70}|"[a-z0-9'()+_,./:=?-]{1,70}")\z"#).unwrap()
});

enum Kind {
    Html,
    Plain,
    Alternative(String),
}
struct Entity<'a> {
    wire: &'a str,
    payload: &'a str,
    kind: Kind,
    cte: Option<&'a str>,
    ascii: bool,
}

pub(super) fn body(bytes: &[u8]) -> Option<Cow<'_, str>> {
    if bytes.len() > MAX_WIRE {
        return None;
    }
    let wire = std::str::from_utf8(bytes).ok()?;
    let parser = MessageParser::new()
        .header_content_type(HeaderName::ContentType)
        .header_raw(HeaderName::ContentTransferEncoding);
    let root = entity(&parser, wire, true)?;
    match &root.kind {
        Kind::Plain => None,
        Kind::Html => decode(&parser, root),
        Kind::Alternative(boundary) => {
            if root.cte.is_some_and(|v| {
                !(v.eq_ignore_ascii_case("8bit")
                    || (v.eq_ignore_ascii_case("7bit") && root.payload.is_ascii()))
            }) {
                return None;
            }
            let [a, b] = alternatives(root.payload, boundary)?;
            let a = entity(&parser, a, false)?;
            let b = entity(&parser, b, false)?;
            let (html, plain) = match (&a.kind, &b.kind) {
                (Kind::Html, Kind::Plain) => (a, b),
                (Kind::Plain, Kind::Html) => (b, a),
                _ => return None,
            };
            decode(&parser, plain)?;
            decode(&parser, html)
        }
    }
}

fn entity<'a>(parser: &MessageParser, wire: &'a str, root: bool) -> Option<Entity<'a>> {
    // Bound header work before calling the library. Enforce proper field names/lines
    // because the upstream header parser skips malformed lines and trims names.
    let mut size = 0;
    for line in wire.split_inclusive('\n').take(MAX_HEADER_LINES + 1) {
        size += line.len();
        if size > MAX_HEADER {
            return None;
        }
        let line = line.strip_suffix('\n')?;
        let line = line.strip_suffix('\r').unwrap_or(line);
        if line.is_empty() {
            break;
        }
        if !line.bytes().all(|b| b == b'\t' || b >= 32 && b != 127) {
            return None;
        }
        if !line.starts_with([' ', '\t']) {
            let (name, _) = line.split_once(':')?;
            if name.is_empty() || !name.bytes().all(|b| (33..=126).contains(&b) && b != b':') {
                return None;
            }
        }
    }
    let block = &wire[..size];
    if !(block.ends_with("\n\n") || block.ends_with("\n\r\n")) || block.starts_with([' ', '\t']) {
        return None;
    }
    let mut stream = MessageStream::new(block.as_bytes());
    let mut headers = Vec::new();
    if !stream.parse_headers(parser, &mut headers) || stream.offset() != size {
        return None;
    }
    let mut kind = None;
    let mut cte = None;
    let mut version = None;
    let mut inline = None;
    let mut ascii = true;
    for h in headers {
        let raw = block
            .get(h.offset_start as usize..h.offset_end as usize)?
            .trim_matches([' ', '\t', '\r', '\n']);
        match h.name {
            HeaderName::MimeVersion if raw == "1.0" && version.is_none() => version = Some(()),
            HeaderName::ContentDisposition
                if raw.eq_ignore_ascii_case("inline") && inline.is_none() =>
            {
                inline = Some(())
            }
            HeaderName::ContentTransferEncoding if cte.is_none() => cte = Some(raw),
            HeaderName::ContentType if kind.is_none() => {
                let ct = h.value.as_content_type()?;
                kind = Some(if TEXT.is_match(raw) {
                    ascii = !ct
                        .attribute("charset")
                        .is_some_and(|s| s.eq_ignore_ascii_case("utf-8"));
                    match ct.c_subtype.as_deref()? {
                        "html" => Kind::Html,
                        "plain" => Kind::Plain,
                        _ => return None,
                    }
                } else if root && ALTERNATIVE.is_match(raw) {
                    Kind::Alternative(ct.attribute("boundary")?.to_owned())
                } else {
                    return None;
                });
            }
            HeaderName::MimeVersion
            | HeaderName::ContentDisposition
            | HeaderName::ContentTransferEncoding
            | HeaderName::ContentType => return None,
            _ => (),
        }
    }
    if root && version.is_none() {
        return None;
    }
    Some(Entity {
        wire,
        payload: &wire[size..],
        kind: kind?,
        cte,
        ascii,
    })
}

// The upstream multipart scanner accepts mid-line markers and recovers truncated
// trees at EOF. Fence exactly two physical child ranges before parsing either;
// never hand an attachment, nested message or arbitrary multipart tree to parse().
fn alternatives<'a>(payload: &'a str, boundary: &str) -> Option<[&'a str; 2]> {
    let marker = format!("--{boundary}");
    let mut delimiters = Vec::with_capacity(3);
    let mut offset = 0;
    for line in payload.split_inclusive('\n') {
        let next = offset + line.len();
        let value = line
            .strip_suffix("\r\n")
            .or_else(|| line.strip_suffix('\n'))
            .unwrap_or(line)
            .trim_end_matches([' ', '\t']);
        if let Some(tail) = value.strip_prefix(&marker) {
            match (delimiters.len(), tail) {
                (0 | 1, "") | (2, "--") => delimiters.push((offset, next)),
                _ => return None,
            }
        } else if delimiters.len() == 3 && !value.is_empty() {
            return None;
        }
        offset = next;
    }
    let [a, b, c] = delimiters.as_slice() else {
        return None;
    };
    let piece = |start: usize, end: usize| {
        let text = payload.get(start..end)?;
        text.strip_suffix("\r\n")
            .or_else(|| text.strip_suffix('\n'))
    };
    Some([piece(a.1, b.0)?, piece(b.1, c.0)?])
}

fn decode<'a>(parser: &MessageParser, leaf: Entity<'a>) -> Option<Cow<'a, str>> {
    let raw = leaf.payload;
    let cte = leaf.cte.unwrap_or("7bit");
    let valid = if cte.eq_ignore_ascii_case("7bit") {
        raw.is_ascii()
    } else if cte.eq_ignore_ascii_case("8bit") {
        true
    } else if cte.eq_ignore_ascii_case("base64") {
        canonical_base64(raw)
    } else {
        cte.eq_ignore_ascii_case("quoted-printable") && valid_qp(raw)
    };
    if !valid {
        return None;
    }
    let msg = parser.parse(leaf.wire.as_bytes())?;
    let mut parts = msg.parts.into_iter();
    let part = parts.next()?;
    if parts.next().is_some()
        || part.is_encoding_problem
        || part.offset_body as usize != leaf.wire.len() - raw.len()
        || part.offset_end as usize != leaf.wire.len()
    {
        return None;
    }
    let text = match (leaf.kind, part.body) {
        (Kind::Html, PartType::Html(text)) | (Kind::Plain, PartType::Text(text)) => text,
        _ => return None,
    };
    // Upstream uses from_utf8_lossy for text. Reject replacement characters,
    // including genuine ones: their provenance cannot be proven after decoding.
    (text.len() <= super::MAX_BYTES
        && !text.contains(['\0', '\u{fffd}'])
        && (!leaf.ascii || text.is_ascii()))
    .then_some(text)
}

// Validate canonical padding and zero unused bits; the library still does all decoding.
fn canonical_base64(raw: &str) -> bool {
    let mut digits = 0;
    let mut pads = 0;
    let mut last = 0;
    for b in raw.bytes() {
        match b {
            b' ' | b'\t' | b'\r' | b'\n' => continue,
            b'=' if pads < 2 => {
                pads += 1;
                continue;
            }
            _ if pads != 0 => return false,
            b'A'..=b'Z' => last = b - b'A',
            b'a'..=b'z' => last = b - b'a' + 26,
            b'0'..=b'9' => last = b - b'0' + 52,
            b'+' => last = 62,
            b'/' => last = 63,
            _ => return false,
        }
        digits += 1;
    }
    matches!((digits % 4, pads), (0, 0))
        || (digits % 4, pads, last & 3) == (3, 1, 0)
        || (digits % 4, pads, last & 15) == (2, 2, 0)
}

fn valid_qp(raw: &str) -> bool {
    // Upstream also accepts dangling or non-hex escapes and drops trailing whitespace.
    static QP: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"\A(?:[!-<>-~ \t]|=[0-9A-Fa-f]{2}|=?\r?\n)*\z").unwrap());
    QP.is_match(raw)
        && !raw.lines().any(|l| l.ends_with([' ', '\t']))
        && !raw.ends_with("=\r\n")
        && !raw.ends_with("=\n")
}

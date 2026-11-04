//! Bounded Java Properties grammar, including UTF-16 escape pairs.
use std::{collections::HashMap, path::Path};
pub const MAX_BYTES: usize = 2 * 1024 * 1024;
pub fn read_properties(path: &Path) -> Result<HashMap<String, String>, String> {
    use std::io::Read;
    let mut bytes = vec![];
    std::fs::File::open(path)
        .map_err(|e| e.to_string())?
        .take(MAX_BYTES as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| e.to_string())?;
    if bytes.len() > MAX_BYTES {
        return Err("Properties exceed 2 MiB".into());
    }
    let text = decode_document(&bytes);
    parse(&text)
}
/// java.util.Properties.load(InputStream) interprets file bytes as Latin-1.
/// Unicode typed into the raw editor is a Rust string, not a disk encoding.
pub fn decode_document(bytes: &[u8]) -> String {
    bytes.iter().copied().map(char::from).collect()
}
/// Escape only non-ASCII document characters, keeping separators, comments,
/// continuations and existing literal escapes intact. An odd preceding slash
/// was an identity escape of this character; reuse it as the Unicode introducer.
pub fn encode_document(text: &str) -> Result<Vec<u8>, String> {
    let mut out = String::with_capacity(text.len());
    let (mut start, mut comment, mut slashes, mut cr) = (true, false, 0usize, false);
    for c in text.chars() {
        if c == '\r' || c == '\n' {
            out.push(c);
            if !(c == '\n' && cr) {
                start = comment || slashes % 2 == 0;
                comment = false;
                slashes = 0;
            }
            cr = c == '\r';
            if out.len() > MAX_BYTES {
                return Err("Serialized properties exceed 2 MiB; shorten the draft".into());
            }
            continue;
        }
        cr = false;
        if start && !whitespace(c) {
            comment = matches!(c, '#' | '!');
            start = false;
        }
        if c.is_ascii() {
            out.push(c);
        } else {
            if !comment && slashes % 2 == 1 {
                out.pop();
            }
            for unit in c.encode_utf16(&mut [0; 2]) {
                out.push_str(&format!("\\u{unit:04X}"));
            }
        }
        slashes = if c == '\\' { slashes + 1 } else { 0 };
        if out.len() > MAX_BYTES {
            return Err("Serialized properties exceed 2 MiB; shorten the draft".into());
        }
    }
    Ok(out.into_bytes())
}
fn whitespace(c: char) -> bool {
    matches!(c, ' ' | '\t' | '\u{c}')
}
pub fn unescape(s: &str) -> Result<String, String> {
    let mut units = Vec::with_capacity(s.len());
    let mut chars = s.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            units.extend(c.encode_utf16(&mut [0; 2]).iter().copied());
            continue;
        }
        let Some(c) = chars.next() else {
            break;
        };
        let c = match c {
            't' => '\t',
            'r' => '\r',
            'n' => '\n',
            'f' => '\u{c}',
            'u' => {
                let mut n = 0u16;
                for _ in 0..4 {
                    n = (n << 4)
                        | chars
                            .next()
                            .and_then(|x| x.to_digit(16))
                            .ok_or("Invalid properties Unicode escape")?
                            as u16;
                }
                units.push(n);
                continue;
            }
            c => c,
        };
        units.extend(c.encode_utf16(&mut [0; 2]).iter().copied());
    }
    String::from_utf16(&units).map_err(|_| "Invalid properties UTF-16 escape pair".into())
}
fn lines(text: &str) -> Vec<(String, String)> {
    let text = text.replace("\r\n", "\n").replace('\r', "\n");
    let mut out = vec![];
    let mut logical = String::new();
    let mut physical = String::new();
    let mut continued = false;
    for line in text.split_inclusive('\n') {
        physical.push_str(line);
        let line = line.trim_end_matches(['\r', '\n']);
        // Java comment lines never continue, even when their last byte is a
        // backslash. A # inside an already continued value is literal instead.
        if !continued && line.trim_start_matches(whitespace).starts_with(['#', '!']) {
            out.push((line.to_owned(), std::mem::take(&mut physical)));
            continue;
        }
        logical.push_str(if continued {
            line.trim_start_matches(whitespace)
        } else {
            line
        });
        continued = logical.chars().rev().take_while(|c| *c == '\\').count() % 2 == 1;
        if continued {
            logical.pop();
        } else {
            out.push((std::mem::take(&mut logical), std::mem::take(&mut physical)));
        }
    }
    if !physical.is_empty() {
        out.push((logical, physical));
    }
    out
}
fn entry(line: &str) -> Result<Option<(String, String)>, String> {
    let s = line.trim_start_matches(whitespace);
    if s.is_empty() || s.starts_with(['#', '!']) {
        return Ok(None);
    }
    let mut escaped = false;
    let mut end = s.len();
    for (i, c) in s.char_indices() {
        if !escaped && (whitespace(c) || matches!(c, '=' | ':')) {
            end = i;
            break;
        }
        if c == '\\' {
            escaped = !escaped;
        } else {
            escaped = false;
        }
    }
    let mut value = s[end..].trim_start_matches(whitespace);
    if value.starts_with(['=', ':']) {
        value = value[1..].trim_start_matches(whitespace);
    }
    Ok(Some((unescape(&s[..end])?, unescape(value)?)))
}
pub fn parse(text: &str) -> Result<HashMap<String, String>, String> {
    if text.len() > MAX_BYTES {
        return Err("Properties exceed 2 MiB".into());
    }
    let mut out = HashMap::new();
    for (line, _) in lines(text) {
        if let Some((key, value)) = entry(&line)? {
            out.insert(key, value);
        }
    }
    Ok(out)
}
pub fn escape_property(s: &str, is_key: bool) -> String {
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        match c {
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\u{c}' => out.push_str("\\f"),
            ' ' if is_key || i == 0 => out.push_str("\\ "),
            '=' | ':' | '#' | '!' if is_key => {
                out.push('\\');
                out.push(c);
            }
            c if !(' '..='~').contains(&c) => {
                for unit in c.encode_utf16(&mut [0; 2]) {
                    out.push_str(&format!("\\u{unit:04X}"));
                }
            }
            c => out.push(c),
        }
    }
    out
}
/// Quick editing keeps unrelated physical lines/comments; duplicate target keys collapse.
pub fn set(text: &str, key: &str, value: &str) -> Result<String, String> {
    parse(text)?;
    let mut out = String::new();
    let replacement = format!(
        "{}={}\n",
        escape_property(key, true),
        escape_property(value, false)
    );
    let mut found = false;
    for (logical, physical) in lines(text) {
        if entry(&logical)?.is_some_and(|(k, _)| k == key) {
            if !found {
                out.push_str(&replacement);
                found = true;
            }
        } else {
            out.push_str(&physical);
        }
    }
    if !found {
        if !out.is_empty() && !out.ends_with('\n') {
            out.push('\n');
        }
        out.push_str(&replacement);
    }
    if out.len() > MAX_BYTES {
        return Err("Properties exceed 2 MiB".into());
    }
    Ok(out)
}
pub fn write_properties(path: &Path, map: &HashMap<String, String>) -> Result<(), String> {
    use std::io::Write;
    let parent = path.parent().ok_or("Properties path has no parent")?;
    std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    if std::fs::symlink_metadata(path).is_ok_and(|m| m.file_type().is_symlink() || !m.is_file()) {
        return Err("Properties require a regular file".into());
    }
    let mut keys: Vec<_> = map.keys().collect();
    keys.sort();
    let mut out = tempfile::NamedTempFile::new_in(parent).map_err(|e| e.to_string())?;
    for k in keys {
        writeln!(
            out,
            "{}={}",
            escape_property(k, true),
            escape_property(&map[k], false)
        )
        .map_err(|e| e.to_string())?;
    }
    out.as_file().sync_all().map_err(|e| e.to_string())?;
    out.persist(path).map_err(|e| e.error.to_string())?;
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn java_grammar_roundtrip_and_unknown_comments() {
        let text = "#keep\n!also\nescaped\\ key : \\ leading\ncontinued=hello\\\n  world\ndup=first\ndup:last\n";
        let map = parse(text).unwrap();
        assert_eq!(
            parse("#comment\\\nnext=retained\n").unwrap()["next"],
            "retained"
        );
        assert_eq!(map["escaped key"], " leading");
        assert_eq!(map["continued"], "helloworld");
        assert_eq!(map["dup"], "last");
        let value = " Привет 😀\n§ &a \\u00A7";
        let next = set(text, "motd", value).unwrap();
        assert!(next.starts_with("#keep\n!also"));
        assert_eq!(parse(&next).unwrap()["motd"], value);
        assert!(next.contains("\\uD83D\\uDE00"));
        let key = " a b:=#!😀";
        assert_eq!(parse(&set(&next, key, value).unwrap()).unwrap()[key], value);
        assert_eq!(
            parse(&set(text, "dup", "new").unwrap()).unwrap()["dup"],
            "new"
        );
    }
    #[test]
    fn invalid_utf16_and_budget() {
        for s in ["a=\\u12", "a=\\uD800", "a=\\uDC00", "a=\\uZZZZ"] {
            assert!(parse(s).is_err());
        }
        assert!(parse(&"a".repeat(MAX_BYTES + 1)).is_err());
    }
    #[test]
    fn file_writer_roundtrip() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("server.properties");
        let m = HashMap::from([("a b".into(), " ц😀".into())]);
        write_properties(&p, &m).unwrap();
        assert_eq!(read_properties(&p).unwrap(), m);
    }
}

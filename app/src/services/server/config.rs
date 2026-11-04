//! Bounded configuration snapshots and atomic replacement. No GUI types.
use super::{files, manager, runtime};
use crate::services::{settings::Settings, utils::props};
use std::{
    fs,
    io::{Read, Write},
    path::{Path, PathBuf},
};
pub const QUICK: &[&str] = &[
    "motd",
    "server-port",
    "online-mode",
    "max-players",
    "white-list",
    "view-distance",
    "simulation-distance",
    "difficulty",
    "gamemode",
    "pvp",
    "hardcore",
    "spawn-protection",
    "enable-command-block",
    "spawn-monsters",
    "spawn-animals",
    "allow-nether",
    "enforce-secure-profile",
    "sync-chunk-writes",
    "prevent-proxy-connections",
    "max-tick-time",
];
pub const BOOLS: &[&str] = &[
    "online-mode",
    "white-list",
    "pvp",
    "hardcore",
    "enable-command-block",
    "spawn-monsters",
    "spawn-animals",
    "allow-nether",
    "enforce-secure-profile",
    "sync-chunk-writes",
    "prevent-proxy-connections",
];
#[derive(Clone, PartialEq, Eq)]
pub struct Identity {
    pub id: String,
    pub root: PathBuf,
    pub proxy: bool,
    pub core: String,
}
impl Identity {
    pub fn load(s: &Settings, id: &str) -> Result<Self, String> {
        runtime::valid_id(id)?;
        let dir = s.server_folder(id);
        if fs::symlink_metadata(&dir)
            .map_err(|e| e.to_string())?
            .file_type()
            .is_symlink()
        {
            return Err("Symlink server directories are not supported".into());
        }
        let root = dir.canonicalize().map_err(|e| e.to_string())?;
        if root.parent()
            != Some(
                s.servers_dir()
                    .canonicalize()
                    .map_err(|e| e.to_string())?
                    .as_path(),
            )
        {
            return Err("Invalid server directory".into());
        }
        read(&root, "server.json", 2 * 1024 * 1024)?;
        let m = manager::find_server(s, id)?;
        if m.id != id {
            return Err("Server metadata ID does not match requested server".into());
        }
        Ok(Self {
            id: id.into(),
            root,
            proxy: m.is_proxy(),
            core: m.core,
        })
    }
    pub fn check(&self, s: &Settings) -> Result<(), String> {
        if Self::load(s, &self.id)? != *self {
            return Err("Server configuration or directory changed; reopen tab".into());
        }
        Ok(())
    }
}
pub fn read(root: &Path, name: &str, limit: u64) -> Result<Option<Vec<u8>>, String> {
    let path = files::resolve(root, name)?;
    let md = match fs::symlink_metadata(&path) {
        Ok(m) => m,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.to_string()),
    };
    if !md.is_file() || md.file_type().is_symlink() {
        return Err("Configuration requires regular files".into());
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if md.nlink() != 1 {
            return Err("Hard-linked configuration files are not supported".into());
        }
    }
    if md.len() > limit {
        return Err("Configuration file exceeds size limit".into());
    }
    let mut bytes = vec![];
    fs::File::open(path)
        .map_err(|e| e.to_string())?
        .take(limit + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| e.to_string())?;
    if bytes.len() as u64 > limit {
        return Err("Configuration file exceeds size limit".into());
    }
    Ok(Some(bytes))
}
pub fn stage(root: &Path, name: &str, bytes: &[u8]) -> Result<tempfile::NamedTempFile, String> {
    let path = files::resolve(root, name)?;
    read(root, name, file_limit(name))?;
    if fs::symlink_metadata(&path).is_ok_and(|m| m.permissions().readonly()) {
        return Err("Configuration file is read-only".into());
    }
    let mut tmp =
        tempfile::NamedTempFile::new_in(path.parent().ok_or("Invalid configuration path")?)
            .map_err(|e| e.to_string())?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        tmp.as_file()
            .set_permissions(fs::Permissions::from_mode(0o600))
            .map_err(|e| e.to_string())?;
    }
    tmp.write_all(bytes).map_err(|e| e.to_string())?;
    tmp.as_file().sync_all().map_err(|e| e.to_string())?;
    Ok(tmp)
}
pub fn replace(
    root: &Path,
    name: &str,
    before: &Option<Vec<u8>>,
    bytes: &[u8],
) -> Result<(), String> {
    let tmp = stage(root, name, bytes)?;
    if read(root, name, file_limit(name))? != *before {
        return Err("Configuration changed externally; reload before saving".into());
    }
    tmp.persist(files::resolve(root, name)?)
        .map_err(|e| e.error.to_string())?;
    Ok(())
}
fn file_limit(name: &str) -> u64 {
    if name == "server-icon.png" {
        files::MAX_IMAGE_BYTES
    } else {
        props::MAX_BYTES as u64
    }
}
#[derive(Clone)]
pub struct Properties {
    pub original: Option<Vec<u8>>,
    pub text: String,
}
impl Properties {
    pub fn load(root: &Path) -> Result<Self, String> {
        let original = read(root, "server.properties", props::MAX_BYTES as u64)?;
        let text = original
            .as_ref()
            .map(|b| props::decode_document(b))
            .unwrap_or_default();
        props::parse(&text)?;
        Ok(Self { original, text })
    }
    pub fn save(&self, root: &Path, text: &str) -> Result<Self, String> {
        validate(text)?;
        let serialized = props::encode_document(text)?;
        replace(root, "server.properties", &self.original, &serialized)?;
        Ok(Self {
            original: Some(serialized),
            text: text.into(),
        })
    }
}
pub fn validate(text: &str) -> Result<(), String> {
    let m = props::parse(text)?;
    for key in [
        "server-port",
        "max-players",
        "view-distance",
        "simulation-distance",
        "spawn-protection",
        "max-tick-time",
    ] {
        if let Some(v) = m.get(key) {
            let n = v
                .parse::<i64>()
                .map_err(|_| format!("Invalid number for {key}"))?;
            if (key == "server-port" && !(1..=65535).contains(&n))
                || (key != "max-tick-time" && n < 0)
                || (key == "max-tick-time" && n < -1)
            {
                return Err(format!("Invalid number for {key}"));
            }
        }
    }
    Ok(())
}
pub fn icon(bytes: &[u8]) -> Result<files::DecodedImage, String> {
    if !bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        return Err("Choose a PNG icon".into());
    }
    if bytes.get(12..16) != Some(b"IHDR")
        || bytes.get(16..20) != Some(&64u32.to_be_bytes())
        || bytes.get(20..24) != Some(&64u32.to_be_bytes())
    {
        return Err(
            "Server icon must be exactly 64×64 PNG (dimensions checked before allocation)".into(),
        );
    }
    let image = files::decode_image(bytes, "server-icon.png")?;
    if image.width != 64 || image.height != 64 {
        return Err("Server icon must be exactly 64×64 PNG (no automatic resizing)".into());
    }
    Ok(image)
}
pub fn motd_preview(s: &str) -> String {
    let s = s.replace("\\u00A7", "§").replace("\\u00a7", "§");
    let mut chars = s.chars().peekable();
    let mut out = String::new();
    while let Some(c) = chars.next() {
        if matches!(c, '&' | '§')
            && chars
                .peek()
                .is_some_and(|c| "0123456789abcdefklmnor".contains(c.to_ascii_lowercase()))
        {
            chars.next();
        } else {
            if out.len() + c.len_utf8() > 4096 {
                break;
            }
            out.push(c);
        }
        if out.len() >= 4096 {
            break;
        }
    }
    out
}
pub fn insert_format(s: &str, start: i32, end: i32, code: &str) -> String {
    let boundary = |n: i32| {
        let mut p = (n.max(0) as usize).min(s.len());
        while !s.is_char_boundary(p) {
            p -= 1;
        }
        p
    };
    let a = boundary(start);
    let b = boundary(end);
    let (a, b) = (a.min(b), a.max(b));
    format!("{}&{}{}", &s[..a], code, &s[b..])
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn atomic_conflict_and_invalid_no_write() {
        let d = tempfile::tempdir().unwrap();
        fs::write(
            d.path().join("server.properties"),
            "#c\nmotd=old\nunknown=yes\n",
        )
        .unwrap();
        let s = Properties::load(d.path()).unwrap();
        assert!(s.save(d.path(), "motd=\\uD800").is_err());
        assert!(s.save(d.path(), "server-port=0").is_err());
        let n = s.save(d.path(), "motd=😀\nunknown=yes\n").unwrap();
        assert!(s.save(d.path(), "motd=stale").is_err());
        let reload = Properties::load(d.path()).unwrap();
        assert_eq!(reload.original, n.original);
        assert_eq!(
            props::parse(&reload.text).unwrap(),
            props::parse(&n.text).unwrap()
        );
    }
    #[cfg(unix)]
    #[test]
    fn links_special_and_limits_rejected() {
        use std::os::unix::fs::symlink;
        let d = tempfile::tempdir().unwrap();
        let outside = tempfile::NamedTempFile::new().unwrap();
        symlink(outside.path(), d.path().join("server.properties")).unwrap();
        assert!(Properties::load(d.path()).is_err());
        fs::remove_file(d.path().join("server.properties")).unwrap();
        fs::hard_link(outside.path(), d.path().join("server.properties")).unwrap();
        assert!(Properties::load(d.path()).is_err());
        fs::remove_file(d.path().join("server.properties")).unwrap();
        fs::write(
            d.path().join("server.properties"),
            vec![b'a'; props::MAX_BYTES + 1],
        )
        .unwrap();
        assert!(Properties::load(d.path()).is_err());
    }
    #[test]
    fn preview_and_utf8_selection() {
        assert_eq!(motd_preview("&aHi§l😀\\u00A7r<html>"), "Hi😀<html>");
        assert_eq!(insert_format("a😀b", 2, 2, "a"), "a&a😀b");
        assert!(icon(b"not png").is_err());
    }
    #[test]
    fn icon_checks_ihdr_before_decode_and_accepts_exact_64() {
        let mut bytes = vec![];
        {
            let mut e = png::Encoder::new(&mut bytes, 64, 64);
            e.set_color(png::ColorType::Rgba);
            e.set_depth(png::BitDepth::Eight);
            e.write_header()
                .unwrap()
                .write_image_data(&vec![255; 64 * 64 * 4])
                .unwrap();
        }
        assert_eq!(icon(&bytes).unwrap().height, 64);
        bytes[16..20].copy_from_slice(&u32::MAX.to_be_bytes());
        assert!(icon(&bytes).is_err());
        assert!(icon(&bytes[..20]).is_err());
    }
    #[test]
    fn latin1_unrelated_quick_edit_preserves_java_inputstream_values_and_actual_snapshot() {
        use sha1::{Digest, Sha1};
        let d = tempfile::tempdir().unwrap();
        let path = d.path().join("server.properties");
        let source=b"#legacy\nmotd=caf\xe9\nmax-players=20\nunknown\\ key : caf\xe9\ncontinued=ab\\\n cd\nliteral=\\\\u00A7\n";
        fs::write(&path, source).unwrap();
        let mut expected = java_properties::read(std::io::Cursor::new(source)).unwrap();
        assert_eq!(expected["motd"], "café");
        let baseline = Properties::load(d.path()).unwrap();
        let raw = props::set(&baseline.text, "max-players", "21").unwrap();
        let saved = baseline.save(d.path(), &raw).unwrap();
        let bytes = fs::read(&path).unwrap();
        assert!(bytes.is_ascii());
        assert_eq!(saved.text, raw);
        assert_eq!(saved.original.as_deref(), Some(bytes.as_slice()));
        assert_eq!(
            Sha1::digest(saved.original.as_ref().unwrap()),
            Sha1::digest(&bytes)
        );
        expected.insert("max-players".into(), "21".into());
        assert_eq!(
            java_properties::read(std::io::Cursor::new(&bytes)).unwrap(),
            expected
        );
        let second = props::set(&saved.text, "max-players", "22").unwrap();
        let saved = saved.save(d.path(), &second).unwrap();
        expected.insert("max-players".into(), "22".into());
        assert_eq!(
            java_properties::read(std::io::Cursor::new(fs::read(&path).unwrap())).unwrap(),
            expected
        );
        let mut external = fs::read(&path).unwrap();
        external.extend_from_slice(b"#external\n");
        fs::write(&path, &external).unwrap();
        assert!(saved
            .save(d.path(), "motd=do-not-overwrite\n")
            .err()
            .unwrap()
            .contains("externally"));
        assert_eq!(fs::read(&path).unwrap(), external);
    }
    #[test]
    fn raw_unicode_serializes_java_utf16_without_rewriting_ascii_grammar_or_literal_escapes() {
        let d = tempfile::tempdir().unwrap();
        let raw="# Пр\nключ : Привет\nmotd=Raw 😀 §a\nliteral=\\\\u00A7\ncontinuation=Привет\\\n  мир\nescaped\\ key : \\ leading\nidentity=\\é\n#note\\é\n";
        let saved = Properties::load(d.path())
            .unwrap()
            .save(d.path(), raw)
            .unwrap();
        assert_eq!(saved.text, raw);
        let bytes = fs::read(d.path().join("server.properties")).unwrap();
        assert!(bytes.is_ascii());
        assert_eq!(saved.original.as_deref(), Some(bytes.as_slice()));
        let ascii = std::str::from_utf8(&bytes).unwrap();
        assert_eq!(
            ascii.lines().find(|l| l.starts_with("motd=")).unwrap(),
            r"motd=Raw \uD83D\uDE00 \u00A7a"
        );
        assert!(ascii.contains("literal=\\\\u00A7\n"));
        assert!(ascii.contains("#note\\\\u00E9\n"));
        // java-properties 2 rejects surrogate code units individually. Validate
        // the ACTUAL pair independently with std UTF-16, then let the old Java
        // byte parser validate the entire remaining document and its grammar.
        let pair = ascii.find(r"\uD83D\uDE00").unwrap();
        let pair = &ascii[pair..pair + 12];
        let units = [
            u16::from_str_radix(&pair[2..6], 16).unwrap(),
            u16::from_str_radix(&pair[8..12], 16).unwrap(),
        ];
        let astral = String::from_utf16(&units).unwrap();
        assert_eq!(astral, "😀");
        let reference =
            java_properties::read(std::io::Cursor::new(ascii.replace(pair, "__ASTRAL__"))).unwrap();
        assert_eq!(
            reference["motd"].replace("__ASTRAL__", &astral),
            "Raw 😀 §a"
        );
        assert_eq!(reference["ключ"], "Привет");
        assert_eq!(reference["literal"], r"\u00A7");
        assert_eq!(reference["continuation"], "Приветмир");
        assert_eq!(reference["escaped key"], " leading");
        assert_eq!(reference["identity"], "é");
    }
    #[test]
    fn serialized_unicode_budget_failure_does_not_publish_or_change_snapshot() {
        let d = tempfile::tempdir().unwrap();
        let path = d.path().join("server.properties");
        fs::write(&path, "motd=keep\n").unwrap();
        let baseline = Properties::load(d.path()).unwrap();
        let oversized = format!("motd={}", "😀".repeat(props::MAX_BYTES / 12 + 1));
        assert!(oversized.len() < props::MAX_BYTES);
        assert!(baseline
            .save(d.path(), &oversized)
            .err()
            .unwrap()
            .contains("Serialized"));
        assert_eq!(fs::read(path).unwrap(), baseline.original.unwrap());
    }
}

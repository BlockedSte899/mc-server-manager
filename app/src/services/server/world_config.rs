//! Bounded Java NBT reader. Unused tags are skipped without building an NBT tree.
use flate2::bufread::GzDecoder;
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    fs,
    io::{Read, Write},
    ops::Range,
    path::Path,
};
const MAX_ENCODED: u64 = 16 * 1024 * 1024;
const MAX_DECODED: usize = 64 * 1024 * 1024;
const MAX_TAGS: usize = 1_000_000;
const MAX_DEPTH: usize = 64;
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct WorldSettings {
    pub seed: Option<i64>,
    pub difficulty: String,
    pub hardcore: bool,
    pub allow_cheats: bool,
    pub hardcore_editable: bool,
    pub allow_cheats_editable: bool,
    pub difficulty_editable: bool,
    pub gamerules: Vec<Gamerule>,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Gamerule {
    pub name: String,
    pub value: String,
}
impl Default for WorldSettings {
    fn default() -> Self {
        Self {
            seed: None,
            difficulty: "unknown".into(),
            hardcore: false,
            allow_cheats: false,
            hardcore_editable: false,
            allow_cheats_editable: false,
            difficulty_editable: false,
            gamerules: vec![],
        }
    }
}
#[derive(Clone)]
pub(crate) struct Snapshot {
    pub settings: WorldSettings,
    digest: [u8; 32],
    identity: FileIdentity,
}
pub(crate) fn snapshot(server_dir: &Path, world: &str) -> Result<Snapshot, String> {
    let path = level_path(server_dir, world)?;
    let (raw, meta) = read_level(&path)?;
    snapshot_bytes(&raw, &meta)
}
fn snapshot_bytes(raw: &[u8], meta: &fs::Metadata) -> Result<Snapshot, String> {
    Ok(Snapshot {
        settings: parse_settings(raw)?,
        digest: Sha256::digest(raw).into(),
        identity: identity(meta),
    })
}

#[cfg(unix)]
type FileIdentity = (u64, u64);
#[cfg(unix)]
fn identity(meta: &fs::Metadata) -> FileIdentity {
    use std::os::unix::fs::MetadataExt;
    (meta.dev(), meta.ino())
}
#[cfg(not(unix))]
type FileIdentity = Option<std::time::SystemTime>;
#[cfg(not(unix))]
fn identity(meta: &fs::Metadata) -> FileIdentity {
    meta.created().ok()
}
fn level_path(server_dir: &Path, world: &str) -> Result<std::path::PathBuf, String> {
    super::worlds::valid_world(server_dir, world)?;
    super::files::resolve(server_dir, &format!("{world}/level.dat"))
}
fn read_level(path: &Path) -> Result<(Vec<u8>, fs::Metadata), String> {
    if !fs::symlink_metadata(path).is_ok_and(|m| m.is_file() && !m.file_type().is_symlink()) {
        return Err("level.dat is not a regular file".into());
    }
    let file = fs::File::open(path).map_err(|e| format!("Cannot read level.dat: {e}"))?;
    let meta = file.metadata().map_err(|e| e.to_string())?;
    if !meta.is_file() || meta.len() > MAX_ENCODED {
        return Err("Invalid or oversized level.dat".into());
    }
    let mut raw = Vec::new();
    file.take(MAX_ENCODED + 1)
        .read_to_end(&mut raw)
        .map_err(|e| e.to_string())?;
    if raw.len() as u64 > MAX_ENCODED {
        return Err("level.dat exceeds encoded limit (16 MiB)".into());
    }
    let current = fs::symlink_metadata(path).map_err(|e| e.to_string())?;
    if !current.is_file() || identity(&current) != identity(&meta) {
        return Err("level.dat changed while reading".into());
    }
    Ok((raw, meta))
}

/// Patches are derived from the immutable loaded snapshot, not from widget IDs
/// or inferred tag types. Only the exact fields represented here can change.
#[derive(Default)]
pub(crate) struct Draft {
    pub difficulty: Option<String>,
    pub hardcore: Option<bool>,
    pub allow_cheats: Option<bool>,
    pub rules: BTreeMap<String, String>,
}
pub(crate) fn supported_rule(name: &str, value: &str) -> bool {
    rule_value(value, value).is_ok() && validate_rule(name, value).is_ok()
}
fn rule_value(old: &str, value: &str) -> Result<String, String> {
    if matches!(old, "true" | "false") && matches!(value, "true" | "false") {
        Ok(value.into())
    } else if old.parse::<i32>().is_ok() && value.len() <= 11 {
        value
            .parse::<i32>()
            .map(|v| v.to_string())
            .map_err(|_| "Game rule requires a 32-bit integer".into())
    } else {
        Err("Unsupported game rule value".into())
    }
}
pub(crate) struct ValidatedDraft {
    edits: BTreeMap<String, Vec<u8>>,
    expected: WorldSettings,
}
impl Draft {
    pub fn validate(self, baseline: &Snapshot) -> Result<ValidatedDraft, String> {
        let mut out = ValidatedDraft {
            edits: BTreeMap::new(),
            expected: baseline.settings.clone(),
        };
        if let Some(difficulty) = self.difficulty.filter(|d| d != &out.expected.difficulty) {
            if !out.expected.difficulty_editable {
                return Err("Unsupported NBT difficulty field".into());
            }
            let byte = difficulty_byte(&difficulty)?;
            out.edits.insert("Data/Difficulty".into(), vec![byte]);
            out.expected.difficulty = difficulty;
        }
        for (path, value, previous, editable) in [
            (
                "Data/hardcore",
                self.hardcore,
                &mut out.expected.hardcore,
                out.expected.hardcore_editable,
            ),
            (
                "Data/allowCommands",
                self.allow_cheats,
                &mut out.expected.allow_cheats,
                out.expected.allow_cheats_editable,
            ),
        ] {
            if let Some(value) = value.filter(|v| v != previous) {
                if !editable {
                    return Err("Unsupported NBT world flag".into());
                }
                out.edits.insert(path.into(), vec![u8::from(value)]);
                *previous = value;
            }
        }
        for (name, value) in self.rules {
            let rule = out
                .expected
                .gamerules
                .iter_mut()
                .find(|r| r.name == name)
                .ok_or("Unknown game rule")?;
            if value == rule.value {
                continue;
            }
            let value = rule_value(&rule.value, &value)?;
            if rule.value == value
                || rule
                    .value
                    .parse::<i32>()
                    .ok()
                    .is_some_and(|n| n.to_string() == value)
            {
                continue;
            }
            validate_rule(&name, &value)?;
            let mut bytes = (value.len() as u16).to_be_bytes().to_vec();
            bytes.extend(value.as_bytes());
            out.edits.insert(format!("Data/GameRules/{name}"), bytes);
            rule.value = value;
        }
        Ok(out)
    }
}
impl ValidatedDraft {
    pub fn is_empty(&self) -> bool {
        self.edits.is_empty()
    }
}

/// Call only while holding a stopped reservation. This deliberately cannot
/// provide a sandbox against external same-path replacements after recheck.
pub(crate) fn save_stopped(
    root: &Path,
    world: &str,
    baseline: &Snapshot,
    draft: &ValidatedDraft,
    mut before_persist: impl FnMut() -> Result<(), String>,
) -> Result<Snapshot, String> {
    if draft.is_empty() {
        return Ok(baseline.clone());
    }
    let path = level_path(root, world)?;
    let parent = path.parent().ok_or("Invalid world path")?;
    let parent_id = identity(&fs::metadata(parent).map_err(|e| e.to_string())?);
    let (raw, meta) = read_level(&path)?;
    let conflict = "level.dat changed; discard or reopen the settings before retrying";
    if Sha256::digest(&raw)[..] != baseline.digest || identity(&meta) != baseline.identity {
        return Err(conflict.into());
    }
    if meta.permissions().readonly() {
        return Err("level.dat is read-only".into());
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if meta.nlink() != 1 {
            return Err("level.dat has multiple hard links".into());
        }
    }
    let bytes = decode(&raw)?;
    let mut positions = parse(&bytes)?.positions;
    let mut changes = draft
        .edits
        .iter()
        .map(|(key, replacement)| {
            Ok((
                positions
                    .remove(key)
                    .ok_or("Unsupported NBT field layout")?,
                replacement,
            ))
        })
        .collect::<Result<Vec<_>, String>>()?;
    changes.sort_unstable_by_key(|(range, _)| range.start);
    let gzip = raw.starts_with(&[0x1f, 0x8b]);
    let mut staged = tempfile::NamedTempFile::new_in(parent).map_err(|e| e.to_string())?;
    let mut bounded = BoundedWriter {
        inner: staged.as_file_mut(),
        left: MAX_ENCODED as usize,
    };
    let emit = |writer: &mut dyn Write| -> Result<(), String> {
        let mut offset = 0;
        let mut budget = MAX_DECODED;
        for (range, replacement) in &changes {
            let chunk = bytes
                .get(offset..range.start)
                .ok_or("Overlapping NBT edits")?;
            budget = budget
                .checked_sub(chunk.len() + replacement.len())
                .ok_or("Edited NBT exceeds decoded limit")?;
            writer
                .write_all(chunk)
                .and_then(|()| writer.write_all(replacement))
                .map_err(|e| e.to_string())?;
            offset = range.end;
        }
        if bytes.len() - offset > budget {
            return Err("Edited NBT exceeds decoded limit".into());
        }
        writer
            .write_all(&bytes[offset..])
            .map_err(|e| e.to_string())
    };
    if gzip {
        let mut encoder = flate2::write::GzEncoder::new(&mut bounded, flate2::Compression::fast());
        emit(&mut encoder)?;
        encoder.finish().map_err(|e| e.to_string())?;
    } else {
        emit(&mut bounded)?;
    }
    drop(bytes);
    staged
        .as_file()
        .set_permissions(meta.permissions())
        .and_then(|()| staged.as_file().sync_all())
        .map_err(|e| e.to_string())?;
    let (staged_bytes, staged_meta) = read_level(staged.path())?;
    let result = snapshot_bytes(&staged_bytes, &staged_meta)?;
    if result.settings != draft.expected {
        return Err("Edited level.dat did not validate".into());
    }
    before_persist()?;
    if level_path(root, world)? != path
        || identity(&fs::metadata(parent).map_err(|e| e.to_string())?) != parent_id
    {
        return Err(conflict.into());
    }
    let (fresh, current) = read_level(&path)?;
    if fresh != raw
        || identity(&current) != identity(&meta)
        || current.permissions() != meta.permissions()
    {
        return Err(conflict.into());
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if current.nlink() != 1 {
            return Err(conflict.into());
        }
    }
    before_persist()?;
    staged.persist(&path).map_err(|e| e.error.to_string())?;
    Ok(result)
}
struct BoundedWriter<W> {
    inner: W,
    left: usize,
}
impl<W: Write> Write for BoundedWriter<W> {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        if bytes.len() > self.left {
            return Err(std::io::Error::other(
                "Edited level.dat exceeds encoded limit",
            ));
        }
        let n = self.inner.write(bytes)?;
        self.left -= n;
        Ok(n)
    }
    fn flush(&mut self) -> std::io::Result<()> {
        self.inner.flush()
    }
}
pub fn parse_settings(raw: &[u8]) -> Result<WorldSettings, String> {
    parse(&decode(raw)?).map(|p| p.out)
}
fn decode(raw: &[u8]) -> Result<std::borrow::Cow<'_, [u8]>, String> {
    if raw.len() as u64 > MAX_ENCODED {
        return Err("level.dat exceeds encoded limit (16 MiB)".into());
    }
    if raw.starts_with(&[0x1f, 0x8b]) {
        let mut decoded = Vec::new();
        let mut gzip = GzDecoder::new(raw);
        (&mut gzip)
            .take(MAX_DECODED as u64 + 1)
            .read_to_end(&mut decoded)
            .map_err(|e| format!("Invalid level.dat gzip: {e}"))?;
        if decoded.len() > MAX_DECODED {
            return Err("level.dat exceeds decoded limit (64 MiB)".into());
        }
        if !gzip.into_inner().is_empty() {
            return Err("Trailing level.dat gzip data".into());
        }
        Ok(decoded.into())
    } else {
        Ok(raw.into())
    }
}
fn parse(bytes: &[u8]) -> Result<Parser<'_>, String> {
    let mut p = Parser {
        bytes,
        pos: 0,
        remaining: MAX_TAGS,
        out: WorldSettings::default(),
        data_seen: false,
        modern_seed: false,
        positions: BTreeMap::new(),
    };
    if p.byte()? != 10 {
        return Err("level.dat is not an NBT compound".into());
    }
    p.string()?;
    p.tag(10, "", 0)?;
    if !p.data_seen || p.pos != bytes.len() {
        return Err("Invalid level.dat Data/trailing bytes".into());
    }
    p.out.hardcore_editable = p.positions.contains_key("Data/hardcore");
    p.out.allow_cheats_editable = p.positions.contains_key("Data/allowCommands");
    p.out.difficulty_editable = p.positions.contains_key("Data/Difficulty");
    Ok(p)
}
struct Parser<'a> {
    bytes: &'a [u8],
    pos: usize,
    remaining: usize,
    out: WorldSettings,
    data_seen: bool,
    modern_seed: bool,
    positions: BTreeMap<String, Range<usize>>,
}
impl<'a> Parser<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8], String> {
        let end = self.pos.checked_add(n).ok_or("NBT length overflow")?;
        let value = self.bytes.get(self.pos..end).ok_or("Truncated NBT")?;
        self.pos = end;
        Ok(value)
    }
    fn byte(&mut self) -> Result<u8, String> {
        Ok(self.take(1)?[0])
    }
    fn string(&mut self) -> Result<String, String> {
        let b = self.take(2)?;
        let n = usize::from(u16::from_be_bytes([b[0], b[1]]));
        java_utf8(self.take(n)?)
    }
    fn count(&mut self) -> Result<usize, String> {
        let b = self.take(4)?;
        let n = i32::from_be_bytes([b[0], b[1], b[2], b[3]]);
        usize::try_from(n).map_err(|_| "Negative NBT length".into())
    }
    fn integer(&mut self, n: usize) -> Result<i64, String> {
        let b = self.take(n)?;
        let mut out = if b[0] & 0x80 != 0 { -1i64 } else { 0 };
        for v in b {
            out = (out << 8) | i64::from(*v);
        }
        Ok(out)
    }
    fn tag(&mut self, tag: u8, path: &str, depth: usize) -> Result<(), String> {
        if depth > MAX_DEPTH || self.remaining == 0 {
            return Err("NBT depth/tag budget exceeded".into());
        }
        self.remaining -= 1;
        let start = self.pos;
        match tag {
            1..=4 => {
                let v = self.integer(1 << (tag - 1))?;
                match path {
                    "Data/WorldGenSettings/seed" => {
                        self.out.seed = Some(v);
                        self.modern_seed = true;
                    }
                    "Data/RandomSeed" if !self.modern_seed => self.out.seed = Some(v),
                    "Data/Difficulty" => {
                        self.out.difficulty = match v {
                            0 => "peaceful",
                            1 => "easy",
                            2 => "normal",
                            3 => "hard",
                            _ => return Err("Invalid NBT difficulty".into()),
                        }
                        .into();
                        if tag == 1 {
                            self.record(path, start)?;
                        }
                    }
                    "Data/hardcore" | "Data/allowCommands" => {
                        if path == "Data/hardcore" {
                            self.out.hardcore = v != 0;
                        } else {
                            self.out.allow_cheats = v != 0;
                        }
                        if tag == 1 && matches!(v, 0 | 1) {
                            self.record(path, start)?;
                        }
                    }
                    _ => {}
                }
            }
            5 => {
                self.take(4)?;
            }
            6 => {
                self.take(8)?;
            }
            7 | 11 | 12 => {
                let n = self.count()?;
                let size = match tag {
                    11 => 4,
                    12 => 8,
                    _ => 1,
                };
                self.take(n.checked_mul(size).ok_or("NBT array overflow")?)?;
            }
            8 => {
                let value = self.string()?;
                if let Some(name) = path.strip_prefix("Data/GameRules/") {
                    if !name.contains('/') {
                        self.out.gamerules.push(Gamerule {
                            name: name.into(),
                            value,
                        });
                        self.record(path, start)?;
                    }
                }
            }
            9 => {
                let kind = self.byte()?;
                let count = self.count()?;
                if count > self.remaining || (count != 0 && !(1..=12).contains(&kind)) {
                    return Err("Invalid NBT list length/type".into());
                }
                for _ in 0..count {
                    self.tag(kind, "", depth + 1)?;
                }
            }
            10 => {
                let mut seen = std::collections::BTreeSet::new();
                if path == "Data" {
                    self.data_seen = true;
                }
                loop {
                    let kind = self.byte()?;
                    if kind == 0 {
                        break;
                    }
                    let name = self.string()?;
                    let next = match path {
                        "" if depth == 0 && name == "Data" => name,
                        "Data"
                            if matches!(
                                name.as_str(),
                                "WorldGenSettings"
                                    | "GameRules"
                                    | "RandomSeed"
                                    | "Difficulty"
                                    | "hardcore"
                                    | "allowCommands"
                            ) =>
                        {
                            format!("Data/{name}")
                        }
                        "Data/WorldGenSettings" if name == "seed" => format!("{path}/{name}"),
                        "Data/GameRules" => format!("{path}/{name}"),
                        _ => String::new(),
                    };
                    if !next.is_empty() && !seen.insert(next.clone()) {
                        return Err("Ambiguous duplicate level.dat fields".into());
                    }
                    if seen.len() > 4096 {
                        return Err("Too many level.dat settings fields".into());
                    }
                    self.tag(kind, &next, depth + 1)?;
                }
            }
            _ => return Err("Unknown NBT tag".into()),
        }
        Ok(())
    }
    fn record(&mut self, path: &str, start: usize) -> Result<(), String> {
        if self
            .positions
            .insert(path.into(), start..self.pos)
            .is_some()
        {
            return Err("Ambiguous duplicate level.dat fields".into());
        }
        Ok(())
    }
}
/// Java DataInput.readUTF uses modified UTF-8 (CESU-8 surrogate pairs and
/// C0 80 for NUL). Accept standard UTF-8 as well, but never lossy replacement.
fn java_utf8(bytes: &[u8]) -> Result<String, String> {
    if let Ok(s) = std::str::from_utf8(bytes) {
        return Ok(s.into());
    }
    let mut units = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        let first = bytes[i];
        i += 1;
        let unit = if first < 0x80 {
            u16::from(first)
        } else if (0xc0..=0xdf).contains(&first) {
            let next = *bytes.get(i).ok_or("Truncated NBT UTF-8")?;
            i += 1;
            if next & 0xc0 != 0x80 {
                return Err("Invalid NBT UTF-8".into());
            }
            let v = (u16::from(first & 31) << 6) | u16::from(next & 63);
            if v < 128 && v != 0 {
                return Err("Invalid NBT UTF-8".into());
            }
            v
        } else if (0xe0..=0xef).contains(&first) {
            let second = *bytes.get(i).ok_or("Truncated NBT UTF-8")?;
            let third = *bytes.get(i + 1).ok_or("Truncated NBT UTF-8")?;
            i += 2;
            if second & 0xc0 != 0x80 || third & 0xc0 != 0x80 {
                return Err("Invalid NBT UTF-8".into());
            }
            let v = (u16::from(first & 15) << 12)
                | (u16::from(second & 63) << 6)
                | u16::from(third & 63);
            if v < 2048 {
                return Err("Invalid NBT UTF-8".into());
            }
            v
        } else {
            return Err("Invalid NBT UTF-8".into());
        };
        units.push(unit);
    }
    String::from_utf16(&units).map_err(|_| "Invalid NBT UTF-16 surrogate".into())
}
pub(crate) fn difficulty_byte(value: &str) -> Result<u8, String> {
    match value {
        "peaceful" => Ok(0),
        "easy" => Ok(1),
        "normal" => Ok(2),
        "hard" => Ok(3),
        _ => Err("Invalid difficulty".into()),
    }
}
pub fn difficulty_command(value: &str) -> Result<String, String> {
    difficulty_byte(value)?;
    Ok(format!("difficulty {value}"))
}
pub fn gamerule_command(name: &str, value: &str) -> Result<String, String> {
    validate_rule(name, value)?;
    Ok(format!("gamerule {name} {value}"))
}
fn validate_rule(name: &str, value: &str) -> Result<(), String> {
    if name.is_empty()
        || name.len() > 128
        || !name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
        || value.is_empty()
        || value.len() > 1024
        || value.contains(['\r', '\n', '\0'])
        || value.chars().any(|c| c.is_control())
    {
        return Err("Gamerule requires an ASCII name and a single-line value".into());
    }
    Ok(())
}
#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::io::Write;
    fn name(out: &mut Vec<u8>, tag: u8, name: &str) {
        out.push(tag);
        out.extend((name.len() as u16).to_be_bytes());
        out.extend(name.as_bytes());
    }
    pub(crate) fn minimal(seed: i64) -> Vec<u8> {
        let mut b = vec![10, 0, 0];
        name(&mut b, 10, "Data");
        name(&mut b, 4, "RandomSeed");
        b.extend(1i64.to_be_bytes());
        name(&mut b, 10, "WorldGenSettings");
        name(&mut b, 4, "seed");
        b.extend(seed.to_be_bytes());
        b.push(0);
        name(&mut b, 1, "Difficulty");
        b.push(3);
        name(&mut b, 1, "hardcore");
        b.push(1);
        name(&mut b, 1, "allowCommands");
        b.push(1);
        name(&mut b, 10, "GameRules");
        name(&mut b, 8, "doDaylightCycle");
        b.extend(4u16.to_be_bytes());
        b.extend(b"true");
        name(&mut b, 8, "customRule");
        let v = "Привет мир";
        b.extend((v.len() as u16).to_be_bytes());
        b.extend(v.as_bytes());
        name(&mut b, 8, "randomTickSpeed");
        b.extend([0, 1, b'3']);
        b.extend([0, 0, 0]);
        b
    }
    fn gzip(raw: &[u8]) -> Vec<u8> {
        let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
        gz.write_all(raw).unwrap();
        gz.finish().unwrap()
    }

    #[test]
    fn stopped_nbt_batch_is_atomic_and_preserves_unknown_bytes_order_and_form() {
        let mut raw = minimal(i64::MIN);
        raw.pop();
        name(&mut raw, 8, "otherRootTag");
        raw.extend([0, 8, 0xc0, 0x80, 0xed, 0xa0, 0xbd, 0xed, 0xb8, 0x80, 0]);
        for encoded in [raw.clone(), gzip(&raw)] {
            let t = tempfile::tempdir().unwrap();
            let dir = t.path().join("world");
            fs::create_dir(&dir).unwrap();
            let path = dir.join("level.dat");
            fs::write(&path, &encoded).unwrap();
            fs::write(dir.join("level.dat_old"), b"do not touch").unwrap();
            fs::write(t.path().join("server.properties"), b"level-name=world").unwrap();
            let loaded = snapshot(t.path(), "world").unwrap();
            let draft = Draft {
                difficulty: Some("easy".into()),
                hardcore: Some(false),
                allow_cheats: Some(false),
                rules: BTreeMap::from([
                    ("doDaylightCycle".into(), "false".into()),
                    ("randomTickSpeed".into(), "-2147483648".into()),
                ]),
            }
            .validate(&loaded)
            .unwrap();
            assert_eq!(draft.edits.len(), 5);
            let rejected =
                save_stopped(t.path(), "world", &loaded, &draft, || Err("revoked".into()));
            assert_eq!(rejected.err().as_deref(), Some("revoked"));
            assert_eq!(fs::read(&path).unwrap(), encoded);
            let saved = save_stopped(t.path(), "world", &loaded, &draft, || Ok(())).unwrap();
            assert_eq!(saved.settings.seed, Some(i64::MIN));
            assert!(!saved.settings.hardcore && !saved.settings.allow_cheats);
            assert_eq!(saved.settings.difficulty, "easy");
            let saved_bytes = fs::read(&path).unwrap();
            assert_eq!(saved_bytes.starts_with(&[0x1f, 0x8b]), encoded != raw);
            let before = parse(&raw).unwrap().positions;
            let after_raw = decode(&saved_bytes).unwrap();
            let after = parse(&after_raw).unwrap().positions;
            let erase_edits = |bytes: &[u8], positions: &BTreeMap<String, Range<usize>>| {
                let mut positions: Vec<_> =
                    draft.edits.keys().map(|k| positions[k].clone()).collect();
                positions.sort_by_key(|r| r.start);
                let mut bytes = bytes.to_vec();
                for range in positions.into_iter().rev() {
                    bytes.drain(range);
                }
                bytes
            };
            assert_eq!(erase_edits(&raw, &before), erase_edits(&after_raw, &after));
            assert_eq!(
                fs::read(dir.join("level.dat_old")).unwrap(),
                b"do not touch"
            );
            assert_eq!(
                fs::read(t.path().join("server.properties")).unwrap(),
                b"level-name=world"
            );
            assert_eq!(fs::read_dir(&dir).unwrap().count(), 2);
        }
    }

    #[test]
    fn stopped_nbt_rejects_ambiguous_types_conflicts_and_unsafe_shapes() {
        let raw = minimal(17);
        let mut duplicate = raw.clone();
        duplicate.truncate(duplicate.len() - 2);
        name(&mut duplicate, 1, "allowCommands");
        duplicate.extend([0, 0, 0]);
        assert!(parse_settings(&duplicate)
            .unwrap_err()
            .contains("duplicate"));
        let mut trailer = gzip(&raw);
        trailer.extend(gzip(&raw));
        assert!(parse_settings(&trailer).unwrap_err().contains("Trailing"));
        let mut wrong_type = vec![10, 0, 0];
        name(&mut wrong_type, 10, "Data");
        name(&mut wrong_type, 3, "Difficulty");
        wrong_type.extend([0, 0, 0, 2, 0, 0]);
        assert!(!parse_settings(&wrong_type).unwrap().difficulty_editable);
        assert!(parse_settings(&vec![0; MAX_ENCODED as usize + 1]).is_err());
        let t = tempfile::tempdir().unwrap();
        let dir = t.path().join("world");
        fs::create_dir(&dir).unwrap();
        let path = dir.join("level.dat");
        fs::write(&path, &raw).unwrap();
        let loaded = snapshot(t.path(), "world").unwrap();
        for (name, value) in [
            ("customRule", "7"),
            ("randomTickSpeed", "2147483648"),
            ("doDaylightCycle", "yes"),
            ("doDaylightCycle", "true\nstop"),
        ] {
            assert!(Draft {
                rules: BTreeMap::from([(name.into(), value.into())]),
                ..Default::default()
            }
            .validate(&loaded)
            .is_err());
        }
        let draft = Draft {
            difficulty: Some("normal".into()),
            ..Default::default()
        }
        .validate(&loaded)
        .unwrap();
        let external = minimal(21);
        assert!(save_stopped(t.path(), "world", &loaded, &draft, || {
            fs::write(&path, &external).unwrap();
            Ok(())
        })
        .err()
        .unwrap()
        .contains("changed"));
        assert_eq!(fs::read(&path).unwrap(), external);
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 1);
        #[cfg(unix)]
        {
            fs::rename(&path, dir.join("elsewhere")).unwrap();
            std::os::unix::fs::symlink(dir.join("elsewhere"), &path).unwrap();
            assert!(snapshot(t.path(), "world").is_err());
        }
    }
    #[test]
    fn raw_gzip_modern_legacy_exact_seed_unicode() {
        assert_eq!(
            java_utf8(&[0xed, 0xa0, 0xbd, 0xed, 0xb8, 0x80]).unwrap(),
            "😀"
        );
        assert_eq!(java_utf8(&[0xc0, 0x80]).unwrap(), "\0");
        assert!(java_utf8(&[0xed, 0xa0, 0xbd]).is_err());
        let raw = minimal(i64::MIN + 1);
        for bytes in [raw.clone(), {
            let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
            gz.write_all(&raw).unwrap();
            gz.finish().unwrap()
        }] {
            let settings = parse_settings(&bytes).unwrap();
            assert_eq!(settings.seed, Some(i64::MIN + 1));
            assert_eq!(settings.difficulty, "hard");
            assert!(settings.hardcore && settings.allow_cheats);
            assert!(settings.gamerules.iter().any(|r| r.value == "Привет мир"));
        }
        let mut legacy = vec![10, 0, 0];
        name(&mut legacy, 10, "Data");
        name(&mut legacy, 4, "RandomSeed");
        legacy.extend(i64::MAX.to_be_bytes());
        legacy.extend([0, 0]);
        assert_eq!(parse_settings(&legacy).unwrap().seed, Some(i64::MAX));
        let mut long = vec![10, 0, 0];
        name(&mut long, 10, "Data");
        name(&mut long, 8, &"x".repeat(40000));
        long.extend([0, 0, 0, 0]);
        assert!(parse_settings(&long).is_ok());
    }
    #[test]
    fn malformed_nbt_and_command_injection_rejected() {
        for raw in [
            vec![],
            vec![
                10, 0, 0, 10, 0, 4, b'D', b'a', b't', b'a', 9, 0, 1, b'x', 1, 255, 255, 255, 255,
            ],
            vec![10, 0, 0, 11, 0, 1, b'x', 127, 255, 255, 255],
            vec![10, 255, 255],
            vec![1, 0, 0],
            vec![0x1f, 0x8b, 0, 0],
        ] {
            assert!(parse_settings(&raw).is_err());
        }
        assert_eq!(difficulty_command("easy").unwrap(), "difficulty easy");
        assert!(difficulty_command("easy\nstop").is_err());
        for (key, value) in [
            ("doRule\nstop", "true"),
            ("do Rule", "true"),
            ("valid", "true\rstop"),
            ("a/b", "true"),
            ("valid", ""),
        ] {
            assert!(gamerule_command(key, value).is_err());
        }
        assert_eq!(
            gamerule_command("doDaylightCycle", "false").unwrap(),
            "gamerule doDaylightCycle false"
        );
    }
    #[cfg(target_os = "linux")]
    #[test]
    fn hostile_world_memory_limited_children() {
        for case in [
            "nbt-depth",
            "nbt-list",
            "nbt-array",
            "nbt-gzip",
            "zip64",
            "zip-actual",
        ] {
            let out=std::process::Command::new("timeout").args(["25s","bash","-c","ulimit -c 0; ulimit -v 524288; ulimit -t 15; exec \"$1\" --exact \"$2\" --nocapture","world-limit"]).arg(std::env::current_exe().unwrap()).arg("services::server::world_config::tests::hostile_world_worker").env("MC_WORLD_HOSTILE_CHILD_5B",case).output().unwrap();
            assert!(
                out.status.success(),
                "{case}: {} {}",
                String::from_utf8_lossy(&out.stdout),
                String::from_utf8_lossy(&out.stderr)
            );
            assert!(String::from_utf8_lossy(&out.stdout).contains("bounded production error:"));
        }
    }
    #[cfg(target_os = "linux")]
    #[test]
    fn hostile_world_worker() {
        use std::io::{Seek, SeekFrom};
        let Ok(case) = std::env::var("MC_WORLD_HOSTILE_CHILD_5B") else {
            return;
        };
        let error = match case.as_str() {
            "nbt-depth" => {
                let mut b = vec![10, 0, 0];
                for _ in 0..20000 {
                    b.extend([10, 0, 0]);
                }
                b.resize(b.len() + 20001, 0);
                parse_settings(&b).unwrap_err()
            }
            "nbt-list" | "nbt-array" => {
                let mut b = vec![10, 0, 0];
                name(&mut b, if case == "nbt-list" { 9 } else { 12 }, "huge");
                if case == "nbt-list" {
                    b.push(10);
                }
                b.extend(i32::MAX.to_be_bytes());
                parse_settings(&b).unwrap_err()
            }
            "nbt-gzip" => {
                let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
                for _ in 0..1025 {
                    gz.write_all(&[0; 64 * 1024]).unwrap();
                }
                parse_settings(&gz.finish().unwrap()).unwrap_err()
            }
            "zip64" => {
                let t = tempfile::tempdir().unwrap();
                std::fs::create_dir_all(t.path().join("world/region")).unwrap();
                std::fs::create_dir(t.path().join("backups")).unwrap();
                let mut f = std::fs::File::create(t.path().join("backups/evil.zip")).unwrap();
                let extension = 1024 * 1024 * 1024u64;
                let mut record = vec![];
                record.extend(b"PK\x06\x06");
                record.extend((44 + extension).to_le_bytes());
                record.extend([0; 44]);
                f.write_all(&record).unwrap();
                f.seek(SeekFrom::Start(56 + extension)).unwrap();
                f.write_all(b"PK\x06\x07").unwrap();
                f.write_all(&0u32.to_le_bytes()).unwrap();
                f.write_all(&0u64.to_le_bytes()).unwrap();
                f.write_all(&1u32.to_le_bytes()).unwrap();
                f.write_all(b"PK\x05\x06\0\0\0\0").unwrap();
                f.write_all(&[255; 4]).unwrap();
                f.write_all(&[255; 8]).unwrap();
                f.write_all(&[0; 2]).unwrap();
                let e =
                    super::super::worlds::restore_to(t.path(), "evil.zip", "world").unwrap_err();
                assert!(e.contains("extensible"), "{e}");
                e
            }
            "zip-actual" => {
                let t = tempfile::tempdir().unwrap();
                std::fs::create_dir_all(t.path().join("world/region")).unwrap();
                std::fs::write(t.path().join("world/region/old"), b"old").unwrap();
                std::fs::create_dir(t.path().join("backups")).unwrap();
                let path = t.path().join("backups/bomb.zip");
                {
                    let mut z = zip::ZipWriter::new(std::fs::File::create(&path).unwrap());
                    z.start_file(
                        "level.dat",
                        zip::write::SimpleFileOptions::default()
                            .compression_method(zip::CompressionMethod::Deflated),
                    )
                    .unwrap();
                    for _ in 0..1024 {
                        z.write_all(&[b'a'; 1024]).unwrap();
                    }
                    z.finish().unwrap();
                }
                let mut bytes = std::fs::read(&path).unwrap();
                let at = bytes.windows(4).position(|b| b == b"PK\x01\x02").unwrap();
                bytes[at + 24..at + 28].copy_from_slice(&2u32.to_le_bytes());
                std::fs::write(&path, bytes).unwrap();
                let e = super::super::worlds::restore_test_limit(
                    t.path(),
                    "bomb.zip",
                    "world",
                    4,
                    false,
                )
                .unwrap_err();
                assert_eq!(
                    std::fs::read(t.path().join("world/region/old")).unwrap(),
                    b"old"
                );
                e
            }
            _ => panic!("Unknown case"),
        };
        println!("bounded production error: {error}");
    }
}

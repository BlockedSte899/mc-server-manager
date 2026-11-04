//! Bounded Java NBT reader. Unused tags are skipped without building an NBT tree.
use flate2::read::GzDecoder;
use serde::Serialize;
use std::{io::Read, path::Path};
const MAX_ENCODED: u64 = 16 * 1024 * 1024;
const MAX_DECODED: usize = 64 * 1024 * 1024;
const MAX_TAGS: usize = 1_000_000;
const MAX_DEPTH: usize = 64;
#[derive(Debug, Clone, Serialize)]
pub struct WorldSettings {
    pub seed: Option<i64>,
    pub difficulty: String,
    pub hardcore: bool,
    pub allow_cheats: bool,
    pub gamerules: Vec<Gamerule>,
}
#[derive(Debug, Clone, Serialize)]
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
            gamerules: vec![],
        }
    }
}
pub fn read_settings(server_dir: &Path, world: &str) -> Result<WorldSettings, String> {
    super::worlds::valid_world(server_dir, world)?;
    let path = super::files::resolve(server_dir, &format!("{world}/level.dat"))?;
    let mut raw = Vec::new();
    std::fs::File::open(path)
        .map_err(|e| format!("Cannot read level.dat: {e}"))?
        .take(MAX_ENCODED + 1)
        .read_to_end(&mut raw)
        .map_err(|e| e.to_string())?;
    if raw.len() as u64 > MAX_ENCODED {
        return Err("level.dat exceeds encoded limit (16 MiB)".into());
    }
    parse_settings(&raw)
}
pub fn parse_settings(raw: &[u8]) -> Result<WorldSettings, String> {
    if raw.len() as u64 > MAX_ENCODED {
        return Err("level.dat exceeds encoded limit (16 MiB)".into());
    }
    let mut decoded = Vec::new();
    let bytes = if raw.starts_with(&[0x1f, 0x8b]) {
        GzDecoder::new(raw)
            .take(MAX_DECODED as u64 + 1)
            .read_to_end(&mut decoded)
            .map_err(|e| format!("Invalid level.dat gzip: {e}"))?;
        if decoded.len() > MAX_DECODED {
            return Err("level.dat exceeds decoded limit (64 MiB)".into());
        }
        &decoded
    } else {
        raw
    };
    let mut p = Parser {
        bytes,
        pos: 0,
        remaining: MAX_TAGS,
        out: WorldSettings::default(),
        data_seen: false,
        modern_seed: false,
    };
    if p.byte()? != 10 {
        return Err("level.dat is not an NBT compound".into());
    }
    p.string()?;
    p.tag(10, "", 0)?;
    if !p.data_seen || p.pos != bytes.len() {
        return Err("Invalid level.dat Data/trailing bytes".into());
    }
    Ok(p.out)
}
struct Parser<'a> {
    bytes: &'a [u8],
    pos: usize,
    remaining: usize,
    out: WorldSettings,
    data_seen: bool,
    modern_seed: bool,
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
                        .into()
                    }
                    "Data/hardcore" => self.out.hardcore = v != 0,
                    "Data/allowCommands" => self.out.allow_cheats = v != 0,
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
                    self.tag(kind, &next, depth + 1)?;
                }
            }
            _ => return Err("Unknown NBT tag".into()),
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
pub fn difficulty_command(value: &str) -> Result<String, String> {
    if !matches!(value, "peaceful" | "easy" | "normal" | "hard") {
        return Err("Invalid difficulty".into());
    }
    Ok(format!("difficulty {value}"))
}
pub fn gamerule_command(name: &str, value: &str) -> Result<String, String> {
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
    Ok(format!("gamerule {name} {value}"))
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
        b.extend([0, 0, 0]);
        b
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

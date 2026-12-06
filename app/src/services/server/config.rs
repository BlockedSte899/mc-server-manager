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
        Self::from_metadata(
            root.clone(),
            id,
            read(&root, manager::META_FILE, METADATA_LIMIT)?,
        )
    }
    pub(crate) fn from_metadata(
        root: PathBuf,
        id: &str,
        original: Option<Vec<u8>>,
    ) -> Result<Self, String> {
        let m: manager::ServerMeta = original
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .ok_or_else(|| format!("Server '{id}' not found"))?;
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
pub(crate) const METADATA_LIMIT: u64 = 2 * 1024 * 1024;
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
        Self::from_original(read(root, "server.properties", props::MAX_BYTES as u64)?)
    }
    pub(crate) fn from_original(original: Option<Vec<u8>>) -> Result<Self, String> {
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
pub fn icon_with_policy(bytes: &[u8], strict: bool) -> Result<files::DecodedImage, String> {
    if bytes.len() as u64 > files::MAX_IMAGE_BYTES {
        return Err("File exceeds preview size limit".into());
    }
    if !bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        return Err("Choose a PNG icon".into());
    }
    if strict && !png_has_exact_icon_dimensions(bytes) {
        return Err(
            "Server icon must be exactly 64×64 PNG (dimensions checked before allocation)".into(),
        );
    }
    check_png_chunks(&bytes[8..])?;
    let image = files::decode_image(bytes, "server-icon.png")?;
    // The Files decoder has already checked frame/allocation bounds. Run the
    // row decoder with Adler-32 checking enabled. It may stop after the output
    // rows, so this is not exhaustive verification of the IDAT zlib remainder
    // or Adler-32 trailer. Metadata envelopes and chunk CRCs were checked above.
    let mut options = png::DecodeOptions::default();
    options.set_ignore_adler32(false);
    options.set_ignore_text_chunk(true);
    options.set_ignore_iccp_chunk(true);
    let mut reader = png::Decoder::new_with_options(std::io::Cursor::new(bytes), options)
        .read_info()
        .map_err(|e| e.to_string())?;
    while reader.next_row().map_err(|e| e.to_string())?.is_some() {}
    Ok(image)
}

fn png_has_exact_icon_dimensions(bytes: &[u8]) -> bool {
    bytes.get(8..16) == Some(b"\0\0\0\rIHDR")
        && bytes.get(16..20) == Some(&64u32.to_be_bytes())
        && bytes.get(20..24) == Some(&64u32.to_be_bytes())
}

pub(crate) fn icon_for_display(
    bytes: &[u8],
    strict: bool,
) -> Result<Option<files::DecodedImage>, String> {
    if strict
        && bytes.starts_with(b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR")
        && bytes.len() >= 33
        && !png_has_exact_icon_dimensions(bytes)
    {
        return Ok(None);
    }
    icon_with_policy(bytes, strict).map(icon_preview).map(Some)
}

// Bounded static PNG profile for server icons, not the general Files decoder.
// Standard chunks below have explicit ordering and payload rules. Unknown
// ancillary extensions remain opaque; their framing, name and CRC still count.
fn check_png_chunks(mut chunks: &[u8]) -> Result<(), String> {
    use std::collections::HashSet;
    const END: &str = "Incomplete PNG or trailing data after IEND";
    const HEADER: &str = "Invalid PNG IHDR";
    const ORDER: &str = "Invalid PNG chunk order or duplicate chunk";
    const DATA: &str = "Invalid PNG chunk data";
    let mut format = None;
    let mut palette = 0;
    let mut idat = false;
    let mut idat_ended = false;
    let mut seen = HashSet::new();
    let mut suggested = HashSet::new();
    let mut inflated_budget = 4 * 1024 * 1024;
    while let Some((header, rest)) = chunks.split_first_chunk::<8>() {
        let len = u32::from_be_bytes([header[0], header[1], header[2], header[3]]) as usize;
        let kind = &header[4..];
        let (data, rest) = rest.split_at_checked(len).ok_or(END)?;
        let (crc, tail) = rest.split_first_chunk::<4>().ok_or(END)?;
        if !kind.iter().all(u8::is_ascii_alphabetic) || !kind[2].is_ascii_uppercase() {
            return Err("Invalid PNG chunk name".into());
        }
        let mut computed = flate2::Crc::new();
        computed.update(kind);
        computed.update(data);
        if computed.sum() != u32::from_be_bytes(*crc) {
            return Err("PNG chunk checksum does not match".into());
        }
        chunks = tail;
        let Some((depth, color)) = format else {
            let [w @ .., depth, color, compression, filter, interlace] = data else {
                return Err(HEADER.into());
            };
            if kind != b"IHDR"
                || w.len() != 8
                || w.as_chunks::<4>().0.iter().any(|&d| {
                    let d = u32::from_be_bytes(d);
                    !(1..=i32::MAX as u32).contains(&d)
                })
                || !matches!(
                    (*color, *depth),
                    (0, 1 | 2 | 4 | 8 | 16) | (3, 1 | 2 | 4 | 8) | (2 | 4 | 6, 8 | 16)
                )
                || (*compression, *filter) != (0, 0)
                || *interlace > 1
            {
                return Err(HEADER.into());
            }
            format = Some((*depth, *color));
            continue;
        };
        if idat && kind != b"IDAT" {
            idat_ended = true;
        }
        match kind {
            b"IHDR" => return Err(ORDER.into()),
            b"PLTE" => {
                if idat || palette != 0 || [b"bKGD", b"tRNS"].iter().any(|k| seen.contains(&k[..]))
                {
                    return Err(ORDER.into());
                }
                if matches!(color, 0 | 4)
                    || !(3..=768).contains(&len)
                    || !len.is_multiple_of(3)
                    || (color == 3 && len / 3 > 1 << depth)
                {
                    return Err(DATA.into());
                }
                palette = len / 3;
                continue;
            }
            b"IDAT" => {
                if idat_ended || (color == 3 && palette == 0) {
                    return Err(ORDER.into());
                }
                idat = true;
                continue;
            }
            b"IEND" if idat && data.is_empty() && tail.is_empty() => return Ok(()),
            b"IEND" => return Err(END.into()),
            b"acTL" | b"fcTL" | b"fdAT" => {
                return Err("Animated PNG server icons are not supported".into())
            }
            _ if kind[0].is_ascii_uppercase() => {
                return Err("Unsupported critical PNG chunk".into())
            }
            _ => (),
        }

        // sPLT/text can repeat. tIME/text may also appear after image data.
        let before_palette = matches!(
            kind,
            b"cHRM" | b"gAMA" | b"iCCP" | b"sBIT" | b"sRGB" | b"cICP" | b"mDCV" | b"cLLI"
        );
        let before_data = before_palette
            || matches!(
                kind,
                b"bKGD" | b"tRNS" | b"hIST" | b"pHYs" | b"sPLT" | b"eXIf"
            );
        if (before_data && idat)
            || (before_palette && palette != 0)
            || ((before_data && kind != b"sPLT" || kind == b"tIME") && !seen.insert(kind))
        {
            return Err(ORDER.into());
        }
        let samples = |n: usize| {
            len == n * 2
                && data
                    .as_chunks::<2>()
                    .0
                    .iter()
                    .all(|&s| u32::from(u16::from_be_bytes(s)) < (1u32 << depth))
        };
        let valid = match kind {
            b"pHYs" => len == 9 && data[8] <= 1,
            b"gAMA" => len == 4 && data != [0; 4],
            b"cHRM" => {
                len == 32
                    && data
                        .as_chunks::<4>()
                        .0
                        .iter()
                        .all(|&s| u32::from_be_bytes(s) <= 100_000)
            }
            b"sRGB" => len == 1 && data[0] <= 3 && !seen.contains(b"iCCP".as_slice()),
            b"cICP" => len == 4 && data[2] == 0 && data[3] <= 1,
            b"mDCV" => len == 24,
            b"cLLI" => len == 8,
            b"sBIT" => {
                let (channels, bound) = match color {
                    0 => (1, depth),
                    2 => (3, depth),
                    3 => (3, 8),
                    4 => (2, depth),
                    _ => (4, depth),
                };
                len == channels && data.iter().all(|b| (1..=bound).contains(b))
            }
            b"bKGD" => match color {
                3 => len == 1 && usize::from(data[0]) < palette,
                0 | 4 => samples(1),
                _ => samples(3),
            },
            b"tRNS" => match color {
                0 => samples(1),
                2 => samples(3),
                3 => (1..=palette).contains(&len),
                _ => false,
            },
            b"hIST" => palette != 0 && len == 2 * palette,
            b"tIME" => valid_png_time(data),
            // Embedded TIFF and ICC bodies are not interpreted as documents.
            b"eXIf" => len >= 8 && matches!(&data[..4], b"II\x2a\0" | b"MM\0\x2a"),
            b"sPLT" => png_keyword(data).is_some_and(|(name, fields)| {
                let stride = match fields.first() {
                    Some(8) => 6,
                    Some(16) => 10,
                    _ => return false,
                };
                if fields.len() <= 1
                    || !(fields.len() - 1).is_multiple_of(stride)
                    || suggested.len() >= 256
                    || !suggested.insert(name)
                {
                    return false;
                }
                fields[1..]
                    .chunks_exact(stride)
                    .map(|e| &e[stride - 2..])
                    .is_sorted_by(|a, b| a >= b)
            }),
            b"tEXt" | b"zTXt" | b"iTXt" | b"iCCP" => {
                png_metadata(kind, data, color, &mut inflated_budget)
                    && (kind != b"iCCP" || !seen.contains(b"sRGB".as_slice()))
            }
            _ => true,
        };
        if !valid {
            return Err(DATA.into());
        }
    }
    Err(END.into())
}

fn valid_png_time(data: &[u8]) -> bool {
    let &[a, b, month, day, hour, minute, second] = data else {
        return false;
    };
    let year = u16::from_be_bytes([a, b]);
    let days = match month {
        2 if year.is_multiple_of(4) && (!year.is_multiple_of(100) || year.is_multiple_of(400)) => {
            29
        }
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        _ => return false,
    };
    (1..=days).contains(&day) && hour <= 23 && minute <= 59 && second <= 60
}

fn png_keyword(data: &[u8]) -> Option<(&[u8], &[u8])> {
    let (key, value) = png_field(data)?;
    ((1..=79).contains(&key.len())
        && key.iter().all(|b| matches!(b, 32..=126 | 161..=255))
        && !key.starts_with(b" ")
        && !key.ends_with(b" ")
        && !key.windows(2).any(|w| w == b"  "))
    .then_some((key, value))
}

fn png_field(data: &[u8]) -> Option<(&[u8], &[u8])> {
    let i = data.iter().position(|&b| b == 0)?;
    Some((&data[..i], &data[i + 1..]))
}

fn png_metadata(kind: &[u8], data: &[u8], color: u8, budget: &mut usize) -> bool {
    let Some((_, value)) = png_keyword(data) else {
        return false;
    };
    let valid_text = |bytes: &[u8]| !bytes.contains(&0);
    match kind {
        b"tEXt" => valid_text(value),
        b"zTXt" | b"iCCP" => {
            let Some((&0, zlib)) = value.split_first() else {
                return false;
            };
            let Some(bytes) = png_inflate(zlib, budget) else {
                return false;
            };
            if kind == b"zTXt" {
                valid_text(&bytes)
            } else {
                let space: &[u8] = if matches!(color, 0 | 4) {
                    b"GRAY"
                } else {
                    b"RGB "
                };
                bytes.len() >= 132
                    && bytes[..4] == (bytes.len() as u32).to_be_bytes()
                    && &bytes[16..20] == space
                    && &bytes[36..40] == b"acsp"
            }
        }
        b"iTXt" => {
            let [compressed @ 0..=1, method, fields @ ..] = value else {
                return false;
            };
            // Readers ignore the method byte when the text is uncompressed.
            if *compressed == 1 && *method != 0 {
                return false;
            }
            let Some((lang, fields)) = png_field(fields) else {
                return false;
            };
            let Some((translated, text)) = png_field(fields) else {
                return false;
            };
            if (!lang.is_empty()
                && (!lang[0].is_ascii_alphabetic()
                    || !lang
                        .split(|&b| b == b'-')
                        .all(|s| !s.is_empty() && s.iter().all(u8::is_ascii_alphanumeric))))
                || std::str::from_utf8(translated).is_err()
            {
                return false;
            }
            let utf8 = |bytes: &[u8]| valid_text(bytes) && std::str::from_utf8(bytes).is_ok();
            if *compressed == 0 {
                utf8(text)
            } else {
                png_inflate(text, budget).is_some_and(|b| utf8(&b))
            }
        }
        _ => false,
    }
}

fn png_inflate(mut input: &[u8], budget: &mut usize) -> Option<Vec<u8>> {
    use flate2::{Decompress, FlushDecompress, Status};
    let mut zlib = Decompress::new(true);
    let mut bytes = Vec::new();
    let mut scratch = [0; 8192];
    loop {
        let (i, o) = (zlib.total_in(), zlib.total_out());
        let status = zlib
            .decompress(input, &mut scratch, FlushDecompress::None)
            .ok()?;
        let used = (zlib.total_in() - i) as usize;
        let produced = (zlib.total_out() - o) as usize;
        *budget = budget.checked_sub(produced)?;
        bytes.extend_from_slice(&scratch[..produced]);
        input = &input[used..];
        if status == Status::StreamEnd {
            return input.is_empty().then_some(bytes);
        }
        if used == 0 && produced == 0 {
            return None;
        }
    }
}

pub(crate) fn icon_preview(mut image: files::DecodedImage) -> files::DecodedImage {
    const EDGE: u32 = 96;
    let (w, h) = (image.width, image.height);
    let edge = w.max(h);
    if edge <= EDGE {
        return image;
    }
    let (width, height) = ((w * EDGE).div_ceil(edge), (h * EDGE).div_ceil(edge));
    let mut rgba = Vec::with_capacity((width * height * 4) as usize);
    // Average source boxes in alpha-weighted color, emitting straight RGBA.
    // Transparent pixels won't bleed their hidden color into opaque edges.
    for y in 0..height {
        for x in 0..width {
            let (left, right) = (x * w / width, (x + 1) * w / width);
            let (top, bottom) = (y * h / height, (y + 1) * h / height);
            let mut alpha = 0u64;
            let mut rgb = [0u64; 3];
            for row in top..bottom {
                let start = ((row * w + left) * 4) as usize;
                let end = ((row * w + right) * 4) as usize;
                for [r, g, b, a] in image.rgba[start..end].as_chunks::<4>().0 {
                    let a = u64::from(*a);
                    alpha += a;
                    for (sum, channel) in rgb.iter_mut().zip([r, g, b]) {
                        *sum += u64::from(*channel) * a;
                    }
                }
            }
            let count = u64::from((right - left) * (bottom - top));
            rgba.extend(rgb.map(|sum| ((sum + alpha / 2) / alpha.max(1)) as u8));
            rgba.push(((alpha + count / 2) / count) as u8);
        }
    }
    image.rgba = rgba;
    image.width = width;
    image.height = height;
    image
}
pub(crate) fn icon_dimensions_allowed(strict: bool, width: u32, height: u32) -> bool {
    !strict || (width == 64 && height == 64)
}

pub fn icon(bytes: &[u8]) -> Result<files::DecodedImage, String> {
    icon_with_policy(bytes, true)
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

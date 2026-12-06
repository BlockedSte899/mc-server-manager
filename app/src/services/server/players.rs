use serde::{Deserialize, Serialize};
use std::path::Path;

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct Entry {
    pub name: String,
    pub uuid: String,
}

#[derive(Debug, Clone, Serialize, Default)]
pub struct PlayersView {
    pub online: Vec<String>,
    pub max_online: i32,
    pub whitelist_enabled: bool,
    pub whitelist: Vec<Entry>,
    pub banned: Vec<Entry>,
    pub banned_ips: Vec<String>,
    pub ops: Vec<Entry>,
    pub usercache: Vec<Entry>,
}

fn read_json_entries(dir: &Path, file: &str) -> Vec<Entry> {
    checked_entries(dir, file).unwrap_or_default()
}
fn checked_entries(dir: &Path, file: &str) -> Result<Vec<Entry>, String> {
    let Some(bytes) = super::config::read(dir, file, 2 * 1024 * 1024)? else {
        return Ok(vec![]);
    };
    let entries: Vec<Entry> = serde_json::from_slice(&bytes)
        .map_err(|_| format!("Invalid {file}: expected a player array"))?;
    if entries.len() > 10_000 {
        return Err(format!("Too many entries in {file}"));
    }
    if entries
        .iter()
        .any(|e| e.name.len() > 64 || e.name.chars().any(char::is_control) || e.uuid.len() > 128)
    {
        return Err(format!("Invalid or oversized player entry in {file}"));
    }
    Ok(entries
        .into_iter()
        .map(|mut e| {
            e.uuid = if e.uuid.contains('-') {
                e.uuid.clone()
            } else {
                add_uuid_dashes(&e.uuid)
            };
            e
        })
        .collect())
}

fn add_uuid_dashes(uuid: &str) -> String {
    if uuid.len() != 32 || !uuid.bytes().all(|c| c.is_ascii_hexdigit()) {
        return uuid.to_string();
    }
    format!(
        "{}-{}-{}-{}-{}",
        &uuid[0..8],
        &uuid[8..12],
        &uuid[12..16],
        &uuid[16..20],
        &uuid[20..32]
    )
}

/// Strips minecraft section-sign colour codes.
pub fn strip_color(s: &str) -> String {
    let chars: Vec<char> = s.chars().collect();
    let mut out = String::with_capacity(s.len());
    let mut i = 0;
    while i < chars.len() {
        if chars[i] == '\u{00a7}' && i + 1 < chars.len() {
            i += 2;
            continue;
        }
        out.push(chars[i]);
        i += 1;
    }
    out
}

/// Parses the most recent `/list` output to extract online players + max.
/// Only genuine, well-formed summary lines are accepted so that mangled
/// kick/ban feedback can never pollute the player cache.
pub fn parse_online(lines: &[String]) -> (Vec<String>, i32) {
    for raw in lines.iter().rev() {
        let line = strip_color(raw);
        if let Some((names, max)) = parse_summary_line(&line) {
            return (names, max);
        }
    }
    (Vec::new(), 0)
}

/// Extracts a strict `/list` summary: "<…> There are N of a max of M players
/// online: name1, name2 …". Returns `None` unless the surrounding text matches
/// the canonical shape and every parsed name is a valid player name, so merged
/// or corrupted lines (e.g. "Banned There are 1 of a max of 20 players
/// online: BlockedSte899 Bye!") are rejected outright.
fn parse_summary_line(line: &str) -> Option<(Vec<String>, i32)> {
    let lower = line.to_ascii_lowercase();
    let i = lower.find("players online")?;
    // Require a canonical "of a max of <M> " right before "players online".
    let before = &lower[..i];
    let marker = "of a max of ";
    let mi = before.rfind(marker)?;
    let after_marker = before[mi + marker.len()..].trim_start();
    let start = before.find("there are ")?;
    let prefix = before[..start].trim_end();
    if !prefix.is_empty() && !prefix.ends_with("]:") && !prefix.ends_with(']') {
        return None;
    }
    let count = before[start + "there are ".len()..mi]
        .trim()
        .parse::<usize>()
        .ok()?;
    let digits: String = after_marker
        .chars()
        .take_while(|c| c.is_ascii_digit())
        .collect();
    if digits.is_empty() {
        return None;
    }
    if !after_marker[digits.len()..].trim().is_empty() {
        return None;
    }
    let raw = line[i + "players online".len()..].trim_start();
    let raw = raw.strip_prefix(':').unwrap_or(raw).trim_start();
    let names: Vec<String> = if raw.is_empty() {
        vec![]
    } else {
        raw.split(',').map(|s| s.trim().to_string()).collect()
    };
    // Accept an empty list, or a list whose every entry is a valid player name.
    // Any leftover junk (e.g. a merged "BlockedSte899 Bye!") yields no valid
    // names and rejects the whole line so it can't pollute the cache.
    if names.len() == count && names.iter().all(|s| is_valid_name(s)) {
        let max = extract_max(line).unwrap_or(0);
        return Some((names, max));
    }
    None
}

/// Minecraft-style player name: `[A-Za-z0-9_]{1,16}`.
pub fn is_valid_name(s: &str) -> bool {
    !s.is_empty() && s.len() <= 16 && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
}

fn extract_max(line: &str) -> Option<i32> {
    // "There are 3 of a max of 20 players online: ..."
    let lower = line.to_ascii_lowercase();
    if let Some(idx) = lower.find("of a max of") {
        let rest = lower[idx + "of a max of".len()..].trim_start();
        let num: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
        return num.parse().ok();
    }
    // "8/20 players"
    if let Some(idx) = lower.find('/') {
        let after = &lower[idx + 1..];
        let num: String = after.chars().take_while(|c| c.is_ascii_digit()).collect();
        if !num.is_empty() {
            return num.parse().ok();
        }
    }
    None
}

/// Reads players from the on-disk console log as a fallback when the in-memory
/// console tail is empty (e.g. right after boot).
pub fn read_online_from_logs(dir: &Path) -> (Vec<String>, i32) {
    parse_online(&bounded_log_tail(dir))
}
pub fn bounded_log_tail(dir: &Path) -> Vec<String> {
    use std::io::{Read, Seek, SeekFrom};
    let Ok(path) = super::files::resolve(dir, "logs/latest.log") else {
        return vec![];
    };
    let Ok(md) = std::fs::symlink_metadata(&path) else {
        return vec![];
    };
    if !md.is_file() {
        return vec![];
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if md.nlink() != 1 {
            return vec![];
        }
    }
    let Ok(mut f) = std::fs::File::open(path) else {
        return vec![];
    };
    let start = md.len().saturating_sub(256 * 1024);
    if f.seek(SeekFrom::Start(start)).is_err() {
        return vec![];
    }
    let mut bytes = vec![];
    if f.take(256 * 1024).read_to_end(&mut bytes).is_err() {
        return vec![];
    }
    let text = String::from_utf8_lossy(&bytes);
    let mut lines = text.lines();
    if start > 0 {
        lines.next();
    }
    lines.map(str::to_owned).collect()
}

/// Parses Velocity's `velocity list` output:
/// - "No players currently connected."
/// - "1 player(s) connected: [Alice]"
/// - "2 player(s) connected: [Alice, Bob]" (older, one bracket = all players)
/// - "2 player(s) connected: [Hub, Alice], [Hub2, Bob]" (newer, server prefix)
pub fn parse_online_velocity(lines: &[String]) -> (Vec<String>, i32) {
    for raw in lines.iter().rev() {
        let line = strip_color(raw);
        let lower = line.to_ascii_lowercase();
        if !lower.contains("player(s) connected") && !lower.contains("players currently connected")
        {
            continue;
        }
        if lower.contains("no players") {
            return (Vec::new(), 1);
        }
        // max: the number right before " player(s)"
        let mut max = 0;
        if let Some(idx) = lower.find(" player") {
            let digits: String = lower[..idx]
                .chars()
                .rev()
                .take_while(|c| c.is_ascii_digit())
                .collect::<Vec<char>>()
                .into_iter()
                .rev()
                .collect();
            if let Ok(n) = digits.parse::<i32>() {
                max = n;
            }
        }
        let mut names = Vec::new();
        let summary = line
            .split_once("connected:")
            .map(|(_, tail)| tail)
            .unwrap_or("");
        let brackets: Vec<String> = summary
            .match_indices('[')
            .filter_map(|(i, _)| {
                summary[i..]
                    .find(']')
                    .map(|e| summary[i + 1..i + e].to_string())
            })
            .collect();
        // A single [server, player] group is ambiguous. Only accept it as
        // the historical all-player form when its count matches the summary.
        let multi = brackets.len() > 1
            || brackets
                .first()
                .is_some_and(|b| b.split(',').count() == max as usize + 1);
        for inner in brackets {
            let parts: Vec<String> = inner.split(',').map(|p| p.trim().to_string()).collect();
            if parts.is_empty() {
                continue;
            }
            let pick: Vec<String> = if multi && parts.len() > 1 {
                parts[1..].to_vec()
            } else {
                parts
            };
            for n in pick {
                if is_valid_name(&n) && !names.contains(&n) {
                    names.push(n);
                }
            }
        }
        if names.len() == max as usize {
            return (names, max.max(1));
        }
    }
    (Vec::new(), 0)
}

/// Derives the online-player snapshot from a single console line, mutating the
/// shared cache and returning the new `(names, max)` when it changed. No server
/// commands are ever sent from here.
///
/// Handled messages:
/// - `/list` summary (printed at boot): "There are N of a max of M players online: …"
/// - Java join/leave: "X joined the game" / "X left the game"
/// - Velocity connect/disconnect: "X has connected" / "X has disconnected"
pub async fn update_from_line(
    cache: &crate::services::server::process::PlayersCache,
    id: &str,
    raw: &str,
    is_proxy: bool,
) -> Option<(Vec<String>, i32)> {
    let line = strip_color(raw).trim().to_string();
    if line.is_empty() {
        return None;
    }

    let mut guard = cache.lock().await;
    let entry = guard.entry(id.to_string()).or_insert((Vec::new(), 0));
    let (names, max) = entry;
    if is_proxy {
        let (parsed, parsed_max) = parse_online_velocity(std::slice::from_ref(&line));
        if parsed_max > 0 {
            let changed = *names != parsed || *max != parsed_max;
            *names = parsed;
            *max = parsed_max;
            return changed.then(|| (names.clone(), *max));
        }
    }

    // Authoritative snapshot from a well-formed `/list` summary (or the boot
    // line). Mangled feedback like "Banned There are 1 of a max of 20 players
    // online: BlockedSte899 Bye!" is rejected by parse_summary_line so it can
    // never put fake player names into the cache.
    if let Some((parsed, parsed_max)) = parse_summary_line(&line) {
        let changed = *names != parsed;
        if changed || parsed_max > 0 {
            *names = parsed;
            if parsed_max > 0 {
                *max = parsed_max;
            }
            return Some((names.clone(), *max));
        }
        return None;
    }

    let mutation = if is_proxy {
        matched_text_before(&line, "has connected")
            .filter(|u| is_valid_name(u))
            .map(|u| add_name(names, &u))
            .or_else(|| {
                matched_text_before(&line, "has disconnected")
                    .filter(|u| is_valid_name(u))
                    .map(|u| remove_name(names, &u))
            })
    } else {
        matched_text_before(&line, "joined the game")
            .filter(|u| is_valid_name(u))
            .map(|u| add_name(names, &u))
            .or_else(|| {
                matched_text_before(&line, "left the game")
                    .filter(|u| is_valid_name(u))
                    .map(|u| remove_name(names, &u))
            })
            .or_else(|| {
                matched_text_before(&line, "lost connection")
                    .filter(|u| is_valid_name(u))
                    .map(|u| remove_name(names, &u))
            })
    };
    match mutation {
        Some(updated) => {
            *names = updated;
            Some((names.clone(), *max))
        }
        None => None,
    }
}

/// If `needle` occurs in `line`, returns the trimmed word(s) right before it.
fn matched_text_before(line: &str, needle: &str) -> Option<String> {
    let idx = line.find(needle)?;
    let after = line[idx + needle.len()..].trim();
    if !after.is_empty() && !(needle == "lost connection" && after.starts_with(':')) {
        return None;
    }
    let mut before = line[..idx].trim_end();
    if before.ends_with(')') {
        if let Some((head, _)) = before.rsplit_once(" (") {
            before = head;
        }
    }
    let name = before.rsplit(' ').next().unwrap_or("").to_string();
    let prefix = before.strip_suffix(&name)?.trim_end();
    if !prefix.is_empty() && !prefix.ends_with("]:") && !prefix.ends_with(']') {
        return None;
    }
    if name.is_empty() {
        return None;
    }
    Some(name)
}

fn add_name(names: &mut Vec<String>, name: &str) -> Vec<String> {
    if !names.iter().any(|n| n.eq_ignore_ascii_case(name)) {
        names.push(name.to_string());
    }
    names.clone()
}

fn remove_name(names: &mut Vec<String>, name: &str) -> Vec<String> {
    names.retain(|n| !n.eq_ignore_ascii_case(name));
    names.clone()
}

/// Reads a `key=value` property from server.properties.
pub fn read_prop(dir: &Path, key: &str) -> Option<String> {
    super::config::Properties::load(dir)
        .ok()
        .and_then(|p| crate::services::utils::props::parse(&p.text).ok())?
        .remove(key)
}

pub fn action(kind: &str, target: &str, proxy: bool) -> Result<String, String> {
    if target.contains(['\r', '\n', '\0']) || target.len() > 4096 {
        return Err("Commands must be a single bounded line".into());
    }
    if kind == "command" && proxy {
        let line = target.trim().trim_start_matches('/').trim();
        if line.is_empty() {
            return Err("Enter a command".into());
        }
        return Ok(line.into());
    }
    if kind == "list" {
        return Ok(if proxy { "velocity list" } else { "list" }.into());
    }
    if proxy {
        return Err("Player management actions are unavailable for proxies".into());
    }
    let ip = matches!(kind, "ban-ip" | "pardon-ip");
    if (ip && target.parse::<std::net::IpAddr>().is_err()) || (!ip && !is_valid_name(target)) {
        return Err("Use a valid player name (1–16 ASCII letters, digits, _) or IP address".into());
    }
    Ok(match kind {
        "kick" => format!("kick {target} Bye!"),
        "ban" | "op" | "deop" | "pardon" | "ban-ip" | "pardon-ip" => format!("{kind} {target}"),
        "whitelist-add" => format!("whitelist add {target}"),
        "whitelist-remove" => format!("whitelist remove {target}"),
        // Java dedicated server resolves an ONLINE name to its address.
        // Controller additionally checks current online membership/session.
        "ban-ip-player" => format!("ban-ip {target}"),
        _ => return Err("Unsupported player action".into()),
    })
}
pub fn read_checked(dir: &Path) -> Result<PlayersView, String> {
    read_checked_snapshot(dir).map(|(view, _)| view)
}
pub(crate) fn read_checked_snapshot(dir: &Path) -> Result<(PlayersView, IpBans), String> {
    super::config::Properties::load(dir)?;
    let mut view = read_view(dir);
    view.whitelist = checked_entries(dir, "whitelist.json")?;
    view.ops = checked_entries(dir, "ops.json")?;
    view.banned = checked_entries(dir, "banned-players.json")?;
    view.usercache = checked_entries(dir, "usercache.json")?;
    let bans = IpBans::load(dir)?;
    view.banned_ips = bans.addresses();
    Ok((view, bans))
}

/// Exact disk identity, not normalized IpAddr equality. Only the controller's
/// stopped-process reservation authorizes publishing this narrow recovery.
#[derive(Clone, Debug)]
pub(crate) struct IpBans {
    original: Option<Vec<u8>>,
    entries: Vec<serde_json::Value>,
}
impl IpBans {
    pub(crate) fn load(root: &Path) -> Result<Self, String> {
        let original = super::config::read(root, "banned-ips.json", 2 * 1024 * 1024)?;
        let entries: Vec<serde_json::Value> = match &original {
            Some(bytes) => serde_json::from_slice(bytes).map_err(|_| "Invalid banned-ips.json")?,
            None => vec![],
        };
        if entries.len() > 10_000 {
            return Err("Too many banned IPs".into());
        }
        for entry in &entries {
            if !entry
                .get("ip")
                .and_then(|v| v.as_str())
                .is_some_and(|s| s.parse::<std::net::IpAddr>().is_ok())
            {
                return Err("Invalid banned-ips.json entry".into());
            }
        }
        Ok(Self { original, entries })
    }
    pub(crate) fn addresses(&self) -> Vec<String> {
        self.entries
            .iter()
            .filter_map(|v| v.get("ip")?.as_str().map(str::to_owned))
            .collect()
    }
    pub(crate) fn remove(&self, root: &Path, target: &str) -> Result<Self, String> {
        if target.parse::<std::net::IpAddr>().is_err() {
            return Err("Invalid IP address".into());
        }
        let matches = self
            .entries
            .iter()
            .filter(|v| v.get("ip").and_then(|v| v.as_str()) == Some(target))
            .count();
        // Never choose arbitrarily among duplicate exact identities with different
        // metadata. Reload/repair explicitly instead of deleting unrelated rows.
        if matches != 1 {
            return Err("Selected IP ban is missing or duplicated; refresh Players".into());
        }
        let index = self
            .entries
            .iter()
            .position(|v| v.get("ip").and_then(|v| v.as_str()) == Some(target))
            .ok_or("Selected IP ban is missing")?;
        // Do NOT serialize opaque metadata through Value: huge JSON numbers can
        // otherwise round through f64, and unrelated escapes/order would change.
        // Scan only delimiter boundaries in the ALREADY validated array, then
        // remove one entry + its separator while keeping every other byte.
        let bytes = without_ip_entry(
            self.original.as_deref().ok_or("Missing IP ban snapshot")?,
            index,
            self.entries.len(),
        )?;
        let checked: Vec<serde_json::Value> =
            serde_json::from_slice(&bytes).map_err(|_| "Invalid IP ban recovery output")?;
        if checked.len() + 1 != self.entries.len()
            || !checked.iter().eq(self
                .entries
                .iter()
                .enumerate()
                .filter_map(|(i, v)| (i != index).then_some(v)))
        {
            return Err("IP ban recovery changed an unrelated entry".into());
        }
        if bytes.len() > 2 * 1024 * 1024 {
            return Err("Too many banned IP bytes".into());
        }
        super::config::replace(root, "banned-ips.json", &self.original, &bytes)?;
        // Publish only a checked read of actual disk, never optimistically hide.
        Self::load(root)
    }
}

fn without_ip_entry(original: &[u8], index: usize, count: usize) -> Result<Vec<u8>, String> {
    let invalid = || "Invalid IP ban snapshot boundaries".to_owned();
    let open = original
        .iter()
        .position(|b| !b.is_ascii_whitespace())
        .ok_or_else(invalid)?;
    let close = original
        .iter()
        .rposition(|b| !b.is_ascii_whitespace())
        .ok_or_else(invalid)?;
    if open >= close || original[open] != b'[' || original[close] != b']' {
        return Err(invalid());
    }
    let mut spans = Vec::with_capacity(count);
    let (mut start, mut depth, mut string, mut escaped) = (open + 1, 0usize, false, false);
    for (at, &byte) in original.iter().enumerate().take(close).skip(open + 1) {
        if string {
            if escaped {
                escaped = false;
            } else if byte == b'\\' {
                escaped = true;
            } else if byte == b'"' {
                string = false;
            }
        } else {
            match byte {
                b'"' => string = true,
                b'[' | b'{' => depth += 1,
                b']' | b'}' => depth = depth.checked_sub(1).ok_or_else(invalid)?,
                b',' if depth == 0 => {
                    spans.push(start..at);
                    start = at + 1;
                }
                _ => {}
            }
        }
    }
    if string || escaped || depth != 0 {
        return Err(invalid());
    }
    spans.push(start..close);
    if spans.len() != count || index >= spans.len() {
        return Err(invalid());
    }
    let from = if index + 1 == spans.len() && index > 0 {
        spans[index - 1].end
    } else {
        spans[index].start
    };
    let to = if index + 1 < spans.len() {
        spans[index + 1].start
    } else {
        spans[index].end
    };
    let mut bytes = Vec::with_capacity(original.len() - (to - from));
    bytes.extend_from_slice(&original[..from]);
    bytes.extend_from_slice(&original[to..]);
    Ok(bytes)
}

/// Reads whitelist/ops/banned/user cache from a server directory.
pub fn read_view(dir: &Path) -> PlayersView {
    let whitelist_enabled = read_prop(dir, "white-list")
        .map(|v| v.eq_ignore_ascii_case("true"))
        .unwrap_or(false);

    let banned_ips = super::config::read(dir, "banned-ips.json", 2 * 1024 * 1024)
        .ok()
        .flatten()
        .and_then(|t| serde_json::from_slice::<Vec<serde_json::Value>>(&t).ok())
        .map(|v| {
            v.iter()
                .filter_map(|x| x.get("ip").and_then(|i| i.as_str()).map(String::from))
                .collect()
        })
        .unwrap_or_default();

    let max_online = read_prop(dir, "max-players")
        .and_then(|v| v.parse::<i32>().ok())
        .filter(|v| *v > 0)
        .unwrap_or(20);

    PlayersView {
        online: Vec::new(),
        max_online,
        whitelist_enabled,
        whitelist: read_json_entries(dir, "whitelist.json"),
        banned: read_json_entries(dir, "banned-players.json"),
        banned_ips,
        ops: read_json_entries(dir, "ops.json"),
        usercache: read_json_entries(dir, "usercache.json"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn offline_ip_recovery_keeps_opaque_entry_bytes_at_every_position() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("banned-ips.json");
        let entries=[br#" {"ip":"::1","nested":["comma, bracket ] quote \"",{"more":[1,2]}]} "#.as_slice(),br#" { "ip" : "2001:DB8::1", "opaque" : 1000000000000000000000000000001, "escape":"\u0041" } "#.as_slice(),br#" {"ip":"192.0.2.10","future":{"float":1.23000e+2,"slash":"\\"}} "#.as_slice()];
        for (selected, target) in ["::1", "2001:DB8::1", "192.0.2.10"].into_iter().enumerate() {
            let original = [b" \n[".as_slice(), &entries.join(&b','), b"]\n "].concat();
            std::fs::write(&path, &original).unwrap();
            IpBans::load(dir.path())
                .unwrap()
                .remove(dir.path(), target)
                .unwrap();
            let kept = entries
                .iter()
                .enumerate()
                .filter_map(|(i, v)| (i != selected).then_some(*v))
                .collect::<Vec<_>>();
            let expected = [b" \n[".as_slice(), &kept.join(&b','), b"]\n "].concat();
            assert_eq!(
                std::fs::read(&path).unwrap(),
                expected,
                "only selected entry/separator may change"
            );
        }
        std::fs::write(&path, b"[ {\"ip\":\"::1\"} ]").unwrap();
        IpBans::load(dir.path())
            .unwrap()
            .remove(dir.path(), "::1")
            .unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"[]");
    }
    #[test]
    fn offline_ip_recovery_exact_snapshot_metadata_and_conflicts() {
        let d = tempfile::tempdir().unwrap();
        let path = d.path().join("banned-ips.json");
        let original=br#"[{"ip":"::1","reason":"fixture","future":{"a":42}},{"ip":"0:0:0:0:0:0:0:1","reason":"different spelling"},{"ip":"192.0.2.10","expires":"forever","extra":[1,2]},{"ip":"2001:db8::7","source":"fixture"}]"#;
        std::fs::write(&path, original).unwrap();
        let snapshot = IpBans::load(d.path()).unwrap();
        let before: Vec<serde_json::Value> = serde_json::from_slice(original).unwrap();
        assert!(snapshot.remove(d.path(), "::2").is_err());
        assert!(snapshot.remove(d.path(), "::1\nstop").is_err());
        assert_eq!(std::fs::read(&path).unwrap(), original);
        let remaining = snapshot.remove(d.path(), "::1").unwrap().addresses();
        assert_eq!(remaining, ["0:0:0:0:0:0:0:1", "192.0.2.10", "2001:db8::7"]);
        let after: Vec<serde_json::Value> =
            serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        assert_eq!(after, before[1..]);
        let bytes = std::fs::read(&path).unwrap();
        assert!(snapshot.remove(d.path(), "::1").is_err());
        assert_eq!(std::fs::read(&path).unwrap(), bytes);
        std::fs::write(
            &path,
            br#"[{"ip":"::1"},{"ip":"::1","reason":"duplicate"}]"#,
        )
        .unwrap();
        let duplicate = IpBans::load(d.path()).unwrap();
        assert!(duplicate
            .remove(d.path(), "::1")
            .unwrap_err()
            .contains("duplicated"));
        std::fs::write(&path, b"{broken").unwrap();
        assert!(IpBans::load(d.path()).is_err());
        assert!(duplicate.remove(d.path(), "::1").is_err());
        std::fs::remove_file(&path).unwrap();
        assert!(snapshot.remove(d.path(), "::1").is_err());
        assert!(IpBans::load(d.path())
            .unwrap()
            .remove(d.path(), "::1")
            .is_err());
        assert!(!path.exists());
        std::fs::write(&path, vec![b' '; 2 * 1024 * 1024 + 1]).unwrap();
        assert!(IpBans::load(d.path()).is_err());
        std::fs::write(
            &path,
            format!("[{}]", vec![r#"{"ip":"::1"}"#; 10_001].join(",")),
        )
        .unwrap();
        assert!(IpBans::load(d.path()).is_err());
        #[cfg(unix)]
        {
            std::fs::remove_file(&path).unwrap();
            let external = tempfile::NamedTempFile::new().unwrap();
            std::os::unix::fs::symlink(external.path(), &path).unwrap();
            assert!(snapshot.remove(d.path(), "::1").is_err());
            std::fs::remove_file(&path).unwrap();
            std::fs::hard_link(external.path(), &path).unwrap();
            assert!(snapshot.remove(d.path(), "::1").is_err());
        }
    }
    #[test]
    fn strict_vanilla_max_whitespace_and_malicious_names() {
        assert_eq!(parse_online(&["[12:00:00] [Server thread/INFO]: There are 2 of a max of 20 players online: Alice, Bob".into()]),(vec!["Alice".into(),"Bob".into()],20));
        assert_eq!(
            parse_online(&["There are 0 of a max of 20 players online:".into()]),
            (vec![], 20)
        );
        for line in [
            "There are 2 of a max of 20 players online: Alice, bad name",
            "Banned There are 1 of a max of 20 players online: Alice",
            "There are 3 of a max of 20 players online: Alice",
        ] {
            assert_eq!(parse_online(&[line.into()]), (vec![], 0));
        }
    }
    #[test]
    fn velocity_prefix_and_server_groups() {
        for line in [
            "[12:00:00 INFO]: 2 player(s) connected: [Alice, Bob]",
            "[INFO]: 2 player(s) connected: [Hub, Alice], [Hub2, Bob]",
            "1 player(s) connected: [Hub, Alice]",
        ] {
            let parsed = parse_online_velocity(&[line.into()]);
            assert_eq!(parsed.0[0], "Alice");
            assert!(!parsed.0.contains(&"Hub".into()));
        }
        assert!(
            parse_online_velocity(&["No players currently connected.".into()])
                .0
                .is_empty()
        );
    }
    #[test]
    fn command_validation_and_ip_routing() {
        assert_eq!(action("kick", "Alice", false).unwrap(), "kick Alice Bye!");
        assert_eq!(action("ban-ip", "::1", false).unwrap(), "ban-ip ::1");
        assert_eq!(
            action("pardon-ip", "127.0.0.1", false).unwrap(),
            "pardon-ip 127.0.0.1"
        );
        assert_eq!(
            action("command", " /velocity list ", true).unwrap(),
            "velocity list"
        );
        for name in [
            "",
            "a b",
            "../../x",
            "имя",
            "abcdefghijklmnopq",
            "Alice\nsay bad",
            "Alice\r",
            "Alice\0",
        ] {
            assert!(action("op", name, false).is_err());
        }
        assert!(action("ban-ip", "notIP", false).is_err());
        assert_eq!(
            action("ban-ip-player", "Alice", false).unwrap(),
            "ban-ip Alice"
        );
        assert!(action("ban-ip-player", "127.0.0.1", false).is_err());
        assert!(action("ban-ip-player", "Alice", true).is_err());
        for ip in ["127.0.0.1", "2001:db8::1", "::1"] {
            assert!(action("ban-ip", ip, false).is_ok());
            assert!(action("pardon-ip", ip, false).is_ok());
        }
        for ip in [
            "Alice",
            "999.1.1.1",
            "127.0.0.1\nsay bad",
            "::1 stop",
            "[::1]",
            "127.0.0.1:25565",
        ] {
            assert!(action("ban-ip", ip, false).is_err());
            assert!(action("pardon-ip", ip, false).is_err());
        }
        assert!(action("command", "say hi\nstop", true).is_err());
        assert!(action("command", " / ", true).is_err());
        assert!(action("op", "Alice", true).is_err());
    }
    #[test]
    fn json_limits_invalid_and_unicode_uuid_no_panic() {
        let d = tempfile::tempdir().unwrap();
        std::fs::write(
            d.path().join("ops.json"),
            r#"[{"name":"Alice","uuid":"😀😀😀😀😀😀😀😀"}]"#,
        )
        .unwrap();
        assert_eq!(
            read_checked(d.path()).unwrap().ops[0].uuid,
            "😀😀😀😀😀😀😀😀"
        );
        std::fs::write(d.path().join("ops.json"), "{broken").unwrap();
        assert!(read_checked(d.path()).is_err());
        std::fs::write(d.path().join("ops.json"), vec![b' '; 2 * 1024 * 1024 + 1]).unwrap();
        assert!(read_checked(d.path()).is_err());
    }
    #[tokio::test]
    async fn live_join_leave_and_velocity_list_cache() {
        let cache = Default::default();
        assert_eq!(
            update_from_line(&cache, "a", "[INFO]: Alice joined the game", false)
                .await
                .unwrap()
                .0,
            vec!["Alice"]
        );
        assert!(
            update_from_line(&cache, "a", "[INFO]: Alice left the game", false)
                .await
                .unwrap()
                .0
                .is_empty()
        );
        assert_eq!(
            update_from_line(
                &cache,
                "p",
                "[INFO]: 1 player(s) connected: [Hub, Alice]",
                true
            )
            .await
            .unwrap()
            .0,
            vec!["Alice"]
        );
    }
}

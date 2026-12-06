//! Plain-text console state. No UI types, filesystem access or text deduplication.
use crate::services::utils::ringbuffer::ConsoleSnapshot;
use std::collections::{BTreeMap, VecDeque};

pub const CAPACITY: usize = 8000;

/// Strip CSI, OSC (BEL or ST terminated), and other terminal controls. An EOF
/// clear-screen escape is data, never an instruction to erase the UI buffer.
pub fn clean(raw: &str) -> Vec<String> {
    let mut plain = String::with_capacity(raw.len());
    let mut chars = raw.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '\u{1b}' {
            match chars.next() {
                Some('[') => {
                    for c in chars.by_ref() {
                        if ('@'..='~').contains(&c) {
                            break;
                        }
                    }
                }
                Some(']') | Some('P') | Some('^') | Some('_') => {
                    while let Some(c) = chars.next() {
                        if c == '\u{7}' {
                            break;
                        }
                        if c == '\u{1b}' && chars.peek() == Some(&'\\') {
                            chars.next();
                            break;
                        }
                    }
                }
                Some(c) if (' '..='/').contains(&c) => {
                    for c in chars.by_ref() {
                        if ('0'..='~').contains(&c) {
                            break;
                        }
                    }
                }
                _ => {}
            }
        } else if !ch.is_control() || matches!(ch, '\r' | '\n' | '\t') {
            plain.push(ch);
        }
    }
    plain
        .replace("<--[HERE]", "")
        .split(['\r', '\n'])
        .filter_map(|s| {
            let s = s.trim();
            let lower = s
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ")
                .to_lowercase();
            (!s.is_empty()
                && ![
                    "players online",
                    "player(s) connected",
                    "players currently connected",
                ]
                .iter()
                .any(|noise| lower.contains(noise)))
            .then(|| s.to_string())
        })
        .collect()
}

#[derive(Default)]
pub struct ConsoleState {
    pub generation: u64,
    pub server: String,
    pub loading: bool,
    pub booted: bool,
    pub query: String,
    pub lines: VecDeque<String>,
    pub row_ids: VecDeque<u64>,
    next_row_id: u64,
    watermark: u64,
    pending: BTreeMap<u64, String>,
    markers: Vec<String>,
    status: String,
}

impl ConsoleState {
    pub fn open(&mut self, server: &str, status: &str) -> u64 {
        self.generation += 1;
        self.server = server.into();
        self.status = status.into();
        self.query.clear();
        self.reset();
        self.generation
    }
    fn reset(&mut self) {
        self.lines.clear();
        self.row_ids.clear();
        self.pending.clear();
        self.markers.clear();
        self.loading = true;
        self.booted = false;
        self.watermark = 0;
    }
    pub fn clear(&mut self) -> u64 {
        self.generation += 1;
        self.reset();
        self.generation
    }
    pub fn back(&mut self) {
        self.generation += 1;
        self.server.clear();
        self.loading = false;
    }
    pub fn append(&mut self, raw: &str) {
        for line in clean(raw) {
            self.lines.push_back(line);
            self.row_ids.push_back(self.next_row_id);
            self.next_row_id = self.next_row_id.wrapping_add(1);
        }
        while self.lines.len() > CAPACITY {
            self.lines.pop_front();
            self.row_ids.pop_front();
        }
    }
    pub fn live(&mut self, server: &str, sequence: u64, line: String) {
        if server != self.server || sequence <= self.watermark {
            return;
        }
        if self.loading {
            self.pending.insert(sequence, line);
            while self.pending.len() > CAPACITY {
                self.pending.pop_first();
            }
        } else {
            self.watermark = sequence;
            self.append(&line);
        }
    }
    pub fn complete(&mut self, generation: u64, snapshot: ConsoleSnapshot) -> bool {
        if generation != self.generation || self.server.is_empty() {
            return false;
        }
        self.lines.clear();
        self.row_ids.clear();
        self.watermark = snapshot.watermark;
        for (_, line) in snapshot.lines {
            self.append(&line);
        }
        for (seq, line) in std::mem::take(&mut self.pending) {
            if seq > self.watermark {
                self.append(&line);
                self.watermark = seq;
            }
        }
        for marker in std::mem::take(&mut self.markers) {
            self.append(&marker);
        }
        self.loading = false;
        self.booted = true;
        true
    }
    pub fn status(&mut self, status: &str) {
        if status == "stopped" && self.status != "stopped" && !self.status.is_empty() {
            let marker = "=== Server stopped ===";
            if self.loading {
                self.markers.push(marker.into());
            } else {
                self.append(marker);
            }
        }
        self.status = status.into();
    }
    pub fn visible(&self) -> impl Iterator<Item = &String> {
        let query = self.query.to_lowercase();
        self.lines
            .iter()
            .filter(move |line| query.is_empty() || line.to_lowercase().contains(&query))
    }
}

#[derive(Default)]
pub struct History {
    entries: VecDeque<String>,
    index: Option<usize>,
    draft: String,
}
impl History {
    pub fn record(&mut self, command: String) {
        self.entries.push_front(command);
        self.entries.truncate(50);
        self.reset();
    }
    pub fn reset(&mut self) {
        self.index = None;
        self.draft.clear();
    }
    pub fn up(&mut self, draft: &str) -> String {
        if self.entries.is_empty() {
            return draft.into();
        }
        self.index = Some(match self.index {
            None => {
                self.draft = draft.into();
                0
            }
            Some(i) => (i + 1).min(self.entries.len() - 1),
        });
        self.entries[self.index.unwrap_or(0)].clone()
    }
    pub fn down(&mut self) -> String {
        self.index = self.index.and_then(|i| i.checked_sub(1));
        self.index
            .map(|i| self.entries[i].clone())
            .unwrap_or_else(|| self.draft.clone())
    }
}

pub const COMMANDS: [(&str, &str); 34] = [
    ("help", "list of available commands"),
    ("list", "online players"),
    ("say", "broadcast a message"),
    ("me", "broadcast an action"),
    ("msg", "private message a player"),
    ("tell", "alias of msg"),
    ("reply", "answer the last private message"),
    ("tps", "ticks per second"),
    ("seed", "show the world seed"),
    ("time set", "set the world time"),
    ("time query", "show the world time"),
    ("weather", "clear or change the weather"),
    ("difficulty", "change the difficulty"),
    ("gamemode", "change a player's game mode"),
    ("gamerule", "read or change a game rule"),
    ("tp", "teleport a player"),
    ("kill", "kill a player or entity"),
    ("give", "give items to a player"),
    ("summon", "spawn an entity"),
    ("clear", "clear a player's inventory"),
    ("effect", "apply a status effect"),
    ("whitelist", "manage the whitelist"),
    ("kick", "disconnect a player"),
    ("ban", "ban a player"),
    ("pardon", "unban a player"),
    ("op", "grant operator status"),
    ("deop", "revoke operator status"),
    ("save-all", "flush all pending writes"),
    ("save-off", "disable world saving"),
    ("save-on", "re-enable world saving"),
    ("stop", "stop the server"),
    ("restart", "restart the server"),
    ("reload", "reload configuration"),
    ("listplugins", "installed plugins (plugin servers)"),
];

pub fn suggestions(input: &str) -> Vec<(&'static str, &'static str)> {
    let q = input.trim().trim_start_matches('/').to_lowercase();
    if q.is_empty() {
        return Vec::new();
    }
    COMMANDS
        .iter()
        .filter(|(name, _)| name.starts_with(&q))
        .chain(
            COMMANDS
                .iter()
                .filter(|(name, _)| !name.starts_with(&q) && name.contains(&q)),
        )
        .take(8)
        .copied()
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::services::utils::RingBuffer;
    #[test]
    fn cleaner_terminal_unicode_noise() {
        assert_eq!(
            clean("\x1b[31mПривет 🌍\x1b[0m\r\rnext<--[HERE]\n\x1b[2J-- EOF --"),
            ["Привет 🌍", "next", "-- EOF --"]
        );
        assert_eq!(
            clean("\x1b]8;;https://example.org\x07link\x1b]8;;\x1b\\"),
            ["link"]
        );
        assert!(clean(
            "There are 2 players\tONLINE: A\rPlayer(s) connected: A\rplayers currently connected"
        )
        .is_empty());
        assert_eq!(clean("ok\x1b[?25l\x1b]unfinished"), ["ok"]);
    }
    #[test]
    fn bounded_search_restores_history() {
        let mut c = ConsoleState::default();
        for i in 0..9000 {
            c.append(&format!("Привет {i}"));
        }
        assert_eq!(c.lines.len(), CAPACITY);
        c.query = "ПРИВЕТ 8999".into();
        assert_eq!(c.visible().count(), 1);
        c.query.clear();
        assert_eq!(c.visible().count(), CAPACITY);
        assert_eq!(c.lines.front().unwrap(), "Привет 1000");
        assert_eq!(c.row_ids.len(), CAPACITY);
        assert_eq!(c.row_ids.front(), Some(&1000));
    }
    #[test]
    fn snapshot_live_overlap_no_text_dedup() {
        let mut c = ConsoleState::default();
        let mut ring = RingBuffer::new(8000);
        let g = c.open("a", "running");
        let first = ring.push("same".into());
        c.live("a", first, "same".into());
        let snapshot = ring.snapshot();
        let second = ring.push("same".into());
        c.live("a", second, "same".into());
        c.complete(g, snapshot);
        c.live("a", first, "same".into());
        assert_eq!(
            c.lines.iter().cloned().collect::<Vec<_>>(),
            ["same", "same"]
        );
        assert_ne!(c.row_ids[0], c.row_ids[1]);
    }
    #[test]
    fn stale_aba_back_clear_and_delayed_events() {
        let mut c = ConsoleState::default();
        let mut ring = RingBuffer::new(8000);
        let first = ring.push("old".into());
        let old = ring.snapshot();
        let a = c.open("a", "running");
        c.open("b", "stopped");
        let newer = c.open("a", "running");
        assert!(!c.complete(a, old.clone()));
        c.back();
        assert!(!c.complete(newer, old.clone()));
        c.open("a", "running");
        let clear = c.clear();
        ring.clear();
        c.live("a", first, "old".into());
        c.live("b", first + 1, "wrong".into());
        c.complete(clear, ring.snapshot());
        assert!(c.lines.is_empty());
        assert!(!c.complete(a, old));
        let seq = ring.push("after clear".into());
        c.live("a", seq, "after clear".into());
        assert_eq!(c.lines.len(), 1);
    }
    #[test]
    fn stop_marker_transition_once_even_pending() {
        let mut c = ConsoleState::default();
        let g = c.open("a", "running");
        c.status("stopped");
        c.status("stopped");
        c.complete(g, ConsoleSnapshot::default());
        c.status("stopped");
        assert_eq!(c.lines.len(), 1);
        c.status("running");
        c.status("stopped");
        assert_eq!(c.lines.len(), 2);
    }
    #[test]
    fn history_cap_navigation_draft() {
        let mut h = History::default();
        assert_eq!(h.up("draft"), "draft");
        for i in 0..60 {
            h.record(i.to_string());
        }
        assert_eq!(h.entries.len(), 50);
        assert_eq!(h.up("draft"), "59");
        assert_eq!(h.up("ignored"), "58");
        assert_eq!(h.down(), "59");
        assert_eq!(h.down(), "draft");
        for _ in 0..80 {
            h.up("");
        }
        assert_eq!(h.up(""), "10");
    }
    #[test]
    fn all_commands_and_suggestion_priority() {
        assert_eq!(COMMANDS.len(), 34);
        assert!(suggestions(" ").is_empty());
        assert_eq!(suggestions(" /TIME ")[0].0, "time set");
        assert_eq!(suggestions("s").len(), 8);
        assert_eq!(suggestions("op")[0].0, "op");
        assert!(suggestions("say hello").is_empty());
    }
}

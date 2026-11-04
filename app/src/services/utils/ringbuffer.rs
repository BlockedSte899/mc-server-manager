use std::collections::VecDeque;
use std::sync::atomic::{AtomicU64, Ordering};

// Process-wide sequence survives buffer replacement / server restarts. Never
// persisted: this only orders in-memory snapshots and channel deliveries.
static SEQUENCE: AtomicU64 = AtomicU64::new(0);

pub fn next_sequence() -> u64 {
    SEQUENCE.fetch_add(1, Ordering::Relaxed) + 1
}

#[derive(Clone, Debug, Default)]
pub struct ConsoleSnapshot {
    pub watermark: u64,
    pub lines: Vec<(u64, String)>,
}

/// A bounded, thread-safe console buffer.
#[derive(Default)]
pub struct RingBuffer {
    buf: VecDeque<(u64, String)>,
    cap: usize,
    watermark: u64,
}

impl RingBuffer {
    pub fn new(cap: usize) -> Self {
        Self {
            buf: VecDeque::new(),
            cap,
            watermark: next_sequence(),
        }
    }

    pub fn push(&mut self, line: String) -> u64 {
        self.watermark = next_sequence();
        self.buf.push_back((self.watermark, line));
        while self.buf.len() > self.cap {
            self.buf.pop_front();
        }
        self.watermark
    }

    pub fn clear(&mut self) {
        self.buf.clear();
        self.watermark = next_sequence();
    }

    pub fn to_vec(&self) -> Vec<String> {
        self.buf.iter().map(|(_, line)| line.clone()).collect()
    }

    pub fn snapshot(&self) -> ConsoleSnapshot {
        ConsoleSnapshot {
            watermark: self.watermark,
            lines: self.buf.iter().cloned().collect(),
        }
    }

    pub fn last(&self) -> Option<String> {
        self.buf.back().map(|(_, line)| line.clone())
    }

    pub fn len(&self) -> usize {
        self.buf.len()
    }

    pub fn is_empty(&self) -> bool {
        self.buf.is_empty()
    }
}

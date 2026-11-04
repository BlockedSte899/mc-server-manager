//! Disk logs: bounded tail, original line counts, no UI dependency.
use std::{
    collections::VecDeque,
    fs::{self, File},
    io::{BufRead, BufReader},
    path::{Path, PathBuf},
    time::UNIX_EPOCH,
};

#[derive(Debug, Default)]
pub struct LogView {
    pub path: String,
    pub lines: Vec<String>,
    pub total_lines: u64,
    pub truncated: bool,
}

/// The frontend historically requests 600 (API default 0 means 400).
pub const UI_MAX_LINES: usize = 600;

pub fn read(folder: &Path, max_lines: usize) -> Result<LogView, String> {
    if !folder.is_dir() {
        return Err("server folder not found".into());
    }
    let Some(path) = choose_path(folder)? else {
        return Ok(LogView::default());
    };
    let max = if max_lines == 0 {
        400
    } else {
        max_lines.min(5000)
    };
    let read = || -> Result<LogView, std::io::Error> {
        let reader = BufReader::new(File::open(&path)?);
        let mut tail = VecDeque::with_capacity(max);
        let mut total = 0u64;
        for line in reader.lines() {
            let line = line?;
            total = total.saturating_add(1);
            if tail.len() == max {
                tail.pop_front();
            }
            tail.push_back(line);
        }
        Ok(LogView {
            path: path.to_string_lossy().into_owned(),
            lines: tail
                .into_iter()
                .flat_map(|s| super::console::clean(&s))
                .collect(),
            total_lines: total,
            truncated: total > max as u64,
        })
    };
    read().map_err(|e| format!("failed to read {}: {e}", path.display()))
}

fn choose_path(folder: &Path) -> Result<Option<PathBuf>, String> {
    let logs = folder.join("logs");
    let latest = logs.join("latest.log");
    if latest.is_file() {
        return Ok(Some(latest));
    }
    let entries = match fs::read_dir(&logs) {
        Ok(entries) => Some(entries),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(e) => return Err(format!("failed to read {}: {e}", logs.display())),
    };
    let mut newest = None;
    if let Some(entries) = entries {
        for entry in entries {
            let entry = entry.map_err(|e| e.to_string())?;
            let path = entry.path();
            let meta = entry.metadata().map_err(|e| e.to_string())?;
            if !meta.is_file() || path.extension().is_none_or(|ext| ext != "log") {
                continue;
            }
            let candidate = (meta.modified().unwrap_or(UNIX_EPOCH), path);
            if newest.as_ref().is_none_or(|prev| &candidate > prev) {
                newest = Some(candidate);
            }
        }
    }
    Ok(newest.map(|(_, path)| path).or_else(|| {
        let root = folder.join("server.log");
        root.is_file().then_some(root)
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    struct Fixture(PathBuf);
    impl Fixture {
        fn new() -> Self {
            let path = std::env::temp_dir().join(format!("mcsm-logs-{}", uuid::Uuid::new_v4()));
            fs::create_dir_all(path.join("logs")).unwrap();
            Self(path)
        }
    }
    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
    #[test]
    fn priority_newest_fallback_and_empty() {
        let f = Fixture::new();
        assert!(read(&f.0, 0).unwrap().path.is_empty());
        fs::write(f.0.join("server.log"), "root").unwrap();
        assert_eq!(read(&f.0, 1).unwrap().lines, ["root"]);
        fs::write(f.0.join("logs/a.log"), "older").unwrap();
        File::options()
            .write(true)
            .open(f.0.join("logs/a.log"))
            .unwrap()
            .set_modified(UNIX_EPOCH)
            .unwrap();
        fs::write(f.0.join("logs/b.log"), "newest").unwrap();
        assert_eq!(read(&f.0, 1).unwrap().lines, ["newest"]);
        fs::write(f.0.join("logs/latest.log"), "latest").unwrap();
        File::options()
            .write(true)
            .open(f.0.join("logs/latest.log"))
            .unwrap()
            .set_modified(UNIX_EPOCH)
            .unwrap();
        assert_eq!(read(&f.0, 1).unwrap().lines, ["latest"]);
    }
    #[test]
    fn counts_raw_tail_cleaned_and_limits() {
        let f = Fixture::new();
        let path = f.0.join("logs/latest.log");
        fs::write(
            &path,
            "one\n\x1b[31mПривет\x1b[0m\rnext\nplayers online\nlast",
        )
        .unwrap();
        let v = read(&f.0, 3).unwrap();
        assert_eq!(v.total_lines, 4);
        assert!(v.truncated);
        assert_eq!(v.lines, ["Привет", "next", "last"]);
        fs::write(&path, "x\n".repeat(6001)).unwrap();
        for (request, expected) in [(0, 400), (1, 1), (600, 600), (9999, 5000)] {
            let v = read(&f.0, request).unwrap();
            assert_eq!(v.lines.len(), expected);
            assert_eq!(v.total_lines, 6001);
            assert!(v.truncated);
        }
    }
    #[test]
    fn missing_invalid_utf8_and_invalid_logs_directory_errors() {
        let f = Fixture::new();
        assert!(read(&f.0.join("missing"), 1).is_err());
        fs::write(f.0.join("logs/latest.log"), [0xff, 0xfe]).unwrap();
        assert!(read(&f.0, 1).unwrap_err().contains("failed to read"));
        fs::remove_dir_all(f.0.join("logs")).unwrap();
        fs::write(f.0.join("logs"), "not directory").unwrap();
        assert!(read(&f.0, 1).is_err());
    }
}

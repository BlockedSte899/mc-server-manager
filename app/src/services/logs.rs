//! Disk logs: bounded tail, original line counts, no UI dependency.
use sha2::{Digest, Sha256};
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
    /// Presentation identities include the complete raw prefix, so append keeps
    /// old IDs, repeated lines differ, and rewrite/truncate cannot alias a suffix.
    pub row_ids: Vec<String>,
    pub total_lines: u64,
    pub truncated: bool,
    pub file_identity: String,
    pub checkpoint: String,
    pub continued: bool,
}

/// The frontend historically requests 600 (API default 0 means 400).
pub const UI_MAX_LINES: usize = 600;

pub fn read(folder: &Path, max_lines: usize) -> Result<LogView, String> {
    read_with_checkpoint(folder, max_lines, None)
}

/// Read-only presentation continuity proof; no persisted format or write.
pub fn read_with_checkpoint(
    folder: &Path,
    max_lines: usize,
    checkpoint: Option<(u64, String)>,
) -> Result<LogView, String> {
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
        let file = File::open(&path)?;
        let metadata = file.metadata()?;
        #[cfg(unix)]
        let file_id = {
            use std::os::unix::fs::MetadataExt;
            format!("{}:{}", metadata.dev(), metadata.ino())
        };
        #[cfg(not(unix))]
        let file_id = format!("{:?}", metadata.created().ok());
        let reader = BufReader::new(file);
        let mut tail = VecDeque::with_capacity(max);
        let mut total = 0u64;
        let mut prefix = Sha256::new();
        let mut continued = checkpoint.is_none();
        let mut last_prefix = String::new();
        for line in reader.lines() {
            let line = line?;
            total = total.saturating_add(1);
            prefix.update((line.len() as u64).to_le_bytes());
            prefix.update(line.as_bytes());
            last_prefix = format!("{:x}", prefix.clone().finalize());
            if let Some((previous_total, previous_prefix)) = &checkpoint {
                if total == *previous_total {
                    continued = last_prefix == *previous_prefix;
                }
            }
            let identity = format!(
                "{}:{file_id}:{total}:{:x}",
                path.display(),
                prefix.clone().finalize()
            );
            if tail.len() == max {
                tail.pop_front();
            }
            tail.push_back((line, identity));
        }
        Ok(LogView {
            path: path.to_string_lossy().into_owned(),
            lines: tail
                .iter()
                .flat_map(|(s, _)| super::console::clean(s))
                .collect(),
            row_ids: tail
                .iter()
                .flat_map(|(s, id)| {
                    super::console::clean(s)
                        .into_iter()
                        .enumerate()
                        .map(move |(i, _)| format!("{id}:{i}"))
                })
                .collect(),
            total_lines: total,
            truncated: total > max as u64,
            file_identity: format!("{}:{file_id}", path.display()),
            checkpoint: last_prefix,
            continued,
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
    #[test]
    fn append_tail_ids_repeats_truncate_rotation_and_missing_are_truthful() {
        use std::io::Write;
        let f = Fixture::new();
        let path = f.0.join("logs/latest.log");
        fs::write(&path, "same Ω\n".repeat(600)).unwrap();
        let old = read(&f.0, 600).unwrap();
        assert_eq!(
            old.row_ids
                .iter()
                .collect::<std::collections::HashSet<_>>()
                .len(),
            600
        );
        writeln!(
            File::options().append(true).open(&path).unwrap(),
            "new Привет"
        )
        .unwrap();
        let appended = read(&f.0, 600).unwrap();
        assert_eq!(&old.row_ids[1..], &appended.row_ids[..599]);
        assert_eq!(appended.lines.last().unwrap(), "new Привет");
        let proof =
            read_with_checkpoint(&f.0, 600, Some((old.total_lines, old.checkpoint.clone())))
                .unwrap();
        assert!(proof.continued);
        fs::write(&path, "rewritten\nsame Ω\n").unwrap();
        let rewritten = read(&f.0, 600).unwrap();
        assert!(
            !read_with_checkpoint(&f.0, 600, Some((appended.total_lines, appended.checkpoint)))
                .unwrap()
                .continued
        );
        assert!(rewritten.row_ids.iter().all(|id| !old.row_ids.contains(id)));
        fs::rename(&path, f.0.join("logs/rotated.txt")).unwrap();
        fs::write(&path, "same Ω\n".repeat(600)).unwrap();
        let rotated = read(&f.0, 600).unwrap();
        #[cfg(unix)]
        assert_ne!(old.row_ids, rotated.row_ids);
        assert_eq!(rotated.lines, old.lines);
        fs::remove_file(&path).unwrap();
        assert!(read(&f.0, 600).unwrap().lines.is_empty());
    }
}

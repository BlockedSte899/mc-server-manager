use super::*;
use std::{cell::Cell, sync::atomic::Ordering};

fn entries(root: &Path) -> Vec<std::fs::DirEntry> {
    let mut entries = std::fs::read_dir(root)
        .unwrap()
        .map(Result::unwrap)
        .collect::<Vec<_>>();
    entries.sort_by_key(|e| e.file_name());
    entries
}
#[test]
fn bounded_enumeration_stops_before_excess_stat_and_later_entries() {
    let temp = tempfile::tempdir().unwrap();
    for name in ["a.jar", "b.jar"] {
        std::fs::write(temp.path().join(name), b"fixture").unwrap();
    }
    let cancel = AtomicBool::new(false);
    let exact = collect_artifacts(entries(temp.path()).into_iter().map(Ok), &cancel, 2).unwrap();
    assert_eq!(exact.len(), 2);
    // If the excess artifact were statted it would fail as a nonregular file;
    // count rejection must happen earlier. The later entry must not be visited.
    std::fs::create_dir(temp.path().join("c.jar")).unwrap();
    std::fs::write(temp.path().join("z.jar"), b"unvisited").unwrap();
    let visited = Cell::new(0);
    let iter = entries(temp.path()).into_iter().map(|entry| {
        visited.set(visited.get() + 1);
        Ok(entry)
    });
    assert_eq!(
        collect_artifacts(iter, &cancel, 2).unwrap_err(),
        "Too many export artifacts"
    );
    assert_eq!(visited.get(), 3);
    assert_eq!(
        std::fs::read(temp.path().join("z.jar")).unwrap(),
        b"unvisited"
    );
}
#[test]
fn irrelevant_entries_observe_enumeration_cancellation() {
    let temp = tempfile::tempdir().unwrap();
    for name in ["a.txt", "b.txt", "c.txt", "d.txt"] {
        std::fs::write(temp.path().join(name), b"irrelevant").unwrap();
    }
    let cancel = AtomicBool::new(false);
    let visited = Cell::new(0);
    let iter = entries(temp.path()).into_iter().map(|entry| {
        visited.set(visited.get() + 1);
        if visited.get() == 2 {
            cancel.store(true, Ordering::Release);
        }
        Ok(entry)
    });
    assert_eq!(
        collect_artifacts(iter, &cancel, 2).unwrap_err(),
        "Job cancelled"
    );
    assert_eq!(visited.get(), 2);
}

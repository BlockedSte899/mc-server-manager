//! Bounded logical-line diff and coalesced off-UI projection. Not a text history.
use crate::{ui_worker::LatestWorker, AppWindow, EditorModel};
use slint::ComponentHandle;
use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
};

#[derive(Clone, Debug, Default)]
pub struct Diff {
    pub added: usize,
    pub deleted: usize,
    pub changed: usize,
    pub approximate: bool,
    ranges: Vec<(usize, usize, &'static str)>,
}
impl Diff {
    pub fn count(&self) -> usize {
        self.added + self.deleted + self.changed
    }
    pub fn kind(&self, line: usize) -> &'static str {
        let i = self.ranges.partition_point(|r| r.0 <= line);
        if i > 0 && self.ranges[i - 1].1 >= line {
            self.ranges[i - 1].2
        } else {
            ""
        }
    }
    fn hunk(&mut self, a: usize, b: usize, start: usize, lines: usize) {
        let common = a.min(b);
        self.changed += common;
        self.deleted += a - common;
        self.added += b - common;
        if b > 0 {
            self.ranges.push((
                start + 1,
                start + b,
                if a > 0 { "changed" } else { "added" },
            ));
        } else if a > 0 {
            let line = (start + 1).min(lines.max(1));
            self.ranges.push((line, line, "deleted"));
        }
    }
}
/// Prefix/suffix + patience unique anchors (LIS), bounded256x256 gap LCS.
/// Large ambiguous gaps use a conservative hunk and explicitly set approximate.
pub fn diff(saved: &str, current: &str) -> Diff {
    if saved == current {
        return Diff::default();
    }
    fn count(s: &str) -> usize {
        if s.is_empty() {
            0
        } else {
            s.bytes().filter(|b| *b == b'\n').count() + 1
        }
    }
    let (an, bn) = (count(saved), count(current));
    if an.max(bn) > 200_000 {
        let prefix = saved
            .split('\n')
            .zip(current.split('\n'))
            .take_while(|(x, y)| x == y)
            .count()
            .min(an.min(bn));
        let suffix = saved
            .rsplit('\n')
            .zip(current.rsplit('\n'))
            .take(an.min(bn) - prefix)
            .take_while(|(x, y)| x == y)
            .count();
        let mut out = Diff::default();
        let (a, b) = (an - prefix - suffix, bn - prefix - suffix);
        out.approximate = a > 0 && b > 0;
        out.hunk(a, b, prefix, bn);
        return out;
    }
    fn lines(s: &str) -> Vec<&str> {
        if s.is_empty() {
            Vec::new()
        } else {
            s.split('\n').collect()
        }
    }
    let a = lines(saved);
    let b = lines(current);
    let mut out = Diff::default();
    compare(&a, &b, 0, 0, &mut out, b.len(), 0);
    out.ranges.sort_by_key(|r| r.0);
    let mut merged: Vec<(usize, usize, &'static str)> = Vec::new();
    for r in out.ranges.drain(..) {
        if let Some(last) = merged.last_mut() {
            if r.0 <= last.1 {
                last.1 = last.1.max(r.1);
                if last.2 != r.2 {
                    last.2 = "changed";
                }
                continue;
            }
            if last.2 == r.2 && r.0 == last.1 + 1 {
                last.1 = r.1;
                continue;
            }
        }
        merged.push(r);
    }
    out.ranges = merged;
    out
}
fn compare(
    a: &[&str],
    b: &[&str],
    ao: usize,
    bo: usize,
    out: &mut Diff,
    total: usize,
    depth: usize,
) {
    let prefix = a.iter().zip(b).take_while(|(x, y)| x == y).count();
    let a = &a[prefix..];
    let b = &b[prefix..];
    let ao = ao + prefix;
    let bo = bo + prefix;
    let suffix = a
        .iter()
        .rev()
        .zip(b.iter().rev())
        .take_while(|(x, y)| x == y)
        .count();
    let a = &a[..a.len() - suffix];
    let b = &b[..b.len() - suffix];
    if a.is_empty() || b.is_empty() {
        out.hunk(a.len(), b.len(), bo, total);
        return;
    }
    if a.len() <= 256 && b.len() <= 256 {
        let stride = b.len() + 1;
        let mut table = vec![0u16; (a.len() + 1) * stride];
        for i in (0..a.len()).rev() {
            for j in (0..b.len()).rev() {
                table[i * stride + j] = if a[i] == b[j] {
                    1 + table[(i + 1) * stride + j + 1]
                } else {
                    table[(i + 1) * stride + j].max(table[i * stride + j + 1])
                };
            }
        }
        let (mut i, mut j, mut ai, mut bj) = (0, 0, 0, 0);
        while i < a.len() && j < b.len() {
            if a[i] == b[j] {
                out.hunk(i - ai, j - bj, bo + bj, total);
                i += 1;
                j += 1;
                ai = i;
                bj = j;
            } else if table[(i + 1) * stride + j] >= table[i * stride + j + 1] {
                i += 1;
            } else {
                j += 1;
            }
        }
        out.hunk(a.len() - ai, b.len() - bj, bo + bj, total);
        return;
    }
    if depth >= 16 {
        out.approximate = true;
        out.hunk(a.len(), b.len(), bo, total);
        return;
    }
    let mut left = HashMap::new();
    let mut right = HashMap::new();
    for (i, line) in a.iter().enumerate() {
        left.entry(*line)
            .and_modify(|v: &mut Option<usize>| *v = None)
            .or_insert(Some(i));
    }
    for (i, line) in b.iter().enumerate() {
        right
            .entry(*line)
            .and_modify(|v: &mut Option<usize>| *v = None)
            .or_insert(Some(i));
    }
    let pairs = a
        .iter()
        .enumerate()
        .filter_map(|(i, line)| {
            if left.get(line) == Some(&Some(i)) {
                right.get(line).copied().flatten().map(|j| (i, j))
            } else {
                None
            }
        })
        .collect::<Vec<_>>();
    let mut tails: Vec<usize> = Vec::new();
    let mut previous = vec![None; pairs.len()];
    for (i, pair) in pairs.iter().enumerate() {
        let slot = tails.partition_point(|p| pairs[*p].1 < pair.1);
        if slot > 0 {
            previous[i] = Some(tails[slot - 1]);
        }
        if slot == tails.len() {
            tails.push(i);
        } else {
            tails[slot] = i;
        }
    }
    let mut anchors = Vec::new();
    let mut at = tails.last().copied();
    while let Some(i) = at {
        anchors.push(pairs[i]);
        at = previous[i];
    }
    anchors.reverse();
    if anchors.is_empty() {
        out.approximate = true;
        out.hunk(a.len(), b.len(), bo, total);
        return;
    }
    // Do not retain ancestor hash tables while descending into bounded gaps.
    drop(left);
    drop(right);
    drop(pairs);
    drop(previous);
    drop(tails);
    let (mut ai, mut bj) = (0, 0);
    for (i, j) in anchors {
        compare(
            &a[ai..i],
            &b[bj..j],
            ao + ai,
            bo + bj,
            out,
            total,
            depth + 1,
        );
        ai = i + 1;
        bj = j + 1;
    }
    compare(&a[ai..], &b[bj..], ao + ai, bo + bj, out, total, depth + 1);
}

struct Job {
    saved: slint::SharedString,
    text: slint::SharedString,
}
/// Keep this guard alive alongside the window/controller. Drop cancels the worker.
#[derive(Clone)]
pub struct AnalysisHandle {
    _lifetime: Arc<AnalysisLifetime>,
}
struct AnalysisLifetime {
    worker: LatestWorker<Job>,
}
impl Drop for AnalysisLifetime {
    fn drop(&mut self) {
        self.worker.shutdown();
    }
}
pub fn connect(app: &AppWindow) -> Option<AnalysisHandle> {
    let state = Arc::new(Mutex::new(Diff::default()));
    let weak = app.as_weak();
    let result = state.clone();
    let worker = LatestWorker::new("editor-lines", move |serial, job: Job, ctx| {
        let analysis = diff(&job.saved, &job.text);
        if !ctx.current(serial) {
            return;
        }
        let weak = weak.clone();
        let result = result.clone();
        ctx.deliver(serial, move || {
            if let Some(app) = weak.upgrade() {
                let m = app.global::<EditorModel>();
                m.set_changed_count(analysis.count().min(i32::MAX as usize) as i32);
                m.set_added_count(analysis.added.min(i32::MAX as usize) as i32);
                m.set_deleted_count(analysis.deleted.min(i32::MAX as usize) as i32);
                m.set_diff_approximate(analysis.approximate);
                *result
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner) = analysis;
                m.set_analysis_revision(m.get_analysis_revision().wrapping_add(1));
                m.set_analysis_pending(false);
            }
        });
    });
    app.global::<EditorModel>()
        .set_analysis_available(worker.is_ok());
    let worker = worker.ok()?;
    let weak = app.as_weak();
    let submit = worker.clone();
    let marks = state.clone();
    app.global::<EditorModel>().on_analyze(move || {
        let Some(app) = weak.upgrade() else { return };
        let m = app.global::<EditorModel>();
        *marks
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Diff::default();
        m.set_changed_count(0);
        m.set_added_count(0);
        m.set_deleted_count(0);
        m.set_diff_approximate(false);
        m.set_analysis_revision(m.get_analysis_revision().wrapping_add(1));
        if !m.get_open() || !m.get_ready() || m.get_loading() {
            submit.cancel();
            m.set_analysis_pending(false);
            return;
        }
        let text = m.get_content();
        let saved = m.get_saved_content();
        if text == saved {
            submit.cancel();
            m.set_analysis_pending(false);
            return;
        }
        m.set_analysis_pending(true);
        submit.submit(Job { saved, text });
    });
    app.global::<EditorModel>().on_line_kind(move |line, _| {
        state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .kind(line.max(1) as usize)
            .into()
    });
    Some(AnalysisHandle {
        _lifetime: Arc::new(AnalysisLifetime { worker }),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn logical_diff_hunks_shift_repeats_revert_crlf_and_eof() {
        let d = diff("a\nb\nc\nd", "new\na\nb\nC\nd");
        assert_eq!((d.added, d.changed, d.deleted), (1, 1, 0));
        assert_eq!(d.kind(1), "added");
        assert_eq!(d.kind(4), "changed");
        assert_eq!(d.kind(3), "");
        let d = diff("a\nx\nx\nb\nc", "a\nx\nb\nC");
        assert_eq!(d.count(), 2);
        assert_eq!(d.deleted, 1);
        assert_eq!(diff("", "").count(), 0);
        let d = diff("a\nb", "");
        assert_eq!(d.deleted, 2);
        assert_eq!(d.kind(1), "deleted");
        assert_eq!(diff("a\n", "a").deleted, 1);
        assert_eq!(diff("a", "a\n").added, 1);
        assert_eq!(diff("é\r\n世界\r\n", "é\r\n世界\r\n").count(), 0);
        assert_eq!(diff("é\r\n世界", "é\n世界").changed, 1);
        assert_eq!(diff("a\n", "a\n").count(), 0);
    }
    #[test]
    fn bounded_large_unique_and_ambiguous() {
        let before = (0..100_000)
            .map(|i| format!("key{i}=value\n"))
            .collect::<String>();
        let after = format!(
            "new=true\n{}",
            before.replace("key50000=value", "key50000=edit")
        );
        let now = std::time::Instant::now();
        let d = diff(&before, &after);
        assert_eq!(d.count(), 2);
        assert!(!d.approximate);
        eprintln!(
            "100k-line diff {:?}, {} compressed ranges",
            now.elapsed(),
            d.ranges.len()
        );
        let a = format!("a\n{}z", "x\n".repeat(10_000));
        let b = format!("b\n{}y", "q\n".repeat(10_000));
        assert!(diff(&a, &b).approximate);
        let many = "x\n".repeat(400_000);
        let d = diff(&many, &format!("added\n{many}"));
        assert_eq!(d.added, 1);
        assert!(!d.approximate);
    }
}

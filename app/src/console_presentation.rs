//! A bounded coalescing projection, not a second console service. Existing
//!8000-line sequence/ring/search state remains authoritative. Native read-only
//! page pin protects native selection without pausing live publication.
use crate::paged_presentation::{project, update_slots, Job, Pin, Slot};
use crate::{ui_worker::LatestWorker, AppWindow, ConsoleModel, ConsolePage, LogsModel};
use slint::{ComponentHandle, Model, SharedString};
use std::{
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
    time::Duration,
};
pub const PAGE_ROWS: usize = 200;
pub const PAGE_BYTES: usize = 32 * 1024;
// A viewport full of single-row 32KiB records would defeat the aggregate
// shaping bound despite each page being individually bounded.
pub const RECORD_FRAGMENT_BYTES: usize = 2048;

fn fragment_end(text: &str) -> usize {
    let mut end = text.len().min(RECORD_FRAGMENT_BYTES);
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    end
}

#[cfg(test)]
fn row_offsets(lines: &[SharedString]) -> Vec<i32> {
    let mut total = 0;
    lines
        .iter()
        .map(|line| {
            let offset = total;
            let mut rest = line.as_str();
            total += 1;
            while rest.len() > RECORD_FRAGMENT_BYTES {
                rest = &rest[fragment_end(rest)..];
                total += 1;
            }
            offset
        })
        .collect()
}

// Resolve against the viewport AT DELIVERY, not submission: wheel/navigation
// may have moved it while the worker was busy. Typed fragment keys avoid both
// duplicate-text matching and collisions with source IDs containing suffixes.
fn removed_rows(old: &[Slot], new: &[Slot], viewport_y: f32) -> i32 {
    use std::collections::HashMap;
    let positions = new
        .iter()
        .flat_map(|s| {
            s.keys
                .iter()
                .enumerate()
                .map(|(i, k)| (k, s.page.first_row + i as i32))
        })
        .collect::<HashMap<_, _>>();
    let mut previous = vec![None; old.iter().map(|s| s.keys.len()).sum()];
    for slot in old {
        for (i, key) in slot.keys.iter().enumerate() {
            previous[slot.page.first_row as usize + i] = Some(key);
        }
    }
    if previous.is_empty() {
        return 0;
    }
    let anchor = (((-viewport_y - 8.) / 20.).floor().max(0.) as usize).min(previous.len() - 1);
    // First surviving successor clamps an evicted anchor to the new live head,
    // not to a detached historical pin. If no successor survives, the nearest
    // surviving predecessor defines the insertion boundary (after the pin).
    let next = previous[anchor..]
        .iter()
        .flatten()
        .find_map(|key| positions.get(key).copied())
        .or_else(|| {
            previous[..anchor]
                .iter()
                .rev()
                .flatten()
                .find_map(|key| positions.get(key).map(|row| row + 1))
        })
        .unwrap_or(0)
        .min(positions.len().saturating_sub(1) as i32);
    anchor as i32 - next
}

/// Oversized records use byte-exact, UTF8-safe visual continuation rows. Only
/// actual source record boundaries add LF; fragments live in separate pages.
pub fn pages(lines: &[SharedString]) -> (Vec<ConsolePage>, Vec<SharedString>) {
    let mut pages = Vec::new();
    let mut tones = Vec::new();
    let mut text = String::new();
    let mut rows = 0;
    let flush =
        |pages: &mut Vec<ConsolePage>, text: &mut String, rows: &mut usize, total: usize| {
            if *rows > 0 {
                pages.push(ConsolePage {
                    text: std::mem::take(text).into(),
                    first_row: (total - *rows) as i32,
                    rows: *rows as i32,
                    continuation: false,
                    ..Default::default()
                });
                *rows = 0;
            }
        };
    for line in lines {
        let kind = SharedString::from(severity(line));
        if line.len() > RECORD_FRAGMENT_BYTES {
            flush(&mut pages, &mut text, &mut rows, tones.len());
            let mut rest = line.as_str();
            let mut continuation = false;
            while !rest.is_empty() {
                let end = fragment_end(rest);
                pages.push(ConsolePage {
                    text: rest[..end].into(),
                    first_row: tones.len() as i32,
                    rows: 1,
                    continuation,
                    ..Default::default()
                });
                tones.push(kind.clone());
                rest = &rest[end..];
                continuation = true;
            }
        } else {
            if rows == PAGE_ROWS || text.len() + usize::from(rows > 0) + line.len() > PAGE_BYTES {
                flush(&mut pages, &mut text, &mut rows, tones.len());
            }
            if rows > 0 {
                text.push('\n');
            }
            text.push_str(line);
            rows += 1;
            tones.push(kind);
        }
    }
    flush(&mut pages, &mut text, &mut rows, tones.len());
    (pages, tones)
}
pub struct Presentation {
    _timer: slint::Timer,
    worker: LatestWorker<Job>,
}
impl Drop for Presentation {
    fn drop(&mut self) {
        self.worker.shutdown();
    }
}
pub fn severity(line: &str) -> &'static str {
    let mut rest = line.trim_start();
    for _ in 0..3 {
        let Some(inner) = rest.strip_prefix('[') else {
            return "";
        };
        let Some((prefix, tail)) = inner.split_once(']') else {
            return "";
        };
        if prefix.contains("://") {
            return "";
        }
        let token = prefix.rsplit(['/', ' ']).next().unwrap_or("");
        let kind = match token {
            "INFO" => "info",
            "WARN" | "WARNING" => "warn",
            "ERROR" | "SEVERE" => "error",
            _ => "",
        };
        if !kind.is_empty() {
            return if tail.starts_with(':') || tail.starts_with(' ') {
                kind
            } else {
                ""
            };
        }
        rest = tail.trim_start();
    }
    ""
}
// The two globals deliberately have independent workers, pins, page models and
// dirty bits. This macro is an adapter, not two implementations of projection.
macro_rules! connect_channel {
    ($name:ident, $model:ident, $tab:literal) => {
        pub fn $name(app: &AppWindow) -> Option<Presentation> {
            let dirty = Arc::new(AtomicBool::new(true));
            let published = Arc::new(Mutex::new(Vec::<Slot>::new()));
            let page_model = std::rc::Rc::new(slint::VecModel::<ConsolePage>::default());
            app.global::<$model>().set_pages(page_model.into());
            let weak = app.as_weak();
            let retry = dirty.clone();
            let metadata = published.clone();
            let worker = LatestWorker::new("console-text", move |serial, job: Job, ctx| {
                let output = project(&job);
                let weak = weak.clone();
                let retry = retry.clone();
                let metadata = metadata.clone();
                ctx.deliver(serial, move || {
                    if let Some(app) = weak.upgrade() {
                        if !app.global::<crate::DesktopModel>().get_window_visible()
                            || !app.window().is_visible()
                        {
                            retry.store(true, Ordering::Release);
                            return;
                        }
                        let m = app.global::<$model>();
                        if app.global::<crate::ServerView>().get_server_id() != job.server
                            || m.get_source_server() != job.server
                        {
                            return;
                        }
                        if m.get_pinned_page() != job.pin.as_ref().map_or(-1, |p| p.index as i32) {
                            retry.store(true, Ordering::Release);
                            return;
                        }
                        let publication_y = m.get_viewport_y();
                        let removed = removed_rows(
                            &metadata
                                .lock()
                                .unwrap_or_else(std::sync::PoisonError::into_inner),
                            &output.slots,
                            publication_y,
                        );
                        // Capture BEFORE extent changes can clamp ScrollView's old y.
                        m.set_publication_y(publication_y);
                        m.set_removed_visual_rows(removed);
                        m.set_display_row_ids(slint::ModelRc::new(slint::VecModel::from(
                            output.ids,
                        )));
                        m.set_display_row_offsets(slint::ModelRc::new(slint::VecModel::from(
                            output.offsets,
                        )));
                        m.set_display_text(output.text);
                        m.set_frozen_source(slint::ModelRc::new(slint::VecModel::from(job.source)));
                        m.set_display_count(job.lines.len() as i32);
                        m.set_visual_rows(output.tones.len() as i32);
                        if let Some(model) = m
                            .get_pages()
                            .as_any()
                            .downcast_ref::<slint::VecModel<ConsolePage>>()
                        {
                            update_slots(model, &output.slots, job.pin.as_ref().map(|p| p.index));
                        }
                        m.set_display_tones(slint::ModelRc::new(slint::VecModel::from(
                            output.tones,
                        )));
                        *metadata
                            .lock()
                            .unwrap_or_else(std::sync::PoisonError::into_inner) = output.slots;
                        // Apply displacement in THIS delivery transaction. Slint
                        // changed handlers are deferred; restoring a captured y
                        // there can overwrite a later wheel/navigation, and may
                        // not have run before the next source is submitted.
                        // The viewer clamps the current position to its actual
                        // extent; it never replays this publication's old y.
                        if !m.get_following() {
                            m.set_viewport_y(publication_y + removed as f32 * 20.);
                        }
                        m.set_display_revision(m.get_display_revision().wrapping_add(1));
                    }
                });
            });
            app.global::<$model>()
                .set_presentation_available(worker.is_ok());
            let worker = worker.ok()?;
            let weak = app.as_weak();
            app.global::<$model>().on_copy_all(move || {
                if let Some(app) = weak.upgrade() {
                    let m = app.global::<$model>();
                    if m.get_source_server() != app.global::<crate::ServerView>().get_server_id() {
                        return;
                    }
                    let rows = m.get_source_lines().iter().collect::<Vec<_>>();
                    app.invoke_copy_text(
                        rows.iter()
                            .map(|s| s.as_str())
                            .collect::<Vec<_>>()
                            .join("\n")
                            .into(),
                    );
                }
            });
            let pending = dirty.clone();
            app.global::<$model>().on_present(move || {
                pending.store(true, Ordering::Release);
            });
            let weak = app.as_weak();
            let pending = dirty.clone();
            let cancel = worker.clone();
            let reset_metadata = published.clone();
            app.global::<$model>().on_reset_output(move || {
                cancel.cancel();
                pending.store(true, Ordering::Release);
                reset_metadata
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .clear();
                if let Some(app) = weak.upgrade() {
                    let m = app.global::<$model>();
                    m.set_pinned_page(-1);
                    m.set_selection_held(false);
                    m.set_removed_visual_rows(0);
                    m.set_publication_y(0.);
                    m.set_display_row_ids(Default::default());
                    m.set_display_row_offsets(Default::default());
                    m.set_frozen_source(Default::default());
                    m.set_display_text("".into());
                    m.set_display_tones(Default::default());
                    m.set_display_count(0);
                    m.set_pages(slint::ModelRc::new(
                        slint::VecModel::<ConsolePage>::default(),
                    ));
                    m.set_visual_rows(0);
                    m.set_display_revision(m.get_display_revision().wrapping_add(1));
                    m.set_following(true);
                }
            });
            let weak = app.as_weak();
            let cancel = worker.clone();
            let pending = dirty.clone();
            app.global::<$model>().on_suspend_output(move || {
                cancel.cancel(); // retires queued deliveries, including hide/show ABA
                pending.store(true, Ordering::Release);
                if let Some(app) = weak.upgrade() {
                    let m = app.global::<$model>();
                    // A manual viewport/native selection can contain historical
                    // text no longer in the bounded ring. It is NOT disposable.
                    if disposable(
                        m.get_following(),
                        m.get_selection_held(),
                        m.get_pinned_page(),
                    ) {
                        m.invoke_reset_output();
                    }
                }
            });
            let timer = slint::Timer::default();
            let weak = app.as_weak();
            let submit = worker.clone();
            timer.start(
                slint::TimerMode::Repeated,
                Duration::from_millis(350),
                move || {
                    let Some(app) = weak.upgrade() else { return };
                    if !app.global::<crate::DesktopModel>().get_window_visible()
                        || !app.window().is_visible()
                        || app.global::<crate::Nav>().get_current_screen() != "server"
                        || app.global::<crate::ServerView>().get_active_tab() != $tab
                    {
                        return;
                    }
                    let m = app.global::<$model>();
                    if m.get_source_server() != app.global::<crate::ServerView>().get_server_id() {
                        return;
                    }
                    if dirty.swap(false, Ordering::AcqRel) {
                        let limit = if $tab == "console" {
                            crate::services::console::CAPACITY
                        } else {
                            usize::MAX
                        };
                        let pin = usize::try_from(m.get_pinned_page()).ok().and_then(|index| {
                            published
                                .lock()
                                .unwrap_or_else(std::sync::PoisonError::into_inner)
                                .get(index)
                                .cloned()
                                .map(|slot| Pin { index, slot })
                        });
                        submit.submit(Job {
                            lines: m.get_lines().iter().take(limit).collect(),
                            source: m.get_source_lines().iter().take(limit).collect(),
                            server: m.get_source_server(),
                            ids: m.get_source_row_ids().iter().take(limit).collect(),
                            pin,
                        });
                    }
                },
            );
            Some(Presentation {
                _timer: timer,
                worker,
            })
        }
    };
}
connect_channel!(connect, ConsoleModel, "console");
connect_channel!(connect_logs, LogsModel, "logs");
fn disposable(following: bool, selection_held: bool, pinned_page: i32) -> bool {
    following && !selection_held && pinned_page < 0
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_reconstructable_following_pages_are_disposable() {
        assert!(disposable(true, false, -1));
        assert!(!disposable(false, false, -1));
        assert!(!disposable(true, true, -1));
        assert!(!disposable(true, false, 0));
    }
    #[test]
    fn identity_anchor_counts_oversize_visual_rows_not_text_overlap() {
        let lines = vec![
            SharedString::from("Ж".repeat(2050)),
            "same".into(),
            "same".into(),
        ];
        let offsets = row_offsets(&lines);
        assert_eq!(offsets, vec![0, 3, 4]);
        assert_eq!(pages(&lines).1.len(), 5);
        let job = Job {
            lines,
            source: vec![],
            server: "s".into(),
            ids: vec!["a".into(), "b".into(), "c".into()],
            pin: None,
        };
        let old = project(&job);
        let new = project(&Job {
            lines: job.lines[1..].to_vec(),
            ids: job.ids[1..].to_vec(),
            ..job
        });
        assert_eq!(removed_rows(&old.slots, &new.slots, -75.), 3);
        // Fragment zero was evicted: clamp to the first surviving row.
        assert_eq!(removed_rows(&old.slots, &new.slots, -15.), 0);
        assert_eq!(removed_rows(&old.slots, &old.slots, -95.), 0);
    }
    fn reconstructed(pages: &[ConsolePage]) -> String {
        let mut output = String::new();
        for (i, page) in pages.iter().enumerate() {
            if i > 0 && !page.continuation {
                output.push('\n');
            }
            output.push_str(&page.text);
        }
        output
    }
    #[test]
    fn fragment_anchor_suffix_collision_pin_and_empty_clamp() {
        let mut job = Job {
            lines: vec![
                "pin".into(),
                "Ж".repeat(2050).into(),
                "same".into(),
                "same".into(),
            ],
            source: vec![],
            server: "s".into(),
            ids: vec!["pin".into(), "a".into(), "a:fragment:1".into(), "b".into()],
            pin: None,
        };
        let initial = project(&job);
        job.pin = Some(Pin {
            index: 0,
            slot: initial.slots[0].clone(),
        });
        job.lines.remove(0);
        job.ids.remove(0);
        let old = project(&job);
        assert_eq!(removed_rows(&old.slots, &old.slots, -55.), 0);
        job.lines.remove(0);
        job.ids.remove(0);
        let new = project(&job);
        // Evicted fragment1 must NOT match source ID "a:fragment:1".
        // Clamp at the first surviving successor (new row1): old row2-new row1.
        assert_eq!(removed_rows(&old.slots, &new.slots, -55.), 1);
        assert_eq!(removed_rows(&old.slots, &new.slots, -95.), 3);
        assert_eq!(removed_rows(&old.slots, &new.slots, -15.), 0);
        assert_eq!(removed_rows(&old.slots, &[], -95.), 4);
        assert_eq!(removed_rows(&[], &new.slots, -95.), 0);
    }
    #[test]
    fn pages_have_exact_boundaries_extent_and_duplicates() {
        let lines = (0..8000)
            .map(|i| SharedString::from(format!("[INFO] row {i} Ω Привет")))
            .collect::<Vec<_>>();
        let (built, tones) = pages(&lines);
        assert_eq!(built.len(), 40);
        assert_eq!(tones.len(), 8000);
        for (index, page) in built.iter().enumerate() {
            assert_eq!(page.rows, 200);
            assert_eq!(page.first_row, (index * 200) as i32);
            assert_eq!(page.text.split('\n').count(), 200);
            assert!(!page.text.ends_with('\n'));
            assert!(page.text.len() <= PAGE_BYTES);
        }
        assert!(built[0].text.ends_with("row 199 Ω Привет"));
        assert!(built[1]
            .text
            .starts_with("[INFO] row 200 Ω Привет\n[INFO] row 201"));
        assert!(built.last().unwrap().text.ends_with("row 7999 Ω Привет"));
        assert_eq!(
            reconstructed(&built),
            lines
                .iter()
                .map(|s| s.as_str())
                .collect::<Vec<_>>()
                .join("\n")
        );
        let repeated = vec![SharedString::from("same Ω"); 8000];
        assert_eq!(
            reconstructed(&pages(&repeated).0),
            vec!["same Ω"; 8000].join("\n")
        );
    }
    #[test]
    fn byte_budget_single_oversized_records_preserve_every_utf8_byte() {
        for record in ["x".repeat(1_000_000), "αЖ🦀".repeat(140_000)] {
            let lines = vec![
                "[INFO] before".into(),
                format!("[WARN] {record}").into(),
                "".into(),
                "after".into(),
            ];
            let (built, tones) = pages(&lines);
            assert_eq!(
                reconstructed(&built),
                lines
                    .iter()
                    .map(|s| s.as_str())
                    .collect::<Vec<_>>()
                    .join("\n")
            );
            assert!(built
                .iter()
                .all(|p| p.text.len() <= PAGE_BYTES && p.rows <= PAGE_ROWS as i32));
            assert!(built.iter().any(|p| p.continuation));
            assert_eq!(tones[0], "info");
            assert!(tones[1..tones.len() - 2].iter().all(|s| s == "warn"));
            assert_eq!(
                built.iter().map(|p| p.rows as usize).sum::<usize>(),
                tones.len()
            );
            for pair in built.windows(2) {
                assert_eq!(pair[0].first_row + pair[0].rows, pair[1].first_row);
            }
        }
    }
    #[test]
    fn byte_budget_applies_before_row_limit() {
        let lines = vec![SharedString::from("Ω".repeat(900)); 201];
        let (built, _) = pages(&lines);
        assert!(built.len() > 2);
        assert!(built
            .iter()
            .all(|p| p.text.len() <= PAGE_BYTES && p.rows <= 200));
        assert_eq!(
            reconstructed(&built),
            lines
                .iter()
                .map(|s| s.as_str())
                .collect::<Vec<_>>()
                .join("\n")
        );
    }
    #[test]
    fn anchored_levels_not_message_keywords() {
        for (s, k) in [
            ("[12:00:00] [Server thread/INFO]: Ready", "info"),
            ("[12:00:00 WARN]: Watch 世界", "warn"),
            ("[main/ERROR]: failed", "error"),
            ("[WARNING] Hello", "warn"),
            ("[SEVERE]: no", "error"),
            ("message contains ERROR and [INFO]", ""),
            ("[12:00:00] [main/INFO]: URL /ERROR", "info"),
            ("[URL/ERROR]suffix", ""),
            ("https://ERROR.test", ""),
            ("\u{0416}[INFO] x", ""),
            ("[thread] message [ERROR] x", ""),
        ] {
            assert_eq!(severity(s), k, "{s}");
        }
    }
    #[test]
    fn projection_8000_repeated_unicode_lines() {
        let lines = vec!["[main/INFO]: одинаковые Ω 世界"; 8000];
        let now = std::time::Instant::now();
        let text = lines.join("\n");
        let tones = lines.iter().map(|s| severity(s)).collect::<Vec<_>>();
        assert_eq!(text.split('\n').count(), 8000);
        assert_eq!(tones.len(), 8000);
        assert!(tones.iter().all(|s| *s == "info"));
        eprintln!(
            "8000-line console join+severity {:?}, {} bytes",
            now.elapsed(),
            text.len()
        );
    }
}

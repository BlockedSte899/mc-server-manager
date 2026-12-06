//! Shared immutable-page projection. Focus pins ONE native row in a stable
//! VecModel; it never pauses either source or publication.
use crate::{
    console_presentation::{pages, PAGE_BYTES, PAGE_ROWS, RECORD_FRAGMENT_BYTES},
    ConsolePage,
};
use slint::{Model, SharedString, VecModel};
use std::collections::HashSet;

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) struct Key(pub SharedString, pub usize);
#[derive(Clone, Default)]
pub(crate) struct Slot {
    pub page: ConsolePage,
    pub keys: Vec<Key>,
    pub tones: Vec<SharedString>,
}
#[derive(Clone)]
pub(crate) struct Pin {
    pub index: usize,
    pub slot: Slot,
}
pub(crate) struct Job {
    pub lines: Vec<SharedString>,
    pub source: Vec<SharedString>,
    pub server: SharedString,
    pub ids: Vec<SharedString>,
    pub pin: Option<Pin>,
}
pub(crate) struct Output {
    pub slots: Vec<Slot>,
    pub tones: Vec<SharedString>,
    pub ids: Vec<SharedString>,
    pub offsets: Vec<i32>,
    pub text: SharedString,
}

// Keys identify visual fragments, not content. Equal messages remain distinct.
// Splitting the live segments at the pinned range lets a partially filled last
// page remain immutable while new records immediately form a following page.
pub(crate) fn project(job: &Job) -> Output {
    let (built, original_tones) = pages(&job.lines);
    let mut keys = Vec::with_capacity(original_tones.len());
    for (i, line) in job.lines.iter().enumerate() {
        let id = job
            .ids
            .get(i)
            .cloned()
            .unwrap_or_else(|| format!("legacy:{i}").into());
        let mut rest = line.as_str();
        let mut fragment = 0;
        loop {
            keys.push(Key(id.clone(), fragment));
            if rest.len() <= RECORD_FRAGMENT_BYTES {
                break;
            }
            let mut end = RECORD_FRAGMENT_BYTES;
            while !rest.is_char_boundary(end) {
                end -= 1;
            }
            rest = &rest[end..];
            fragment += 1;
        }
    }
    let pinned: HashSet<_> = job
        .pin
        .as_ref()
        .map(|p| p.slot.keys.iter().cloned().collect())
        .unwrap_or_default();
    let first_pin = keys.iter().position(|k| pinned.contains(k));
    let mut ordered = Vec::new();
    let mut pending = Slot::default();
    let flush = |pending: &mut Slot, ordered: &mut Vec<Slot>| {
        if pending.page.rows > 0 {
            ordered.push(std::mem::take(pending));
        }
    };
    if let Some(pin) = job.pin.as_ref().filter(|_| first_pin.is_none()) {
        ordered.push(pin.slot.clone());
    }
    let mut row = 0;
    for page in built {
        // Oversized fragments contain no LF (clean records have no literal LF).
        for text in page.text.split('\n') {
            if first_pin == Some(row) {
                flush(&mut pending, &mut ordered);
                if let Some(pin) = &job.pin {
                    ordered.push(pin.slot.clone());
                }
            }
            if !pinned.contains(&keys[row]) {
                let isolated =
                    page.rows == 1 && (page.continuation || text.len() >= RECORD_FRAGMENT_BYTES);
                if isolated
                    || pending.page.rows == PAGE_ROWS as i32
                    || pending.page.text.len() + text.len() + usize::from(pending.page.rows > 0)
                        > PAGE_BYTES
                {
                    flush(&mut pending, &mut ordered);
                }
                if pending.page.rows > 0 {
                    pending.page.text += "\n";
                } else {
                    pending.page.continuation = page.continuation;
                }
                pending.page.text += text;
                pending.page.rows += 1;
                pending.keys.push(keys[row].clone());
                pending.tones.push(original_tones[row].clone());
                if isolated {
                    flush(&mut pending, &mut ordered);
                }
            }
            row += 1;
        }
    }
    flush(&mut pending, &mut ordered);
    let mut tones = Vec::new();
    let mut ids = Vec::new();
    let mut offsets = Vec::new();
    for slot in &mut ordered {
        slot.page.first_row = tones.len() as i32;
        for (i, key) in slot.keys.iter().enumerate() {
            // Visual fragment keys also provide exact eviction anchors.
            ids.push(if key.1 == 0 {
                key.0.clone()
            } else {
                format!("{}:fragment:{}", key.0, key.1).into()
            });
            offsets.push(slot.page.first_row + i as i32);
        }
        tones.extend(slot.tones.iter().cloned());
    }
    // Keep the selected repeater row at exactly the original index. Only other
    // slots are recycled; replacing ModelRc/set_vec would destroy native selection.
    if let Some(pin) = &job.pin {
        if let Some(position) = ordered.iter().position(|s| s.keys == pin.slot.keys) {
            let selected = ordered.remove(position);
            let count = (ordered.len() + 1).max(pin.index + 1);
            let mut slots = vec![Slot::default(); count];
            slots[pin.index] = selected;
            let free = (0..count).filter(|i| *i != pin.index);
            for (index, slot) in free.zip(ordered) {
                slots[index] = slot;
            }
            ordered = slots;
        }
    }
    let mut indices = (0..ordered.len())
        .filter(|i| ordered[*i].page.rows > 0)
        .collect::<Vec<_>>();
    indices.sort_unstable_by_key(|i| ordered[*i].page.first_row);
    for (position, index) in indices.iter().enumerate() {
        let page = &mut ordered[*index].page;
        page.first_slot = indices[0] as i32;
        page.last_slot = indices[indices.len() - 1] as i32;
        page.previous_slot = indices[position.saturating_sub(1)] as i32;
        page.next_slot = indices[(position + 1).min(indices.len() - 1)] as i32;
    }
    Output {
        slots: ordered,
        tones,
        ids,
        offsets,
        text: job
            .lines
            .iter()
            .map(|s| s.as_str())
            .collect::<Vec<_>>()
            .join("\n")
            .into(),
    }
}

pub(crate) fn update_slots(model: &VecModel<ConsolePage>, slots: &[Slot], pin: Option<usize>) {
    // Never remove/insert before a selected row. RowChanged updates bindings in
    // place; do not notify its unchanged text (native caret/anchor stay native).
    for (i, slot) in slots.iter().enumerate() {
        if i >= model.row_count() {
            model.push(slot.page.clone());
        } else if Some(i) != pin || model.row_data(i).is_some_and(|old| old != slot.page) {
            model.set_row_data(i, slot.page.clone());
        }
    }
    while model.row_count() > slots.len() {
        model.remove(model.row_count() - 1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn job(first: usize, end: usize) -> Job {
        Job {
            lines: (first..end).map(|_| "same Ω".into()).collect(),
            source: Vec::new(),
            server: "s".into(),
            ids: (first..end).map(|i| i.to_string().into()).collect(),
            pin: None,
        }
    }
    fn ordered(output: &Output) -> Vec<&Slot> {
        let mut v = output
            .slots
            .iter()
            .filter(|s| s.page.rows > 0)
            .collect::<Vec<_>>();
        v.sort_by_key(|s| s.page.first_row);
        v
    }
    #[test]
    fn immutable_partial_tail_pin_adds_suffix_without_duplicate_or_missing_ids() {
        let initial = project(&job(0, 199));
        let mut next = job(0, 202);
        next.pin = Some(Pin {
            index: 0,
            slot: initial.slots[0].clone(),
        });
        let output = project(&next);
        assert_eq!(output.slots[0].page.text, initial.slots[0].page.text);
        assert_eq!(output.slots[0].page.rows, 199);
        assert_eq!(output.slots[1].page.first_row, 199);
        assert_eq!(
            output.ids,
            (0..202)
                .map(|i| SharedString::from(i.to_string()))
                .collect::<Vec<_>>()
        );
    }
    #[test]
    fn one_pin_survives_entire_ring_and_days_of_slot_recycling() {
        let initial = project(&job(0, 8000));
        let pin = Pin {
            index: 39,
            slot: initial.slots[39].clone(),
        };
        for first in [1, 199, 200, 7801, 8000, 90000, 900000] {
            let mut input = job(first, first + 8000);
            input.pin = Some(pin.clone());
            let output = project(&input);
            assert!(output.slots.len() <= 41);
            assert_eq!(output.slots[39].page.text, pin.slot.page.text);
            let all = ordered(&output)
                .into_iter()
                .flat_map(|s| s.keys.iter().cloned())
                .collect::<Vec<_>>();
            assert_eq!(all.iter().collect::<HashSet<_>>().len(), all.len());
            assert!(all.contains(&Key((first + 7999).to_string().into(), 0)));
            assert!(output.tones.len() <= 8200);
            for pair in ordered(&output).windows(2) {
                assert_eq!(
                    pair[0].page.first_row + pair[0].page.rows,
                    pair[1].page.first_row
                );
            }
        }
    }
    #[test]
    fn oversized_unicode_fragment_pin_is_bounded_and_byte_exact() {
        let mut input = job(0, 3);
        input.lines[1] = "αЖ🦀".repeat(9000).into();
        let original = project(&input);
        input.pin = Some(Pin {
            index: 2,
            slot: original.slots[2].clone(),
        });
        input.lines.push("new tail".into());
        input.ids.push("3".into());
        let output = project(&input);
        let mut text = String::new();
        for (i, slot) in ordered(&output).into_iter().enumerate() {
            if i > 0 && !slot.page.continuation {
                text.push('\n');
            }
            text.push_str(&slot.page.text);
            assert!(slot.page.text.len() <= PAGE_BYTES);
            assert!(slot.page.rows <= 200);
        }
        assert_eq!(
            text,
            input
                .lines
                .iter()
                .map(|s| s.as_str())
                .collect::<Vec<_>>()
                .join("\n")
        );
    }
}

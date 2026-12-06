//! Bounded, deterministic Players pages. No IO, HTTP, process or disk writes.
use crate::{AppWindow, OnlinePlayer, PlayersModel};
use slint::{ComponentHandle, Model, ModelRc, SharedString, VecModel};
use std::collections::BTreeMap;

pub const PAGE_SIZE: usize = 32;
pub const PAGES: [&str; 5] = ["online", "ops", "whitelist", "banned", "ips"];

pub fn sorted_names(names: impl IntoIterator<Item = String>) -> Vec<String> {
    let mut unique = BTreeMap::new();
    for name in names {
        unique.entry(name.to_ascii_lowercase()).or_insert(name);
    }
    unique.into_values().collect()
}
fn strings(model: ModelRc<SharedString>) -> Vec<String> {
    model.iter().map(|s| s.to_string()).collect()
}
pub fn entries(app: &AppWindow, page: &str) -> Vec<String> {
    let m = app.global::<PlayersModel>();
    sorted_names(match page {
        "ops" => strings(m.get_ops()),
        "whitelist" => strings(m.get_whitelist()),
        "banned" => strings(m.get_banned()),
        "ips" => strings(m.get_banned_ips()),
        _ => m.get_online().iter().map(|r| r.name.to_string()).collect(),
    })
}
pub fn candidates(app: &AppWindow) -> Vec<String> {
    let m = app.global::<PlayersModel>();
    let mut names = entries(app, "online");
    if m.get_active_page() != "ips" {
        names.extend(strings(m.get_usercache()));
        for page in ["ops", "whitelist", "banned"] {
            names.extend(entries(app, page));
        }
    }
    let query = m.get_picker_query().to_ascii_lowercase();
    sorted_names(names.into_iter().filter(|n| {
        crate::services::server::players::is_valid_name(n)
            && n.to_ascii_lowercase().contains(&query)
    }))
}
fn slice(names: &[String], requested: i32) -> (&[String], i32, i32) {
    let pages = names.len().div_ceil(PAGE_SIZE).max(1);
    let index = (requested.max(0) as usize).min(pages - 1);
    let start = index * PAGE_SIZE;
    (
        &names[start..(start + PAGE_SIZE).min(names.len())],
        index as i32,
        pages as i32,
    )
}
pub fn sync_rows(
    model: ModelRc<OnlinePlayer>,
    rows: Vec<OnlinePlayer>,
    set: impl FnOnce(ModelRc<OnlinePlayer>),
) {
    if let Some(v) = model.as_any().downcast_ref::<VecModel<OnlinePlayer>>() {
        while v.row_count() > rows.len() {
            v.remove(v.row_count() - 1);
        }
        for (i, row) in rows.into_iter().enumerate() {
            if i >= v.row_count() {
                v.push(row);
            } else if v.row_data(i).as_ref() != Some(&row) {
                v.set_row_data(i, row);
            }
        }
    } else {
        set(ModelRc::new(VecModel::from(rows)));
    }
}
/// Reuse cached heads only. Caller schedules the returned, bounded request set.
pub fn project(app: &AppWindow, head: impl Fn(&str) -> Option<slint::Image>) -> Vec<String> {
    let m = app.global::<PlayersModel>();
    let page = m.get_active_page();
    let make = |name: &String, address: bool| {
        let avatar = if address { None } else { head(name) };
        OnlinePlayer {
            name: name.into(),
            placeholder: avatar.is_none(),
            avatar: avatar.unwrap_or_default(),
        }
    };
    let names = entries(app, &page);
    let (visible, index, pages) = slice(&names, m.get_page_index());
    m.set_entry_count(names.len() as i32);
    m.set_page_index(index);
    m.set_page_count(pages);
    sync_rows(
        m.get_page_rows(),
        visible.iter().map(|n| make(n, page == "ips")).collect(),
        |r| m.set_page_rows(r),
    );
    let mut requested = if page == "online" {
        names
    } else if page == "ips" {
        vec![]
    } else {
        visible.to_vec()
    };
    if m.get_picker_open() {
        let candidates = candidates(app);
        let (visible, index, pages) = slice(&candidates, m.get_picker_index());
        m.set_picker_count(candidates.len() as i32);
        m.set_picker_index(index);
        m.set_picker_pages(pages);
        sync_rows(
            m.get_picker_rows(),
            visible.iter().map(|n| make(n, false)).collect(),
            |r| m.set_picker_rows(r),
        );
        requested.extend_from_slice(visible);
    } else {
        m.set_picker_rows(ModelRc::default());
        m.set_picker_count(0);
    }
    sorted_names(
        requested
            .into_iter()
            .filter(|name| crate::services::server::players::is_valid_name(name)),
    )
}
pub fn select_page(app: &AppWindow, page: &str) -> bool {
    let m = app.global::<PlayersModel>();
    if !PAGES.contains(&page) || (m.get_is_proxy() && page != "online") {
        return false;
    }
    m.set_active_page(page.into());
    m.set_page_index(0);
    m.set_picker_open(false);
    m.set_picker_query("".into());
    m.set_picker_index(0);
    true
}
pub fn choose_player(app: &AppWindow, name: &str) -> bool {
    let m = app.global::<PlayersModel>();
    if !m.get_picker_open() || !candidates(app).iter().any(|n| n == name) {
        return false;
    }
    match m.get_active_page().as_str() {
        "ops" => m.set_op_name(name.into()),
        "whitelist" => m.set_whitelist_name(name.into()),
        "banned" => m.set_ban_target(name.into()),
        _ => return false,
    }
    m.set_picker_open(false);
    true
}

/// Guarded decode preserves source pixels (no smooth general thumbnail path).
pub(crate) fn avatar(bytes: &[u8]) -> Result<crate::services::server::mods::media::Image, String> {
    if bytes.len() > 256 * 1024 {
        return Err("Avatar exceeds size limit".into());
    }
    let decoded = crate::services::server::files::decode_image(bytes, "avatar.png")?;
    let raw = image::RgbaImage::from_raw(decoded.width, decoded.height, decoded.rgba)
        .ok_or("Invalid avatar")?;
    let raw = image::imageops::resize(&raw, 32, 32, image::imageops::FilterType::Nearest);
    Ok(crate::services::server::mods::media::Image {
        width: 32,
        height: 32,
        rgba: std::sync::Arc::new(raw.into_raw()),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn all_ten_thousand_entries_reachable_and_clamped() {
        let names = (0..10000)
            .map(|n| format!("Player{n:05}"))
            .collect::<Vec<_>>();
        let mut seen = vec![];
        for page in 0..313 {
            seen.extend_from_slice(slice(&names, page).0);
        }
        assert_eq!(seen, names);
        assert_eq!(slice(&names, i32::MAX).1, 312);
        assert_eq!(slice(&[], -5), (&[][..], 0, 1));
        assert_eq!(
            sorted_names(["Bob".into(), "alice".into(), "ALICE".into()]),
            ["alice", "Bob"]
        );
    }
    #[test]
    fn nearest_avatar_keeps_only_original_colors_and_rejects_invalid() {
        let pixels = image::RgbaImage::from_fn(64, 64, |x, y| {
            if (x + y) % 2 == 0 {
                image::Rgba([255, 0, 0, 255])
            } else {
                image::Rgba([0, 0, 255, 255])
            }
        });
        let mut bytes = std::io::Cursor::new(vec![]);
        pixels
            .write_to(&mut bytes, image::ImageFormat::Png)
            .unwrap();
        let head = avatar(bytes.get_ref()).unwrap();
        assert_eq!((head.width, head.height), (32, 32));
        assert!(head
            .rgba
            .as_chunks::<4>()
            .0
            .iter()
            .all(|p| *p == [255, 0, 0, 255] || *p == [0, 0, 255, 255]));
        assert!(avatar(b"invalid").is_err());
        assert!(avatar(&vec![0; 256 * 1024 + 1]).is_err());
        let pixels = image::RgbaImage::from_fn(8, 8, |x, y| {
            image::Rgba([x as u8 * 31, y as u8 * 31, 0, 255])
        });
        let mut bytes = std::io::Cursor::new(vec![]);
        pixels
            .write_to(&mut bytes, image::ImageFormat::Png)
            .unwrap();
        let head = avatar(bytes.get_ref()).unwrap();
        for y in 0..32 {
            for x in 0..32 {
                assert_eq!(
                    &head.rgba[(y * 32 + x) * 4..(y * 32 + x + 1) * 4],
                    &pixels.get_pixel(x as u32 / 4, y as u32 / 4).0
                );
            }
        }
    }
}

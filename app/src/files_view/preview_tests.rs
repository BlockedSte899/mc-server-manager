//! Actual connected passive worker/controller tests, owned temp image bytes only.
use super::*;

fn pixel(row: &crate::FileItem) -> [u8; 4] {
    row.thumbnail.to_rgba8().unwrap().as_bytes()[..4]
        .try_into()
        .unwrap()
}
fn row(app: &AppWindow, name: &str) -> crate::FileItem {
    app.global::<FilesModel>()
        .get_entries()
        .iter()
        .find(|r| r.name == name)
        .unwrap()
}
pub(super) async fn checks() {
    let fixture = tempfile::tempdir().unwrap();
    let root = fixture.path();
    metadata(root, "alpha");
    metadata(root, "beta");
    for (id, color) in [("alpha", [0, 0, 255, 255]), ("beta", [255, 0, 0, 255])] {
        image::RgbaImage::from_pixel(320, 160, image::Rgba(color))
            .save(root.join(id).join("sample.png"))
            .unwrap();
        image::RgbaImage::from_pixel(16, 8, image::Rgba(color))
            .save(root.join(id).join("stamp.bmp"))
            .unwrap();
        fs::write(root.join(id).join("bad.png"), b"not an image").unwrap();
    }
    fs::write(root.join("alpha/clear.svg"),r#"<svg xmlns="http://www.w3.org/2000/svg" width="20" height="40"><rect width="20" height="40" fill="red" fill-opacity="0.5"/></svg>"#).unwrap();
    let core = Arc::new(CoreState::new(Settings {
        servers_dir: root.to_string_lossy().into(),
        notify_desktop: false,
        ..Default::default()
    }));
    let gates = Arc::new(Mutex::new(None::<Arc<Gate>>));
    let calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let first = Arc::new(Gate::default());
    *gates.lock().unwrap() = Some(first.clone());
    let deps = FilesDependencies {
        pick_files: Arc::new(|| Box::pin(async { None })),
        open_path: Arc::new(|_| Err("no OS opener".into())),
        before_thumbnail: {
            let gates = gates.clone();
            let calls = calls.clone();
            Arc::new(move || {
                calls.fetch_add(1, Ordering::SeqCst);
                let gate = gates.lock().unwrap().take();
                if let Some(gate) = gate {
                    gate.wait();
                }
            })
        },
        ..Default::default()
    };
    let app = AppWindow::new().unwrap();
    let (_, bridge) = crate::bridge::connect_with_files_dependencies(
        &app,
        core.clone(),
        crate::settings_view::SettingsDependencies {
            path: root.join("settings.json"),
            autostart: Arc::new(DesktopAutostart {
                config_root: root.join("xdg"),
                executable: root.join("unused"),
            }),
            discover: Arc::new(|| Box::pin(async { vec![] })),
            pick_folder: Arc::new(|_| Box::pin(async { None })),
        },
        Default::default(),
        deps,
    );
    app.show().unwrap();
    app.window().set_size(slint::LogicalSize::new(1280., 820.));
    until("preview cards", || app.get_server_count() == 2).await;
    open(&app, "alpha").await;
    until("first passive read gate", || {
        first.entered.load(Ordering::SeqCst)
    })
    .await;
    assert!(!app.get_files_busy() && !app.get_files_loading());
    assert!(!row(&app, "sample.png").has_thumbnail);
    app.global::<FilesModel>()
        .invoke_select("sample.png".into(), false);
    app.global::<FilesModel>().invoke_sort("size".into());
    app.global::<FilesModel>().invoke_set_view("grid".into());
    let model = app.global::<FilesModel>().get_entries();
    assert_eq!(
        calls.load(Ordering::SeqCst),
        1,
        "sort/selection do not spawn another decoder"
    );
    first.release();
    until("real RGBA preview", || {
        row(&app, "sample.png").has_thumbnail
    })
    .await;
    assert_eq!(
        model,
        app.global::<FilesModel>().get_entries(),
        "completion mutates current rows, never replaces model"
    );
    assert!(row(&app, "sample.png").selected);
    assert_eq!(app.get_files_selected(), 1);
    assert_eq!(pixel(&row(&app, "sample.png")), [0, 0, 255, 255]);
    let size = row(&app, "sample.png").thumbnail.size();
    assert_eq!((size.width, size.height), (96, 48));
    until("transparent SVG preview", || {
        row(&app, "clear.svg").has_thumbnail
    })
    .await;
    let alpha = pixel(&row(&app, "clear.svg"))[3];
    assert!((127..=128).contains(&alpha));
    assert!(!row(&app, "bad.png").has_thumbnail);
    assert!(app.get_files_error().is_empty());
    app.global::<FilesModel>()
        .invoke_open_entry("sample.png".into());
    until("full viewer separate decode", || !app.get_image_loading()).await;
    assert_eq!(app.get_image_size(), "320 × 160");
    app.global::<ImageViewerModel>().invoke_close();
    // Explicit refresh invalidates even identical size/modified metadata.
    until("stamp initially cached", || {
        row(&app, "stamp.bmp").has_thumbnail
    })
    .await;
    let path = root.join("alpha/stamp.bmp");
    let old = fs::metadata(&path).unwrap();
    image::RgbaImage::from_pixel(16, 8, image::Rgba([0, 255, 0, 255]))
        .save(&path)
        .unwrap();
    fs::OpenOptions::new()
        .write(true)
        .open(&path)
        .unwrap()
        .set_modified(old.modified().unwrap())
        .unwrap();
    assert_eq!(fs::metadata(&path).unwrap().len(), old.len());
    app.global::<FilesModel>().invoke_refresh();
    settled(&app).await;
    until("same-metadata refreshed preview", || {
        row(&app, "stamp.bmp").has_thumbnail
    })
    .await;
    assert_eq!(pixel(&row(&app, "stamp.bmp")), [0, 255, 0, 255]);
    // A pending old-directory job cannot paint the same filename on another server.
    let pending = Arc::new(Gate::default());
    *gates.lock().unwrap() = Some(pending.clone());
    app.global::<FilesModel>().invoke_refresh();
    settled(&app).await;
    until("pending preview", || pending.entered.load(Ordering::SeqCst)).await;
    open(&app, "beta").await;
    assert!(!row(&app, "sample.png").has_thumbnail);
    pending.release();
    until("new server preview", || {
        row(&app, "sample.png").has_thumbnail
    })
    .await;
    assert_eq!(pixel(&row(&app, "sample.png")), [255, 0, 0, 255]);
    assert_eq!(app.get_files_server(), "beta");
    for i in 0..140 {
        image::RgbaImage::from_pixel(2, 2, image::Rgba([i as u8, 100, 120, 255]))
            .save(root.join("beta").join(format!("tile{i:03}.bmp")))
            .unwrap();
    }
    app.global::<FilesModel>().invoke_sort("name".into());
    app.global::<FilesModel>().invoke_refresh();
    settled(&app).await;
    let m = app.global::<FilesModel>();
    m.invoke_thumbnail_range(0, 140);
    until("bounded first page previews", || {
        m.get_entries()
            .iter()
            .take(96)
            .filter(|r| files::is_image(&r.name) && r.name != "bad.png")
            .all(|r| r.has_thumbnail)
    })
    .await;
    assert!(m.get_entries().iter().filter(|r| r.has_thumbnail).count() <= 96);
    m.invoke_thumbnail_range(96, 240);
    until("rolling later page previews", || {
        m.get_entries()
            .iter()
            .skip(96)
            .filter(|r| files::is_image(&r.name))
            .all(|r| r.has_thumbnail)
    })
    .await;
    assert!(m.get_entries().iter().filter(|r| r.has_thumbnail).count() <= 96);
    assert!(m.get_entries().iter().take(96).all(|r| !r.has_thumbnail));
    assert!(!app.get_files_busy() && !app.get_files_loading());
    // Actual Settings root transaction while a decoder is pending: old work
    // cannot cross the directory epoch even with the SAME ID/relative filename.
    let pending_root = Arc::new(Gate::default());
    *gates.lock().unwrap() = Some(pending_root.clone());
    m.invoke_refresh();
    settled(&app).await;
    until("pending root preview", || {
        pending_root.entered.load(Ordering::SeqCst)
    })
    .await;
    let moved = root.join("moved");
    fs::create_dir(&moved).unwrap();
    metadata(&moved, "alpha");
    image::RgbaImage::from_pixel(320, 160, image::Rgba([0, 255, 0, 255]))
        .save(moved.join("alpha/sample.png"))
        .unwrap();
    let mut settings = core.settings.lock().await.clone();
    settings.servers_dir = moved.to_string_lossy().into();
    crate::app_core::save_settings(
        &core,
        root.join("settings.json"),
        Arc::new(DesktopAutostart {
            config_root: root.join("xdg"),
            executable: root.join("unused"),
        }),
        settings,
        None,
        false,
    )
    .await
    .unwrap();
    m.invoke_thumbnail_range(0, 32);
    assert!(!m.get_ready());
    assert_eq!(m.get_entries().row_count(), 0);
    pending_root.release();
    app.global::<ServersModel>()
        .invoke_open_server("alpha".into());
    app.global::<ServerView>().invoke_select_tab("files".into());
    settled(&app).await;
    until("new root preview", || row(&app, "sample.png").has_thumbnail).await;
    assert_eq!(pixel(&row(&app, "sample.png")), [0, 255, 0, 255]);
    // Closing clears image ownership, and canonical-root symlink admission stays strict.
    m.invoke_close();
    assert_eq!(m.get_entries().row_count(), 0);
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(moved.join("alpha"), moved.join("linked")).unwrap();
        m.invoke_open("linked".into());
        until("symlink root refused", || !m.get_loading()).await;
        assert!(!m.get_ready());
        assert!(m.get_error().contains("Symlink"));
        assert_eq!(m.get_entries().row_count(), 0);
    }
    eprintln!("connected thumbnails: real RGBA/alpha/aspect; single blocked worker, selection/sort/current model retained; same-metadata refresh; stale same-name A→B ignored;96-visible rolling/128-cache bounds; full viewer separate; quiet fallback/symlink root refusal");
    app.hide().unwrap();
    drop(bridge);
}

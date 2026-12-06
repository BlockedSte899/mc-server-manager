#![cfg(target_os = "linux")]
//! Real async controller + real transaction, synthetic temp server and fake IO.
#[path = "../examples/support/gallery.rs"]
mod gallery;
use i_slint_backend_testing::ElementHandle;
use mc_server_manager_lib::*;
use services::{
    catalog::Job,
    server::core_change::{Artifact, Fetch},
};
use slint::{
    platform::{Key, WindowEvent},
    ComponentHandle,
};
use std::{
    io::Write,
    sync::{
        atomic::{AtomicBool, AtomicUsize, Ordering},
        Arc,
    },
    time::{Duration, Instant},
};
fn jar() -> Vec<u8> {
    let mut z = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    let options =
        zip::write::SimpleFileOptions::default().last_modified_time(zip::DateTime::default());
    z.start_file("META-INF/MANIFEST.MF", options).unwrap();
    z.write_all(b"Manifest-Version: 1.0\nMain-Class: fixture.Main\n\n")
        .unwrap();
    z.start_file("fixture/Main.class", options).unwrap();
    z.write_all(&[0xca, 0xfe, 0xba, 0xbe, 0, 0, 0, 65]).unwrap();
    z.start_file("fixture", options).unwrap();
    z.write_all(b"synthetic").unwrap();
    z.finish().unwrap().into_inner()
}
struct Gate {
    calls: Arc<AtomicUsize>,
    permit: Arc<tokio::sync::Semaphore>,
}
impl Fetch for Gate {
    fn fetch(&self, _: String, _: String, _: Arc<AtomicBool>) -> Job<Result<Artifact, String>> {
        self.calls.fetch_add(1, Ordering::AcqRel);
        let gate = self.permit.clone();
        Box::pin(async move {
            let _p = gate.acquire().await.map_err(|e| e.to_string())?;
            Ok(Artifact {
                bytes: jar(),
                source: None,
            })
        })
    }
}
fn e(app: &AppWindow, id: &str) -> ElementHandle {
    ElementHandle::find_by_element_id(app, id)
        .next()
        .unwrap_or_else(|| panic!("missing {id}"))
}
async fn turn() {
    let (tx, rx) = tokio::sync::oneshot::channel();
    slint::Timer::single_shot(Duration::from_millis(2), move || {
        let _ = tx.send(());
    });
    rx.await.unwrap();
}
async fn until(why: &str, condition: impl Fn() -> bool) {
    let end = Instant::now() + Duration::from_secs(10);
    while !condition() {
        assert!(Instant::now() < end, "timeout {why}");
        turn().await;
    }
}
fn reveal(app: &AppWindow, id: &str) -> ElementHandle {
    let scroll = e(app, "CoreChangeDialog::scroll");
    scroll.scroll(0., 100000.);
    for _ in 0..25 {
        if let Some(item) = ElementHandle::find_by_element_id(app, id).next() {
            let (p, s, q, t) = (
                item.absolute_position(),
                item.size(),
                scroll.absolute_position(),
                scroll.size(),
            );
            if p.y >= q.y && p.y + s.height <= q.y + t.height {
                assert!(p.x >= q.x - 0.1 && p.x + s.width <= q.x + t.width + 0.1);
                return item;
            }
        }
        scroll.scroll(0., -60.);
    }
    panic!("unreachable {id}");
}
#[test]
fn real_core_dialog_acknowledgments_async_cancel_retarget_and_persistent_apply() {
    let rt = tokio::runtime::Runtime::new().unwrap();
    let _guard = rt.enter();
    i_slint_backend_testing::init_integration_test_with_system_time();
    let completed = std::rc::Rc::new(std::cell::Cell::new(false));
    let done = completed.clone();
    slint::spawn_local(async move {
        let root=tempfile::tempdir().unwrap();let dir=root.path().join("alpha");std::fs::create_dir(&dir).unwrap();
        std::fs::write(dir.join("server.json"),serde_json::to_vec(&serde_json::json!({"id":"alpha","name":"Fixture","java":21,"java_path":dir.join("never-run-java").to_string_lossy(),"core":"paper","mc_version":"1.21.1","loader_version":null,"jar":"original.jar","min_ram":512,"max_ram":2048,"created_at":"fixture","is_proxy":false})).unwrap()).unwrap();
        std::fs::write(dir.join("original.jar"),jar()).unwrap();std::fs::write(dir.join("eula.txt"),b"eula=false\n").unwrap();
        let before=std::fs::read(dir.join("server.json")).unwrap();
        let core=Arc::new(app_core::CoreState::new(services::settings::Settings{servers_dir:root.path().to_string_lossy().into(),notify_desktop:false,..Default::default()}));
        let app=AppWindow::new().unwrap();font_view::apply_startup(&app,"monocraft","dejavu");
        gallery::wire_view_only(&app);let calls=Arc::new(AtomicUsize::new(0));let permit=Arc::new(tokio::sync::Semaphore::new(0));
        let _controller=core_change_view::connect_with(&app,core.clone(),Arc::new(Gate{calls:calls.clone(),permit:permit.clone()}));
        app.show().unwrap();
        gallery::show(&app,"launch","en",false).unwrap();
        app.global::<ServerView>().set_server_id("alpha".into());app.global::<ServerView>().set_status("stopped".into());
        let model=app.global::<CoreChangeModel>();model.invoke_show();
        app.global::<ServerView>().invoke_select_identity("beta".into());
        app.global::<ServerView>().invoke_select_identity("alpha".into());
        assert!(!model.get_open(), "A→B→A invalidates synchronously, without a timer");
        until("stale inspection suppressed",||!model.get_open()).await;
        assert_eq!(model.get_current(),"");assert_eq!(calls.load(Ordering::Acquire),0);
        for lang in ["en","ru"] {for(w,h)in[(940.,620.),(1280.,820.)] {
            gallery::show(&app,"launch",lang,false).unwrap();
            app.global::<ServerView>().set_server_id("alpha".into());app.global::<ServerView>().set_core("paper".into());app.global::<ServerView>().set_status("stopped".into());
            app.global::<LaunchModel>().set_server_id("alpha".into());app.global::<LaunchModel>().set_dirty(false);
            app.window().set_size(slint::LogicalSize::new(w,h));
            let m=app.global::<CoreChangeModel>();m.invoke_show();
            until("real metadata inspection",||!m.get_loading()).await;
            assert!(m.get_error().is_empty());assert_eq!(m.get_current(),"paper");assert_eq!(m.get_minecraft(),"1.21.1");
            m.invoke_confirm();assert_eq!(calls.load(Ordering::Acquire),0);assert!(!m.get_busy());
            for id in ["paper","purpur","compatibility","external"] {reveal(&app,&format!("CoreChangeDialog::{id}"));}
            for id in ["apply","cancel","restore"] {
                let item=e(&app,&format!("CoreChangeDialog::{id}"));let(p,s)=(item.absolute_position(),item.size());
                assert!(p.x>=0. && p.y>=0. && p.x+s.width<=w+0.1 && p.y+s.height<=h+0.1);
            }
            assert_eq!(e(&app,"CoreChangeDialog::apply").accessible_enabled(),Some(false));
            reveal(&app,"CoreChangeDialog::compatibility").invoke_accessible_default_action();
            reveal(&app,"CoreChangeDialog::external").invoke_accessible_default_action();
            assert!(m.get_acknowledged() && m.get_external_acknowledged());
            m.invoke_select_core("paper".into());assert!(!m.get_acknowledged());m.invoke_select_core("purpur".into());
            // Escape closes without publication, regardless of safe initial focus.
            app.window().dispatch_event(WindowEvent::KeyPressed{text:Key::Escape.into()});
            app.window().dispatch_event(WindowEvent::KeyReleased{text:Key::Escape.into()});
            until("escape closed",||!m.get_open()).await;
        }}
        let m=app.global::<CoreChangeModel>();m.invoke_show();until("inspection",||!m.get_loading()).await;
        m.set_acknowledged(true);m.set_external_acknowledged(true);m.invoke_confirm();
        until("reserved fake fetch",||calls.load(Ordering::Acquire)==1 && core.process.busy("alpha")).await;
        let settings=core.settings.lock().await.clone();
        assert!(services::server::runtime::reserve(&core.process,&settings,"alpha",true).await.is_err());
        let ran=Arc::new(AtomicBool::new(false));let work=ran.clone();
        assert!(services::server::worlds::run(&core.process,&settings,"alpha",true,move |_|{work.store(true,Ordering::Release);Ok(())}).await.is_err());
        assert!(!ran.load(Ordering::Acquire));
        let sink:services::events::SharedSink=Arc::new(services::events::StderrSink::new());
        assert!(services::server::manager::delete_server(sink.as_ref(),&core.process,&settings,"alpha").await.is_err());
        let meta=services::server::manager::find_server(&settings,"alpha").unwrap();
        let blocked=services::server::process::start(sink,core.ui_visible.clone(),&core.process,core.system.clone(),&settings,&meta,core.players.clone()).await.unwrap_err();
        assert!(blocked.contains("being changed"));
        app.global::<ServerView>().invoke_select_identity("beta".into());
        app.global::<ServerView>().invoke_select_identity("alpha".into());
        assert!(!m.get_open(), "fetch ticket invalidated before returning to A");
        until("retarget cancelled and released",||!m.get_open() && !m.get_busy() && !core.process.has_operations()).await;
        assert_eq!(std::fs::read(dir.join("server.json")).unwrap(),before);
        app.global::<ServerView>().set_server_id("alpha".into());m.invoke_show();until("fresh reopened inspection",||!m.get_loading()).await;
        permit.add_permits(1);m.set_acknowledged(true);m.set_external_acknowledged(true);m.invoke_confirm();
        until("real apply",||m.get_applied()).await;
        assert!(!m.get_uncertain());assert_eq!(services::server::manager::load_meta(&dir).unwrap().core,"purpur");
        assert_eq!(std::fs::read(dir.join("eula.txt")).unwrap(),b"eula=false\n");assert!(!core.process.has_operations());
        m.invoke_cancel();m.invoke_show();until("history reopened",||!m.get_loading()).await;assert!(m.get_can_restore());
        app.hide().unwrap();done.set(true);slint::quit_event_loop().unwrap();
    }).unwrap();
    slint::run_event_loop_until_quit().unwrap();
    assert!(completed.get());
}

#![cfg(target_os = "linux")]
//! Real transaction, fake artifact IO only; no server, installer or network.
use mc_server_manager_lib::services::{
    catalog::Job,
    server::{
        core_change::{self, Artifact, Faults, Fetch, NoFaults, Phase, Plan},
        manager,
        process::ProcessManager,
        runtime,
    },
    settings::Settings,
};
use std::{
    collections::BTreeMap,
    io::Write,
    path::Path,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
};
fn jar(label: &str) -> Vec<u8> {
    let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    // FileOptions::default uses wall-clock write time; DateTime::default is
    // fixed at 1980-01-01 00:00:00. Preserve strict whole-JAR byte assertions.
    let options =
        zip::write::SimpleFileOptions::default().last_modified_time(zip::DateTime::default());
    zip.start_file("META-INF/MANIFEST.MF", options).unwrap();
    zip.write_all(b"Manifest-Version: 1.0\nMain-Class: fixture.Main\n\n")
        .unwrap();
    zip.start_file("fixture/Main.class", options).unwrap();
    zip.write_all(&[0xca, 0xfe, 0xba, 0xbe, 0, 0, 0, 65])
        .unwrap();
    zip.start_file("fixture.txt", options).unwrap();
    zip.write_all(label.as_bytes()).unwrap();
    zip.finish().unwrap().into_inner()
}
#[test]
fn synthetic_core_jars_have_fixed_timestamps_and_repeatable_complete_bytes() {
    let bytes = jar("old");
    assert_eq!(bytes, jar("old"));
    assert_ne!(bytes, jar("new"));
    let mut archive = zip::ZipArchive::new(std::io::Cursor::new(bytes)).unwrap();
    assert_eq!(archive.len(), 3);
    for index in 0..archive.len() {
        // Deterministic regression: catches wall-clock defaults without sleeping
        // across a DOS two-second boundary or modifying the system clock.
        let entry = archive.by_index(index).unwrap();
        assert_eq!(
            entry.last_modified(),
            Some(zip::DateTime::default()),
            "{}",
            entry.name()
        );
    }
}
struct Fake;
impl Fetch for Fake {
    fn fetch(&self, _: String, _: String, _: Arc<AtomicBool>) -> Job<Result<Artifact, String>> {
        Box::pin(async {
            Ok(Artifact {
                bytes: jar("new"),
                source: Some("https://fixture.invalid/core.jar".into()),
            })
        })
    }
}
struct Hook<F: Fn(Phase) -> Result<(), String> + Send + Sync>(F);
impl<F: Fn(Phase) -> Result<(), String> + Send + Sync> Faults for Hook<F> {
    fn at(&self, p: Phase) -> Result<(), String> {
        (self.0)(p)
    }
}
fn fixture() -> (tempfile::TempDir, Settings, ProcessManager, Plan) {
    let root = tempfile::tempdir().unwrap();
    let dir = root.path().join("alpha");
    std::fs::create_dir(&dir).unwrap();
    std::fs::write(dir.join("server.json"),serde_json::to_vec(&serde_json::json!({"id":"alpha","name":"Keep name","core":"paper","mc_version":"1.21.1","loader_version":null,"java":21,"jar":"original.jar","min_ram":512,"max_ram":2048,"created_at":"fixture","is_proxy":false,"extension":{"keep":true},"auto_backup_days":7})).unwrap()).unwrap();
    std::fs::write(dir.join("original.jar"), jar("old")).unwrap();
    for name in [
        "world/region/data",
        "world_nether/DIM-1/data",
        "config/user.yml",
        "mods/user.jar",
        "plugins/user.jar",
        "unknown",
        "eula.txt",
        "server.properties",
    ] {
        let p = dir.join(name);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(
            p,
            if name == "eula.txt" {
                "eula=false\n"
            } else {
                "user fixture"
            },
        )
        .unwrap();
    }
    let settings = Settings {
        servers_dir: root.path().to_string_lossy().into(),
        ..Default::default()
    };
    let current = core_change::inspect(&settings, "alpha").unwrap();
    let plan = Plan {
        id: "alpha".into(),
        expected: current.expected,
        identity: current.identity,
        ticket: Default::default(),
        epoch: 0,
        target: "purpur".into(),
        mc: "1.21.1".into(),
        restore: false,
    };
    (root, settings, ProcessManager::default(), plan)
}
fn protected(root: &Path) -> BTreeMap<String, (u64, u64, Vec<u8>)> {
    use std::os::unix::fs::MetadataExt;
    fn walk(root: &Path, dir: &Path, out: &mut BTreeMap<String, (u64, u64, Vec<u8>)>) {
        for e in std::fs::read_dir(dir).unwrap() {
            let p = e.unwrap().path();
            let rel = p.strip_prefix(root).unwrap().to_string_lossy().into_owned();
            if rel.starts_with(".zinc-core-") || rel == "server.json" {
                continue;
            }
            let m = std::fs::symlink_metadata(&p).unwrap();
            if m.is_dir() {
                walk(root, &p, out)
            } else {
                out.insert(rel, (m.dev(), m.ino(), std::fs::read(p).unwrap()));
            }
        }
    }
    let mut out = BTreeMap::new();
    walk(root, root, &mut out);
    out
}
#[tokio::test]
async fn real_switch_persists_reopens_and_restores_without_touching_user_files() {
    let (_root, s, pm, plan) = fixture();
    let dir = s.server_folder("alpha");
    let before = protected(&dir);
    let out = core_change::apply(
        pm.clone(),
        s.clone(),
        plan,
        Arc::new(Fake),
        Arc::new(AtomicBool::new(false)),
        Arc::new(NoFaults),
    )
    .await
    .unwrap();
    assert!(!out.uncertain);
    assert_eq!(out.meta.core, "purpur");
    assert!(out.meta.jar.starts_with(".zinc-core-"));
    assert_eq!(protected(&dir), before);
    assert!(!pm.busy("alpha"));
    let json: serde_json::Value =
        serde_json::from_slice(&std::fs::read(dir.join("server.json")).unwrap()).unwrap();
    assert_eq!(json["extension"]["keep"], true);
    assert_eq!(json["auto_backup_days"], 7);
    assert_eq!(
        std::fs::read(dir.join("eula.txt")).unwrap(),
        b"eula=false\n"
    );
    assert_eq!(
        std::fs::read(dir.join(&out.generation).join("previous.jar")).unwrap(),
        jar("old")
    );
    core_change::check_start(&s, "alpha", &out.meta).unwrap();
    // A user edit after the switch is not erased by runtime-only restoration.
    std::fs::write(dir.join("original.jar"), jar("user edit after publication")).unwrap();
    let after_user_edit = protected(&dir);
    let reopened = core_change::inspect(&s, "alpha").unwrap();
    assert!(reopened.can_restore);
    let restore = Plan {
        id: "alpha".into(),
        expected: reopened.expected,
        identity: reopened.identity,
        ticket: Default::default(),
        epoch: 0,
        target: "paper".into(),
        mc: "1.21.1".into(),
        restore: true,
    };
    let restored = core_change::apply(
        pm.clone(),
        s.clone(),
        restore,
        Arc::new(Fake),
        Arc::new(AtomicBool::new(false)),
        Arc::new(NoFaults),
    )
    .await
    .unwrap();
    assert_eq!(restored.meta.core, "paper");
    assert_eq!(
        std::fs::read(dir.join(&restored.meta.jar)).unwrap(),
        jar("old")
    );
    assert_eq!(protected(&dir), after_user_edit);
    assert!(dir.join(out.meta.jar).is_file());
    assert!(!pm.has_operations());
    core_change::check_start(&s, "alpha", &restored.meta).unwrap();
}
#[tokio::test]
async fn faults_cancel_stale_and_corrupt_artifacts_fail_before_publication_or_report_uncertain() {
    for phase in [
        Phase::Read,
        Phase::Prepared,
        Phase::BeforeCommit,
        Phase::AfterCommit,
        Phase::Sync,
    ] {
        let (_root, s, pm, plan) = fixture();
        let dir = s.server_folder("alpha");
        let before = std::fs::read(dir.join("server.json")).unwrap();
        let files = protected(&dir);
        let hook = Hook(move |p| {
            if p == phase {
                Err("injected".into())
            } else {
                Ok(())
            }
        });
        let result = core_change::apply(
            pm.clone(),
            s.clone(),
            plan,
            Arc::new(Fake),
            Arc::new(AtomicBool::new(false)),
            Arc::new(hook),
        )
        .await;
        if matches!(phase, Phase::AfterCommit | Phase::Sync) {
            let out = result.unwrap();
            assert!(out.uncertain);
            assert_eq!(manager::find_server(&s, "alpha").unwrap().core, "purpur");
            assert!(core_change::inspect(&s, "alpha").unwrap().can_restore);
        } else {
            assert!(result.is_err());
            assert_eq!(std::fs::read(dir.join("server.json")).unwrap(), before);
        }
        assert_eq!(protected(&dir), files);
        assert!(!pm.has_operations());
    }
    let (_root, s, pm, plan) = fixture();
    let before = std::fs::read(s.server_folder("alpha").join("server.json")).unwrap();
    let cancel = Arc::new(AtomicBool::new(false));
    let flag = cancel.clone();
    let hook = Hook(move |p| {
        if p == Phase::Prepared {
            flag.store(true, Ordering::Release);
        }
        Ok(())
    });
    assert!(core_change::apply(
        pm.clone(),
        s.clone(),
        plan,
        Arc::new(Fake),
        cancel,
        Arc::new(hook)
    )
    .await
    .is_err());
    assert_eq!(
        std::fs::read(s.server_folder("alpha").join("server.json")).unwrap(),
        before
    );
    assert!(!pm.has_operations());
}
#[tokio::test]
async fn reserved_target_stale_metadata_epoch_symlinks_and_generation_tamper_are_rejected() {
    for mode in ["metadata", "epoch", "link", "generation"] {
        let (_root, s, pm, plan) = fixture();
        let dir = s.server_folder("alpha");
        let before = std::fs::read(dir.join("server.json")).unwrap();
        let settings = s.clone();
        let manager = pm.clone();
        let change_dir = dir.clone();
        let hook = Hook(move |p| {
            if p == Phase::BeforeCommit {
                match mode {
                    "metadata" => {
                        std::fs::write(change_dir.join("server.json"), b"{\"external\":true}")
                            .unwrap();
                    }
                    "epoch" => {
                        manager.directory_epoch.fetch_add(1, Ordering::AcqRel);
                    }
                    "link" => {
                        let saved = change_dir.join("saved.json");
                        std::fs::rename(change_dir.join("server.json"), &saved).unwrap();
                        std::os::unix::fs::symlink(saved, change_dir.join("server.json")).unwrap();
                    }
                    _ => {
                        let gen = std::fs::read_dir(&change_dir)
                            .unwrap()
                            .map(|e| e.unwrap().path())
                            .find(|p| {
                                p.file_name()
                                    .unwrap()
                                    .to_string_lossy()
                                    .starts_with(".zinc-core-")
                            })
                            .unwrap();
                        std::fs::write(gen.join("publish.json"), b"tampered").unwrap();
                    }
                }
            }
            Ok(())
        });
        assert!(
            core_change::apply(
                pm.clone(),
                settings,
                plan,
                Arc::new(Fake),
                Arc::new(AtomicBool::new(false)),
                Arc::new(hook)
            )
            .await
            .is_err(),
            "{mode}"
        );
        if mode != "metadata" {
            assert_eq!(std::fs::read(dir.join("server.json")).unwrap(), before);
        } else {
            assert_eq!(
                std::fs::read(dir.join("server.json")).unwrap(),
                b"{\"external\":true}"
            );
        }
        assert!(!pm.has_operations());
    }
    let (_root, s, pm, plan) = fixture();
    let lease = runtime::reserve(&pm, &s, "alpha", true).await.unwrap();
    assert!(core_change::apply(
        pm.clone(),
        s.clone(),
        plan,
        Arc::new(Fake),
        Arc::new(AtomicBool::new(false)),
        Arc::new(NoFaults)
    )
    .await
    .is_err());
    drop(lease);
}
#[tokio::test]
async fn unsafe_pairs_jar_paths_bad_jars_and_retained_history_damage_are_fail_closed() {
    // Exact directory identity, not identical metadata bytes, binds inspection.
    let (root, s, pm, plan) = fixture();
    let old = root.path().join("alpha");
    let moved = root.path().join("retained-external-directory");
    std::fs::rename(&old, &moved).unwrap();
    std::fs::create_dir(&old).unwrap();
    std::fs::copy(moved.join("server.json"), old.join("server.json")).unwrap();
    std::fs::copy(moved.join("original.jar"), old.join("original.jar")).unwrap();
    assert!(core_change::apply(
        pm,
        s.clone(),
        plan,
        Arc::new(Fake),
        Arc::new(AtomicBool::new(false)),
        Arc::new(NoFaults)
    )
    .await
    .is_err());
    assert_eq!(manager::find_server(&s, "alpha").unwrap().core, "paper");
    for mode in ["parent-path", "symlink", "hardlink", "capacity", "shutdown"] {
        let (_root, s, pm, mut plan) = fixture();
        let dir = s.server_folder("alpha");
        match mode {
            "parent-path" => {
                let mut v: serde_json::Value =
                    serde_json::from_slice(&std::fs::read(dir.join("server.json")).unwrap())
                        .unwrap();
                v["jar"] = "../outside.jar".into();
                std::fs::write(dir.join("server.json"), serde_json::to_vec(&v).unwrap()).unwrap();
                plan.expected = core_change::hash(&std::fs::read(dir.join("server.json")).unwrap());
            }
            "symlink" => {
                std::fs::rename(dir.join("original.jar"), dir.join("kept.jar")).unwrap();
                std::os::unix::fs::symlink("kept.jar", dir.join("original.jar")).unwrap();
            }
            "hardlink" => {
                std::fs::hard_link(dir.join("original.jar"), dir.join("kept.jar")).unwrap()
            }
            "capacity" => {
                for i in 0..16 {
                    std::fs::create_dir(dir.join(format!(".zinc-core-incomplete-{i}"))).unwrap();
                }
            }
            _ => pm.quitting.store(true, Ordering::Release),
        }
        let before = std::fs::read(dir.join("server.json")).unwrap();
        assert!(
            core_change::apply(
                pm.clone(),
                s.clone(),
                plan,
                Arc::new(Fake),
                Arc::new(AtomicBool::new(false)),
                Arc::new(NoFaults)
            )
            .await
            .is_err(),
            "{mode}"
        );
        assert_eq!(std::fs::read(dir.join("server.json")).unwrap(), before);
        assert!(!pm.has_operations());
    }
    for (target, mc) in [
        ("velocity", "1.21.1"),
        ("fabric", "1.21.1"),
        ("paper", "1.21.1"),
        ("purpur", "1.20.1"),
    ] {
        let (_root, s, pm, mut plan) = fixture();
        plan.target = target.into();
        plan.mc = mc.into();
        assert!(core_change::apply(
            pm.clone(),
            s.clone(),
            plan,
            Arc::new(Fake),
            Arc::new(AtomicBool::new(false)),
            Arc::new(NoFaults)
        )
        .await
        .is_err());
        assert_eq!(manager::find_server(&s, "alpha").unwrap().core, "paper");
        assert!(!pm.has_operations());
    }
    struct Bad;
    impl Fetch for Bad {
        fn fetch(&self, _: String, _: String, _: Arc<AtomicBool>) -> Job<Result<Artifact, String>> {
            Box::pin(async {
                Ok(Artifact {
                    bytes: b"not a jar".to_vec(),
                    source: None,
                })
            })
        }
    }
    let (_root, s, pm, plan) = fixture();
    assert!(core_change::apply(
        pm.clone(),
        s.clone(),
        plan.clone(),
        Arc::new(Bad),
        Arc::new(AtomicBool::new(false)),
        Arc::new(NoFaults)
    )
    .await
    .is_err());
    let out = core_change::apply(
        pm,
        s.clone(),
        plan,
        Arc::new(Fake),
        Arc::new(AtomicBool::new(false)),
        Arc::new(NoFaults),
    )
    .await
    .unwrap();
    std::fs::write(
        s.server_folder("alpha").join(out.meta.jar.clone()),
        b"corrupt",
    )
    .unwrap();
    assert!(core_change::check_start(&s, "alpha", &out.meta).is_err());
    assert!(!core_change::inspect(&s, "alpha").unwrap().can_restore);
}

#[tokio::test]
async fn final_shutdown_and_session_invalidation_protect_switch_and_restore_and_late_cancel_is_honest(
) {
    for restore in [false, true] {
        for mode in ["shutdown", "invalidate", "late"] {
            let (_root, s, pm, mut plan) = fixture();
            if restore {
                core_change::apply(
                    pm.clone(),
                    s.clone(),
                    plan,
                    Arc::new(Fake),
                    Arc::new(AtomicBool::new(false)),
                    Arc::new(NoFaults),
                )
                .await
                .unwrap();
                let current = core_change::inspect(&s, "alpha").unwrap();
                plan = Plan {
                    id: "alpha".into(),
                    expected: current.expected,
                    identity: current.identity,
                    ticket: Default::default(),
                    epoch: 0,
                    target: "paper".into(),
                    mc: "1.21.1".into(),
                    restore: true,
                };
            }
            let dir = s.server_folder("alpha");
            let before = std::fs::read(dir.join("server.json")).unwrap();
            let files = protected(&dir);
            let ticket = plan.ticket.clone();
            let manager = pm.clone();
            let cancel = Arc::new(AtomicBool::new(false));
            let flag = cancel.clone();
            let hook = Hook(move |phase| {
                if phase == Phase::FinalCheck {
                    if mode == "shutdown" {
                        manager.quitting.store(true, Ordering::Release);
                    }
                    if mode == "invalidate" {
                        assert!(ticket.invalidate());
                    }
                }
                if phase == Phase::Publishing && mode == "late" {
                    assert!(!ticket.invalidate(), "publication boundary already crossed");
                    flag.store(true, Ordering::Release);
                }
                Ok(())
            });
            let result = core_change::apply(
                pm.clone(),
                s.clone(),
                plan,
                Arc::new(Fake),
                cancel,
                Arc::new(hook),
            )
            .await;
            if mode == "late" {
                let out = result.unwrap();
                assert!(!out.uncertain);
                assert_eq!(out.meta.core, if restore { "paper" } else { "purpur" });
                core_change::check_start(&s, "alpha", &out.meta).unwrap();
            } else {
                assert!(result.is_err(), "{mode}/restore={restore}");
                assert_eq!(std::fs::read(dir.join("server.json")).unwrap(), before);
            }
            assert_eq!(protected(&dir), files);
            assert!(!pm.has_operations());
        }
    }
}

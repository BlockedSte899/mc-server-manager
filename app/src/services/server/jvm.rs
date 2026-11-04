use crate::services::server::manager::ServerMeta;

/// Aikar's default flags — the community-standard tuning for Paper and its
/// forks (https://mcflags.emc.gs). Uses a throughput-first G1GC configuration
/// that is safe on Java 17+.
pub const AIKAR_FLAGS: &str = "-XX:+UseG1GC \
-XX:+ParallelRefProcEnabled \
-XX:MaxGCPauseMillis=200 \
-XX:+UnlockExperimentalVMOptions \
-XX:+DisableExplicitGC \
-XX:+AlwaysPreTouch \
-XX:G1NewSizePercent=30 \
-XX:G1MaxNewSizePercent=40 \
-XX:G1HeapRegionSize=8M \
-XX:G1ReservePercent=20 \
-XX:G1HeapWastePercent=5 \
-XX:G1MixedGCCountTarget=4 \
-XX:InitiatingHeapOccupancyPercent=15 \
-XX:G1MixedGCLiveThresholdPercent=90 \
-XX:G1RSetUpdatingPauseTimePercent=5 \
-XX:SurvivorRatio=32 \
-XX:+PerfDisableSharedMem \
-XX:MaxTenuringThreshold=1 \
-XX:+UseStringDeduplication";

/// Conservative G1GC tuning for vanilla / Forge / Fabric. Keeps garbage
/// collection predictable without the experimental Paper-only options.
pub const VANILLA_FLAGS: &str = "-XX:+UseG1GC \
-XX:MaxGCPauseMillis=100 \
-XX:+UnlockExperimentalVMOptions \
-XX:+DisableExplicitGC \
-XX:+ParallelRefProcEnabled";

/// Resolves the extra JVM arguments for a server, honouring the preset.
/// Returns an empty vector for "auto" and "none" (the default, bare launch).
pub fn extra_args(meta: &ServerMeta) -> Vec<String> {
    match meta.jvm_preset.as_str() {
        "aikar" => AIKAR_FLAGS.split_whitespace().map(str::to_string).collect(),
        "vanilla" => VANILLA_FLAGS
            .split_whitespace()
            .map(str::to_string)
            .collect(),
        "custom" => meta
            .jvm_args
            .split_whitespace()
            .filter(|a| !a.is_empty())
            .map(str::to_string)
            .collect(),
        _ => Vec::new(),
    }
}

/// Private staged loader runtime, but keep cwd at the existing server so mods,
/// worlds and configs stay in place. Fabric/Quilt otherwise default to the
/// *old* cwd/server.jar instead of the newly downloaded game jar.
pub fn runtime_args(meta: &ServerMeta, server_dir: &std::path::Path) -> Vec<String> {
    if !meta.jar.starts_with(".runtime-") {
        return Vec::new();
    }
    let key = match meta.core.as_str() {
        "fabric" => "fabric.gameJarPath",
        "quilt" => "loader.gameJarPath",
        _ => return Vec::new(),
    };
    let parent = std::path::Path::new(&meta.jar)
        .parent()
        .unwrap_or_else(|| std::path::Path::new(""));
    vec![format!(
        "-D{key}={}",
        server_dir.join(parent).join("server.jar").display()
    )]
}

/// The full java command line for a server, as shown in the UI so the user can
/// see exactly what will be executed.
pub fn full_command(java: &str, meta: &ServerMeta, server_dir: &std::path::Path) -> String {
    let mut parts: Vec<String> = vec![java.to_string()];
    parts.push(format!("-Xms{}M", meta.min_ram));
    parts.push(format!("-Xmx{}M", meta.max_ram));
    parts.extend(extra_args(meta));
    parts.extend(runtime_args(meta, server_dir));
    if meta.jar.ends_with("unix_args.txt") {
        parts.push(format!("@{}", server_dir.join(&meta.jar).display()));
    } else {
        parts.push("-jar".into());
        parts.push(server_dir.join(&meta.jar).to_string_lossy().to_string());
    }
    parts.push("nogui".into());
    // Display only: never passed to a shell. Quote each actual argv token.
    parts
        .into_iter()
        .map(|p| {
            if p.contains(|c: char| c.is_whitespace() || matches!(c, '"' | '\\' | '\'')) {
                format!("\"{}\"", p.replace('\\', "\\\\").replace('"', "\\\""))
            } else {
                p
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn display_matches_actual_argv_plain_jar_and_forge_argfile_with_spaces() {
        let mut meta:ServerMeta=serde_json::from_value(serde_json::json!({"id":"alpha","name":"Alpha","java":21,"core":"vanilla","mc_version":"1.21.1","jar":"server file.jar","min_ram":512,"max_ram":2048,"created_at":"fixture","is_proxy":false,"jvm_preset":"custom","jvm_args":"-Dfixture=true -XX:+UseG1GC"})).unwrap();
        let dir = std::path::Path::new("/fixture/server with spaces");
        let java = std::path::Path::new("/fixture/jdk with spaces/bin/java");
        for jar in [
            "server file.jar",
            ".runtime/libraries/forge build/unix_args.txt",
        ] {
            meta.jar = jar.into();
            let command = crate::services::server::process::java_command(java, &meta, dir);
            let argv = command
                .as_std()
                .get_args()
                .map(|s| s.to_string_lossy().into_owned())
                .collect::<Vec<_>>();
            assert_eq!(
                &argv[..4],
                ["-Xms512M", "-Xmx2048M", "-Dfixture=true", "-XX:+UseG1GC"]
            );
            let display = full_command(&java.to_string_lossy(), &meta, dir);
            assert!(display.starts_with("\"/fixture/jdk with spaces/bin/java\" -Xms512M -Xmx2048M"));
            if jar.ends_with("unix_args.txt") {
                assert!(!argv.contains(&"-jar".into()));
                assert_eq!(argv[4], format!("@{}", dir.join(jar).display()));
                assert!(display.contains("\"@/fixture/server with spaces/.runtime/libraries/forge build/unix_args.txt\" nogui"));
            } else {
                assert_eq!(argv[4], "-jar");
                assert!(
                    display.ends_with("-jar \"/fixture/server with spaces/server file.jar\" nogui")
                );
            }
            assert_eq!(command.as_std().get_current_dir(), Some(dir));
        }
        meta.jvm_preset = "aikar".into();
        assert_eq!(
            extra_args(&meta).len(),
            AIKAR_FLAGS.split_whitespace().count()
        );
        meta.jvm_preset = "vanilla".into();
        assert_eq!(
            extra_args(&meta).len(),
            VANILLA_FLAGS.split_whitespace().count()
        );
        meta.jvm_preset = "auto".into();
        assert!(extra_args(&meta).is_empty());
    }
    #[test]
    fn staged_fabric_quilt_use_the_new_game_jar_without_changing_worlds_cwd() {
        let mut meta:ServerMeta=serde_json::from_value(serde_json::json!({"id":"alpha","name":"Alpha","java":21,"core":"fabric","mc_version":"1.21.1","jar":".runtime-fixture/fabric-server-launch.jar","min_ram":512,"max_ram":2048,"created_at":"fixture","is_proxy":false})).unwrap();
        let dir = std::path::Path::new("/fixture/space dir");
        for (core, key) in [
            ("fabric", "fabric.gameJarPath"),
            ("quilt", "loader.gameJarPath"),
        ] {
            meta.core = core.into();
            let expected = format!("-D{key}=/fixture/space dir/.runtime-fixture/server.jar");
            assert_eq!(
                runtime_args(&meta, dir).as_slice(),
                std::slice::from_ref(&expected)
            );
            let cmd = crate::services::server::process::java_command(
                std::path::Path::new("java"),
                &meta,
                dir,
            );
            assert!(cmd.as_std().get_args().any(|a| a == expected.as_str()));
            assert_eq!(cmd.as_std().get_current_dir(), Some(dir));
            assert!(full_command("java", &meta, dir).contains(&format!("\"{expected}\"")));
        }
    }
}

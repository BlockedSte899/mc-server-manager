use std::path::Path;

/// A timeout must reap the child before its owned staging directory can be
/// removed. Dropping Command::status on timeout only schedules a kill.
pub(crate) async fn run_installer(
    cmd: &mut tokio::process::Command,
    core: &str,
) -> Result<(), String> {
    let mut child = cmd
        .spawn()
        .map_err(|_| format!("Failed to launch {core} installer"))?;
    let status = match tokio::time::timeout(std::time::Duration::from_secs(900), child.wait()).await
    {
        Ok(result) => result.map_err(|_| format!("Failed to wait for {core} installer"))?,
        Err(_) => {
            let _ = child.start_kill();
            let _ = child.wait().await;
            return Err(format!("{core} installer timed out"));
        }
    };
    if !status.success() {
        return Err(format!("{core} installer exited with {status}"));
    }
    Ok(())
}

/// Finds the `unix_args.txt` launcher file that modern Forge/NeoForge
/// installers produce (the real run target: `java @libraries/.../unix_args.txt`
/// — there is no runnable jar in the directory anymore). Returns the path
/// relative to `server_dir`, newest version first.
pub fn detect_args_file(dir: &Path, core: &str) -> Option<String> {
    let rel = match core {
        "forge" => "libraries/net/minecraftforge/forge",
        "neoforge" => "libraries/net/neoforged/neoforge",
        _ => return None,
    };
    let base = dir.join(rel);
    let mut best: Option<(std::time::SystemTime, String)> = None;
    if let Ok(versions) = std::fs::read_dir(&base) {
        for v in versions.flatten() {
            let args = v.path().join("unix_args.txt");
            if !args.is_file() {
                continue;
            }
            let modified = args
                .metadata()
                .and_then(|m| m.modified())
                .unwrap_or(std::time::UNIX_EPOCH);
            if best.as_ref().is_none_or(|(t, _)| modified > *t) {
                best = Some((
                    modified,
                    format!("{rel}/{}/unix_args.txt", v.file_name().to_string_lossy()),
                ));
            }
        }
    }
    best.map(|(_, p)| p)
}

/// Picks the most likely runnable server jar in a directory,
/// preferring ones that look like the core (forge/neoforge/fabric/quilt/nuke).
pub fn detect_server_jar(dir: &Path, core: &str) -> Option<String> {
    let keywords: Vec<&str> = match core {
        "forge" => vec!["forge"],
        "neoforge" => vec!["neoforge"],
        "fabric" => vec!["fabric"],
        "quilt" => vec!["quilt"],
        "vanilla" => vec!["minecraft_server", "server"],
        _ => vec![core],
    };
    let mut jars: Vec<(std::time::SystemTime, String)> = Vec::new();
    if let Ok(entries) = std::fs::read_dir(dir) {
        for entry in entries.flatten() {
            let p = entry.path();
            if p.extension().map(|e| e == "jar").unwrap_or(false) {
                let name = p
                    .file_name()
                    .map(|f| f.to_string_lossy().to_string())
                    .unwrap_or_default();
                let lower = name.to_lowercase();
                if lower.contains("installer") || lower.contains("-sources") {
                    continue;
                }
                if keywords.is_empty() {
                    continue;
                }
                if !keywords.iter().any(|k| lower.contains(k)) {
                    continue;
                }
                let modified = p
                    .metadata()
                    .and_then(|m| m.modified())
                    .unwrap_or(std::time::UNIX_EPOCH);
                jars.push((modified, name));
            }
        }
    }
    jars.sort_by_key(|a| std::cmp::Reverse(a.0));
    jars.into_iter().map(|(_, n)| n).next()
}

/// Runs a Fabric server installer (`fabric-installer.jar server ...`).
/// Returns the produced server jar name (usually `fabric-server-launch.jar`).
pub async fn install_fabric(
    java: &Path,
    server_dir: &Path,
    installer: &Path,
    mc: &str,
    loader: &str,
) -> Result<String, String> {
    let mut cmd = tokio::process::Command::new(java);
    cmd.kill_on_drop(true);
    crate::services::utils::console::hide_console(&mut cmd);
    cmd.arg("-jar")
        .arg(installer)
        .arg("server")
        .arg("-mcversion")
        .arg(mc)
        .arg("-loader")
        .arg(loader)
        // Without this flag the installer does not fetch the official
        // Minecraft server jar and the fabric-server-launch.jar fails at boot
        // with "Missing game jar ... server.jar".
        .arg("-downloadMinecraft")
        .arg("-dir")
        .arg(server_dir)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    run_installer(&mut cmd, "fabric").await?;
    let _ = std::fs::remove_file(installer);
    Ok("fabric-server-launch.jar".to_string())
}

/// Runs a Quilt server installer.
pub async fn install_quilt(
    java: &Path,
    server_dir: &Path,
    installer: &Path,
    mc: &str,
    loader: &str,
) -> Result<String, String> {
    let mut cmd = tokio::process::Command::new(java);
    cmd.kill_on_drop(true);
    crate::services::utils::console::hide_console(&mut cmd);
    // Quilt installer CLI (0.13+): the loader version is a POSITIONAL
    // argument and --install-dir takes an `=`-joined value; `--loader` /
    // separate `--install-dir` are rejected with a help text and EXIT CODE 0,
    // which used to look like a successful install with no files created.
    cmd.arg("-jar")
        .arg(installer)
        .arg("install")
        .arg("server")
        .arg(mc)
        .arg(loader)
        .arg(format!("--install-dir={}", server_dir.display()))
        // Same as Fabric's -downloadMinecraft: without the official server.jar
        // the launch jar cannot start the server.
        .arg("--download-server")
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    run_installer(&mut cmd, "quilt").await?;
    let _ = std::fs::remove_file(installer);
    let launch_jar = server_dir.join("quilt-server-launch.jar");
    if !launch_jar.exists() {
        return Err(
            "quilt installer finished but did not create quilt-server-launch.jar".to_string(),
        );
    }
    Ok("quilt-server-launch.jar".to_string())
}

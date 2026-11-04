mod build_support;

fn main() {
    println!("cargo:rerun-if-changed=build_support.rs");
    build_support::run_build(build)
        .unwrap_or_else(|error| panic!("failed to spawn Slint build worker: {error}"));
}

fn build() {
    println!("cargo:rerun-if-env-changed=MCSM_XKB_CONFIG_ROOT");
    if let Ok(path) = std::env::var("MCSM_XKB_CONFIG_ROOT") {
        println!("cargo:rustc-env=MCSM_XKB_CONFIG_ROOT={path}");
    }
    // PO string literals use JSON-compatible escapes. Keep Rust backend
    // messages in the very same source catalog as the Slint translations.
    let po = std::fs::read_to_string("translations/ru/LC_MESSAGES/mc-server-manager.po")
        .expect("read bundled translation catalog");
    let mut id = String::new();
    let mut context = false;
    let mut generated = String::from("pub fn message(text: &str, russian: bool) -> &str { if !russian { return text; } match text {\n");
    for line in po.lines() {
        if line.is_empty() {
            context = false;
        }
        if line.starts_with("msgctxt ") {
            context = true;
        }
        if let Some(value) = line.strip_prefix("msgid ") {
            id = value.to_string();
        } else if let Some(value) = line.strip_prefix("msgstr ") {
            if !context && id != "\"\"" && !value.is_empty() && value != "\"\"" {
                generated.push_str(&format!("{id} => {value},\n"));
            }
        }
    }
    generated.push_str("_ => text, } }\n");
    write_if_changed(
        std::path::PathBuf::from(std::env::var_os("OUT_DIR").unwrap()).join("rust_messages.rs"),
        generated,
    );
    println!("cargo:rerun-if-changed=translations/ru/LC_MESSAGES/mc-server-manager.po");
    // In 1.18 @tr("text") implicitly uses the enclosing component name as
    // msgctxt (there is NO contextless fallback). The legacy dictionary has
    // no contexts. Expand its shared entries for each source component at
    // build time, preserving any explicit, translator-authored overrides.
    let mut contexts = std::collections::BTreeSet::new();
    for entry in std::fs::read_dir("ui").unwrap().flatten() {
        if entry.path().extension().is_some_and(|ext| ext == "slint") {
            for line in std::fs::read_to_string(entry.path()).unwrap().lines() {
                let line = line.trim().strip_prefix("export ").unwrap_or(line.trim());
                if let Some(name) = line
                    .strip_prefix("component ")
                    .and_then(|tail| tail.split_whitespace().next())
                {
                    contexts.insert(name.to_string());
                }
            }
        }
    }
    let blocks = po.split("\n\n").collect::<Vec<_>>();
    let mut expanded = po.clone();
    for block in &blocks {
        let Some(id) = block.lines().find(|line| line.starts_with("msgid ")) else {
            continue;
        };
        if id == "msgid \"\"" || block.lines().any(|line| line.starts_with("msgctxt ")) {
            continue;
        }
        for context in &contexts {
            let context_line = format!("msgctxt \"{context}\"");
            if blocks.iter().any(|existing| {
                existing.lines().any(|line| line == context_line)
                    && existing.lines().any(|line| line == id)
            }) {
                continue;
            }
            expanded.push_str("\n\n");
            expanded.push_str(&block.replacen("msgid ", &format!("{context_line}\nmsgid "), 1));
        }
    }
    let bundle =
        std::path::PathBuf::from(std::env::var_os("OUT_DIR").unwrap()).join("bundled-translations");
    let destination = bundle.join("ru/LC_MESSAGES");
    std::fs::create_dir_all(&destination).unwrap();
    write_if_changed(destination.join("mc-server-manager.po"), expanded);
    println!("cargo:rerun-if-changed=ui");
    // Debug info embeds element type names and ids into the generated
    // component: it is required by the testing backend
    // (ElementHandle::find_by_element_id / accessible-label search in
    // tests/ui_smoke.rs) and by the embedded Slint MCP server
    // (get_element_tree / find_elements_by_id). This is the programmatic
    // equivalent of setting SLINT_EMIT_DEBUG_INFO=1, but unconditional so
    // headless tests work from a plain `cargo test` without env vars.
    slint_build::compile_with_config(
        "ui/appwindow.slint",
        slint_build::CompilerConfiguration::new()
            .with_debug_info(true)
            .with_bundled_translations(bundle),
    )
    .unwrap();
}

fn write_if_changed(path: impl AsRef<std::path::Path>, text: String) {
    let path = path.as_ref();
    if std::fs::read_to_string(path).ok().as_ref() != Some(&text) {
        std::fs::write(path, text).unwrap();
    }
}

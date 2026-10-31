fn main() {
    // Debug info embeds element type names and ids into the generated
    // component: it is required by the testing backend
    // (ElementHandle::find_by_element_id / accessible-label search in
    // tests/ui_smoke.rs) and by the embedded Slint MCP server
    // (get_element_tree / find_elements_by_id). This is the programmatic
    // equivalent of setting SLINT_EMIT_DEBUG_INFO=1, but unconditional so
    // headless tests work from a plain `cargo test` without env vars.
    slint_build::compile_with_config(
        "ui/appwindow.slint",
        slint_build::CompilerConfiguration::new().with_debug_info(true),
    )
    .unwrap();
}

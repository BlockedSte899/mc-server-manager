#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    if let Some(code) = mc_server_manager_lib::cli::entry() {
        std::process::exit(code);
    }
    mc_server_manager_lib::run();
}

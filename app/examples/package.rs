//! Build-time tooling only, not linked into the desktop application.
#[path = "../../packaging/tools.rs"]
mod tools;

fn main() {
    if let Err(error) = tools::run(std::env::args().skip(1).collect()) {
        eprintln!("packaging: {error}");
        std::process::exit(1);
    }
}

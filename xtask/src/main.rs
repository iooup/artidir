//! `cargo xtask`: development tasks for this repository. Not shipped.

mod check;
mod generate;
mod metadata;
mod notices;
mod skills;
mod unicode;

use std::process::ExitCode;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("check") => check::run(),
        Some("gen") => generate::run(&check::workspace_root()),
        _ => {
            eprintln!("usage: cargo xtask check | cargo xtask gen");
            ExitCode::from(2)
        }
    }
}

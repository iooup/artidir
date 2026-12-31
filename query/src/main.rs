//! `artidir-query`: reads one request on standard input, writes its answer
//! as one line on standard output, and ends (`query/README.md`). It takes
//! no argument, and reads nothing of the environment.

use std::io::{Read, Write};
use std::process::ExitCode;

fn main() -> ExitCode {
    let mut request = Vec::new();
    if let Err(error) = std::io::stdin().read_to_end(&mut request) {
        eprintln!("artidir-query: {error}");
        return ExitCode::from(2);
    }
    let Some(answer) = artidir_query::answer(&request) else {
        eprintln!("artidir-query: not a request");
        return ExitCode::from(2);
    };
    match writeln!(std::io::stdout(), "{answer}") {
        Ok(()) => ExitCode::SUCCESS,
        Err(_) => ExitCode::from(1),
    }
}

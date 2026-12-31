//! `cdamux measures` (factory slice 0.3): see `cdamux/docs/measures.md`.

use cdamux_core::measures;
use std::path::PathBuf;
use std::process::ExitCode;

#[derive(clap::Args)]
pub struct MeasuresArgs {
    /// First day (`YYYY-MM-DD`, UTC); the report starts on its Monday.
    #[arg(long)]
    since: String,
    /// Project checkout to count (repeatable, default: the current directory).
    #[arg(long)]
    repo: Vec<PathBuf>,
    /// The report as JSON instead of the Markdown table.
    #[arg(long)]
    json: bool,
}

pub fn run(a: &MeasuresArgs) -> ExitCode {
    let Some(since) = measures::parse_day(&a.since) else {
        eprintln!("measures: --since must be YYYY-MM-DD");
        return ExitCode::from(2);
    };
    let Some(home) = cdamux_core::cdamux_home() else {
        eprintln!("measures: CDAMUX_HOME / XDG_STATE_HOME / HOME unset");
        return ExitCode::FAILURE;
    };
    let repos = if a.repo.is_empty() { vec![PathBuf::from(".")] } else { a.repo.clone() };
    let report = measures::report(&home, &repos, since, cdamux_core::log::now_millis());
    if a.json {
        println!("{report}");
    } else {
        print!("{}", measures::render(&report));
    }
    ExitCode::SUCCESS
}

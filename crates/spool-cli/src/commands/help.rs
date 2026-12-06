use clap::CommandFactory;

/// The help text `spool help` prints, identical to `spool --help`'s grouped
/// long form. Tests assert on this production render instead of building their own
/// clap command.
pub(crate) fn help_text() -> String {
    let mut command = crate::cli::Cli::command();
    command.render_long_help().to_string()
}

pub(super) fn print_help() {
    print!("{}", help_text());
}

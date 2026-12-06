use clap::CommandFactory;

/// Print the same help `spool --help` renders, for `spool help`.
pub(super) fn print_help() {
    let mut command = crate::cli::Cli::command();
    print!("{}", command.render_help());
}

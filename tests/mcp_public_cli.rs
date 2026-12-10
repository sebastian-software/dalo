//! A downstream exhaustive match must keep compiling when the binary gains MCP.
use dalo::cli::{Cli, ColorChoice, Command, GlobalOptions};

fn exhaustively_match(command: Command) {
    match command {
        Command::Init => (),
        Command::Install => (),
        Command::Migrate(_) => (),
        Command::Project(_) => (),
        Command::Promote(_) => (),
        Command::Assistant(_) => (),
        Command::Target(_) => (),
        Command::Source(_) => (),
        Command::Agent(_) => (),
        Command::Plugin(_) => (),
        Command::Tool(_) => (),
        Command::Hook(_) => (),
        Command::Binary(_) => (),
        Command::Plan(_) => (),
        Command::Team(_) => (),
        Command::Status(_) => (),
        Command::Next => (),
        Command::Sync(_) => (),
        Command::Autosync(_) => (),
        Command::Adopt(_) => (),
        Command::Resolve(_) => (),
        Command::Doctor(_) => (),
        Command::Audit(_) => (),
        Command::Approve(_) => (),
        Command::Instructions(_) => (),
        Command::Telemetry(_) => (),
        Command::Completions(_) => (),
        Command::Manpage => (),
        Command::MigrateV2(_) => (),
    }
}

#[test]
fn core_cli_should_preserve_public_structs_and_the_exhaustive_enum() {
    let options = GlobalOptions {
        store: "/store".into(),
        json: false,
        dry_run: true,
    };
    let cli = Cli {
        store: Some(options.store),
        project: None,
        global: false,
        json: options.json,
        dry_run: options.dry_run,
        color: ColorChoice::Never,
        command: Some(Command::Init),
    };
    exhaustively_match(cli.command.unwrap());
}

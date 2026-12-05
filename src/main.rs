use std::process::ExitCode;

use dalo::cli::{BinaryCli, run_binary_cli, write_error};
use dalo::error::DaloExitCode;
use dalo::term;

fn main() -> ExitCode {
    sigpipe::reset();
    #[cfg(target_os = "linux")]
    if std::env::args_os().nth(1).as_deref() == Some(std::ffi::OsStr::new("__delivery-sandbox")) {
        return match dalo::delivery::run_linux_delivery_sandbox(
            std::env::args_os().skip(2).collect(),
        ) {
            Ok(()) => DaloExitCode::Success.into(),
            Err(error) => {
                eprintln!("error: {error}");
                DaloExitCode::UnsafeState.into()
            }
        };
    }
    let binary = BinaryCli::parse();
    term::set_color_choice(binary.cli.color);
    let json = binary.cli.json;
    let store_root = binary.error_store_root();
    match run_binary_cli(binary) {
        Ok(()) => DaloExitCode::Success.into(),
        Err(error) => {
            write_error(
                &error,
                json,
                store_root.as_deref(),
                &mut std::io::stderr().lock(),
            );
            error.exit_code().into()
        }
    }
}

mod agent;
mod dither;
mod hidpi;
mod platform;

use std::env;
use std::process::ExitCode;

fn usage() {
    println!("fosxed — Fix OS X Extended Display\n");
    println!("Control GPU dithering and configure HiDPI on external macOS displays.\n");
    println!("Usage:");
    println!("  fosxed status          Show display services and dithering state");
    println!("  fosxed disable         Disable dithering on external displays");
    println!("  fosxed enable          Enable dithering on external displays");
    println!("  fosxed watch           Monitor display changes and keep dithering disabled");
    println!("  fosxed hidpi [status|plan|install] [--display ID] [--size WIDTHxHEIGHT]");
    println!("  fosxed hidpi uninstall --model VENDOR:PRODUCT");
    println!("  fosxed --version       Show version");
    println!("  fosxed install-agent   Install and start a per-user LaunchAgent");
    println!("  fosxed uninstall-agent Stop and remove the LaunchAgent");
}

fn failure(message: &str, code: u8) -> ExitCode {
    eprintln!("Error: {message}");
    ExitCode::from(code)
}

fn main() -> ExitCode {
    let Ok(args) = env::args_os()
        .skip(1)
        .map(|arg| arg.into_string())
        .collect::<Result<Vec<_>, _>>()
    else {
        return failure("command arguments must be valid UTF-8", 2);
    };
    let command = args.first().map_or("status", String::as_str);
    if command != "hidpi" && args.len() > 1 {
        return failure(&format!("unexpected arguments after {command}"), 2);
    }
    let result = match command {
        "status" => dither::status(),
        "disable" => dither::change(false),
        "enable" => dither::change(true),
        "watch" => dither::watch(),
        "hidpi" => match hidpi::parse(&args[1..]) {
            Ok(command) => hidpi::run(command),
            Err(error) => return failure(&error, 2),
        },
        "install-agent" => agent::install(),
        "uninstall-agent" => agent::uninstall(),
        "--version" | "-V" => {
            println!("fosxed {}", env!("CARGO_PKG_VERSION"));
            Ok(())
        }
        "help" | "--help" | "-h" => {
            usage();
            Ok(())
        }
        _ => {
            usage();
            return failure(&format!("unknown command: {command}"), 2);
        }
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => failure(&error, 1),
    }
}

use spool_config::{bundled_default, check, reset, user_config_path};
use std::io::{self, Write};

const CONFIG_USAGE: &str = "Usage:
  spool config path     Print the config file path
  spool config check     Evaluate the config without touching any file
  spool config effective Print the active config path and resolved keybindings
  spool config reset     Back up the current config and replace it with the bundled default
  spool config show      Print the bundled default config";

pub(crate) fn run(args: &[String]) -> i32 {
    if args.len() != 1 {
        print_usage();
        return 1;
    }

    let path = user_config_path();
    match args[0].as_str() {
        "path" => {
            println!("{}", path.display());
            0
        }
        "check" => match check(&path) {
            Ok(_config) => {
                println!("ok");
                0
            }
            Err(error) => {
                print_error(&error);
                1
            }
        },
        "effective" => match check(&path) {
            Ok(config) => {
                println!("config: {}", path.display());
                println!("keys: {}", config.key_bindings.len());
                for binding in config.key_bindings {
                    println!("  {} -> {}", binding.chord, binding.command.summary());
                }
                0
            }
            Err(error) => {
                print_error(&error);
                1
            }
        },
        "reset" => match reset(&path) {
            Ok(report) => {
                println!(
                    "✅ Reset {} from the bundled default",
                    report.path.display()
                );
                if let Some(backup_path) = report.backup_path {
                    println!("   Previous config backed up to {}", backup_path.display());
                }
                println!("   Restart the daemon for it to take effect.");
                0
            }
            Err(error) => {
                print_error(&error);
                1
            }
        },
        "show" => {
            let mut stdout = io::stdout().lock();
            if let Err(error) = stdout.write_all(bundled_default().as_bytes()) {
                eprintln!("spool: {error}");
                return 1;
            }
            0
        }
        _ => {
            print_usage();
            1
        }
    }
}

fn print_usage() {
    println!("{CONFIG_USAGE}");
}

fn print_error(error: &dyn std::fmt::Display) {
    eprintln!("spool: {error}");
}

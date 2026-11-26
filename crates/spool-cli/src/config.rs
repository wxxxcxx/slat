use spool_config::{
    ConfigFormat, MigrationReport, bundled_source, check, check_document, config_dir,
    discover_user, migrate, report_discovery, reset, user_config_path,
};
use std::io::{self, Write};
use std::path::PathBuf;

const CONFIG_USAGE: &str = "Usage:
  spool config path      Print the selected config file and its format
  spool config check     Evaluate the config without touching any file
  spool config effective Print the active config file, its format and resolved keybindings
  spool config reset     Back up the current config and replace it with the bundled default
  spool config show      Print the bundled default config
  spool config show --format lua|json|toml|yaml
                         Render the bundled default in that format
  spool config migrate [--from PATH] [--to PATH] [--force] [--json]
                         Transitional: evaluate init.lua and write its values as
                         config.toml (removed when Lua support is removed)

Top-level keys that are misspelled are ignored (their defaults stay in
effect). Check `spool config effective` after editing a key name.";

pub(crate) fn run(args: &[String]) -> i32 {
    let Some(command) = args.first().map(String::as_str) else {
        print_usage();
        return 1;
    };

    if command == "show" {
        return run_show(&args[1..]);
    }
    if command == "migrate" {
        return run_migrate(&args[1..]);
    }
    if args.len() != 1 {
        print_usage();
        return 1;
    }

    let discovery = discover_user();
    let path = discovery.selected_path().to_path_buf();
    match command {
        "path" => {
            report_discovery(&discovery);
            println!("{}", path.display());
            println!("format: {}", discovery.selected_format().as_str());
            0
        }
        "check" => {
            report_discovery(&discovery);
            match check(&path) {
                Ok(_config) => {
                    println!("ok");
                    0
                }
                Err(error) => {
                    print_error(&error);
                    1
                }
            }
        }
        "effective" => {
            report_discovery(&discovery);
            match check_document(&path) {
                Ok(document) => {
                    let format = discovery.selected_format();
                    println!("config: {}", path.display());
                    println!("format: {}", format.as_str());
                    println!(
                        "windowFrameAnimation: {}",
                        document.layout.window_frame_animation
                    );
                    println!(
                        "spaceSwitchAnimation: {}",
                        document.layout.space_switch_animation.as_str()
                    );
                    println!(
                        "spaceStretchDurationMs: {}",
                        document.layout.space_stretch_duration_ms
                    );
                    println!("keys: {}", document.layout.key_bindings.len());
                    for binding in document.layout.key_bindings {
                        println!("  {} -> {}", binding.chord, binding.command.summary());
                    }
                    println!();
                    print!("{}", crate::rules::render_rules(&document.rule_set));
                    0
                }
                Err(error) => {
                    print_error(&error);
                    1
                }
            }
        }
        "reset" => match reset(&user_config_path()) {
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
        _ => {
            print_usage();
            1
        }
    }
}

struct MigrateOptions {
    from: PathBuf,
    to: PathBuf,
    force: bool,
    json: bool,
}

fn parse_migrate_options(args: &[String]) -> Result<MigrateOptions, String> {
    let mut from: Option<PathBuf> = None;
    let mut to: Option<PathBuf> = None;
    let mut force = false;
    let mut json = false;
    let mut index = 0;
    while index < args.len() {
        let flag = args[index].as_str();
        match flag {
            "--force" => force = true,
            "--json" => json = true,
            "--from" | "--to" => {
                let Some(value) = args.get(index + 1) else {
                    return Err(format!("{flag} needs a path"));
                };
                if flag == "--from" {
                    from = Some(PathBuf::from(value));
                } else {
                    to = Some(PathBuf::from(value));
                }
                index += 1;
            }
            other => return Err(format!("unknown migrate option `{other}`")),
        }
        index += 1;
    }
    let directory = config_dir();
    Ok(MigrateOptions {
        from: from.unwrap_or_else(|| directory.join("init.lua")),
        to: to.unwrap_or_else(|| directory.join("config.toml")),
        force,
        json,
    })
}

fn run_migrate(args: &[String]) -> i32 {
    let options = match parse_migrate_options(args) {
        Ok(options) => options,
        Err(error) => {
            eprintln!("spool: config migrate: {error}");
            print_usage();
            return 1;
        }
    };
    match migrate(&options.from, &options.to, options.force) {
        Ok(report) => {
            if options.json {
                match serde_json::to_string_pretty(&serde_json::json!({
                    "source": report.source,
                    "destination": report.destination,
                    "topLevelKeys": report.top_level_keys,
                    "keyBindings": report.key_bindings,
                    "windowRules": report.window_rules,
                    "backup": report.backup,
                })) {
                    Ok(json) => println!("{json}"),
                    Err(error) => {
                        eprintln!("spool: cannot render the migration summary as JSON: {error}");
                        return 1;
                    }
                }
            } else {
                print_migration_summary(&report);
            }
            0
        }
        Err(error) => {
            print_error(&error);
            1
        }
    }
}

fn print_migration_summary(report: &MigrationReport) {
    println!(
        "✅ Migrated {} to {}",
        report.source.display(),
        report.destination.display()
    );
    println!(
        "   Preserved {} top-level keys ({} keybindings, {} window rules)",
        report.top_level_keys, report.key_bindings, report.window_rules
    );
    println!("   The original init.lua was not modified.");
    if let Some(backup) = &report.backup {
        println!("   Previous destination backed up to {}", backup.display());
    }
}

fn run_show(args: &[String]) -> i32 {
    let format = match args {
        [] => ConfigFormat::Lua,
        [flag, name] if flag == "--format" => match ConfigFormat::from_name(name) {
            Some(format) => format,
            None => {
                eprintln!(
                    "spool: unknown config format `{name}`; expected lua, json, toml or yaml"
                );
                return 1;
            }
        },
        _ => {
            print_usage();
            return 1;
        }
    };
    match bundled_source(format) {
        Ok(source) => {
            let mut stdout = io::stdout().lock();
            if let Err(error) = stdout.write_all(source.as_bytes()) {
                eprintln!("spool: {error}");
                return 1;
            }
            0
        }
        Err(error) => {
            print_error(&error);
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

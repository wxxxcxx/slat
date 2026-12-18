use crate::cli::ConfigCommand;
use spool_config::{
    ConfigFormat, bundled_source, check_document, discover_user, report_discovery, report_warnings,
    reset, user_config_path,
};
use std::io::{self, Write};

pub(crate) fn run(command: ConfigCommand) -> i32 {
    match command {
        ConfigCommand::Show(args) => run_show(&args.format),
        ConfigCommand::Path => {
            let discovery = discover_user();
            report_discovery(&discovery);
            let path = discovery.selected_path().to_path_buf();
            println!("{}", path.display());
            println!("format: {}", discovery.selected_format().as_str());
            0
        }
        ConfigCommand::Check => {
            let discovery = discover_user();
            report_discovery(&discovery);
            let path = discovery.selected_path().to_path_buf();
            match check_document(&path) {
                Ok(document) => {
                    // Unknown keys only warn: the document still loads, so a
                    // file with warnings stays exit 0.
                    report_warnings(&document.warnings);
                    println!("ok");
                    0
                }
                Err(error) => {
                    print_error(&error);
                    1
                }
            }
        }
        ConfigCommand::Effective => {
            let discovery = discover_user();
            report_discovery(&discovery);
            let path = discovery.selected_path().to_path_buf();
            match check_document(&path) {
                Ok(document) => {
                    report_warnings(&document.warnings);
                    let format = discovery.selected_format();
                    let focus_ring = document.layout.focus_ring;
                    let toast = document.layout.toast;
                    println!("config: {}", path.display());
                    println!("format: {}", format.as_str());
                    println!(
                        "windowFrameAnimation: {}",
                        document.layout.window_frame_animation
                    );
                    println!(
                        "layoutTransitionAnimation: {}",
                        document.layout.layout_transition_animation
                    );
                    println!(
                        "layoutTransitionDurationMs: {}",
                        document.layout.layout_transition_duration_ms
                    );
                    println!(
                        "spaceSwitchAnimation: {}",
                        document.layout.space_switch_animation.as_str()
                    );
                    println!(
                        "spaceStretchDurationMs: {}",
                        document.layout.space_stretch_duration_ms
                    );
                    println!(
                        "standInFadeOutDurationMs: {}",
                        document.layout.standin_fade_out_duration_ms
                    );
                    println!(
                        "focusRing: enabled={} color={} durationMs={} strokeWidth={} \
                         outset={} glowRadius={} glowOpacity={} pulseCount={}",
                        focus_ring.enabled,
                        color_name(focus_ring.color),
                        focus_ring.duration_ms,
                        focus_ring.stroke_width,
                        focus_ring.outset,
                        focus_ring.glow_radius,
                        focus_ring.glow_opacity,
                        focus_ring.pulse_count
                    );
                    println!(
                        "toast: enabled={} durationMs={} position={} shadow={} strokeWidth={} strokeColor={}",
                        toast.enabled,
                        toast.duration_ms,
                        toast.position.as_str(),
                        toast.shadow,
                        toast.stroke.width,
                        color_name(toast.stroke.color)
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
        ConfigCommand::Reset => {
            // Report the same discovery note (legacy files, shadowed paths) the
            // other config commands print before acting.
            report_discovery(&discover_user());
            match reset(&user_config_path()) {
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
            }
        }
    }
}

fn run_show(name: &str) -> i32 {
    let Some(format) = ConfigFormat::from_name(name) else {
        eprintln!("spool: unknown config format `{name}`; expected json, toml or yaml");
        return 1;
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

/// The colour spelling the config accepts, so `config effective` prints a
/// value the user can paste back.
fn color_name(color: spool_domain::BackdropColor) -> String {
    use spool_domain::{BackdropColor, PresentationColor};
    match color {
        BackdropColor::None => "none".to_owned(),
        BackdropColor::Semantic(PresentationColor::White) => "white".to_owned(),
        BackdropColor::Semantic(PresentationColor::Label) => "label".to_owned(),
        BackdropColor::Semantic(PresentationColor::Accent) => "accent".to_owned(),
        BackdropColor::Semantic(PresentationColor::Rgba(red, green, blue, alpha))
        | BackdropColor::Rgba(red, green, blue, alpha) => {
            format!("#{red:02X}{green:02X}{blue:02X}{alpha:02X}")
        }
    }
}

fn print_error(error: &dyn std::fmt::Display) {
    eprintln!("spool: {error}");
}

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

/// The `windowRules` summary `config effective` appends for the bundled
/// default (no rules configured). Kept in one place so a future summary change
/// updates all three format checks together.
pub(crate) const NO_RULES_SUMMARY: &str = concat!(
    "\nwindowRules: enabled=true adoptExisting=false rules=0\n",
    "  (no rules; every window follows the built-in classifier)\n",
);

pub(crate) const CONFIG_USAGE: &str = concat!(
    "Usage:\n",
    "  spool config path      Print the selected config file and its format\n",
    "  spool config check     Validate the config without touching any file\n",
    "  spool config effective Print the active config file, its format and resolved keybindings\n",
    "  spool config reset     Back up the current config and replace it with the bundled default\n",
    "  spool config show      Print the bundled default config\n",
    "  spool config show --format json|toml|yaml\n",
    "                         Render the bundled default in that format\n\n",
    "Top-level keys that are misspelled are ignored (their defaults stay in\n",
    "effect). Check `spool config effective` after editing a key name.\n",
);

static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

pub(crate) struct TempHome(pub(crate) PathBuf);

impl TempHome {
    pub(crate) fn new(name: &str) -> Self {
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let counter = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "spool-config-cli-{name}-{}-{nonce}-{counter}",
            std::process::id()
        ));
        fs::create_dir_all(&path).unwrap();
        Self(path)
    }

    pub(crate) fn config_path(&self) -> PathBuf {
        self.0.join(".config/spool/config.toml")
    }
}

impl Drop for TempHome {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

pub(crate) fn run(home: &TempHome, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_spool"))
        .args(args)
        .env("CFFIXED_USER_HOME", &home.0)
        .env("HOME", &home.0)
        .env(
            "SPOOL_SOCKET_PATH",
            home.0.join("daemon-is-not-running.sock"),
        )
        .output()
        .unwrap()
}

pub(crate) fn bundled_default() -> String {
    fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../crates/spool-config/resources/default.toml"),
    )
    .unwrap()
}

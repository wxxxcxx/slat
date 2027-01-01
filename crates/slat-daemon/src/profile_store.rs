//! Atomic persistence for per-Space Slot Profiles.
//!
//! The store deliberately knows nothing about windows, chains, focus, floating
//! containers, or Layout Memory. Its only persisted facts are Space IDs and
//! their ratio arrays.

use slat_core::SlotProfile;
use slat_platform_api::legacy::{DiagnosticLevel, SpaceId};
use std::collections::BTreeMap;
use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

const PROFILE_FILE_NAME: &str = "profiles.json";

#[derive(Debug, Clone, Default)]
pub(crate) struct SlotProfileStore {
    path: Option<PathBuf>,
}

#[derive(Debug)]
pub(crate) struct LoadedProfiles {
    pub profiles: BTreeMap<SpaceId, SlotProfile>,
    pub diagnostic: Option<ProfileDiagnostic>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ProfileDiagnostic {
    pub level: DiagnosticLevel,
    pub message: &'static str,
    pub reason: String,
}

impl SlotProfileStore {
    pub(crate) fn at(path: impl Into<PathBuf>) -> Self {
        Self {
            path: Some(path.into()),
        }
    }

    pub(crate) fn path(&self) -> Option<&Path> {
        self.path.as_deref()
    }

    pub(crate) fn load(&self) -> LoadedProfiles {
        let Some(path) = self.path() else {
            return LoadedProfiles {
                profiles: BTreeMap::new(),
                diagnostic: None,
            };
        };
        let bytes = match fs::read(path) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                return LoadedProfiles {
                    profiles: BTreeMap::new(),
                    diagnostic: Some(ProfileDiagnostic {
                        level: DiagnosticLevel::Notice,
                        message: "slot profile store missing; using defaults",
                        reason: error.to_string(),
                    }),
                };
            }
            Err(error) => {
                return LoadedProfiles {
                    profiles: BTreeMap::new(),
                    diagnostic: Some(ProfileDiagnostic {
                        level: DiagnosticLevel::Error,
                        message: "slot profile store unreadable; using defaults",
                        reason: error.to_string(),
                    }),
                };
            }
        };
        match decode(&bytes) {
            Ok(profiles) => LoadedProfiles {
                profiles,
                diagnostic: None,
            },
            Err(reason) => LoadedProfiles {
                profiles: BTreeMap::new(),
                diagnostic: Some(ProfileDiagnostic {
                    level: DiagnosticLevel::Error,
                    message: "slot profile store invalid; using defaults",
                    reason,
                }),
            },
        }
    }

    pub(crate) fn save(&self, profiles: &BTreeMap<SpaceId, SlotProfile>) -> io::Result<()> {
        let Some(path) = self.path() else {
            return Ok(());
        };
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        atomic_write(path, &encode(profiles))
    }
}

pub(crate) fn production_path(config_path: &Path) -> PathBuf {
    config_path.with_file_name(PROFILE_FILE_NAME)
}

fn encode(profiles: &BTreeMap<SpaceId, SlotProfile>) -> Vec<u8> {
    let spaces = profiles
        .iter()
        .map(|(space, profile)| (space.0.to_string(), profile.ratios().to_vec()))
        .collect::<BTreeMap<_, _>>();
    serde_json::to_vec(&serde_json::json!({ "spaces": spaces })).unwrap_or_else(|_| b"{}".to_vec())
}

fn decode(bytes: &[u8]) -> Result<BTreeMap<SpaceId, SlotProfile>, String> {
    let value: serde_json::Value =
        serde_json::from_slice(bytes).map_err(|error| error.to_string())?;
    let object = value
        .as_object()
        .ok_or_else(|| "root was not an object".to_string())?;
    if object.keys().any(|key| key != "spaces") {
        return Err("unexpected root field".into());
    }
    let spaces = object
        .get("spaces")
        .and_then(serde_json::Value::as_object)
        .ok_or_else(|| "spaces was not an object".to_string())?;
    let mut profiles = BTreeMap::new();
    for (raw_space, raw_ratios) in spaces {
        let space = raw_space
            .parse::<u64>()
            .map(SpaceId)
            .map_err(|_| format!("invalid SpaceId: {raw_space}"))?;
        let ratios = raw_ratios
            .as_array()
            .ok_or_else(|| format!("profile for Space {raw_space} was not an array"))?
            .iter()
            .map(|ratio| {
                ratio
                    .as_f64()
                    .ok_or_else(|| format!("profile for Space {raw_space} contained a non-number"))
            })
            .collect::<Result<Vec<_>, _>>()?;
        let profile = SlotProfile::from_ratios(ratios)
            .ok_or_else(|| format!("profile for Space {raw_space} contained an invalid ratio"))?;
        profiles.insert(space, profile);
    }
    Ok(profiles)
}

fn atomic_write(path: &Path, bytes: &[u8]) -> io::Result<()> {
    static NEXT_TEMP: AtomicU64 = AtomicU64::new(0);
    let sequence = NEXT_TEMP.fetch_add(1, Ordering::Relaxed);
    let mut temporary = path.as_os_str().to_owned();
    temporary.push(format!(".tmp.{}.{}", std::process::id(), sequence));
    let temporary = PathBuf::from(temporary);
    let result = (|| {
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temporary)?;
        file.write_all(bytes)?;
        file.sync_all()?;
        fs::rename(&temporary, path)
    })();
    if result.is_err() {
        let _ = fs::remove_file(&temporary);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::{SlotProfileStore, production_path};
    use slat_core::SlotProfile;
    use slat_platform_api::legacy::SpaceId;
    use std::collections::BTreeMap;
    use std::fs;
    use std::path::PathBuf;

    fn temporary_path(name: &str) -> PathBuf {
        std::env::temp_dir().join(format!("slat-profile-store-{}-{name}", std::process::id()))
    }

    fn cleanup(path: &std::path::Path) {
        let _ = fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn writes_only_space_to_slot_profile_facts() {
        let path = temporary_path("shape").join("profiles.json");
        cleanup(&path);
        let profiles = BTreeMap::from([
            (
                SpaceId(7),
                SlotProfile::from_ratios(vec![0.25, 0.75]).unwrap(),
            ),
            (SpaceId(9), SlotProfile::default()),
        ]);
        SlotProfileStore::at(&path)
            .save(&profiles)
            .expect("profile save succeeds");
        let text = fs::read_to_string(&path).unwrap();
        assert!(!text.contains("window"));
        assert!(!text.contains("chain"));
        assert!(!text.contains("focus"));
        let loaded = SlotProfileStore::at(&path).load();
        assert_eq!(loaded.profiles, profiles);
        assert!(loaded.diagnostic.is_none());
        assert_eq!(
            fs::read_dir(path.parent().unwrap()).unwrap().count(),
            1,
            "the atomic temporary file is renamed away"
        );
        cleanup(&path);
    }

    #[test]
    fn missing_and_invalid_files_fall_back_without_loading_partial_facts() {
        let path = temporary_path("invalid").join("profiles.json");
        cleanup(&path);
        let missing = SlotProfileStore::at(&path).load();
        assert!(missing.profiles.is_empty());
        assert!(missing.diagnostic.is_some());

        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, br#"{"spaces":{"7":[0.4],"8":[1.5]}}"#).unwrap();
        let invalid = SlotProfileStore::at(&path).load();
        assert!(invalid.profiles.is_empty());
        assert!(invalid.diagnostic.is_some());
        cleanup(&path);
    }

    #[test]
    fn production_path_is_adjacent_to_the_toml_config() {
        assert_eq!(
            production_path(std::path::Path::new("/tmp/home/.config/slat/config.toml")),
            std::path::PathBuf::from("/tmp/home/.config/slat/profiles.json")
        );
    }
}

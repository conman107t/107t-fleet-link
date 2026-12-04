// 107T Fleet Link: new file, not part of the original Hardpoint.
//! What the player chose to send, kept between runs in `settings.json` in the app's folder
//! (%APPDATA%\107T Fleet Command on Windows). No secrets are kept here.

use std::path::{Path, PathBuf};

use fleet_proto::card::{Consent, Sharing, card_fields};
use fleet_proto::consent::SendConsent;
use serde::{Deserialize, Serialize};

pub const FOLDER: &str = "107T Fleet Command";

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Settings {
    /// The fields the player sends, field by field.
    pub consent: SendConsent,
}

impl Default for Settings {
    /// Ship and character status on; the detail fields (power, shield faces, speed, altitude) off,
    /// since the board does not show them yet.
    fn default() -> Self {
        Self {
            consent: SendConsent::groups(Sharing {
                ship: true,
                character: true,
                detail: false,
            }),
        }
    }
}

impl Settings {
    /// Only card fields can be turned on: the detail fields stay off in version 1.
    pub fn set_fields<'a>(&mut self, ids: impl IntoIterator<Item = &'a str>) {
        let mut consent = SendConsent::none();
        let ids: Vec<&str> = ids.into_iter().collect();
        for f in card_fields() {
            consent.set(f.id, ids.contains(&f.id));
        }
        consent.group(Consent::Detail, false);
        self.consent = consent;
    }
}

/// The app's folder: %APPDATA% on Windows, Application Support on a Mac, ~/.config elsewhere.
pub fn folder() -> PathBuf {
    let home = std::env::home_dir().unwrap_or_default();
    let base = if cfg!(windows) {
        std::env::var_os("APPDATA")
            .map_or_else(|| home.join("AppData").join("Roaming"), PathBuf::from)
    } else if cfg!(target_os = "macos") {
        home.join("Library").join("Application Support")
    } else {
        std::env::var_os("XDG_CONFIG_HOME").map_or_else(|| home.join(".config"), PathBuf::from)
    };
    base.join(FOLDER)
}

pub fn load(path: &Path) -> Settings {
    std::fs::read_to_string(path)
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_default()
}

pub fn save(path: &Path, settings: &Settings) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = path.with_extension("json.tmp");
    std::fs::write(
        &tmp,
        serde_json::to_string_pretty(settings).unwrap_or_default(),
    )?;
    std::fs::rename(tmp, path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_send_ship_and_character_but_no_detail() {
        let s = Settings::default();
        assert!(s.consent.allows("ship.name") && s.consent.allows("char.health"));
        assert!(!s.consent.allows("detail.power"));
    }

    #[test]
    fn choosing_fields_cannot_turn_on_detail() {
        let mut s = Settings::default();
        s.set_fields(["ship.name", "detail.power", "made.up"]);
        assert!(s.consent.allows("ship.name"));
        assert!(!s.consent.allows("ship.hull"));
        assert!(!s.consent.allows("detail.power"));
    }

    #[test]
    fn settings_round_trip_on_disk() {
        let dir = std::env::temp_dir().join(format!("fc-settings-{}", crate::random_text(6)));
        let path = dir.join("settings.json");
        let mut s = Settings::default();
        s.set_fields(["ship.name"]);
        save(&path, &s).unwrap();
        assert_eq!(load(&path), s);
        let _ = std::fs::remove_dir_all(dir);
    }
}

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
    /// The overlay over the game.
    #[serde(default)]
    pub overlay: Overlay,
}

/// Where the overlay sits on the screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Corner {
    TopLeft,
    #[default]
    TopRight,
    BottomLeft,
    BottomRight,
}

pub const OVERLAY_MIN_SIZE: f64 = 0.6;
pub const OVERLAY_MAX_SIZE: f64 = 2.0;

/// The overlay: a small always-on-top window of tiles, one per person in the chosen groups.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Overlay {
    pub shown: bool,
    /// Group ids to show (their subgroups too). Empty: the group the player is in.
    pub groups: Vec<String>,
    pub corner: Corner,
    /// Tile scale, 0.6 to 2.
    pub size: f64,
}

impl Default for Overlay {
    fn default() -> Self {
        Self {
            shown: false,
            groups: Vec::new(),
            corner: Corner::default(),
            size: 1.0,
        }
    }
}

impl Overlay {
    /// Within limits: a size in range, at most 50 groups of sane ids.
    pub fn checked(mut self) -> Self {
        self.size = if self.size.is_finite() {
            self.size.clamp(OVERLAY_MIN_SIZE, OVERLAY_MAX_SIZE)
        } else {
            1.0
        };
        self.groups.retain(|g| !g.is_empty() && g.len() <= 64);
        self.groups.truncate(50);
        self
    }

    /// Where the overlay window goes on a monitor at (`x`, `y`), `w` by `h` physical pixels with
    /// the given scale factor: a strip down the chosen side, as wide as the tiles. The page puts
    /// the tiles at the strip's top or bottom.
    pub fn placement(&self, x: i32, y: i32, w: u32, h: u32, scale: f64) -> (i32, i32, u32, u32) {
        let wanted = (200.0 * self.size + 8.0) * scale;
        let width = if wanted.is_finite() && wanted > 0.0 {
            u32::try_from(wanted.round() as i64).unwrap_or(w).min(w)
        } else {
            w
        };
        let left = match self.corner {
            Corner::TopLeft | Corner::BottomLeft => x,
            Corner::TopRight | Corner::BottomRight => {
                x.saturating_add(i32::try_from(w - width).unwrap_or(0))
            }
        };
        (left, y, width, h)
    }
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
            overlay: Overlay::default(),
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
    #[test]
    fn overlay_sits_down_the_chosen_side() {
        let mut o = Overlay::default();
        // Top right on a 1920x1080 monitor at 100%: a 208-pixel strip at the right edge.
        assert_eq!(o.placement(0, 0, 1920, 1080, 1.0), (1712, 0, 208, 1080));
        o.corner = Corner::BottomLeft;
        o.size = 2.0;
        // A second monitor to the left, at 150%.
        assert_eq!(
            o.placement(-2560, 0, 2560, 1440, 1.5),
            (-2560, 0, 612, 1440)
        );
    }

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

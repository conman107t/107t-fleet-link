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
    /// The last session joined, for the Rejoin button: the server's and session's ids and
    /// names, nothing else.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_session: Option<crate::app::Target>,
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
    /// Where the player dragged it ([`Overlay::position`]).
    Custom,
}

/// A monitor in physical pixels, for placing the overlay.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Monitor {
    pub x: i32,
    pub y: i32,
    pub w: u32,
    pub h: u32,
    pub scale: f64,
}

impl Monitor {
    fn contains(&self, x: i32, y: i32) -> bool {
        let (x, y) = (i64::from(x), i64::from(y));
        x >= i64::from(self.x)
            && y >= i64::from(self.y)
            && x < i64::from(self.x) + i64::from(self.w)
            && y < i64::from(self.y) + i64::from(self.h)
    }
}

pub const OVERLAY_MIN_SIZE: f64 = 0.6;
pub const OVERLAY_MAX_SIZE: f64 = 2.0;

/// The overlay: a small always-on-top window of tiles, one per person in the player's own group.
/// Only that group, never a whole fleet: there is no setting to show others. (Settings saved by
/// older versions may carry a `groups` list; it is ignored.)
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Overlay {
    pub shown: bool,
    pub corner: Corner,
    /// Tile scale, 0.6 to 2.
    pub size: f64,
    /// With [`Corner::Custom`]: the top-left corner the player dragged it to, in physical pixels
    /// on the virtual desktop.
    pub position: Option<[i32; 2]>,
}

impl Default for Overlay {
    fn default() -> Self {
        Self {
            shown: false,
            corner: Corner::default(),
            size: 1.0,
            position: None,
        }
    }
}

impl Overlay {
    /// Within limits: a size in range.
    pub fn checked(mut self) -> Self {
        self.size = if self.size.is_finite() {
            self.size.clamp(OVERLAY_MIN_SIZE, OVERLAY_MAX_SIZE)
        } else {
            1.0
        };
        self
    }

    /// Where the overlay window goes: a strip as wide as the tiles, down the chosen side of the
    /// main monitor (the page puts the tiles at its top or bottom), or from the spot the player
    /// dragged it to down to that monitor's bottom edge. A dragged spot that is on no monitor any
    /// more (a screen was unplugged) falls back to the top right of the main one.
    pub fn placement(&self, monitors: &[Monitor], primary: usize) -> Option<(i32, i32, u32, u32)> {
        let width = |m: &Monitor| {
            let wanted = (200.0 * self.size + 8.0) * m.scale;
            if wanted.is_finite() && wanted > 0.0 {
                u32::try_from(wanted.round() as i64).unwrap_or(m.w).min(m.w)
            } else {
                m.w
            }
        };
        let offset = |n: u32| i32::try_from(n).unwrap_or(0);
        if let (Corner::Custom, Some([px, py])) = (self.corner, self.position)
            && let Some(m) = monitors.iter().find(|m| m.contains(px, py))
        {
            let w = width(m);
            let min_h = (120.0 * m.scale).round() as i32;
            let left = px.clamp(m.x, m.x + offset(m.w - w));
            let top = py.clamp(m.y, (m.y + offset(m.h) - min_h).max(m.y));
            let h = u32::try_from(m.y + offset(m.h) - top).unwrap_or(m.h);
            return Some((left, top, w, h));
        }
        let m = monitors.get(primary).or_else(|| monitors.first())?;
        let w = width(m);
        let left = match self.corner {
            Corner::TopLeft | Corner::BottomLeft => m.x,
            Corner::TopRight | Corner::BottomRight | Corner::Custom => {
                m.x.saturating_add(offset(m.w - w))
            }
        };
        Some((left, m.y, w, m.h))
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
            last_session: None,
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
        let main = Monitor {
            x: 0,
            y: 0,
            w: 1920,
            h: 1080,
            scale: 1.0,
        };
        let left = Monitor {
            x: -2560,
            y: 0,
            w: 2560,
            h: 1440,
            scale: 1.5,
        };
        let mut o = Overlay::default();
        // Top right on a 1920x1080 monitor at 100%: a 208-pixel strip at the right edge.
        assert_eq!(o.placement(&[main], 0), Some((1712, 0, 208, 1080)));
        o.corner = Corner::BottomLeft;
        o.size = 2.0;
        // A second monitor to the left, at 150%, as the main one.
        assert_eq!(o.placement(&[main, left], 1), Some((-2560, 0, 612, 1440)));
        // Dragged to the middle of the left monitor: from there down to its bottom.
        o.corner = Corner::Custom;
        o.size = 1.0;
        o.position = Some([-1500, 400]);
        assert_eq!(o.placement(&[main, left], 0), Some((-1500, 400, 312, 1040)));
        // Hard against the right edge: kept on screen.
        o.position = Some([1900, 1070]);
        assert_eq!(o.placement(&[main, left], 0), Some((1712, 960, 208, 120)));
        // That monitor is gone: back to the top right of the main one.
        o.position = Some([-1500, 400]);
        assert_eq!(o.placement(&[main], 0), Some((1712, 0, 208, 1080)));
        assert_eq!(o.placement(&[], 0), None);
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
        s.last_session = Some(crate::app::Target {
            guild: "1".into(),
            guild_name: "107T".into(),
            session: "abc".into(),
            session_name: "Mining run".into(),
        });
        save(&path, &s).unwrap();
        assert_eq!(load(&path), s);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn settings_saved_before_the_rejoin_button_still_load() {
        let mut old = serde_json::to_value(Settings::default()).unwrap();
        old.as_object_mut().unwrap().remove("last_session");
        let s: Settings = serde_json::from_value(old).unwrap();
        assert_eq!(s, Settings::default());
        // Nothing to rejoin is not written at all.
        assert!(
            serde_json::to_value(&s)
                .unwrap()
                .get("last_session")
                .is_none()
        );
    }
}

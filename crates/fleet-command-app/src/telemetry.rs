// 107T Fleet Link: new file, not part of the original Hardpoint.
//! Turning on Star Citizen 4.x's telemetry. The game serves it only when the Windows user
//! environment variable `GRPC_CLIENT_SERVER_ENABLED` is `true`, read from the RSI Launcher's
//! environment when the launcher starts. This module reads that setting and, only when the player
//! clicks the button for it, sets it with Windows' own `setx` (the same as typing
//! `setx GRPC_CLIENT_SERVER_ENABLED true`). It is a per-user setting: no administrator rights, and
//! nothing outside the player's own account changes. The launcher still has to be restarted by
//! the player; the app never closes other programs.

use std::sync::Mutex;
use std::time::{Duration, Instant};

use serde::Serialize;

pub const VARIABLE: &str = "GRPC_CLIENT_SERVER_ENABLED";

/// How long a read of the setting is reused (the control page asks every second).
const REUSE: Duration = Duration::from_secs(15);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Switch {
    On,
    Off,
    /// Not Windows (development on a Mac), or the setting could not be read.
    Unsupported,
}

static LAST: Mutex<Option<(Instant, Switch)>> = Mutex::new(None);

/// Whether a value of the variable turns the telemetry on.
pub fn is_on(value: &str) -> bool {
    let v = value.trim();
    v.eq_ignore_ascii_case("true") || v == "1"
}

/// The variable's value in the output of `reg query HKCU\Environment /v GRPC_CLIENT_SERVER_ENABLED`.
pub fn parse_reg_query(output: &str) -> Option<String> {
    output.lines().find_map(|line| {
        let mut parts = line.split_whitespace();
        if !parts.next()?.eq_ignore_ascii_case(VARIABLE) {
            return None;
        }
        let _type = parts.next()?;
        Some(parts.collect::<Vec<_>>().join(" "))
    })
}

/// The setting now, read at most every 15 seconds. Blocking: call it off the async threads.
pub fn status() -> Switch {
    let mut last = LAST
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if let Some((at, s)) = *last
        && at.elapsed() < REUSE
    {
        return s;
    }
    let s = imp::read();
    *last = Some((Instant::now(), s));
    s
}

/// Turns the setting on (the player clicked the button). Blocking.
pub fn turn_on() -> Result<Switch, String> {
    imp::turn_on()?;
    let s = imp::read();
    *LAST
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner) = Some((Instant::now(), s));
    if s == Switch::On {
        tracing::info!("game telemetry setting turned on");
        Ok(s)
    } else {
        Err("Windows did not keep the setting".to_owned())
    }
}

#[cfg(windows)]
mod imp {
    use std::os::windows::process::CommandExt;
    use std::path::PathBuf;
    use std::process::Command;

    use super::{Switch, VARIABLE, is_on, parse_reg_query};

    /// No console window flashes up from the app's window.
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;

    /// Windows' own tools by full path, never whatever a search path would find first.
    fn system32(exe: &str) -> PathBuf {
        let root = std::env::var_os("SystemRoot").unwrap_or_else(|| "C:\\Windows".into());
        PathBuf::from(root).join("System32").join(exe)
    }

    pub fn read() -> Switch {
        let out = Command::new(system32("reg.exe"))
            .args(["query", r"HKCU\Environment", "/v", VARIABLE])
            .creation_flags(CREATE_NO_WINDOW)
            .output();
        match out {
            // reg.exe fails when the variable is not there at all: that is "off".
            Ok(o) if !o.status.success() => Switch::Off,
            Ok(o) => match parse_reg_query(&String::from_utf8_lossy(&o.stdout)) {
                Some(v) if is_on(&v) => Switch::On,
                _ => Switch::Off,
            },
            Err(e) => {
                tracing::warn!("cannot read the telemetry setting: {e}");
                Switch::Unsupported
            }
        }
    }

    pub fn turn_on() -> Result<(), String> {
        let out = Command::new(system32("setx.exe"))
            .args([VARIABLE, "true"])
            .creation_flags(CREATE_NO_WINDOW)
            .output()
            .map_err(|e| format!("cannot run setx: {e}"))?;
        if out.status.success() {
            Ok(())
        } else {
            Err(format!(
                "setx failed: {}",
                String::from_utf8_lossy(&out.stderr).trim()
            ))
        }
    }
}

#[cfg(not(windows))]
mod imp {
    use super::Switch;

    pub fn read() -> Switch {
        Switch::Unsupported
    }

    pub fn turn_on() -> Result<(), String> {
        Err("this only works on Windows".to_owned())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_value_from_reg_query_output() {
        let out = "\r\nHKEY_CURRENT_USER\\Environment\r\n    GRPC_CLIENT_SERVER_ENABLED    REG_SZ    true\r\n\r\n";
        assert_eq!(parse_reg_query(out).as_deref(), Some("true"));
        assert!(is_on("true") && is_on("TRUE") && is_on("1"));
        assert!(!is_on("false") && !is_on("") && !is_on("0"));
        assert_eq!(parse_reg_query("HKEY_CURRENT_USER\\Environment\r\n"), None);
    }
}

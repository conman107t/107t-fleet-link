// 107T Fleet Link: new file, not part of the original Hardpoint.
//! Where the login credential and the game's telemetry passphrase are kept between runs: Windows
//! Credential Manager, which Windows protects for the signed-in Windows user. Elsewhere
//! (development on a Mac) they are kept in memory only, so they are asked for again each run.
//! Neither is ever written to the settings file or the log.

use crate::site::Account;

#[cfg(windows)]
const SERVICE: &str = "107T Fleet Command";
#[cfg(windows)]
const USER: &str = "login";
#[cfg(windows)]
const PASSPHRASE: &str = "game passphrase";

pub struct Vault {
    #[cfg(not(windows))]
    memory: std::sync::Mutex<Option<Account>>,
    #[cfg(not(windows))]
    passphrase: std::sync::Mutex<Option<String>>,
}

impl Default for Vault {
    fn default() -> Self {
        Self::new()
    }
}

impl Vault {
    pub fn new() -> Self {
        Self {
            #[cfg(not(windows))]
            memory: std::sync::Mutex::new(None),
            #[cfg(not(windows))]
            passphrase: std::sync::Mutex::new(None),
        }
    }

    /// The game's telemetry passphrase, if one was saved.
    #[cfg(windows)]
    pub fn passphrase(&self) -> Option<String> {
        keyring::Entry::new(SERVICE, PASSPHRASE)
            .ok()?
            .get_password()
            .ok()
    }

    #[cfg(not(windows))]
    pub fn passphrase(&self) -> Option<String> {
        self.passphrase.lock().ok()?.clone()
    }

    /// Saves the passphrase, or forgets it (`None`).
    #[cfg(windows)]
    pub fn set_passphrase(&self, passphrase: Option<&str>) {
        let Ok(entry) = keyring::Entry::new(SERVICE, PASSPHRASE) else {
            return;
        };
        let done = match passphrase {
            Some(p) => entry.set_password(p),
            None => match entry.delete_credential() {
                Err(keyring::Error::NoEntry) => Ok(()),
                other => other,
            },
        };
        if let Err(e) = done {
            tracing::warn!("could not save the game passphrase: {e}");
        }
    }

    #[cfg(not(windows))]
    pub fn set_passphrase(&self, passphrase: Option<&str>) {
        if let Ok(mut m) = self.passphrase.lock() {
            *m = passphrase.map(str::to_owned);
        }
    }

    /// The saved login, if any and not expired.
    pub fn load(&self) -> Option<Account> {
        let account = self.read()?;
        (account.expires > crate::now_secs() + 60).then_some(account)
    }

    #[cfg(windows)]
    fn read(&self) -> Option<Account> {
        let entry = keyring::Entry::new(SERVICE, USER).ok()?;
        serde_json::from_str(&entry.get_password().ok()?).ok()
    }

    #[cfg(not(windows))]
    fn read(&self) -> Option<Account> {
        self.memory.lock().ok()?.clone()
    }

    #[cfg(windows)]
    pub fn save(&self, account: &Account) {
        let saved = keyring::Entry::new(SERVICE, USER)
            .and_then(|e| e.set_password(&serde_json::to_string(account).unwrap_or_default()));
        if let Err(e) = saved {
            tracing::warn!("could not save the login: {e}");
        }
    }

    #[cfg(not(windows))]
    pub fn save(&self, account: &Account) {
        if let Ok(mut m) = self.memory.lock() {
            *m = Some(account.clone());
        }
    }

    #[cfg(windows)]
    pub fn clear(&self) {
        if let Ok(entry) = keyring::Entry::new(SERVICE, USER) {
            let _ = entry.delete_credential();
        }
    }

    #[cfg(not(windows))]
    pub fn clear(&self) {
        if let Ok(mut m) = self.memory.lock() {
            *m = None;
        }
    }
}

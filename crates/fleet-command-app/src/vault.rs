// 107T Fleet Link: new file, not part of the original Hardpoint.
//! Where the login credential is kept between runs: Windows Credential Manager, which Windows
//! protects for the signed-in Windows user. Elsewhere (development on a Mac) it is kept in memory
//! only, so the app logs in again each run.

use crate::site::Account;

#[cfg(windows)]
const SERVICE: &str = "107T Fleet Command";
#[cfg(windows)]
const USER: &str = "login";

pub struct Vault {
    #[cfg(not(windows))]
    memory: std::sync::Mutex<Option<Account>>,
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

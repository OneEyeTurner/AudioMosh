//! `discord.json` and `friends.json`, beside the identity key. `mosh_core` reads and writes
//! their text. Only their user may read them (`files::write_atomic`).

use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use mosh_core::discord::{self, Account};
use mosh_core::friends::{self, Friends};
use tauri::{AppHandle, Manager};

use crate::files::{beside_identity, write_atomic};

/// Where the two files are. None where the system has no config folder: the sign-in then lasts
/// until the app closes.
#[derive(Debug, Clone, Default)]
pub struct Files {
    pub account: Option<PathBuf>,
    pub friends: Option<PathBuf>,
}

impl Files {
    pub fn of(app: &AppHandle) -> Self {
        let beside = |name| beside_identity(app.path().app_config_dir(), name);
        Self {
            account: beside(discord::FILE),
            friends: beside(friends::FILE),
        }
    }

    /// The signed-in account and its friends. None when there is no file or it does not read,
    /// which leaves the friends file alone and unread.
    pub fn load(&self) -> Option<(Account, Friends)> {
        let account = read(self.account.as_deref()).and_then(|t| Account::parse(&t))?;
        let friends = read(self.friends.as_deref())
            .and_then(|t| Friends::parse(&t))
            .unwrap_or_default();
        Some((account, friends))
    }

    pub fn save_account(&self, account: &Account) {
        save(
            self.account.as_deref(),
            account.to_json().as_bytes(),
            "the sign-in",
        );
    }

    pub fn save_friends(&self, friends: &Friends) {
        save(
            self.friends.as_deref(),
            friends.to_json().as_bytes(),
            "the friends list",
        );
    }

    pub fn delete_account(&self) {
        delete(self.account.as_deref(), "the sign-in");
    }

    pub fn delete_friends(&self) {
        delete(self.friends.as_deref(), "the friends list");
    }
}

fn read(path: Option<&Path>) -> Option<String> {
    std::fs::read_to_string(path?).ok()
}

fn save(path: Option<&Path>, bytes: &[u8], what: &str) {
    if let Some(path) = path
        && let Err(e) = write_atomic(path, bytes)
    {
        eprintln!("discord: could not save {what} ({:?})", e.kind());
    }
}

/// A file that cannot be deleted is emptied, so the next start still reads as signed out.
fn delete(path: Option<&Path>, what: &str) {
    if let Some(path) = path
        && let Err(e) = std::fs::remove_file(path)
        && e.kind() != ErrorKind::NotFound
    {
        eprintln!("discord: could not delete {what} ({:?})", e.kind());
        save(Some(path), b"{}", what);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::files::downgrade_fixture;

    #[test]
    fn this_build_writes_discord_json_as_its_fixture() {
        downgrade_fixture(discord::FILE, discord::fixture().to_json().as_bytes());
    }

    #[test]
    fn this_build_writes_friends_json_as_its_fixture() {
        downgrade_fixture(friends::FILE, friends::fixture().to_json().as_bytes());
    }
}

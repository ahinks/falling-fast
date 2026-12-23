//! Keys and tokens in the OS keyring (Secret Service on Linux, Credential
//! Manager on Windows). Nothing here writes a secret to a file; the account
//! names are the brain's environment variable names (`OPENROUTER_API_KEY`, ...).

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use keyring_core::{CredentialStore, Entry, Error};

const SERVICE: &str = "fallingfast-tray";

#[derive(Clone)]
enum Store {
    Keyring,
    /// Tests only: nothing touches the real keyring.
    Memory(Arc<Mutex<HashMap<String, String>>>),
    /// Tests only: a keyring that is locked or has no Secret Service.
    Failing,
    /// Tests only: works, except that this one account cannot be deleted.
    Stubborn(Arc<Mutex<HashMap<String, String>>>, String),
}

#[derive(Clone)]
pub struct Secrets(Store);

impl Secrets {
    pub fn failing() -> Self {
        Self(Store::Failing)
    }

    /// Tests only: an in-memory keyring that refuses to delete `account`.
    pub fn stubborn(account: &str) -> Self {
        Self(Store::Stubborn(Arc::default(), account.to_owned()))
    }

    pub fn os() -> Self {
        Self(Store::Keyring)
    }

    pub fn in_memory() -> Self {
        Self(Store::Memory(Arc::default()))
    }

    /// `Ok(None)` when nothing is saved under `account`.
    pub fn get(&self, account: &str) -> Result<Option<String>, String> {
        match &self.0 {
            Store::Memory(map) | Store::Stubborn(map, _) => Ok(lock(map).get(account).cloned()),
            Store::Failing => Err(UNAVAILABLE.into()),
            Store::Keyring => keyring(account, |entry| entry.get_password()),
        }
    }

    pub fn set(&self, account: &str, value: &str) -> Result<(), String> {
        match &self.0 {
            Store::Memory(map) | Store::Stubborn(map, _) => {
                lock(map).insert(account.to_owned(), value.to_owned());
                Ok(())
            }
            Store::Failing => Err(UNAVAILABLE.into()),
            Store::Keyring => keyring(account, |entry| entry.set_password(value)).map(drop),
        }
    }

    /// Deleting something that is not there is fine.
    pub fn delete(&self, account: &str) -> Result<(), String> {
        match &self.0 {
            Store::Memory(map) => {
                lock(map).remove(account);
                Ok(())
            }
            Store::Stubborn(_, stuck) if stuck == account => Err(UNAVAILABLE.into()),
            Store::Stubborn(map, _) => {
                lock(map).remove(account);
                Ok(())
            }
            Store::Failing => Err(UNAVAILABLE.into()),
            Store::Keyring => keyring(account, |entry| entry.delete_credential()).map(drop),
        }
    }

    /// A saved, non-empty value.
    pub fn has(&self, account: &str) -> bool {
        matches!(self.get(account), Ok(Some(v)) if !v.is_empty())
    }
}

const UNAVAILABLE: &str =
    "The system keyring is not available (locked or not running). Falling Fast cannot save or read keys without it.";

fn lock(map: &Mutex<HashMap<String, String>>) -> std::sync::MutexGuard<'_, HashMap<String, String>> {
    map.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// `run` on `account`'s entry; `None` when nothing is saved there. The store
/// is opened when needed, so a keyring that starts after the app (both start
/// at login) is found by the next try, and one that was restarted by this one.
fn keyring<T>(account: &str, run: impl Fn(&Entry) -> Result<T, Error>) -> Result<Option<T>, String> {
    retried(
        || {
            if keyring_core::get_default_store().is_none() {
                keyring_core::set_default_store(open_store()?);
            }
            run(&Entry::new(SERVICE, account)?)
        },
        || drop(keyring_core::unset_default_store()),
    )
}

/// `attempt`, and once more after `forget` when the connection to the keyring
/// was dead. Not when the keyring is locked or the user said no to its
/// question: that would ask again.
fn retried<T>(attempt: impl Fn() -> Result<T, Error>, forget: impl Fn()) -> Result<Option<T>, String> {
    let mut result = attempt();
    if matches!(result, Err(Error::PlatformFailure(_))) {
        forget();
        result = attempt();
    }
    match result {
        Ok(value) => Ok(Some(value)),
        Err(Error::NoEntry) => Ok(None),
        Err(e) => Err(describe(&e)),
    }
}

#[cfg(target_os = "linux")]
fn open_store() -> Result<Arc<CredentialStore>, Error> {
    Ok(zbus_secret_service_keyring_store::Store::new()?)
}

#[cfg(windows)]
fn open_store() -> Result<Arc<CredentialStore>, Error> {
    Ok(windows_native_keyring_store::Store::new()?)
}

#[cfg(not(any(target_os = "linux", windows)))]
fn open_store() -> Result<Arc<CredentialStore>, Error> {
    Err(Error::NoDefaultStore)
}

/// Plain words; the keyring's own errors never carry the secret.
fn describe(e: &Error) -> String {
    format!("The system keyring is not available ({e}). Falling Fast cannot save or read keys without it.")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn set_get_delete_round_trip() {
        let s = Secrets::in_memory();
        assert_eq!(s.get("A_KEY"), Ok(None));
        s.set("A_KEY", "v1").unwrap();
        assert_eq!(s.get("A_KEY"), Ok(Some("v1".into())));
        assert!(s.has("A_KEY"));
        s.delete("A_KEY").unwrap();
        assert_eq!(s.get("A_KEY"), Ok(None));
        s.delete("A_KEY").unwrap();
    }

    #[test]
    fn clones_share_one_store() {
        let a = Secrets::in_memory();
        let b = a.clone();
        a.set("K", "v").unwrap();
        assert!(b.has("K"));
    }

    #[test]
    fn a_dead_connection_is_opened_again_once_and_a_no_is_not_asked_twice() {
        use std::cell::Cell;
        let (tries, opened) = (Cell::new(0), Cell::new(0));
        let run = |answers: &dyn Fn(u32) -> Result<u8, Error>| {
            tries.set(0);
            opened.set(0);
            let result = retried(
                || {
                    tries.set(tries.get() + 1);
                    answers(tries.get())
                },
                || opened.set(opened.get() + 1),
            );
            (result.is_ok(), tries.get(), opened.get())
        };
        let gone = || Err(Error::PlatformFailure("no such session".into()));
        assert_eq!(run(&|_| Ok(1)), (true, 1, 0));
        assert_eq!(run(&|n| if n == 1 { gone() } else { Ok(1) }), (true, 2, 1));
        assert_eq!(run(&|_| gone()), (false, 2, 1));
        assert_eq!(run(&|_| Err(Error::NoStorageAccess("dismissed".into()))), (false, 1, 0));
        assert_eq!(retried(|| Err::<u8, _>(Error::NoEntry), || {}), Ok(None));
    }
}

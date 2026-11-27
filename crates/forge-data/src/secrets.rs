use std::collections::HashMap;
use std::sync::Mutex;

use anyhow::Context as _;

/// Somewhere safe to keep credentials such as API keys: the operating
/// system's own store in a shipped app, memory in tests.
pub trait SecretStore: Send + Sync + 'static {
    /// The secret called `name`, or `None` if none is stored.
    fn get(&self, name: &str) -> anyhow::Result<Option<String>>;

    /// Stores a secret, replacing any already stored under the name.
    fn set(&self, name: &str, secret: &str) -> anyhow::Result<()>;

    /// Removes a secret. Removing one that is not there is not an error.
    fn delete(&self, name: &str) -> anyhow::Result<()>;
}

/// The operating system's credential store: Keychain on macOS, Credential
/// Manager on Windows, the Secret Service (GNOME Keyring, KWallet) on
/// Linux. Secrets are encrypted by the system and tied to the user's login,
/// and never touch the app's own files.
pub struct Keychain {
    service: String,
}

impl Keychain {
    /// `service` is the name the secrets are filed under, shown to the user
    /// by the system's own tools. Use the app's name or bundle identifier.
    pub fn new(service: impl Into<String>) -> Self {
        Self { service: service.into() }
    }

    fn entry(&self, name: &str) -> anyhow::Result<keyring::Entry> {
        keyring::Entry::new(&self.service, name).context("the system's credential store is not available")
    }
}

impl SecretStore for Keychain {
    fn get(&self, name: &str) -> anyhow::Result<Option<String>> {
        match self.entry(name)?.get_password() {
            Ok(secret) => Ok(Some(secret)),
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(error) => Err(error).with_context(|| format!("could not read `{name}` from the system's credential store")),
        }
    }

    fn set(&self, name: &str, secret: &str) -> anyhow::Result<()> {
        self.entry(name)?
            .set_password(secret)
            .with_context(|| format!("could not save `{name}` to the system's credential store"))
    }

    fn delete(&self, name: &str) -> anyhow::Result<()> {
        match self.entry(name)?.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(error) => Err(error).with_context(|| format!("could not remove `{name}` from the system's credential store")),
        }
    }
}

/// Keeps secrets in memory and forgets them when dropped. For tests, and
/// for running without touching the real credential store.
#[derive(Default)]
pub struct MemorySecrets {
    secrets: Mutex<HashMap<String, String>>,
}

impl SecretStore for MemorySecrets {
    fn get(&self, name: &str) -> anyhow::Result<Option<String>> {
        Ok(self.secrets.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).get(name).cloned())
    }

    fn set(&self, name: &str, secret: &str) -> anyhow::Result<()> {
        self.secrets.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).insert(name.to_owned(), secret.to_owned());
        Ok(())
    }

    fn delete(&self, name: &str) -> anyhow::Result<()> {
        self.secrets.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).remove(name);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn check(store: &dyn SecretStore, name: &str) {
        store.delete(name).unwrap();
        assert_eq!(store.get(name).unwrap(), None);
        store.set(name, "sk-first").unwrap();
        store.set(name, "sk-second \u{1F511}").unwrap();
        assert_eq!(store.get(name).unwrap().as_deref(), Some("sk-second \u{1F511}"));
        store.delete(name).unwrap();
        assert_eq!(store.get(name).unwrap(), None);
        // Deleting what is not there is fine.
        store.delete(name).unwrap();
    }

    #[test]
    fn secrets_in_memory_can_be_stored_replaced_and_removed() {
        check(&MemorySecrets::default(), "api-key");
    }

    /// Touches the real credential store of whoever runs it, so it only
    /// runs when asked for: `cargo test -p forge-data -- --ignored`.
    #[test]
    #[ignore = "uses the operating system's real credential store"]
    fn secrets_in_the_system_store_can_be_stored_replaced_and_removed() {
        check(&Keychain::new("dev.forge.tests"), "forge-data-test-key");
    }
}

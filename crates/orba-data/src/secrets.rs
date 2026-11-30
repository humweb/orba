use std::collections::{BTreeMap, HashMap, HashSet};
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
///
/// On macOS all of an app's secrets are kept in one keychain item, read
/// once and then held in memory, because macOS asks the user for permission
/// per item: one item means one question when the app starts, not one per
/// API key and password. Elsewhere each secret is an entry of its own
/// (Windows limits an entry to 2.5 KB).
pub struct Keychain {
    #[cfg(target_os = "macos")]
    store: Bundled<Entries>,
    #[cfg(not(target_os = "macos"))]
    store: Entries,
}

impl Keychain {
    /// `service` is the name the secrets are filed under, shown to the user
    /// by the system's own tools. Use the app's name or bundle identifier.
    pub fn new(service: impl Into<String>) -> Self {
        let entries = Entries { service: service.into() };
        #[cfg(target_os = "macos")]
        let store = Bundled::new(entries, BUNDLE_NAME);
        #[cfg(not(target_os = "macos"))]
        let store = entries;
        Self { store }
    }
}

impl SecretStore for Keychain {
    fn get(&self, name: &str) -> anyhow::Result<Option<String>> {
        self.store.get(name)
    }

    fn set(&self, name: &str, secret: &str) -> anyhow::Result<()> {
        self.store.set(name, secret)
    }

    fn delete(&self, name: &str) -> anyhow::Result<()> {
        self.store.delete(name)
    }
}

/// The name of the one item that holds all an app's secrets on macOS.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
const BUNDLE_NAME: &str = "orba.secrets";

/// One credential-store entry per secret.
struct Entries {
    service: String,
}

impl Entries {
    fn entry(&self, name: &str) -> anyhow::Result<keyring::Entry> {
        keyring::Entry::new(&self.service, name).context("the system's credential store is not available")
    }
}

impl SecretStore for Entries {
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

/// Keeps every secret in one entry of `inner`, as JSON, read the first time
/// one is asked for and held in memory after. A secret still kept in an
/// entry of its own, as before, is moved into the bundle when first read.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
struct Bundled<S> {
    inner: S,
    name: &'static str,
    state: Mutex<BundleState>,
}

// Only macOS keeps secrets in one bundle; elsewhere this is used by the tests alone.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
#[derive(Default)]
struct BundleState {
    /// `None` until the bundle has been read.
    secrets: Option<BTreeMap<String, String>>,
    /// Names already looked for in entries of their own, found or not.
    looked_for: HashSet<String>,
}

#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
impl<S: SecretStore> Bundled<S> {
    fn new(inner: S, name: &'static str) -> Self {
        Self { inner, name, state: Mutex::new(BundleState::default()) }
    }

    /// Runs `f` on the secrets, reading them first if they have not been.
    /// The lock is held throughout, so two threads asking at once cause one
    /// read, and the user one question.
    fn with<T>(&self, f: impl FnOnce(&mut BundleState, &S) -> anyhow::Result<T>) -> anyhow::Result<T> {
        let mut state = self.state.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        if state.secrets.is_none() {
            let secrets = match self.inner.get(self.name)? {
                // A bundle that cannot be read is an error rather than
                // replaced, so a fault never loses every saved secret.
                Some(json) => serde_json::from_str(&json).context("the app's saved secrets could not be read")?,
                None => BTreeMap::new(),
            };
            state.secrets = Some(secrets);
        }
        f(&mut state, &self.inner)
    }

    fn save(&self, secrets: &BTreeMap<String, String>) -> anyhow::Result<()> {
        if secrets.is_empty() {
            self.inner.delete(self.name)
        } else {
            self.inner.set(self.name, &serde_json::to_string(secrets)?)
        }
    }
}

impl<S: SecretStore> SecretStore for Bundled<S> {
    fn get(&self, name: &str) -> anyhow::Result<Option<String>> {
        self.with(|state, inner| {
            let secrets = state.secrets.as_mut().expect("read above");
            if let Some(secret) = secrets.get(name) {
                return Ok(Some(secret.clone()));
            }
            if name == self.name || !state.looked_for.insert(name.to_owned()) {
                return Ok(None);
            }
            // Kept the old way: move it into the bundle. If that cannot be
            // saved, the secret is still returned and left where it was.
            let Some(secret) = inner.get(name)? else { return Ok(None) };
            secrets.insert(name.to_owned(), secret.clone());
            if self.save(secrets).is_ok() {
                let _ = inner.delete(name);
            } else {
                secrets.remove(name);
            }
            Ok(Some(secret))
        })
    }

    fn set(&self, name: &str, secret: &str) -> anyhow::Result<()> {
        self.with(|state, inner| {
            let secrets = state.secrets.as_mut().expect("read above");
            let before = secrets.insert(name.to_owned(), secret.to_owned());
            if let Err(error) = self.save(secrets) {
                match before {
                    Some(before) => secrets.insert(name.to_owned(), before),
                    None => secrets.remove(name),
                };
                return Err(error);
            }
            // An entry of its own left from before would otherwise come back after a delete.
            if state.looked_for.insert(name.to_owned()) {
                let _ = inner.delete(name);
            }
            Ok(())
        })
    }

    fn delete(&self, name: &str) -> anyhow::Result<()> {
        self.with(|state, inner| {
            let secrets = state.secrets.as_mut().expect("read above");
            if let Some(before) = secrets.remove(name)
                && let Err(error) = self.save(secrets)
            {
                secrets.insert(name.to_owned(), before);
                return Err(error);
            }
            state.looked_for.insert(name.to_owned());
            inner.delete(name)
        })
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

/// The secrets of records the app keeps: the password of each saved
/// connection, the token of each account. The record itself lives in the
/// app's database; its secret lives in the credential store under a name
/// made from the kind of record and its id, and the two are kept in step.
///
/// ```
/// use std::sync::Arc;
/// use orba_data::{MemorySecrets, RecordSecrets};
///
/// let secrets = RecordSecrets::new(Arc::new(MemorySecrets::default()), "connection");
/// // Save the row, then its secret; if the secret cannot be kept, the
/// // row is taken back out, so there is never a record without one.
/// let id = secrets.save(Some("hunter2"), || Ok(7), |_id| Ok(())).unwrap();
/// assert_eq!(secrets.get(&id).unwrap().as_deref(), Some("hunter2"));
/// // Delete the secret with the row.
/// secrets.delete(&id).unwrap();
/// assert_eq!(secrets.get(&id).unwrap(), None);
/// ```
#[derive(Clone)]
pub struct RecordSecrets {
    store: std::sync::Arc<dyn SecretStore>,
    kind: String,
}

impl RecordSecrets {
    /// `kind` names the kind of record, such as `connection`. Do not
    /// change it once the app has users: their secrets are filed under it.
    pub fn new(store: std::sync::Arc<dyn SecretStore>, kind: impl Into<String>) -> Self {
        Self { store, kind: kind.into() }
    }

    /// The name a record's secret is stored under.
    pub fn name(&self, id: &impl std::fmt::Display) -> String {
        format!("{}-{id}", self.kind)
    }

    pub fn get(&self, id: &impl std::fmt::Display) -> anyhow::Result<Option<String>> {
        self.store.get(&self.name(id))
    }

    /// Stores a record's secret. `None` or an empty secret removes it.
    pub fn set(&self, id: &impl std::fmt::Display, secret: Option<&str>) -> anyhow::Result<()> {
        match secret.filter(|secret| !secret.is_empty()) {
            Some(secret) => self.store.set(&self.name(id), secret),
            None => self.store.delete(&self.name(id)),
        }
    }

    /// Removes a record's secret. Call it when the record is deleted.
    pub fn delete(&self, id: &impl std::fmt::Display) -> anyhow::Result<()> {
        self.store.delete(&self.name(id))
    }

    /// Saves a record and its secret as one step. `save` writes the row
    /// and returns its id; the secret is then stored under that id. If
    /// storing it fails, `undo` is called to take the row back out (or
    /// put the old one back), and the failure is returned, so the app
    /// never keeps a record whose secret was lost.
    ///
    /// This order suits a new record, which has no id until its row is
    /// written. To change an existing record and its secret, store the
    /// secret first with [`Self::set`] and write the row only if that
    /// worked: a failed keychain write then leaves the old row alone.
    ///
    /// `None` for the secret leaves whatever is stored as it is, for
    /// saving a record whose secret the user did not retype. To remove a
    /// secret, call [`Self::set`] with `None`.
    pub fn save<Id: std::fmt::Display>(&self, secret: Option<&str>, save: impl FnOnce() -> anyhow::Result<Id>, undo: impl FnOnce(&Id) -> anyhow::Result<()>) -> anyhow::Result<Id> {
        let id = save()?;
        let Some(secret) = secret else { return Ok(id) };
        if let Err(error) = self.set(&id, Some(secret)) {
            let error = error.context("the secret could not be kept, so the record was not saved");
            return Err(match undo(&id) {
                Ok(()) => error,
                Err(undo_error) => error.context(format!("and taking the record back out failed too: {undo_error:#}")),
            });
        }
        Ok(id)
    }
}

#[cfg(test)]
mod record_tests {
    use super::*;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};

    /// A store that refuses to keep anything.
    struct Locked;

    impl SecretStore for Locked {
        fn get(&self, _: &str) -> anyhow::Result<Option<String>> {
            Ok(None)
        }
        fn set(&self, _: &str, _: &str) -> anyhow::Result<()> {
            anyhow::bail!("the keychain is locked")
        }
        fn delete(&self, _: &str) -> anyhow::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn a_record_is_taken_back_out_when_its_secret_cannot_be_kept() {
        let undone = AtomicBool::new(false);
        let secrets = RecordSecrets::new(Arc::new(Locked), "connection");
        let error = secrets
            .save(Some("hunter2"), || Ok(7), |id| {
                assert_eq!(*id, 7);
                undone.store(true, Ordering::SeqCst);
                Ok(())
            })
            .unwrap_err();
        assert!(undone.load(Ordering::SeqCst));
        assert!(format!("{error:#}").contains("the keychain is locked"), "{error:#}");
        // Saving without retyping the secret touches neither.
        assert_eq!(secrets.save(None, || Ok(8), |_| panic!("nothing to undo")).unwrap(), 8);
    }

    #[test]
    fn each_kind_of_record_keeps_its_secrets_apart() {
        let store: Arc<dyn SecretStore> = Arc::new(MemorySecrets::default());
        let (connections, accounts) = (RecordSecrets::new(store.clone(), "connection"), RecordSecrets::new(store, "account"));
        connections.set(&1, Some("a")).unwrap();
        accounts.set(&1, Some("b")).unwrap();
        assert_eq!(connections.get(&1).unwrap().as_deref(), Some("a"));
        assert_eq!(accounts.get(&1).unwrap().as_deref(), Some("b"));
        // An empty secret removes what was stored.
        connections.set(&1, Some("")).unwrap();
        assert_eq!(connections.get(&1).unwrap(), None);
        assert_eq!(connections.name(&42), "connection-42");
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

    /// A store that counts how often it is read, as macOS asks the user once per read.
    #[derive(Default)]
    struct Counted {
        secrets: MemorySecrets,
        reads: std::sync::atomic::AtomicUsize,
    }

    /// Shared, so the test can look inside while the bundle owns it.
    #[derive(Clone, Default)]
    struct Shared(std::sync::Arc<Counted>);

    impl std::ops::Deref for Shared {
        type Target = Counted;
        fn deref(&self) -> &Counted {
            &self.0
        }
    }

    impl SecretStore for Shared {
        fn get(&self, name: &str) -> anyhow::Result<Option<String>> {
            self.reads.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            self.secrets.get(name)
        }
        fn set(&self, name: &str, secret: &str) -> anyhow::Result<()> {
            self.secrets.set(name, secret)
        }
        fn delete(&self, name: &str) -> anyhow::Result<()> {
            self.secrets.delete(name)
        }
    }

    fn reads(counted: &Counted) -> usize {
        counted.reads.load(std::sync::atomic::Ordering::SeqCst)
    }

    #[test]
    fn bundled_secrets_behave_like_any_store() {
        let counted = Shared::default();
        check(&Bundled::new(counted.clone(), "bundle"), "api-key");
        assert_eq!(counted.secrets.get("bundle").unwrap(), None, "an empty bundle is removed");
    }

    #[test]
    fn bundled_secrets_are_read_from_the_system_once() {
        let counted = Shared::default();
        counted.secrets.set("bundle", r#"{"anthropic":"sk-a","connection-1":"postgres://x"}"#).unwrap();
        let store = Bundled::new(counted.clone(), "bundle");
        assert_eq!(store.get("anthropic").unwrap().as_deref(), Some("sk-a"));
        assert_eq!(store.get("connection-1").unwrap().as_deref(), Some("postgres://x"));
        assert_eq!(store.get("anthropic").unwrap().as_deref(), Some("sk-a"));
        assert_eq!(reads(&counted), 1);
        // A secret never saved is looked for the old way once, then not again.
        assert_eq!(store.get("openai").unwrap(), None);
        assert_eq!(store.get("openai").unwrap(), None);
        assert_eq!(reads(&counted), 2);
        // Saved and removed without reading again, and kept for the next launch.
        store.set("openai", "sk-o").unwrap();
        store.delete("anthropic").unwrap();
        assert_eq!(reads(&counted), 2);
        let next = Bundled::new(counted.clone(), "bundle");
        assert_eq!(next.get("openai").unwrap().as_deref(), Some("sk-o"));
        assert_eq!(next.get("anthropic").unwrap(), None);
    }

    #[test]
    fn secrets_kept_one_per_entry_move_into_the_bundle() {
        let counted = Shared::default();
        counted.secrets.set("connection-1", "postgres://old").unwrap();
        let store = Bundled::new(counted.clone(), "bundle");
        assert_eq!(store.get("connection-1").unwrap().as_deref(), Some("postgres://old"));
        assert_eq!(counted.secrets.get("connection-1").unwrap(), None, "the old entry is removed");
        assert!(counted.secrets.get("bundle").unwrap().unwrap().contains("postgres://old"));
        // Deleting one that was never read removes the old entry too.
        counted.secrets.set("connection-2", "postgres://two").unwrap();
        store.delete("connection-2").unwrap();
        assert_eq!(counted.secrets.get("connection-2").unwrap(), None);
    }

    #[test]
    fn a_damaged_bundle_is_an_error_and_left_alone() {
        let counted = Shared::default();
        counted.secrets.set("bundle", "{ not json").unwrap();
        let store = Bundled::new(counted.clone(), "bundle");
        assert!(store.get("anthropic").is_err());
        assert!(store.set("anthropic", "sk").is_err());
        assert_eq!(counted.secrets.get("bundle").unwrap().as_deref(), Some("{ not json"));
    }

    /// Touches the real credential store of whoever runs it, so it only
    /// runs when asked for: `cargo test -p orba-data -- --ignored`.
    #[test]
    #[ignore = "uses the operating system's real credential store"]
    fn secrets_in_the_system_store_can_be_stored_replaced_and_removed() {
        check(&Keychain::new("dev.orba.tests"), "orba-data-test-key");
    }
}

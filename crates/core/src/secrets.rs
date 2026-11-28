use std::{collections::BTreeMap, sync::Mutex};

use anyhow::{Context, Result};

pub trait SecretStore: Send + Sync {
    fn get(&self, reference: &str) -> Result<Option<String>>;
    fn put(&self, reference: &str, value: &str) -> Result<()>;
    fn delete(&self, reference: &str) -> Result<()>;
}

#[derive(Debug, Default)]
pub struct MemorySecrets {
    values: Mutex<BTreeMap<String, String>>,
}

impl SecretStore for MemorySecrets {
    fn get(&self, reference: &str) -> Result<Option<String>> {
        Ok(self
            .values
            .lock()
            .expect("secret lock")
            .get(reference)
            .cloned())
    }

    fn put(&self, reference: &str, value: &str) -> Result<()> {
        self.values
            .lock()
            .expect("secret lock")
            .insert(reference.into(), value.into());
        Ok(())
    }

    fn delete(&self, reference: &str) -> Result<()> {
        self.values.lock().expect("secret lock").remove(reference);
        Ok(())
    }
}

pub struct KeyringSecrets {
    service: String,
}

impl KeyringSecrets {
    pub fn new(service: impl Into<String>) -> Self {
        Self {
            service: service.into(),
        }
    }

    fn entry(&self, reference: &str) -> Result<keyring::Entry> {
        keyring::Entry::new(&self.service, reference).context(UNAVAILABLE)
    }

    /// Whether secrets written here survive a restart. This is false when the
    /// crate was built without a platform credential backend, in which case
    /// keyring falls back to an in-memory mock store.
    pub fn is_persistent(&self) -> bool {
        keyring::Entry::new(&self.service, "persistence-probe").is_ok_and(|entry| {
            entry
                .get_credential()
                .downcast_ref::<keyring::mock::MockCredential>()
                .is_none()
        })
    }
}

const UNAVAILABLE: &str = "Unable to access OS credential storage. On Linux, make sure a Secret Service provider (GNOME Keyring or KWallet) is running and unlocked";

impl Default for KeyringSecrets {
    fn default() -> Self {
        Self::new("dev.mcpswitch.desktop")
    }
}

impl SecretStore for KeyringSecrets {
    fn get(&self, reference: &str) -> Result<Option<String>> {
        match self.entry(reference)?.get_password() {
            Ok(value) => Ok(Some(value)),
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(error) => Err(error).context(UNAVAILABLE),
        }
    }

    fn put(&self, reference: &str, value: &str) -> Result<()> {
        self.entry(reference)?
            .set_password(value)
            .context(UNAVAILABLE)
    }

    fn delete(&self, reference: &str) -> Result<()> {
        match self.entry(reference)?.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(error) => Err(error).context(UNAVAILABLE),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Guards against building without a keyring platform feature, which makes
    /// every secret silently disappear on restart. Creating an entry does not
    /// touch the real credential store.
    #[test]
    #[cfg(any(
        target_os = "macos",
        target_os = "windows",
        target_os = "linux",
        target_os = "freebsd",
        target_os = "openbsd"
    ))]
    fn keyring_uses_a_persistent_platform_store() {
        assert!(KeyringSecrets::new("dev.mcpswitch.test").is_persistent());
    }

    #[test]
    fn memory_secrets_round_trip() {
        let secrets = MemorySecrets::default();
        secrets.put("secret://a", "value").unwrap();
        assert_eq!(secrets.get("secret://a").unwrap().as_deref(), Some("value"));
        secrets.delete("secret://a").unwrap();
        assert_eq!(secrets.get("secret://a").unwrap(), None);
    }
}

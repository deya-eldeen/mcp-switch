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
        keyring::Entry::new(&self.service, reference)
            .context("Unable to access OS credential storage")
    }
}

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
            Err(error) => Err(error).context("Unable to read a secret from OS credential storage"),
        }
    }

    fn put(&self, reference: &str, value: &str) -> Result<()> {
        self.entry(reference)?
            .set_password(value)
            .context("Unable to save a secret in OS credential storage")
    }

    fn delete(&self, reference: &str) -> Result<()> {
        match self.entry(reference)?.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(error) => {
                Err(error).context("Unable to delete a secret from OS credential storage")
            }
        }
    }
}

//! Secrets live in the system's credential store: Keychain on macOS, Credential Manager on
//! Windows. Never in the design file or a settings file.

use std::collections::HashMap;
use std::sync::Mutex;

/// The person's API key for the in-app prompt.
pub const API_KEY: &str = "anthropic-api-key";
/// What an assistant must present to the local server.
pub const MCP_TOKEN: &str = "mcp-access-token";

#[derive(Debug, thiserror::Error)]
#[error("the system credential store failed: {0}")]
pub struct SecretError(pub String);

pub trait SecretStore: Send + Sync {
    fn get(&self, name: &str) -> Result<Option<String>, SecretError>;
    fn set(&self, name: &str, value: &str) -> Result<(), SecretError>;
    fn delete(&self, name: &str) -> Result<(), SecretError>;
}

pub struct SystemStore {
    service: &'static str,
}

impl Default for SystemStore {
    fn default() -> Self {
        Self { service: "Tandem" }
    }
}

fn failed(error: keyring::v1::Error) -> SecretError {
    SecretError(error.to_string())
}

impl SystemStore {
    fn entry(&self, name: &str) -> Result<keyring::v1::Entry, SecretError> {
        keyring::v1::Entry::new(self.service, name).map_err(failed)
    }
}

impl SecretStore for SystemStore {
    fn get(&self, name: &str) -> Result<Option<String>, SecretError> {
        match self.entry(name)?.get_password() {
            Ok(value) => Ok(Some(value)),
            Err(keyring::v1::Error::NoEntry) => Ok(None),
            Err(e) => Err(failed(e)),
        }
    }

    fn set(&self, name: &str, value: &str) -> Result<(), SecretError> {
        self.entry(name)?.set_password(value).map_err(failed)
    }

    fn delete(&self, name: &str) -> Result<(), SecretError> {
        match self.entry(name)?.delete_credential() {
            Ok(()) | Err(keyring::v1::Error::NoEntry) => Ok(()),
            Err(e) => Err(failed(e)),
        }
    }
}

/// Forgets everything on exit. For tests and the demo.
#[derive(Default)]
pub struct MemoryStore(Mutex<HashMap<String, String>>);

impl SecretStore for MemoryStore {
    fn get(&self, name: &str) -> Result<Option<String>, SecretError> {
        Ok(self.0.lock().unwrap().get(name).cloned())
    }

    fn set(&self, name: &str, value: &str) -> Result<(), SecretError> {
        self.0.lock().unwrap().insert(name.into(), value.into());
        Ok(())
    }

    fn delete(&self, name: &str) -> Result<(), SecretError> {
        self.0.lock().unwrap().remove(name);
        Ok(())
    }
}

/// The token for the local server, created on first use and then kept, so that an assistant
/// set up once keeps working.
pub fn access_token(store: &dyn SecretStore) -> Result<String, SecretError> {
    match store.get(MCP_TOKEN)? {
        Some(token) => Ok(token),
        None => new_access_token(store),
    }
}

/// Replaces the token, which disconnects assistants set up with the old one.
pub fn new_access_token(store: &dyn SecretStore) -> Result<String, SecretError> {
    let mut bytes = [0u8; 32];
    getrandom::fill(&mut bytes).map_err(|e| SecretError(e.to_string()))?;
    let token: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
    store.set(MCP_TOKEN, &token)?;
    Ok(token)
}

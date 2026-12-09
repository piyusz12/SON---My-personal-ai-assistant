//! Windows DPAPI (`CryptProtectData` / `CryptUnprotectData`) per-profile secret vault.
//!
//! # Role in SON V5
//! Encrypts BYOK AI provider API keys and external connector OAuth/Bearer tokens at rest
//! inside per-profile `credentials.dpapi` files bound to the logged-in Windows user account
//! and optional profile entropy. Never exposes raw secret values via `Debug` or plain JSON.

use base64::engine::general_purpose::STANDARD as B64;
use base64::Engine as _;
use parking_lot::Mutex;
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use thiserror::Error;
use windows::core::{PCWSTR, PWSTR};
use windows::Win32::Foundation::{LocalFree, HLOCAL};
use windows::Win32::Security::Cryptography::{
    CryptProtectData, CryptUnprotectData, CRYPTPROTECT_UI_FORBIDDEN, CRYPT_INTEGER_BLOB,
};

/// Errors raised during Windows DPAPI encryption, decryption, or atomic vault persistence.
#[derive(Debug, Error)]
pub enum DpapiError {
    #[error("Win32 CryptProtectData failed: {0}")]
    ProtectFailed(String),

    #[error("Win32 CryptUnprotectData failed: {0}")]
    UnprotectFailed(String),

    #[error("Corrupt or invalid secret vault payload: {0}")]
    CorruptVault(String),

    #[error("I/O error accessing secret vault: {0}")]
    Io(#[from] std::io::Error),
}

/// Encrypts `plaintext` for the current Windows user via Win32 `CryptProtectData`.
pub fn dpapi_protect(plaintext: &[u8], entropy: &[u8]) -> Result<Vec<u8>, DpapiError> {
    let mut in_buf = plaintext.to_vec();
    let in_blob = CRYPT_INTEGER_BLOB {
        cbData: u32::try_from(in_buf.len())
            .map_err(|_| DpapiError::ProtectFailed("secret exceeds u32 length".to_string()))?,
        pbData: if in_buf.is_empty() {
            std::ptr::null_mut()
        } else {
            in_buf.as_mut_ptr()
        },
    };
    let mut entropy_buf = entropy.to_vec();
    let entropy_blob = CRYPT_INTEGER_BLOB {
        cbData: u32::try_from(entropy_buf.len())
            .map_err(|_| DpapiError::ProtectFailed("entropy exceeds u32 length".to_string()))?,
        pbData: if entropy_buf.is_empty() {
            std::ptr::null_mut()
        } else {
            entropy_buf.as_mut_ptr()
        },
    };
    let mut out_blob = CRYPT_INTEGER_BLOB::default();
    let ent_ptr = (!entropy.is_empty()).then_some(&raw const entropy_blob);

    // SAFETY: Blobs point to valid pinned stacks for the duration of the synchronous FFI call.
    let res = unsafe {
        CryptProtectData(
            &raw const in_blob,
            PCWSTR::null(),
            ent_ptr,
            None,
            None,
            CRYPTPROTECT_UI_FORBIDDEN,
            &raw mut out_blob,
        )
    };
    in_buf.fill(0);
    entropy_buf.fill(0);
    if let Err(e) = res {
        return Err(DpapiError::ProtectFailed(e.to_string()));
    }
    if out_blob.pbData.is_null() || out_blob.cbData == 0 {
        return Err(DpapiError::ProtectFailed(
            "CryptProtectData returned empty buffer".to_string(),
        ));
    }

    // SAFETY: `out_blob` was allocated by Win32 DPAPI and freed cleanly via `LocalFree`.
    let encrypted = unsafe {
        let slice = std::slice::from_raw_parts(out_blob.pbData, out_blob.cbData as usize);
        let vec = slice.to_vec();
        let _ = LocalFree(Some(HLOCAL(out_blob.pbData.cast())));
        vec
    };
    Ok(encrypted)
}

/// Decrypts DPAPI `ciphertext` bound to the current Windows user and matching `entropy`.
pub fn dpapi_unprotect(ciphertext: &[u8], entropy: &[u8]) -> Result<Vec<u8>, DpapiError> {
    let mut in_buf = ciphertext.to_vec();
    let in_blob = CRYPT_INTEGER_BLOB {
        cbData: u32::try_from(in_buf.len()).map_err(|_| {
            DpapiError::UnprotectFailed("ciphertext exceeds u32 length".to_string())
        })?,
        pbData: if in_buf.is_empty() {
            return Err(DpapiError::UnprotectFailed("empty ciphertext".to_string()));
        } else {
            in_buf.as_mut_ptr()
        },
    };
    let mut entropy_buf = entropy.to_vec();
    let entropy_blob = CRYPT_INTEGER_BLOB {
        cbData: u32::try_from(entropy_buf.len())
            .map_err(|_| DpapiError::UnprotectFailed("entropy exceeds u32 length".to_string()))?,
        pbData: if entropy_buf.is_empty() {
            std::ptr::null_mut()
        } else {
            entropy_buf.as_mut_ptr()
        },
    };
    let mut out_blob = CRYPT_INTEGER_BLOB::default();
    let mut desc_ptr = PWSTR::null();
    let ent_ptr = (!entropy.is_empty()).then_some(&raw const entropy_blob);

    // SAFETY: Blobs point to valid slices during the synchronous Win32 call.
    let res = unsafe {
        CryptUnprotectData(
            &raw const in_blob,
            Some(&raw mut desc_ptr),
            ent_ptr,
            None,
            None,
            CRYPTPROTECT_UI_FORBIDDEN,
            &raw mut out_blob,
        )
    };
    entropy_buf.fill(0);
    if !desc_ptr.is_null() {
        // SAFETY: `desc_ptr` was allocated by `CryptUnprotectData` if populated.
        unsafe {
            let _ = LocalFree(Some(HLOCAL(desc_ptr.0.cast())));
        }
    }
    if let Err(e) = res {
        return Err(DpapiError::UnprotectFailed(e.to_string()));
    }
    if out_blob.pbData.is_null() {
        return Err(DpapiError::UnprotectFailed(
            "CryptUnprotectData returned null payload".to_string(),
        ));
    }

    // SAFETY: Copy out decrypted bytes, zero native memory, and free `HLOCAL`.
    let decrypted = unsafe {
        let mut vec = vec![0u8; out_blob.cbData as usize];
        if !vec.is_empty() {
            std::ptr::copy_nonoverlapping(out_blob.pbData, vec.as_mut_ptr(), vec.len());
            std::ptr::write_bytes(out_blob.pbData, 0, vec.len());
        }
        let _ = LocalFree(Some(HLOCAL(out_blob.pbData.cast())));
        vec
    };
    Ok(decrypted)
}

/// File-backed per-profile encrypted secret store protected by Windows DPAPI.
pub struct DpapiSecretVault {
    path: PathBuf,
    entropy: Vec<u8>,
    lock: Mutex<()>,
}

impl std::fmt::Debug for DpapiSecretVault {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DpapiSecretVault")
            .field("path", &self.path)
            .finish()
    }
}

impl DpapiSecretVault {
    /// Creates a profile-scoped vault bound to `profile_scope` entropy at `path`.
    pub fn open(path: impl Into<PathBuf>, profile_scope: &str) -> Self {
        Self {
            path: path.into(),
            entropy: format!("son-v5-vault:{profile_scope}").into_bytes(),
            lock: Mutex::new(()),
        }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    fn read_map(&self) -> Result<BTreeMap<String, String>, DpapiError> {
        if !self.path.is_file() {
            return Ok(BTreeMap::new());
        }
        let raw = fs::read_to_string(&self.path)?;
        if raw.trim().is_empty() {
            return Ok(BTreeMap::new());
        }
        serde_json::from_str::<BTreeMap<String, String>>(&raw)
            .map_err(|e| DpapiError::CorruptVault(e.to_string()))
    }

    fn write_map(&self, map: &BTreeMap<String, String>) -> Result<(), DpapiError> {
        if let Some(parent) = self.path.parent() {
            fs::create_dir_all(parent)?;
        }
        let json = serde_json::to_string_pretty(map)
            .map_err(|e| DpapiError::CorruptVault(e.to_string()))?;
        let tmp = self.path.with_extension("dpapi.tmp");
        fs::write(&tmp, json)?;
        fs::rename(&tmp, &self.path)?;
        Ok(())
    }

    /// Stores or replaces `key` encrypted via Win32 DPAPI. Empty values remove the key.
    pub fn set_secret(&self, key: &str, plaintext: &str) -> Result<(), DpapiError> {
        let _guard = self.lock.lock();
        let mut map = self.read_map()?;
        if plaintext.is_empty() {
            map.remove(key);
        } else {
            let cipher = dpapi_protect(plaintext.as_bytes(), &self.entropy)?;
            map.insert(key.to_string(), B64.encode(cipher));
        }
        self.write_map(&map)
    }

    /// Retrieves and decrypts `key` strictly inside Rust memory.
    pub fn get_secret(&self, key: &str) -> Result<Option<String>, DpapiError> {
        let _guard = self.lock.lock();
        let map = self.read_map()?;
        let Some(encoded) = map.get(key) else {
            return Ok(None);
        };
        let cipher = B64
            .decode(encoded.as_bytes())
            .map_err(|e| DpapiError::CorruptVault(e.to_string()))?;
        let mut plain = dpapi_unprotect(&cipher, &self.entropy)?;
        let res = std::str::from_utf8(&plain)
            .map(|s| Some(s.to_string()))
            .map_err(|e| DpapiError::CorruptVault(format!("non-UTF8 secret: {e}")));
        plain.fill(0);
        res
    }

    pub fn has_secret(&self, key: &str) -> bool {
        let _guard = self.lock.lock();
        self.read_map()
            .map(|m| m.contains_key(key))
            .unwrap_or(false)
    }

    pub fn delete_secret(&self, key: &str) -> Result<bool, DpapiError> {
        let _guard = self.lock.lock();
        let mut map = self.read_map()?;
        let removed = map.remove(key).is_some();
        if removed {
            self.write_map(&map)?;
        }
        Ok(removed)
    }

    pub fn list_keys(&self) -> Result<Vec<String>, DpapiError> {
        let _guard = self.lock.lock();
        Ok(self.read_map()?.into_keys().collect())
    }

    /// Securely deletes the vault file when deleting a user profile cleanly.
    pub fn purge(&self) -> Result<(), DpapiError> {
        let _guard = self.lock.lock();
        if self.path.is_file() {
            let len = fs::metadata(&self.path)
                .map(|m| m.len() as usize)
                .unwrap_or(0);
            if len > 0 {
                let _ = fs::write(&self.path, vec![0u8; len.min(65_536)]);
            }
            fs::remove_file(&self.path)?;
        }
        Ok(())
    }
}

#[cfg(test)]
#[allow(clippy::expect_used, clippy::unwrap_used)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    #[test]
    fn dpapi_vault_encrypts_isolates_entropy_and_purges_cleanly() {
        let tmp = TempDir::new().expect("tempdir");
        let vault_path = tmp.path().join("credentials.dpapi");
        let vault = DpapiSecretVault::open(&vault_path, "prof_alpha");

        vault
            .set_secret("provider:openai", "sk-test-secret-key-987654")
            .expect("set secret");
        assert!(vault.has_secret("provider:openai"));

        // Verify plaintext secret NEVER appears on disk inside credentials.dpapi!
        let on_disk = fs::read_to_string(&vault_path).expect("read vault file");
        assert!(!on_disk.contains("sk-test-secret-key-987654"));

        let loaded = vault
            .get_secret("provider:openai")
            .expect("get secret")
            .expect("secret present");
        assert_eq!(loaded, "sk-test-secret-key-987654");

        // Verify a second profile scope cannot decrypt `prof_alpha`'s vault (cross-profile isolation).
        let wrong_scope = DpapiSecretVault::open(&vault_path, "prof_beta");
        assert!(wrong_scope.get_secret("provider:openai").is_err());

        assert!(vault.delete_secret("provider:openai").expect("delete"));
        assert!(!vault.has_secret("provider:openai"));

        vault.set_secret("connector:github", "ghp_secret").unwrap();
        vault.purge().expect("purge vault");
        assert!(!vault_path.exists());
    }
}

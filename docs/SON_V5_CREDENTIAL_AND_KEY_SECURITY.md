# SON V5.0 Credential & Key Security Model

Implemented in [`crates/son-windows/src/dpapi.rs`](../crates/son-windows/src/dpapi.rs) (`DpapiSecretVault`) using Windows Win32 `CryptProtectData` and `CryptUnprotectData`.

## Security Properties
1. **Windows DPAPI Encryption**: Secrets are encrypted under the logged-in Windows user account (`CRYPTPROTECT_UI_FORBIDDEN`) with profile-specific entropy (`"son-v5-vault:{profile_id}"`).
2. **Cross-Profile Entropy Isolation**: Decrypting Profile A's ciphertext using Profile B's vault scope fails (`DpapiError::Win32`).
3. **Atomic Storage & Memory Zeroization**: Vault updates write to a `.dpapi.tmp` staging file and atomically replace `credentials.dpapi`. Temporary plaintext byte buffers in `get_secret` are explicitly zeroed (`plain.fill(0)`), and `purge()` zeroes vault file contents before unlinking on profile deletion.
4. **Zero Secret Leakage Rules**:
   - Plain `profile.json`, `providers.json`, `connectors.json`, support diagnostic bundles, and `ProfileExportBundle` never contain API keys or OAuth tokens.
   - `provider.list`, `connector.list`, and `privacy.get` expose only boolean flags (`has_api_key`, `connected`) or secret key names (`list_keys`), never raw values.
   - HTTP adapters send provider/connector keys strictly via HTTP headers (`Authorization`, `x-api-key`, `x-goog-api-key`), never query URLs.
   - C# WPF ViewModels clear key/token input fields (`string.Empty`) immediately after transmitting over Named Pipe IPC.

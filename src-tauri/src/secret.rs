//! The system credential store, and an encrypted vault whose key lives in it.
//!
//! Logins can exceed the 2560 bytes Windows Credential Manager allows, so the
//! system store holds only a 256-bit key and the logins go in an encrypted file.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;

use base64::{Engine, engine::general_purpose::STANDARD as B64};
use chacha20poly1305::{KeyInit, XChaCha20Poly1305, XNonce, aead::Aead};
use serde_json::Value;

use crate::util::{self, Res};

pub trait Creds: Send + Sync {
    fn get(&self, service: &str, account: &str) -> Res<Option<String>>;
    fn set(&self, service: &str, account: &str, value: &str) -> Res<()>;
    fn delete(&self, service: &str, account: &str) -> Res<()>;
}

pub struct System;

/// Goes through `/usr/bin/security`, as Claude Code and Antigravity do: entries
/// stay readable to them, and app updates never trigger a Keychain prompt.
#[cfg(target_os = "macos")]
impl Creds for System {
    fn get(&self, service: &str, account: &str) -> Res<Option<String>> {
        let (code, out) = security(&["find-generic-password", "-a", account, "-s", service, "-w"], "")?;
        match code {
            Some(0) => {
                let text = String::from_utf8_lossy(&out).trim_end_matches('\n').to_string();
                // `security` prints values that are not plain ASCII as hex.
                let decoded = util::unhex(&text).and_then(|b| String::from_utf8(b).ok());
                Ok(Some(decoded.filter(|d| !d.is_empty()).unwrap_or(text)))
            }
            Some(44) => Ok(None),
            _ => Err("không đọc được Keychain (có thể đang bị khoá)".into()),
        }
    }

    fn set(&self, service: &str, account: &str, value: &str) -> Res<()> {
        let data = util::hex(value.as_bytes());
        let line = format!("add-generic-password -U -a \"{account}\" -s \"{service}\" -X {data}\n");
        // stdin keeps the value out of the process list, but `security` reads at
        // most 4096 bytes a line; longer values must go as an argument.
        if line.len() < 4000 {
            security(&["-i"], &line)?;
        } else {
            security(&["add-generic-password", "-U", "-a", account, "-s", service, "-X", &data], "")?;
        }
        // `security -i` exits 0 even when the command inside it fails.
        if self.get(service, account)?.as_deref() != Some(value) {
            return Err("không ghi được vào Keychain".into());
        }
        Ok(())
    }

    fn delete(&self, service: &str, account: &str) -> Res<()> {
        match security(&["delete-generic-password", "-a", account, "-s", service], "")?.0 {
            Some(0 | 44) => Ok(()),
            _ => Err("không xoá được mục trong Keychain".into()),
        }
    }
}

#[cfg(target_os = "macos")]
fn security(args: &[&str], input: &str) -> Res<(Option<i32>, Vec<u8>)> {
    // Long enough for the user to answer an unlock prompt.
    util::run(util::command("/usr/bin/security").args(args), input, std::time::Duration::from_secs(60))
        .map_err(|e| format!("Keychain: {e}"))
}

/// Generic credentials named `service:account`, the layout Antigravity uses.
#[cfg(windows)]
impl Creds for System {
    fn get(&self, service: &str, account: &str) -> Res<Option<String>> {
        use windows_sys::Win32::Foundation::{ERROR_NOT_FOUND, GetLastError};
        use windows_sys::Win32::Security::Credentials::*;
        let target = wide(&format!("{service}:{account}"));
        let mut found: *mut CREDENTIALW = std::ptr::null_mut();
        // SAFETY: `target` is NUL-terminated; on success `found` is valid until CredFree.
        unsafe {
            if CredReadW(target.as_ptr(), CRED_TYPE_GENERIC, 0, &mut found) == 0 {
                let code = GetLastError();
                return if code == ERROR_NOT_FOUND {
                    Ok(None)
                } else {
                    Err(format!("không đọc được Credential Manager (lỗi {code})"))
                };
            }
            let size = (*found).CredentialBlobSize as usize;
            let bytes = if size == 0 {
                Vec::new()
            } else {
                std::slice::from_raw_parts((*found).CredentialBlob, size).to_vec()
            };
            CredFree(found.cast());
            String::from_utf8(bytes).map(Some).map_err(|_| "thông tin đăng nhập có định dạng lạ".into())
        }
    }

    fn set(&self, service: &str, account: &str, value: &str) -> Res<()> {
        use windows_sys::Win32::Foundation::GetLastError;
        use windows_sys::Win32::Security::Credentials::*;
        let mut target = wide(&format!("{service}:{account}"));
        let mut user = wide(account);
        let mut blob = value.as_bytes().to_vec();
        // SAFETY: every pointer outlives the call; all-zero is a valid CREDENTIALW.
        unsafe {
            let mut cred: CREDENTIALW = std::mem::zeroed();
            cred.Type = CRED_TYPE_GENERIC;
            cred.TargetName = target.as_mut_ptr();
            cred.UserName = user.as_mut_ptr();
            cred.CredentialBlobSize = blob.len() as u32;
            cred.CredentialBlob = blob.as_mut_ptr();
            cred.Persist = CRED_PERSIST_LOCAL_MACHINE;
            if CredWriteW(&cred, 0) == 0 {
                return Err(format!("không ghi được Credential Manager (lỗi {})", GetLastError()));
            }
        }
        Ok(())
    }

    fn delete(&self, service: &str, account: &str) -> Res<()> {
        use windows_sys::Win32::Foundation::{ERROR_NOT_FOUND, GetLastError};
        use windows_sys::Win32::Security::Credentials::*;
        let target = wide(&format!("{service}:{account}"));
        // SAFETY: `target` is NUL-terminated.
        unsafe {
            if CredDeleteW(target.as_ptr(), CRED_TYPE_GENERIC, 0) == 0 && GetLastError() != ERROR_NOT_FOUND {
                return Err("không xoá được mục trong Credential Manager".into());
            }
        }
        Ok(())
    }
}

#[cfg(windows)]
pub fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}

#[cfg(not(any(target_os = "macos", windows)))]
impl Creds for System {
    fn get(&self, _: &str, _: &str) -> Res<Option<String>> {
        Err("chỉ hỗ trợ macOS và Windows".into())
    }
    fn set(&self, _: &str, _: &str, _: &str) -> Res<()> {
        Err("chỉ hỗ trợ macOS và Windows".into())
    }
    fn delete(&self, _: &str, _: &str) -> Res<()> {
        Err("chỉ hỗ trợ macOS và Windows".into())
    }
}

const SERVICE: &str = "Agent Switcher";
const ACCOUNT: &str = "vault-key";
/// Also keeps the value from looking like the hex `security` prints.
const KEY_PREFIX: &str = "v1:";

pub struct Vault {
    file: PathBuf,
    creds: Arc<dyn Creds>,
    key: Option<[u8; 32]>,
    items: BTreeMap<String, Value>,
}

impl Vault {
    pub fn open(file: PathBuf, creds: Arc<dyn Creds>) -> Res<Self> {
        let mut vault = Self { file, creds, key: None, items: BTreeMap::new() };
        let Some(text) = util::read(&vault.file)? else { return Ok(vault) };
        let key = vault.stored_key()?.ok_or("không tìm thấy khoá giải mã kho tài khoản trong hệ thống")?;
        let bad = || "không giải mã được kho tài khoản".to_string();
        let data = B64.decode(text.trim()).map_err(|_| bad())?;
        if data.len() < 24 {
            return Err(bad());
        }
        let (nonce, body) = data.split_at(24);
        let plain = XChaCha20Poly1305::new(&key.into())
            .decrypt(XNonce::from_slice(nonce), body)
            .map_err(|_| bad())?;
        vault.items = serde_json::from_slice(&plain).map_err(|_| bad())?;
        vault.key = Some(key);
        Ok(vault)
    }

    fn stored_key(&self) -> Res<Option<[u8; 32]>> {
        let Some(text) = self.creds.get(SERVICE, ACCOUNT)? else { return Ok(None) };
        let key = text.strip_prefix(KEY_PREFIX).and_then(|t| B64.decode(t).ok());
        key.and_then(|k| k.try_into().ok()).map(Some).ok_or_else(|| "khoá kho tài khoản bị hỏng".into())
    }

    pub fn get(&self, id: &str) -> Option<&Value> {
        self.items.get(id)
    }

    pub fn set(&mut self, id: &str, value: Value) -> Res<()> {
        if self.items.get(id) == Some(&value) {
            return Ok(());
        }
        let old = self.items.insert(id.into(), value);
        self.save().inspect_err(|_| match old {
            Some(old) => drop(self.items.insert(id.into(), old)),
            None => drop(self.items.remove(id)),
        })
    }

    pub fn remove(&mut self, id: &str) -> Res<()> {
        self.items.remove(id);
        self.save()
    }

    fn save(&mut self) -> Res<()> {
        let key = match self.key {
            Some(key) => key,
            None => {
                let key = match self.stored_key()? {
                    Some(key) => key,
                    None => {
                        let key = util::random::<32>()?;
                        self.creds.set(SERVICE, ACCOUNT, &format!("{KEY_PREFIX}{}", B64.encode(key)))?;
                        key
                    }
                };
                *self.key.insert(key)
            }
        };
        let nonce = util::random::<24>()?;
        let plain = serde_json::to_vec(&self.items).map_err(|e| e.to_string())?;
        let body = XChaCha20Poly1305::new(&key.into())
            .encrypt(XNonce::from_slice(&nonce), plain.as_slice())
            .map_err(|_| "không mã hoá được kho tài khoản")?;
        util::write(&self.file, B64.encode([&nonce[..], &body].concat()).as_bytes())
    }
}

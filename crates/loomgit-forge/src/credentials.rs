use crate::Result;
use std::{fs, io::Write, path::Path};

pub(crate) fn store(path: &Path, scope: &str, trust: &str, token: &str) -> Result<()> {
    if token.is_empty() || token.len() > 8192 || token.chars().any(char::is_control) {
        return Err("Invalid forge access token".into());
    }
    let directory = path
        .ancestors()
        .find(|p| p.is_dir())
        .ok_or("Missing state directory")?;
    if crate::git(directory, &["rev-parse", "--git-dir"]).is_ok() {
        return Err("Choose a credential state directory outside Git repositories".into());
    }
    let sealed = crypt(path, scope, format!("{trust}\n{token}").as_bytes(), true)?;
    write(path, &sealed)
}

pub(crate) fn write(path: &Path, bytes: &[u8]) -> Result<()> {
    let parent = path.parent().ok_or("Missing state directory")?;
    fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    let mut file = tempfile::NamedTempFile::new_in(parent).map_err(|e| e.to_string())?;
    file.write_all(bytes)
        .and_then(|_| file.as_file().sync_all())
        .map_err(|e| e.to_string())?;
    file.persist(path).map_err(|e| e.to_string())?;
    Ok(())
}

pub(crate) fn read(path: &Path, scope: &str, trust: &str) -> Result<String> {
    match fs::read(path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(String::new()),
        Err(e) => Err(e.to_string()),
        Ok(data) => {
            let value = String::from_utf8(crypt(path, scope, &data, false)?)
                .map_err(|_| "Invalid credential")?;
            Ok(match value.split_once('\n') {
                Some((saved, token)) if saved == trust => token.into(),
                _ => String::new(),
            })
        }
    }
}

#[cfg(windows)]
fn crypt(_path: &Path, scope: &str, data: &[u8], encrypt: bool) -> Result<Vec<u8>> {
    use windows_sys::Win32::{
        Foundation::LocalFree,
        Security::Cryptography::{
            CryptProtectData, CryptUnprotectData, CRYPTPROTECT_UI_FORBIDDEN, CRYPT_INTEGER_BLOB,
        },
    };
    let blob = |b: &[u8]| CRYPT_INTEGER_BLOB {
        cbData: b.len() as u32,
        pbData: b.as_ptr() as *mut u8,
    };
    let mut out = blob(&[]);
    let input = blob(data);
    let entropy = blob(scope.as_bytes());
    unsafe {
        let ok = if encrypt {
            CryptProtectData(
                &input,
                std::ptr::null(),
                &entropy,
                std::ptr::null(),
                std::ptr::null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut out,
            )
        } else {
            CryptUnprotectData(
                &input,
                std::ptr::null_mut(),
                &entropy,
                std::ptr::null(),
                std::ptr::null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut out,
            )
        };
        if ok == 0 {
            return Err(format!(
                "Windows DPAPI: {}",
                std::io::Error::last_os_error()
            ));
        }
        let bytes = std::slice::from_raw_parts(out.pbData, out.cbData as usize).to_vec();
        LocalFree(out.pbData.cast());
        Ok(bytes)
    }
}

#[cfg(not(windows))]
fn crypt(path: &Path, scope: &str, data: &[u8], encrypt: bool) -> Result<Vec<u8>> {
    use aes_gcm::{
        aead::{Aead, KeyInit, Payload},
        Aes256Gcm, Nonce,
    };
    use fs2::FileExt;
    use std::os::unix::fs::OpenOptionsExt;
    use std::process::{Command, Stdio};
    let parent = path.parent().ok_or("Missing state directory")?;
    fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    let lock = fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .mode(0o600)
        .open(parent.join(".key-lock"))
        .map_err(|e| e.to_string())?;
    lock.lock_exclusive().map_err(|e| e.to_string())?;
    let key_scope = loomgit_patch::sha256(parent.as_os_str().as_encoded_bytes());
    let entry = ["application", "loomgit", "state", &key_scope];
    let key = if let Ok(value) = std::env::var("LOOMGIT_FORGE_KEY") {
        value
    } else {
        let result = Command::new("secret-tool")
            .arg("lookup")
            .args(entry)
            .output()
            .map_err(|_| {
                "Configure Secret Service or LOOMGIT_FORGE_KEY for encrypted credentials"
            })?;
        if result.status.success() {
            String::from_utf8(result.stdout)
                .map_err(|_| "Invalid keyring response")?
                .trim()
                .into()
        } else if encrypt {
            let files = fs::read_dir(parent).map_err(|e| e.to_string())?;
            for entry in files {
                let name = entry.map_err(|e| e.to_string())?.file_name();
                let name = name.to_string_lossy();
                if name.len() == 64 && name.bytes().all(|b| b.is_ascii_hexdigit()) {
                    return Err("Unlock the existing Forge encryption key in Secret Service".into());
                }
            }
            let mut random = [0u8; 32];
            getrandom::fill(&mut random).map_err(|e| e.to_string())?;
            let value: String = random.iter().map(|b| format!("{b:02x}")).collect();
            let mut child = Command::new("secret-tool")
                .args(["store", "--label=LoomGit Forge"])
                .args(entry)
                .stdin(Stdio::piped())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .map_err(|e| e.to_string())?;
            child
                .stdin
                .take()
                .unwrap()
                .write_all(value.as_bytes())
                .map_err(|e| e.to_string())?;
            if !child.wait().map_err(|e| e.to_string())?.success() {
                return Err("System keyring unavailable".into());
            }
            value
        } else {
            return Err("Forge encryption key unavailable".into());
        }
    };
    if key.len() != 64 || !key.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err("Expected 32-byte hex encryption key".into());
    }
    let key: Vec<_> = (0..64)
        .step_by(2)
        .map(|i| u8::from_str_radix(&key[i..i + 2], 16).unwrap())
        .collect();
    let cipher = Aes256Gcm::new_from_slice(&key).map_err(|_| "Invalid key")?;
    if encrypt {
        let mut iv = [0; 12];
        getrandom::fill(&mut iv).map_err(|e| e.to_string())?;
        let mut bytes = iv.to_vec();
        bytes.extend(
            cipher
                .encrypt(
                    Nonce::from_slice(&iv),
                    Payload {
                        msg: data,
                        aad: scope.as_bytes(),
                    },
                )
                .map_err(|_| "Credential encryption failed")?,
        );
        Ok(bytes)
    } else {
        if data.len() < 28 {
            return Err("Invalid credential frame".into());
        }
        cipher
            .decrypt(
                Nonce::from_slice(&data[..12]),
                Payload {
                    msg: &data[12..],
                    aad: scope.as_bytes(),
                },
            )
            .map_err(|_| "Credential decryption failed".into())
    }
}

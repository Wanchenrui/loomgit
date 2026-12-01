use aes_gcm::{
    aead::{Aead, KeyInit},
    Aes256Gcm, Nonce,
};
use std::io;

pub(crate) fn random<const N: usize>() -> io::Result<[u8; N]> {
    let mut bytes = [0; N];
    getrandom::fill(&mut bytes).map_err(|e| io::Error::other(e.to_string()))?;
    Ok(bytes)
}

pub(crate) fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

pub(crate) fn key_from_hex(value: &str) -> io::Result<[u8; 32]> {
    let mut key = [0; 32];
    if value.len() != 64 || !value.is_ascii() {
        return Err(io::Error::other("invalid session key"));
    }
    for (i, byte) in key.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&value[i * 2..i * 2 + 2], 16)
            .map_err(|_| io::Error::other("invalid session key"))?;
    }
    Ok(key)
}

pub(crate) fn seal(key: &[u8; 32], plaintext: &[u8]) -> io::Result<Vec<u8>> {
    let iv = random::<12>()?;
    let ciphertext = Aes256Gcm::new(key.into())
        .encrypt(Nonce::from_slice(&iv), plaintext)
        .map_err(|_| io::Error::other("encryption failed"))?;
    let mut frame = iv.to_vec();
    frame.extend_from_slice(&ciphertext);
    Ok(frame)
}

pub(crate) fn open(key: &[u8; 32], frame: &[u8]) -> io::Result<Vec<u8>> {
    if frame.len() < 28 {
        return Err(io::Error::other("invalid encrypted frame"));
    }
    Aes256Gcm::new(key.into())
        .decrypt(Nonce::from_slice(&frame[..12]), &frame[12..])
        .map_err(|_| io::Error::other("invalid encrypted frame"))
}

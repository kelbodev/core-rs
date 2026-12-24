//! Cifratura dei segreti con la master password, byte per byte come `lib/vault-crypto.js` di
//! Kelbo 2 (un vault creato da una versione si apre con l'altra):
//! scrypt (N=131072, r=8, p=1, 32 byte, sale di 16 byte, password in NFC) → chiave principale;
//! HKDF-SHA256 (sale vuoto, info `devdock-vault-enc` / `devdock-vault-verify`) → due sottochiavi;
//! in config.json solo SHA-256(verifyKey) in base64; valori in AES-256-GCM con IV di 12 byte,
//! `{ iv, tag, data }` in base64.

use aes_gcm::aead::{Aead, KeyInit};
use aes_gcm::{Aes256Gcm, Nonce};
use base64::Engine;
use base64::alphabet::STANDARD;
use base64::engine::{DecodePaddingMode, GeneralPurpose, GeneralPurposeConfig};
use hkdf::Hkdf;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use unicode_normalization::UnicodeNormalization;

pub const VERSION: u64 = 1;
pub const MIN_PASSWORD: usize = 10;
const N: u64 = 131072;
const R: u64 = 8;
const P: u64 = 1;

// come Buffer.from(s, 'base64') di Node: padding facoltativo
const B64: GeneralPurpose = GeneralPurpose::new(
    &STANDARD,
    GeneralPurposeConfig::new()
        .with_decode_padding_mode(DecodePaddingMode::Indifferent)
        .with_decode_allow_trailing_bits(true),
);

pub fn b64(bytes: &[u8]) -> String {
    B64.encode(bytes)
}

fn unb64(s: &str) -> Option<Vec<u8>> {
    B64.decode(s).ok()
}

/// `/^[A-Za-z0-9+/]+={0,2}$/`
pub fn is_b64(v: Option<&Value>) -> bool {
    let Some(Value::String(s)) = v else {
        return false;
    };
    let body = s.trim_end_matches('=');
    s.len() - body.len() <= 2
        && !body.is_empty()
        && body
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'+' || b == b'/')
}

#[derive(Clone)]
pub struct Key([u8; 32]);

impl std::fmt::Debug for Key {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Key(…)")
    }
}

#[derive(Debug)]
pub enum CryptoError {
    /// password troppo corta (`password_short`, { min })
    PasswordShort,
    /// parametri di derivazione che questo core non accetta
    Params,
}

fn scrypt_params(kdf: &Value) -> Result<(scrypt::Params, Vec<u8>), CryptoError> {
    let n = kdf
        .get("N")
        .and_then(Value::as_u64)
        .ok_or(CryptoError::Params)?;
    let r = kdf
        .get("r")
        .and_then(Value::as_u64)
        .ok_or(CryptoError::Params)?;
    let p = kdf
        .get("p")
        .and_then(Value::as_u64)
        .ok_or(CryptoError::Params)?;
    // N potenza di 2 (come chiede scrypt di Node); limiti contro un config.json che chieda GB di memoria
    if n < 2 || !n.is_power_of_two() || n > 1 << 20 || r == 0 || r > 32 || p == 0 || p > 16 {
        return Err(CryptoError::Params);
    }
    let params = scrypt::Params::new(n.trailing_zeros() as u8, r as u32, p as u32)
        .map_err(|_| CryptoError::Params)?;
    let salt = kdf
        .get("salt")
        .and_then(Value::as_str)
        .and_then(unb64)
        .ok_or(CryptoError::Params)?;
    Ok((params, salt))
}

/// (encKey, verifyKey) dalla password; lento (scrypt, ~128 MB): da chiamare fuori dal runtime async
fn derive(password: &str, kdf: &Value) -> Result<(Key, [u8; 32]), CryptoError> {
    let (params, salt) = scrypt_params(kdf)?;
    let pw: String = password.nfc().collect();
    let mut master = [0u8; 32];
    scrypt::scrypt(pw.as_bytes(), &salt, &params, &mut master).map_err(|_| CryptoError::Params)?;
    let hk = Hkdf::<Sha256>::new(Some(&[]), &master);
    let mut enc = [0u8; 32];
    let mut verify = [0u8; 32];
    hk.expand(b"devdock-vault-enc", &mut enc)
        .map_err(|_| CryptoError::Params)?;
    hk.expand(b"devdock-vault-verify", &mut verify)
        .map_err(|_| CryptoError::Params)?;
    Ok((Key(enc), verify))
}

fn verifier_of(verify: &[u8; 32]) -> String {
    b64(&Sha256::digest(verify))
}

/// Almeno 10 caratteri (punti di codice, come `[...password].length`)
pub fn check_password(password: Option<&Value>) -> Result<&str, CryptoError> {
    match password {
        Some(Value::String(p)) if p.chars().count() >= MIN_PASSWORD => Ok(p),
        _ => Err(CryptoError::PasswordShort),
    }
}

/// Nuovo vault: (record da salvare in config.json, encKey da tenere in memoria)
pub fn create(password: &str) -> Result<(Value, Key), CryptoError> {
    let salt: [u8; 16] = rand::random();
    let kdf = json!({ "alg": "scrypt", "N": N, "r": R, "p": P, "salt": b64(&salt) });
    let (key, verify) = derive(password, &kdf)?;
    Ok((
        json!({ "version": VERSION, "kdf": kdf, "verifier": verifier_of(&verify) }),
        key,
    ))
}

/// encKey se la password è giusta (confronto a tempo costante), altrimenti None
pub fn open(record: &Value, password: Option<&Value>) -> Result<Option<Key>, CryptoError> {
    let Some(Value::String(password)) =
        password.filter(|p| p.as_str().is_some_and(|s| !s.is_empty()))
    else {
        return Ok(None);
    };
    let (key, verify) = derive(password, &record["kdf"])?;
    let expected = record
        .get("verifier")
        .and_then(Value::as_str)
        .and_then(unb64)
        .unwrap_or_default();
    let actual = Sha256::digest(verify);
    let same = expected.len() == actual.len()
        && expected
            .iter()
            .zip(actual.iter())
            .fold(0u8, |acc, (a, b)| acc | (a ^ b))
            == 0;
    Ok(same.then_some(key))
}

pub fn encrypt(key: &Key, plaintext: &str) -> Value {
    let iv: [u8; 12] = rand::random();
    let cipher = Aes256Gcm::new_from_slice(&key.0).expect("chiave di 32 byte");
    let out = cipher
        .encrypt(&Nonce::from(iv), plaintext.as_bytes())
        .expect("cifratura");
    let (data, tag) = out.split_at(out.len() - 16);
    json!({ "iv": b64(&iv), "tag": b64(tag), "data": b64(data) })
}

/// None se il valore è stato alterato o cifrato con un'altra chiave
pub fn decrypt(key: &Key, bx: &Value) -> Option<String> {
    let iv: [u8; 12] = unb64(bx.get("iv")?.as_str()?)?.try_into().ok()?;
    let mut data = unb64(bx.get("data")?.as_str()?)?;
    let tag = unb64(bx.get("tag")?.as_str()?)?;
    if tag.len() != 16 {
        return None;
    }
    data.extend_from_slice(&tag);
    let cipher = Aes256Gcm::new_from_slice(&key.0).ok()?;
    let plain = cipher.decrypt(&Nonce::from(iv), data.as_slice()).ok()?;
    // come toString('utf8') di Node: sequenze non valide diventano U+FFFD
    Some(String::from_utf8_lossy(&plain).into_owned())
}

/// Forma del blocco "vault" di config.json (null: non ancora creato)
pub fn valid_record(record: &Value) -> bool {
    if record.is_null() {
        return true;
    }
    let kdf = &record["kdf"];
    record.get("version").and_then(Value::as_u64) == Some(VERSION)
        && kdf.get("alg").and_then(Value::as_str) == Some("scrypt")
        && ["N", "r", "p"]
            .iter()
            .all(|k| crate::js::is_integer(kdf.get(*k)))
        && is_b64(kdf.get("salt"))
        && is_b64(record.get("verifier"))
}

/// `{ iv, tag, data }` in base64
pub fn is_box(v: &Value) -> bool {
    v.is_object() && ["iv", "tag", "data"].iter().all(|k| is_b64(v.get(*k)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cifra_e_decifra() {
        let (record, key) = create("una password lunga").unwrap();
        assert!(valid_record(&record));
        let k2 = open(&record, Some(&json!("una password lunga")))
            .unwrap()
            .unwrap();
        assert!(
            open(&record, Some(&json!("un'altra password")))
                .unwrap()
                .is_none()
        );
        let bx = encrypt(&key, "segreto è");
        assert!(is_box(&bx));
        assert_eq!(decrypt(&k2, &bx).as_deref(), Some("segreto è"));
        let mut bad = bx.clone();
        bad["data"] = json!(b64(b"altro"));
        assert_eq!(decrypt(&k2, &bad), None);
    }
}

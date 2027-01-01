//! Envelope encryption: master key, then department key, then item key, then blob key.
//!
//! Every sealed value names its table, column, row and item in the associated data, so ciphertext
//! moved to another place does not open.

use crate::error::Result;
use aes_gcm::aead::{Aead, KeyInit, Payload};
use aes_gcm::{Aes256Gcm, Key, Nonce};
use anyhow::anyhow;
use base64::Engine;
use base64::engine::general_purpose::STANDARD as B64;
use ring::hmac;
use ring::signature::{ED25519, Ed25519KeyPair, KeyPair, UnparsedPublicKey};
use sha2::{Digest, Sha256};
use uuid::Uuid;

const VERSION: u8 = 1;

/// A 256-bit key. Has no Debug or Display so that it cannot reach a log.
#[derive(Clone)]
pub struct DataKey([u8; 32]);

/// Where a sealed value lives.
#[derive(Clone, Copy)]
pub struct Place<'a> {
    pub table: &'a str,
    pub column: &'a str,
    pub row: &'a str,
    pub item: Option<Uuid>,
}

impl Place<'_> {
    fn aad(&self) -> Vec<u8> {
        let item = self.item.map(|i| i.to_string()).unwrap_or_default();
        format!("echoes:v1|{}|{}|{}|{item}", self.table, self.column, self.row).into_bytes()
    }
}

pub fn place<'a>(table: &'a str, column: &'a str, row: &'a str, item: Option<Uuid>) -> Place<'a> {
    Place { table, column, row, item }
}

impl DataKey {
    pub fn random() -> Self {
        Self(rand::random())
    }
    pub fn from_bytes(bytes: [u8; 32]) -> Self {
        Self(bytes)
    }
    fn cipher(&self) -> Aes256Gcm {
        Aes256Gcm::new(&Key::<Aes256Gcm>::from(self.0))
    }

    pub fn seal_raw(&self, plain: &[u8], aad: &[u8]) -> Result<Vec<u8>> {
        let nonce: [u8; 12] = rand::random();
        let sealed = self.cipher().encrypt(&Nonce::from(nonce), Payload { msg: plain, aad }).map_err(|_| anyhow!("encryption failed"))?;
        let mut out = Vec::with_capacity(12 + sealed.len());
        out.extend_from_slice(&nonce);
        out.extend_from_slice(&sealed);
        Ok(out)
    }
    pub fn open_raw(&self, sealed: &[u8], aad: &[u8]) -> Result<Vec<u8>> {
        let (nonce, body) = sealed.split_first_chunk::<12>().ok_or_else(|| anyhow!("sealed value too short"))?;
        let plain = self.cipher().decrypt(&Nonce::from(*nonce), Payload { msg: body, aad });
        Ok(plain.map_err(|_| anyhow!("sealed value does not open"))?)
    }

    pub fn seal(&self, place: Place, plain: &[u8]) -> Result<Vec<u8>> {
        let mut out = vec![VERSION];
        out.extend(self.seal_raw(plain, &place.aad())?);
        Ok(out)
    }
    pub fn open(&self, place: Place, sealed: &[u8]) -> Result<Vec<u8>> {
        match sealed.split_first() {
            Some((&VERSION, rest)) => self.open_raw(rest, &place.aad()),
            _ => Err(anyhow!("unknown sealed value version").into()),
        }
    }
    pub fn seal_str(&self, place: Place, plain: &str) -> Result<Vec<u8>> {
        self.seal(place, plain.as_bytes())
    }
    pub fn open_str(&self, place: Place, sealed: &[u8]) -> Result<String> {
        Ok(String::from_utf8(self.open(place, sealed)?).map_err(|_| anyhow!("sealed text is not UTF-8"))?)
    }
    pub fn open_opt(&self, place: Place, sealed: Option<&[u8]>) -> Result<Option<String>> {
        sealed.map(|s| self.open_str(place, s)).transpose()
    }
    pub fn seal_json(&self, place: Place, value: &impl serde::Serialize) -> Result<Vec<u8>> {
        self.seal(place, &serde_json::to_vec(value)?)
    }
    pub fn open_json<T: serde::de::DeserializeOwned>(&self, place: Place, sealed: &[u8]) -> Result<T> {
        Ok(serde_json::from_slice(&self.open(place, sealed)?)?)
    }

    /// Wraps a child key under this key.
    pub fn wrap(&self, place: Place, child: &DataKey) -> Result<Vec<u8>> {
        self.seal(place, &child.0)
    }
    pub fn unwrap(&self, place: Place, wrapped: &[u8]) -> Result<DataKey> {
        let raw = self.open(place, wrapped)?;
        Ok(DataKey(raw.try_into().map_err(|_| anyhow!("wrapped key has the wrong length"))?))
    }

    /// Keyed hash, for short secrets that a plain hash would not protect.
    pub fn mac(&self, message: &[u8]) -> String {
        hmac_sha256_hex(&self.0, message)
    }

    /// What tells whether two keys are the same one, for a comparison in memory.
    pub fn digest(&self) -> [u8; 32] {
        sha256(&self.0)
    }

    /// Only for a derived key that is meant to be shown.
    pub fn hex(&self) -> String {
        hex(&self.0)
    }

    /// A separate key for one purpose, derived from this one.
    pub fn derive(&self, purpose: &str) -> DataKey {
        let key = hmac::Key::new(hmac::HMAC_SHA256, &self.0);
        let tag = hmac::sign(&key, purpose.as_bytes());
        let mut out = [0u8; 32];
        out.copy_from_slice(tag.as_ref());
        DataKey(out)
    }
}

/// Keys that belong to the installation.
#[derive(Clone)]
pub struct MasterKey {
    /// Tells two master keys apart and says nothing about them.
    pub id: String,
    departments: DataKey,
    /// Seals platform secrets: the Gemini key, TOTP secrets, the signing key, platform reports.
    pub platform: DataKey,
}

impl MasterKey {
    pub fn new(bytes: [u8; 32]) -> Self {
        let root = DataKey(bytes);
        let id = root.derive("echoes:v1:id").hex()[..16].to_owned();
        Self { id, departments: root.derive("echoes:v1:departments"), platform: root.derive("echoes:v1:platform") }
    }
    pub fn wrap_department(&self, department: Uuid, key: &DataKey) -> Result<Vec<u8>> {
        self.departments.wrap(place("departments", "wrapped_dek", &department.to_string(), None), key)
    }
    pub fn unwrap_department(&self, department: Uuid, wrapped: &[u8]) -> Result<DataKey> {
        self.departments.unwrap(place("departments", "wrapped_dek", &department.to_string(), None), wrapped)
    }
}

/// The installation's Ed25519 key. Signs audit checkpoints, locked statements, disposals and packs.
pub struct SigningKey {
    pair: Ed25519KeyPair,
}

impl SigningKey {
    pub fn generate() -> Result<(Self, Vec<u8>)> {
        let document =
            Ed25519KeyPair::generate_pkcs8(&ring::rand::SystemRandom::new()).map_err(|_| anyhow!("cannot generate a signing key"))?;
        let bytes = document.as_ref().to_vec();
        Ok((Self::from_pkcs8(&bytes)?, bytes))
    }
    pub fn from_pkcs8(bytes: &[u8]) -> Result<Self> {
        Ok(Self { pair: Ed25519KeyPair::from_pkcs8(bytes).map_err(|_| anyhow!("signing key is damaged"))? })
    }
    pub fn sign(&self, message: &[u8]) -> String {
        B64.encode(self.pair.sign(message))
    }
    pub fn public_key(&self) -> String {
        B64.encode(self.pair.public_key())
    }
    /// SHA-256 of the raw public key: what a person compares out of band.
    pub fn fingerprint(&self) -> String {
        sha256_hex(self.pair.public_key().as_ref())
    }
    pub fn verify(&self, message: &[u8], signature: &str) -> bool {
        verify_signature(self.pair.public_key().as_ref(), message, signature)
    }
}

pub fn verify_signature(public_key: &[u8], message: &[u8], signature: &str) -> bool {
    B64.decode(signature).is_ok_and(|s| UnparsedPublicKey::new(&ED25519, public_key).verify(message, &s).is_ok())
}

pub fn sha256(data: &[u8]) -> [u8; 32] {
    Sha256::digest(data).into()
}
pub fn sha256_hex(data: &[u8]) -> String {
    hex(&sha256(data))
}
pub fn hex(data: &[u8]) -> String {
    data_encoding::HEXLOWER.encode(data)
}
pub fn hmac_sha256_hex(key: &[u8], message: &[u8]) -> String {
    hex(hmac::sign(&hmac::Key::new(hmac::HMAC_SHA256, key), message).as_ref())
}

/// A random token for a cookie, link or key, and the hash that is stored in its place.
pub fn new_token() -> (String, Vec<u8>) {
    let raw: [u8; 32] = rand::random();
    let token = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(raw);
    let hash = token_hash(&token);
    (token, hash)
}
pub fn token_hash(token: &str) -> Vec<u8> {
    sha256(token.as_bytes()).to_vec()
}
/// Compares two secrets without leaking where they differ.
pub fn same_secret(a: &str, b: &str) -> bool {
    let (a, b) = (sha256(a.as_bytes()), sha256(b.as_bytes()));
    a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

/// JSON with sorted keys and no spaces, so that the same value always has the same hash.
pub fn canonical(value: &serde_json::Value) -> String {
    use serde_json::Value;
    match value {
        Value::Object(map) => {
            let mut keys: Vec<_> = map.iter().collect();
            keys.sort_by(|a, b| a.0.cmp(b.0));
            let inner: Vec<String> = keys.iter().map(|(k, v)| format!("{}:{}", Value::from(k.as_str()), canonical(v))).collect();
            format!("{{{}}}", inner.join(","))
        }
        Value::Array(list) => format!("[{}]", list.iter().map(canonical).collect::<Vec<_>>().join(",")),
        other => other.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sealed_values_only_open_in_their_place() {
        let key = DataKey::random();
        let item = Uuid::new_v4();
        let sealed = key.seal_str(place("items", "title", "r1", Some(item)), "secret").unwrap();
        assert_eq!(key.open_str(place("items", "title", "r1", Some(item)), &sealed).unwrap(), "secret");
        assert!(key.open(place("items", "title", "r2", Some(item)), &sealed).is_err());
        assert!(key.open(place("items", "filename", "r1", Some(item)), &sealed).is_err());
        assert!(key.open(place("items", "title", "r1", Some(Uuid::new_v4())), &sealed).is_err());
        assert!(DataKey::random().open(place("items", "title", "r1", Some(item)), &sealed).is_err());
    }

    #[test]
    fn department_keys_are_bound_to_their_department() {
        let master = MasterKey::new([7; 32]);
        let (a, b) = (Uuid::new_v4(), Uuid::new_v4());
        let wrapped = master.wrap_department(a, &DataKey::random()).unwrap();
        assert!(master.unwrap_department(a, &wrapped).is_ok());
        assert!(master.unwrap_department(b, &wrapped).is_err());
        assert!(MasterKey::new([8; 32]).unwrap_department(a, &wrapped).is_err());
    }

    #[test]
    fn signatures_verify() {
        let (key, stored) = SigningKey::generate().unwrap();
        let signature = key.sign(b"m");
        assert!(key.verify(b"m", &signature));
        assert!(!key.verify(b"n", &signature));
        assert_eq!(SigningKey::from_pkcs8(&stored).unwrap().fingerprint(), key.fingerprint());
    }

    #[test]
    fn canonical_json_sorts_keys() {
        let v = serde_json::json!({"b": [1, {"z": null, "a": "é\n"}], "a": true});
        assert_eq!(canonical(&v), "{\"a\":true,\"b\":[1,{\"a\":\"é\\n\",\"z\":null}]}");
    }
}

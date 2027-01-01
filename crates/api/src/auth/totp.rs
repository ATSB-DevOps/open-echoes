//! Time-based one-time passwords (RFC 6238, SHA-1, 30 s, 6 digits), as authenticator apps expect.

use data_encoding::BASE32_NOPAD;
use ring::hmac;

const STEP: i64 = 30;

pub fn new_secret() -> [u8; 20] {
    rand::random()
}
pub fn secret_text(secret: &[u8]) -> String {
    BASE32_NOPAD.encode(secret)
}
pub fn uri(secret: &[u8], email: &str, organisation: &str) -> String {
    let encode = |s: &str| -> String {
        s.bytes()
            .map(|b| match b {
                b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'@' => (b as char).to_string(),
                _ => format!("%{b:02X}"),
            })
            .collect()
    };
    let issuer = encode(if organisation.is_empty() { "Echoes".into() } else { format!("Echoes {organisation}") }.as_str());
    format!("otpauth://totp/{issuer}:{}?secret={}&issuer={issuer}&algorithm=SHA1&digits=6&period=30", encode(email), secret_text(secret))
}

pub fn code_at(secret: &[u8], step: i64) -> String {
    let key = hmac::Key::new(hmac::HMAC_SHA1_FOR_LEGACY_USE_ONLY, secret);
    let tag = hmac::sign(&key, &step.to_be_bytes());
    let tag = tag.as_ref();
    let at = (tag[19] & 15) as usize;
    let number = u32::from_be_bytes([tag[at] & 127, tag[at + 1], tag[at + 2], tag[at + 3]]) % 1_000_000;
    format!("{number:06}")
}
pub fn step_at(unix: i64) -> i64 {
    unix / STEP
}

/// The time step a code belongs to, when it is current and newer than the last one used.
pub fn check(secret: &[u8], code: &str, last_step: i64, unix: i64) -> Option<i64> {
    let code: String = code.chars().filter(|c| !c.is_whitespace()).collect();
    let now = step_at(unix);
    (now - 1..=now + 1).filter(|s| *s > last_step).find(|s| crate::crypto::same_secret(&code_at(secret, *s), &code))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_rfc_6238() {
        let secret = b"12345678901234567890";
        assert_eq!(code_at(secret, step_at(59)), "287082");
        assert_eq!(code_at(secret, step_at(1_111_111_109)), "081804");
        assert_eq!(code_at(secret, step_at(20_000_000_000)), "353130");
    }

    #[test]
    fn a_step_is_used_once() {
        let secret = new_secret();
        let code = code_at(&secret, step_at(1_000_000));
        let step = check(&secret, &code, 0, 1_000_000).unwrap();
        assert!(check(&secret, &code, step, 1_000_000).is_none());
        assert!(check(&secret, &code, 0, 1_000_000 + 90).is_none());
    }
}

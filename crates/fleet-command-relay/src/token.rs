// 107T Fleet Link: new file, not part of the original Hardpoint.
//! Relay tokens: issued by the website after it checks the user's Discord roles, checked here.
//!
//! A token is `<payload>.<signature>`, both base64url without padding. The payload is the JSON
//! [`Claims`]; the signature is Ed25519 over the payload's base64url text. Only the website holds
//! the signing key: the relay has the public half, so it can check a token but never make one
//! (design, section 8, rule 3).

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use ed25519_dalek::{Signature, Signer, SigningKey, Verifier, VerifyingKey};
use serde::{Deserialize, Serialize};

/// The token format version this relay reads.
pub const TOKEN_VERSION: u32 = 1;
/// The longest a token may live: 10 minutes (design, section 8, rule 2).
pub const MAX_LIFETIME_SECS: i64 = 600;
/// Clock difference tolerated between the website and the relay.
pub const SKEW_SECS: i64 = 30;
/// A token's text is never longer than this.
pub const MAX_TOKEN_LEN: usize = 2048;

/// Which program holds the token.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ClientKind {
    /// The desktop app: sends its own card.
    App,
    /// The fleet board in a browser: watches, and edits the layout when its user organizes.
    Board,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Claims {
    pub v: u32,
    /// The Discord user id.
    pub sub: String,
    /// The name shown on the user's card.
    pub name: String,
    /// The Discord server (guild) id.
    pub guild: String,
    /// The fleet session id.
    pub session: String,
    pub client: ClientKind,
    /// Issued at, Unix seconds.
    pub iat: i64,
    /// Expires at, Unix seconds.
    pub exp: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum TokenError {
    #[error("malformed token")]
    Malformed,
    #[error("bad signature")]
    BadSignature,
    #[error("unsupported token version")]
    Version,
    #[error("token expired")]
    Expired,
    #[error("token issued in the future")]
    NotYetValid,
    #[error("token lifetime too long")]
    TooLong,
    #[error("bad claim: {0}")]
    BadClaim(&'static str),
}

/// A Discord snowflake: 1 to 20 digits.
pub fn is_snowflake(s: &str) -> bool {
    (1..=20).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_digit())
}

/// A session id: 1 to 64 of `A-Z a-z 0-9 _ -`.
pub fn is_session_id(s: &str) -> bool {
    (1..=64).contains(&s.len())
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

impl Claims {
    fn check(&self, now: i64) -> Result<(), TokenError> {
        if self.v != TOKEN_VERSION {
            return Err(TokenError::Version);
        }
        if !is_snowflake(&self.sub) {
            return Err(TokenError::BadClaim("sub"));
        }
        if !is_snowflake(&self.guild) {
            return Err(TokenError::BadClaim("guild"));
        }
        if !is_session_id(&self.session) {
            return Err(TokenError::BadClaim("session"));
        }
        let name = self.name.trim();
        if name.is_empty()
            || self.name.chars().count() > fleet_proto::card::MAX_HANDLE
            || self.name.chars().any(char::is_control)
        {
            return Err(TokenError::BadClaim("name"));
        }
        if self.exp - self.iat > MAX_LIFETIME_SECS || self.exp <= self.iat {
            return Err(TokenError::TooLong);
        }
        if self.iat > now + SKEW_SECS {
            return Err(TokenError::NotYetValid);
        }
        if self.exp <= now {
            return Err(TokenError::Expired);
        }
        Ok(())
    }
}

/// Checks a token's signature and claims at `now` (Unix seconds).
pub fn verify(token: &str, key: &VerifyingKey, now: i64) -> Result<Claims, TokenError> {
    if token.len() > MAX_TOKEN_LEN {
        return Err(TokenError::Malformed);
    }
    let (payload, sig) = token.split_once('.').ok_or(TokenError::Malformed)?;
    let sig = URL_SAFE_NO_PAD
        .decode(sig)
        .map_err(|_| TokenError::Malformed)?;
    let sig = Signature::from_slice(&sig).map_err(|_| TokenError::Malformed)?;
    key.verify(payload.as_bytes(), &sig)
        .map_err(|_| TokenError::BadSignature)?;
    let json = URL_SAFE_NO_PAD
        .decode(payload)
        .map_err(|_| TokenError::Malformed)?;
    let claims: Claims = serde_json::from_slice(&json).map_err(|_| TokenError::Malformed)?;
    claims.check(now)?;
    Ok(claims)
}

/// Makes a token. The website does this; the relay only uses it in tests and tools.
pub fn sign(claims: &Claims, key: &SigningKey) -> String {
    let payload = URL_SAFE_NO_PAD.encode(serde_json::to_vec(claims).expect("claims serialize"));
    let sig = key.sign(payload.as_bytes());
    format!("{payload}.{}", URL_SAFE_NO_PAD.encode(sig.to_bytes()))
}

/// Reads a public key written as base64url (with or without padding) of its 32 bytes.
pub fn parse_public_key(text: &str) -> Result<VerifyingKey, String> {
    let bytes = URL_SAFE_NO_PAD
        .decode(text.trim().trim_end_matches('='))
        .map_err(|_| "the public key is not base64url".to_owned())?;
    let bytes: [u8; 32] = bytes
        .try_into()
        .map_err(|_| "the public key must be 32 bytes".to_owned())?;
    VerifyingKey::from_bytes(&bytes).map_err(|_| "not a valid Ed25519 public key".to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key() -> SigningKey {
        SigningKey::from_bytes(&[7; 32])
    }

    fn claims(now: i64) -> Claims {
        Claims {
            v: 1,
            sub: "123456789012345678".into(),
            name: "Pilot".into(),
            guild: "987654321098765432".into(),
            session: "s-1".into(),
            client: ClientKind::App,
            iat: now,
            exp: now + 600,
        }
    }

    #[test]
    fn a_signed_token_verifies() {
        let c = claims(1_000);
        let t = sign(&c, &key());
        assert_eq!(verify(&t, &key().verifying_key(), 1_001), Ok(c));
    }

    #[test]
    fn tampering_or_another_key_fails() {
        let t = sign(&claims(1_000), &key());
        let other = SigningKey::from_bytes(&[8; 32]).verifying_key();
        assert_eq!(verify(&t, &other, 1_001), Err(TokenError::BadSignature));
        let mut forged = claims(1_000);
        forged.sub = "1".into();
        let payload = URL_SAFE_NO_PAD.encode(serde_json::to_vec(&forged).unwrap());
        let sig = t.split_once('.').unwrap().1;
        assert_eq!(
            verify(&format!("{payload}.{sig}"), &key().verifying_key(), 1_001),
            Err(TokenError::BadSignature)
        );
        assert_eq!(
            verify("nonsense", &key().verifying_key(), 1_001),
            Err(TokenError::Malformed)
        );
    }

    #[test]
    fn expiry_lifetime_and_claims_are_enforced() {
        let k = key();
        let vk = k.verifying_key();
        assert_eq!(
            verify(&sign(&claims(1_000), &k), &vk, 1_600),
            Err(TokenError::Expired)
        );
        let mut long = claims(1_000);
        long.exp = 1_000 + 601;
        assert_eq!(
            verify(&sign(&long, &k), &vk, 1_001),
            Err(TokenError::TooLong)
        );
        let future = claims(2_000);
        assert_eq!(
            verify(&sign(&future, &k), &vk, 1_000),
            Err(TokenError::NotYetValid)
        );
        let mut bad = claims(1_000);
        bad.guild = "not-a-guild".into();
        assert_eq!(
            verify(&sign(&bad, &k), &vk, 1_001),
            Err(TokenError::BadClaim("guild"))
        );
        let mut v2 = claims(1_000);
        v2.v = 2;
        assert_eq!(verify(&sign(&v2, &k), &vk, 1_001), Err(TokenError::Version));
    }

    #[test]
    fn public_keys_parse_from_base64url() {
        let vk = key().verifying_key();
        let text = URL_SAFE_NO_PAD.encode(vk.to_bytes());
        assert_eq!(parse_public_key(&text), Ok(vk));
        assert!(parse_public_key("abc").is_err());
    }

    /// A token made by the website's signer (107t-dashboard `src/lib/fleet/token.ts`) from the
    /// seed [42; 32]. If this fails, the website and the relay no longer agree on the format.
    #[test]
    fn a_token_from_the_website_signer_verifies() {
        const WEBSITE_TOKEN: &str = "eyJ2IjoxLCJzdWIiOiIxMDAwMDAwMDAwMDAwMDAwMDMiLCJuYW1lIjoiUGlsb3QgIMOcbsOvY29kZSDinIgiLCJndWlsZCI6IjExMTExMTExMTExMTExMTExMSIsInNlc3Npb24iOiIwYjlhNmE1Mi02ZjFlLTRjMWEtOWQ3ZS0yYzVmMGExYjNjNGQiLCJjbGllbnQiOiJhcHAiLCJpYXQiOjE3NjQ4MDAwMDAsImV4cCI6MTc2NDgwMDYwMH0.2HKlD2ejI47sEXpI1QnEKacKBs4QjFjCdhWEq7ahQuXN_HmkeSHz3tK6Kntps63zSDe1C-z--jL-2pwHGoy2Dg";
        let website = SigningKey::from_bytes(&[42; 32]).verifying_key();
        assert_eq!(
            parse_public_key("GX9rI-FshTLGq8g4-s1ep4m-DHaykgM0A5v6iz02jWE"),
            Ok(website)
        );
        let claims = verify(WEBSITE_TOKEN, &website, 1_764_800_001).unwrap();
        assert_eq!(claims.sub, "100000000000000003");
        assert_eq!(claims.name, "Pilot  Ünïcode ✈");
        assert_eq!(claims.session, "0b9a6a52-6f1e-4c1a-9d7e-2c5f0a1b3c4d");
        assert_eq!(claims.client, ClientKind::App);
        assert_eq!(claims.exp, 1_764_800_600);
    }
}

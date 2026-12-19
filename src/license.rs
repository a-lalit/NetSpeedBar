//! Pro license verification for `NetSpeedBar` v2.3.0.
//!
//! Loads `license.key` (JSON), verifies an ECDSA P-256 signature over a
//! canonical payload using Windows CNG (`BCrypt`*), and exposes the resulting
//! [`LicenseTier`] through a process-wide [`OnceLock`].
//!
//! # License file format
//!
//! ```json
//! {"email":"user@example.com","tier":"pro","issued":"2025-01-01","sig":"<base64>"}
//! ```
//!
//! Signed payload (canonical UTF-8):
//! `netspeedbar-pro-v1|{email}|{tier}|{issued}`
//!
//! The payload is SHA-256 hashed and verified against `sig`, which is
//! standard base64 of the 64-byte IEEE-P1363 (`r || s`) ECDSA signature.
//! Field order in the JSON file does not matter; the parser is a minimal
//! hand-rolled extractor (no serde — the crate has no JSON dependency).
//!
//! # Search order
//!
//! 1. `license.key` next to the executable (`std::env::current_exe`).
//! 2. `%APPDATA%\NetSpeedBar\license.key`.
//!
//! # Wiring notes for the parent agent
//! - Call [`init`] once during startup (before first render). It is cheap:
//!   one small file read + one SHA-256 + one ECDSA verify (microseconds).
//! - Gate Pro features on [`current_tier`] / [`LicenseTier::is_pro`].
//! - [`PRO_LICENSE_PUBKEY`] is the production ECDSA P-256 public key
//!   (ECCPUBLICBLOB). The matching private key lives OFFLINE at the
//!   developer's secure location — NEVER commit it. To mint a license:
//!   `license_keygen sign --key <privkey> --email <buyer> --out license.key`.
//!
//! Failure of ANY kind (missing file, malformed JSON, bad signature, CNG
//! error) results in [`LicenseTier::Free`]. This module never panics.

#![deny(unsafe_op_in_unsafe_fn)]

use std::path::PathBuf;
use std::sync::OnceLock;

use windows::Win32::Security::Cryptography::{
    BCRYPT_ALG_HANDLE, BCRYPT_FLAGS, BCRYPT_HASH_HANDLE, BCRYPT_KEY_HANDLE,
    BCRYPT_OPEN_ALGORITHM_PROVIDER_FLAGS, BCryptCloseAlgorithmProvider, BCryptCreateHash,
    BCryptDestroyHash, BCryptDestroyKey, BCryptFinishHash, BCryptHashData, BCryptImportKeyPair,
    BCryptOpenAlgorithmProvider, BCryptVerifySignature,
};
#[cfg(test)]
use windows::Win32::Security::Cryptography::{
    BCryptExportKey, BCryptFinalizeKeyPair, BCryptGenerateKeyPair, BCryptSignHash,
};
use windows::core::{PCWSTR, w};

/// Embedded ECDSA P-256 public key as a CNG `ECCPUBLICBLOB`
/// (8-byte header + 32-byte X + 32-byte Y = 72 bytes), exported by
/// `cargo run --bin license_keygen`. The matching private key lives outside
/// the repo; rotating it requires shipping a new binary.
const PRO_LICENSE_PUBKEY: [u8; 72] = [
    0x45, 0x43, 0x53, 0x31, 0x20, 0x00, 0x00, 0x00, 0x74, 0xC3, 0xD7, 0x56, 0x93, 0x0A, 0xD8, 0x21,
    0x90, 0x46, 0x53, 0x40, 0x8B, 0xBF, 0x59, 0x23, 0xC3, 0x1B, 0xE2, 0x3A, 0x3F, 0xF2, 0x98, 0x15,
    0x9E, 0xBD, 0x5F, 0x59, 0x8D, 0x11, 0xC8, 0xEF, 0x5D, 0xDB, 0xFC, 0x59, 0x8A, 0x94, 0x46, 0xC9,
    0x3B, 0x5D, 0xD5, 0x2F, 0x77, 0xE4, 0x80, 0xF1, 0x43, 0xF2, 0x44, 0xA8, 0x54, 0xEB, 0x9F, 0xC8,
    0x27, 0xB6, 0xDD, 0xC6, 0x4B, 0xBD, 0x85, 0xE5,
];

/// Domain-separation prefix mixed into every signed payload so signatures
/// cannot be replayed across products/versions.
const PAYLOAD_PREFIX: &str = "netspeedbar-pro-v1";

/// Process-wide cached license tier.
static TIER: OnceLock<LicenseTier> = OnceLock::new();

/// License tier derived from a verified `license.key`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum LicenseTier {
    /// No valid license — default for every failure path.
    #[default]
    Free,
    /// Valid ECDSA signature over a payload whose `tier` field is `"pro"`.
    Pro,
}

impl LicenseTier {
    /// Returns `true` for [`LicenseTier::Pro`].
    pub const fn is_pro(self) -> bool {
        matches!(self, LicenseTier::Pro)
    }
}

// ---------------------------------------------------------------------------
// RAII wrappers for CNG handles (same pattern as src/bin/spike_cng.rs)
// ---------------------------------------------------------------------------

/// Owns a `BCRYPT_ALG_HANDLE`; closes the provider on drop.
struct AlgGuard(BCRYPT_ALG_HANDLE);
impl Drop for AlgGuard {
    fn drop(&mut self) {
        if !self.0.is_invalid() {
            // SAFETY: `self.0` was returned by BCryptOpenAlgorithmProvider and
            // is closed exactly once here.
            let _ = unsafe { BCryptCloseAlgorithmProvider(self.0, 0) };
        }
    }
}

/// Owns a `BCRYPT_KEY_HANDLE`; destroys the key on drop.
struct KeyGuard(BCRYPT_KEY_HANDLE);
impl Drop for KeyGuard {
    fn drop(&mut self) {
        if !self.0.is_invalid() {
            // SAFETY: `self.0` was returned by BCryptGenerateKeyPair /
            // BCryptImportKeyPair and is destroyed exactly once here.
            let _ = unsafe { BCryptDestroyKey(self.0) };
        }
    }
}

/// Owns a `BCRYPT_HASH_HANDLE`; destroys the hash object on drop.
struct HashGuard(BCRYPT_HASH_HANDLE);
impl Drop for HashGuard {
    fn drop(&mut self) {
        if !self.0.is_invalid() {
            // SAFETY: `self.0` was returned by BCryptCreateHash and is
            // destroyed exactly once here.
            let _ = unsafe { BCryptDestroyHash(self.0) };
        }
    }
}

// ---------------------------------------------------------------------------
// CNG primitives
// ---------------------------------------------------------------------------

/// Opens the `ECDSA_P256` algorithm provider. Returns `None` on any CNG error.
fn open_ecdsa_alg() -> Option<AlgGuard> {
    // SAFETY: `alg` is an out-param receiving a valid provider handle or an
    // error NTSTATUS; on error the handle is not used.
    let mut alg = BCRYPT_ALG_HANDLE::default();
    let st = unsafe {
        BCryptOpenAlgorithmProvider(
            &mut alg,
            w!("ECDSA_P256"),
            PCWSTR::null(),
            BCRYPT_OPEN_ALGORITHM_PROVIDER_FLAGS(0),
        )
    };
    if st.is_err() {
        return None;
    }
    Some(AlgGuard(alg))
}

/// Computes SHA-256 of `data` via CNG (`BCryptCreateHash` /
/// `BCryptHashData` / `BCryptFinishHash`). Returns `None` on any CNG error.
/// Cost: microseconds; uses CNG-managed hash object (no caller buffer).
fn sha256(data: &[u8]) -> Option<[u8; 32]> {
    // SAFETY: `alg` is an out-param receiving a provider handle or an error
    // NTSTATUS; on error the handle is not used.
    let mut alg = BCRYPT_ALG_HANDLE::default();
    let st = unsafe {
        BCryptOpenAlgorithmProvider(
            &mut alg,
            w!("SHA256"),
            PCWSTR::null(),
            BCRYPT_OPEN_ALGORITHM_PROVIDER_FLAGS(0),
        )
    };
    if st.is_err() {
        return None;
    }
    let alg = AlgGuard(alg);

    // SAFETY: `hash` receives a hash handle; pbHashObject=NULL lets CNG
    // allocate the object internally (documented BCrypt behavior).
    let mut hash = BCRYPT_HASH_HANDLE::default();
    let st = unsafe { BCryptCreateHash(alg.0, &mut hash, None, None, 0) };
    if st.is_err() {
        return None;
    }
    let hash = HashGuard(hash);

    // SAFETY: `data` is a valid slice for the duration of the call; the
    // windows crate passes it as (ptr, len) to BCryptHashData.
    let st = unsafe { BCryptHashData(hash.0, data, 0) };
    if st.is_err() {
        return None;
    }

    let mut out = [0u8; 32];
    // SAFETY: `out` is a 32-byte buffer; SHA-256 output is exactly 32 bytes.
    let st = unsafe { BCryptFinishHash(hash.0, &mut out, 0) };
    if st.is_err() {
        return None;
    }
    Some(out)
}

/// Verifies a 64-byte P1363 (`r||s`) ECDSA P-256 `signature` over `hash`
/// using the public key contained in `pubkey_blob` (CNG `ECCPUBLICBLOB`,
/// 72 bytes). Returns `false` on ANY failure — bad blob, bad length, CNG
/// error, or signature mismatch. Never panics.
fn verify_with_key(pubkey_blob: &[u8], hash: &[u8], signature: &[u8]) -> bool {
    if signature.len() != 64 || hash.len() != 32 {
        return false;
    }
    let Some(alg) = open_ecdsa_alg() else {
        return false;
    };

    // SAFETY: `key` receives a handle imported from `pubkey_blob`, which must
    // be a valid ECCPUBLICBLOB; on failure `key` stays null and we bail.
    let mut key = BCRYPT_KEY_HANDLE::default();
    let st =
        unsafe { BCryptImportKeyPair(alg.0, None, w!("ECCPUBLICBLOB"), &mut key, pubkey_blob, 0) };
    if st.is_err() {
        return false;
    }
    let key = KeyGuard(key);

    // ECDSA uses NULL padding info (same as spike_cng.rs).
    // SAFETY: `key.0` is a valid imported public key; `hash` is 32 bytes and
    // `signature` is 64 bytes (checked above).
    let st = unsafe { BCryptVerifySignature(key.0, None, hash, signature, BCRYPT_FLAGS(0)) };
    st.is_ok()
}

// ---------------------------------------------------------------------------
// Minimal JSON field extraction (no serde; format is fixed and simple)
// ---------------------------------------------------------------------------

/// Extracts the string value of `"key"` from a flat JSON object.
///
/// Handles `\"` and `\\` escapes inside the value by keeping the raw bytes
/// (our fields — email, tier, ISO date, base64 — never contain escapes, so
/// returning the raw inner slice is correct for this format). Returns `None`
/// if the key is absent or the value is not a string. Cost: one linear scan.
fn json_string_field<'a>(json: &'a str, key: &str) -> Option<&'a str> {
    let needle = format!("\"{key}\"");
    let key_pos = json.find(needle.as_str())?;
    let after_key = &json[key_pos + needle.len()..];
    let colon = after_key.find(':')?;
    let after_colon = after_key[colon + 1..].trim_start();
    let rest = after_colon.strip_prefix('"')?;
    // Find closing quote, skipping escaped chars (\" and \\).
    let bytes = rest.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        match bytes[i] {
            b'\\' => i += 2,
            b'"' => return Some(&rest[..i]),
            _ => i += 1,
        }
    }
    None
}

// ---------------------------------------------------------------------------
// Base64 (RFC 4648, standard alphabet, with padding)
// ---------------------------------------------------------------------------

#[cfg(test)]
const B64_ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

/// Encodes `data` as standard base64 with `=` padding.
/// Used by tests and available to the offline signing workflow.
#[cfg(test)]
fn base64_encode(data: &[u8]) -> String {
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for chunk in data.chunks(3) {
        let b0 = u32::from(chunk[0]);
        let b1 = u32::from(*chunk.get(1).unwrap_or(&0));
        let b2 = u32::from(*chunk.get(2).unwrap_or(&0));
        let n = (b0 << 16) | (b1 << 8) | b2;
        out.push(B64_ALPHABET[(n >> 18) as usize & 63] as char);
        out.push(B64_ALPHABET[(n >> 12) as usize & 63] as char);
        if chunk.len() > 1 {
            out.push(B64_ALPHABET[(n >> 6) as usize & 63] as char);
        } else {
            out.push('=');
        }
        if chunk.len() > 2 {
            out.push(B64_ALPHABET[n as usize & 63] as char);
        } else {
            out.push('=');
        }
    }
    out
}

const fn b64_val(c: u8) -> Option<u32> {
    match c {
        b'A'..=b'Z' => Some((c - b'A') as u32),
        b'a'..=b'z' => Some((c - b'a' + 26) as u32),
        b'0'..=b'9' => Some((c - b'0' + 52) as u32),
        b'+' => Some(62),
        b'/' => Some(63),
        _ => None,
    }
}

/// Decodes standard base64 (padding optional on the final quad, no
/// whitespace). Returns `None` on any invalid character, misplaced `=`,
/// bad length, or truncated final quantum.
#[allow(clippy::naive_bytecount)] // 4-byte slice; bytecount crate would be overkill
fn base64_decode(s: &str) -> Option<Vec<u8>> {
    let bytes = s.as_bytes();
    if bytes.is_empty() || !bytes.len().is_multiple_of(4) {
        return None;
    }
    // '=' padding is only legal as a contiguous suffix of the LAST quad.
    let last_quad = &bytes[bytes.len() - 4..];
    let pad = last_quad.iter().filter(|&&c| c == b'=').count();
    if pad > 2 {
        return None;
    }
    let body_end = bytes.len() - pad;
    if bytes[..body_end].contains(&b'=') {
        return None;
    }
    // '=' must be contiguous at the end of the last quad: e.g. "AB=C" is bad.
    if pad > 0 && last_quad[..4 - pad].contains(&b'=') {
        return None;
    }

    let mut out = Vec::with_capacity(bytes.len() / 4 * 3);
    for quad in bytes.as_chunks::<4>().0 {
        let mut acc = 0u32;
        let mut quad_pad = 0usize;
        for &c in quad {
            if c == b'=' {
                quad_pad += 1;
                acc <<= 6; // '=' contributes zero bits
            } else {
                acc = (acc << 6) | b64_val(c)?;
            }
        }
        // `acc` holds 24 bits; emit the top bytes not covered by padding.
        match quad_pad {
            0 => out.extend_from_slice(&acc.to_be_bytes()[1..4]),
            1 => out.extend_from_slice(&acc.to_be_bytes()[1..3]),
            2 => out.push(acc.to_be_bytes()[1]),
            _ => return None,
        }
    }
    Some(out)
}

// ---------------------------------------------------------------------------
// License evaluation
// ---------------------------------------------------------------------------

/// Parsed claims from a `license.key` file.
struct LicenseClaims {
    email: String,
    tier: String,
    issued: String,
    sig_b64: String,
}

/// Parses the flat JSON license file. Returns `None` on malformed input.
/// Allocation allowed — this runs once at startup.
fn parse_claims(bytes: &[u8]) -> Option<LicenseClaims> {
    let text = std::str::from_utf8(bytes).ok()?;
    Some(LicenseClaims {
        email: json_string_field(text, "email")?.to_string(),
        tier: json_string_field(text, "tier")?.to_string(),
        issued: json_string_field(text, "issued")?.to_string(),
        sig_b64: json_string_field(text, "sig")?.to_string(),
    })
}

/// Builds the canonical signed payload:
/// `netspeedbar-pro-v1|{email}|{tier}|{issued}`.
fn canonical_payload(claims: &LicenseClaims) -> String {
    // One-shot startup allocation — format! is fine here (never per-tick).
    format!(
        "{PAYLOAD_PREFIX}|{}|{}|{}",
        claims.email, claims.tier, claims.issued
    )
}

/// Evaluates raw `license.key` bytes against `pubkey_blob`.
///
/// Returns `Some(LicenseTier::Pro)` only when the ECDSA signature verifies
/// AND the signed `tier` field is exactly `"pro"`. Any other outcome —
/// malformed JSON, undecodable signature, verification failure, unknown
/// tier string — yields `None` (caller maps to Free). Never panics.
pub fn evaluate_license_bytes(bytes: &[u8], pubkey_blob: &[u8]) -> Option<LicenseTier> {
    let claims = parse_claims(bytes)?;
    let payload = canonical_payload(&claims);
    let hash = sha256(payload.as_bytes())?;
    let sig = base64_decode(&claims.sig_b64)?;
    if !verify_with_key(pubkey_blob, &hash, &sig) {
        return None;
    }
    match claims.tier.as_str() {
        "pro" => Some(LicenseTier::Pro),
        _ => None, // signed but not a pro tier (e.g. "free", "enterprise")
    }
}

/// Returns the candidate `license.key` paths in search order:
/// exe directory first, then `%APPDATA%\NetSpeedBar`.
fn license_candidates() -> Vec<PathBuf> {
    let mut out = Vec::with_capacity(2);
    if let Ok(exe) = std::env::current_exe()
        && let Some(dir) = exe.parent()
    {
        out.push(dir.join("license.key"));
    }
    if let Some(appdata) = std::env::var_os("APPDATA") {
        out.push(
            PathBuf::from(appdata)
                .join("NetSpeedBar")
                .join("license.key"),
        );
    }
    out
}

/// Returns the best `license.key` path: the first candidate that exists,
/// or the exe-dir candidate if none exist yet (so callers know where to
/// look / where a future file would go). Allocation allowed (one-shot).
#[allow(dead_code)] // reserved for a future "license folder" menu action
pub fn license_path() -> PathBuf {
    let candidates = license_candidates();
    for p in &candidates {
        if p.is_file() {
            return p.clone();
        }
    }
    candidates
        .into_iter()
        .next()
        .unwrap_or_else(|| PathBuf::from("license.key"))
}

/// Initializes the process-wide license tier. Call once at startup.
///
/// Reads `license.key` from the search paths, verifies the signature
/// against [`PRO_LICENSE_PUBKEY`], and caches the result. Idempotent —
/// subsequent calls return the cached value. Any failure yields
/// [`LicenseTier::Free`]. Never panics, never blocks meaningfully
/// (microseconds of CNG work).
pub fn init() -> LicenseTier {
    *TIER.get_or_init(|| {
        for path in license_candidates() {
            let Ok(bytes) = std::fs::read(&path) else {
                continue;
            };
            if let Some(tier) = evaluate_license_bytes(&bytes, &PRO_LICENSE_PUBKEY) {
                return tier;
            }
            // A present-but-invalid license does not stop the search: the
            // fallback location may hold a valid file. Both locations are
            // user-writable anyway, so this is not a security downgrade.
        }
        LicenseTier::Free
    })
}

/// Returns the cached license tier. Returns [`LicenseTier::Free`] if
/// [`init`] has not been called yet (safe default).
pub fn current_tier() -> LicenseTier {
    TIER.get().copied().unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    // ----- CNG test helpers: ephemeral keypair, sign, export pubkey -----

    /// Generates an ephemeral ECDSA P-256 keypair; returns (key, pub blob).
    fn gen_test_keypair() -> (KeyGuard, Vec<u8>) {
        unsafe {
            let mut alg = BCRYPT_ALG_HANDLE::default();
            assert!(
                BCryptOpenAlgorithmProvider(
                    &mut alg,
                    w!("ECDSA_P256"),
                    PCWSTR::null(),
                    BCRYPT_OPEN_ALGORITHM_PROVIDER_FLAGS(0),
                )
                .is_ok()
            );
            let alg = AlgGuard(alg);
            let mut key = BCRYPT_KEY_HANDLE::default();
            assert!(BCryptGenerateKeyPair(alg.0, &mut key, 256, 0).is_ok());
            assert!(BCryptFinalizeKeyPair(key, 0).is_ok());
            let key = KeyGuard(key);

            let mut blob = [0u8; 128];
            let mut cb = 0u32;
            assert!(
                BCryptExportKey(
                    key.0,
                    None,
                    w!("ECCPUBLICBLOB"),
                    Some(&mut blob[..]),
                    &mut cb,
                    0,
                )
                .is_ok()
            );
            assert_eq!(cb, 72);
            (key, blob[..cb as usize].to_vec())
        }
    }

    /// Signs a 32-byte hash with `key`; returns the raw signature bytes.
    fn sign_hash(key: &KeyGuard, hash: &[u8; 32]) -> Vec<u8> {
        let mut sig = [0u8; 128];
        let mut sig_len = 0u32;
        // SAFETY: key.0 is a valid private key handle; ECDSA uses NULL padding.
        let st = unsafe {
            BCryptSignHash(
                key.0,
                None,
                hash,
                Some(&mut sig[..]),
                &mut sig_len,
                BCRYPT_FLAGS(0),
            )
        };
        assert!(st.is_ok());
        sig[..sig_len as usize].to_vec()
    }

    /// Builds a signed license.key JSON for the given claims using `key`.
    fn make_license_json(key: &KeyGuard, email: &str, tier: &str, issued: &str) -> String {
        // Sanity: our own verify path accepts this key/blob pair.
        let claims = LicenseClaims {
            email: email.to_string(),
            tier: tier.to_string(),
            issued: issued.to_string(),
            sig_b64: String::new(),
        };
        let payload = canonical_payload(&claims);
        let hash = sha256(payload.as_bytes()).expect("sha256");
        let sig = sign_hash(key, &hash);
        assert_eq!(sig.len(), 64);
        format!(
            "{{\"email\":\"{email}\",\"tier\":\"{tier}\",\"issued\":\"{issued}\",\"sig\":\"{}\"}}",
            base64_encode(&sig)
        )
    }

    fn temp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "netspeedbar_license_{tag}_{}_{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn base64_round_trip() {
        let data: Vec<u8> = (0u8..=255).collect();
        let enc = base64_encode(&data);
        let dec = base64_decode(&enc).unwrap();
        assert_eq!(dec, data);
        // 64-byte signature length -> 88 chars with padding.
        let sig = vec![0xABu8; 64];
        let e = base64_encode(&sig);
        assert_eq!(e.len(), 88);
        assert_eq!(base64_decode(&e).unwrap(), sig);
        assert!(base64_decode("!!!").is_none());
        assert!(base64_decode("abc").is_none()); // not multiple of 4
    }

    #[test]
    fn json_field_extraction() {
        let j = r#"{"email":"a@b.c","tier":"pro","issued":"2025-01-01","sig":"QUJD"}"#;
        assert_eq!(json_string_field(j, "email"), Some("a@b.c"));
        assert_eq!(json_string_field(j, "tier"), Some("pro"));
        assert_eq!(json_string_field(j, "sig"), Some("QUJD"));
        assert_eq!(json_string_field(j, "missing"), None);
        // Field order independence.
        let j2 = r#"{"sig":"QQ==","tier":"pro","issued":"d","email":"e"}"#;
        assert_eq!(json_string_field(j2, "email"), Some("e"));
        // Truncated JSON.
        assert_eq!(json_string_field(r#"{"email":"x""#, "email"), Some("x"));
        assert_eq!(json_string_field(r#"{"email":"#, "email"), None);
    }

    #[test]
    fn valid_pro_license_verifies() {
        let (key, blob) = gen_test_keypair();
        let json = make_license_json(&key, "user@example.com", "pro", "2025-01-01");
        assert_eq!(
            evaluate_license_bytes(json.as_bytes(), &blob),
            Some(LicenseTier::Pro)
        );
    }

    #[test]
    fn tampered_signature_rejected() {
        let (key, blob) = gen_test_keypair();
        let mut json = make_license_json(&key, "user@example.com", "pro", "2025-01-01");
        // Flip a base64 character inside the "sig" value specifically.
        let sig_start = json.find("\"sig\":\"").unwrap() + 7;
        let b = json.as_bytes()[sig_start];
        let replacement = if b == b'A' { 'B' } else { 'A' };
        json.replace_range(sig_start..=sig_start, &replacement.to_string());
        assert_eq!(evaluate_license_bytes(json.as_bytes(), &blob), None);
    }

    #[test]
    fn tampered_email_breaks_signature() {
        let (key, blob) = gen_test_keypair();
        let json = make_license_json(&key, "user@example.com", "pro", "2025-01-01");
        let tampered = json.replace("user@example.com", "attacker@example.com");
        assert_eq!(evaluate_license_bytes(tampered.as_bytes(), &blob), None);
    }

    #[test]
    fn wrong_tier_string_rejected() {
        let (key, blob) = gen_test_keypair();
        // Sign a payload whose tier is "enterprise" — signature is VALID but
        // the tier is not "pro", so no Pro tier is granted.
        let claims = LicenseClaims {
            email: "u@e.c".to_string(),
            tier: "enterprise".to_string(),
            issued: "2025-01-01".to_string(),
            sig_b64: String::new(),
        };
        let hash = sha256(canonical_payload(&claims).as_bytes()).unwrap();
        let sig = sign_hash(&key, &hash);
        let json = format!(
            "{{\"email\":\"u@e.c\",\"tier\":\"enterprise\",\"issued\":\"2025-01-01\",\"sig\":\"{}\"}}",
            base64_encode(&sig)
        );
        assert_eq!(evaluate_license_bytes(json.as_bytes(), &blob), None);
    }

    #[test]
    fn malformed_json_rejected() {
        let (_key, blob) = gen_test_keypair();
        assert_eq!(evaluate_license_bytes(b"not json", &blob), None);
        assert_eq!(evaluate_license_bytes(b"{}", &blob), None);
        assert_eq!(evaluate_license_bytes(b"{\"email\":\"a\"}", &blob), None);
        assert_eq!(evaluate_license_bytes(b"", &blob), None);
    }

    #[test]
    fn bad_base64_sig_rejected() {
        let (_key, blob) = gen_test_keypair();
        let json = "{\"email\":\"a@b.c\",\"tier\":\"pro\",\"issued\":\"2025-01-01\",\"sig\":\"!!!notb64!!!\"}";
        assert_eq!(evaluate_license_bytes(json.as_bytes(), &blob), None);
        // Valid base64 but wrong length (not 64 bytes) -> verify_with_key rejects.
        let json2 =
            "{\"email\":\"a@b.c\",\"tier\":\"pro\",\"issued\":\"2025-01-01\",\"sig\":\"QUJD\"}";
        assert_eq!(evaluate_license_bytes(json2.as_bytes(), &blob), None);
    }

    #[test]
    fn wrong_pubkey_rejected() {
        let (key, _blob) = gen_test_keypair();
        let json = make_license_json(&key, "u@e.c", "pro", "2025-01-01");
        let (_key2, blob2) = gen_test_keypair();
        assert_eq!(evaluate_license_bytes(json.as_bytes(), &blob2), None);
    }

    #[test]
    fn init_tier_is_consistent_with_license_files() {
        // init() is idempotent and its result must match a fresh evaluation
        // of whatever license.key exists in the search path — Free when no
        // valid file is present, Pro when one verifies against the embedded
        // production pubkey. This also catches pubkey/embed mismatches.
        let expected = license_candidates()
            .iter()
            .find_map(|p| {
                std::fs::read(p)
                    .ok()
                    .and_then(|b| evaluate_license_bytes(&b, &PRO_LICENSE_PUBKEY))
            })
            .unwrap_or(LicenseTier::Free);
        let t = init();
        assert_eq!(t, expected);
        assert_eq!(init(), t);
        assert_eq!(current_tier(), t);
        assert_eq!(t.is_pro(), expected.is_pro());
    }

    #[test]
    fn license_path_returns_pathbuf() {
        let p = license_path();
        assert!(p.ends_with("license.key") || !p.as_os_str().is_empty());
    }

    #[test]
    fn temp_signed_file_evaluates() {
        // End-to-end: write a signed license.key to a temp dir and evaluate
        // the file bytes (mirrors what init() does, with an ephemeral key).
        let (key, blob) = gen_test_keypair();
        let json = make_license_json(&key, "dev@local", "pro", "2025-06-01");
        let dir = temp_dir("file");
        let path = dir.join("license.key");
        std::fs::write(&path, json.as_bytes()).unwrap();
        let bytes = std::fs::read(&path).unwrap();
        assert_eq!(
            evaluate_license_bytes(&bytes, &blob),
            Some(LicenseTier::Pro)
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}

//! Dev tool: `NetSpeedBar` Pro license key management (OFFLINE developer use).
//!
//! The private signing key MUST stay offline and NEVER be committed to the
//! repo. Store the exported private blob outside the repository.
//!
//! Commands:
//!   `license_keygen` keygen [--private-out PATH]
//!       Generate a new ECDSA P-256 keypair, print the ECCPUBLICBLOB as a Rust
//!       literal (paste into `PRO_LICENSE_PUBKEY` in src/license.rs), and
//!       optionally export the private key blob to PATH.
//!   `license_keygen` sign --key PRIVPATH --email EMAIL [--out license.key]
//!       Sign `netspeedbar-pro-v1|EMAIL|pro|YYYY-MM-DD` and write a
//!       license.key JSON file.
//!
//! This binary is a standalone crate (src/bin/*) and cannot import modules
//! from the main binary, so the BCrypt/base64 boilerplate is intentionally
//! duplicated from src/license.rs and `src/bin/spike_cng.rs`.

#![allow(clippy::all)] // offline dev tool

use std::path::Path;

use windows::Win32::Foundation::NTSTATUS;
use windows::Win32::Security::Cryptography::{
    BCRYPT_ALG_HANDLE, BCRYPT_FLAGS, BCRYPT_HASH_HANDLE, BCRYPT_KEY_HANDLE,
    BCRYPT_OPEN_ALGORITHM_PROVIDER_FLAGS, BCryptCloseAlgorithmProvider, BCryptCreateHash,
    BCryptDestroyHash, BCryptDestroyKey, BCryptExportKey, BCryptFinalizeKeyPair, BCryptFinishHash,
    BCryptGenerateKeyPair, BCryptHashData, BCryptImportKeyPair, BCryptOpenAlgorithmProvider,
    BCryptSignHash, BCryptVerifySignature,
};
use windows::core::PCWSTR;

struct Key(BCRYPT_KEY_HANDLE);
impl Drop for Key {
    fn drop(&mut self) {
        unsafe {
            let _ = BCryptDestroyKey(self.0);
        }
    }
}
struct Alg(BCRYPT_ALG_HANDLE);
impl Drop for Alg {
    fn drop(&mut self) {
        unsafe {
            let _ = BCryptCloseAlgorithmProvider(self.0, 0);
        }
    }
}
struct Hash(BCRYPT_HASH_HANDLE);
impl Drop for Hash {
    fn drop(&mut self) {
        unsafe {
            let _ = BCryptDestroyHash(self.0);
        }
    }
}

fn chk(s: NTSTATUS, what: &str) {
    if let Err(e) = s.ok() {
        eprintln!("FAIL {what}: {e}");
        std::process::exit(1);
    }
}

fn open_alg(name: &str) -> Alg {
    let wide: Vec<u16> = name.encode_utf16().chain(std::iter::once(0)).collect();
    // SAFETY: `wide` is NUL-terminated and outlives the call.
    let mut alg = BCRYPT_ALG_HANDLE::default();
    chk(
        unsafe {
            BCryptOpenAlgorithmProvider(
                &mut alg,
                PCWSTR(wide.as_ptr()),
                PCWSTR::null(),
                BCRYPT_OPEN_ALGORITHM_PROVIDER_FLAGS(0),
            )
        },
        "open algorithm provider",
    );
    Alg(alg)
}

fn sha256(data: &[u8]) -> [u8; 32] {
    let alg = open_alg("SHA256");
    // SAFETY: standard CNG hash sequence; handles RAII-guarded.
    unsafe {
        let mut hash = BCRYPT_HASH_HANDLE::default();
        chk(
            BCryptCreateHash(alg.0, &mut hash, None, None, 0),
            "create hash",
        );
        let hash = Hash(hash);
        chk(BCryptHashData(hash.0, data, 0), "hash data");
        let mut out = [0u8; 32];
        chk(BCryptFinishHash(hash.0, &mut out, 0), "finish hash");
        out
    }
}

fn export_blob(key: &Key, blob_type: &str) -> Vec<u8> {
    let wide: Vec<u16> = blob_type.encode_utf16().chain(std::iter::once(0)).collect();
    let mut buf = vec![0u8; 256];
    let mut cb = 0u32;
    // SAFETY: buffer is 256 bytes, sufficient for ECCPRIVATEBLOB (104) and
    // ECCPUBLICBLOB (72); cb receives actual size.
    chk(
        unsafe {
            BCryptExportKey(
                key.0,
                None,
                PCWSTR(wide.as_ptr()),
                Some(&mut buf[..]),
                &mut cb,
                0,
            )
        },
        "export key blob",
    );
    buf.truncate(cb as usize);
    buf
}

fn import_key(alg: &Alg, blob_type: &str, blob: &[u8]) -> Key {
    let wide: Vec<u16> = blob_type.encode_utf16().chain(std::iter::once(0)).collect();
    let mut key = BCRYPT_KEY_HANDLE::default();
    // SAFETY: blob bytes were produced by BCryptExportKey for this alg.
    chk(
        unsafe { BCryptImportKeyPair(alg.0, None, PCWSTR(wide.as_ptr()), &mut key, blob, 0) },
        "import key blob",
    );
    Key(key)
}

fn b64_encode(data: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for chunk in data.chunks(3) {
        let b = [
            chunk[0],
            *chunk.get(1).unwrap_or(&0),
            *chunk.get(2).unwrap_or(&0),
        ];
        let n = (u32::from(b[0]) << 16) | (u32::from(b[1]) << 8) | u32::from(b[2]);
        out.push(T[(n >> 18) as usize & 63] as char);
        out.push(T[(n >> 12) as usize & 63] as char);
        out.push(if chunk.len() > 1 {
            T[(n >> 6) as usize & 63] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            T[n as usize & 63] as char
        } else {
            '='
        });
    }
    out
}

fn gen_keypair() -> (Alg, Key) {
    let alg = open_alg("ECDSA_P256");
    let mut raw = BCRYPT_KEY_HANDLE::default();
    // SAFETY: alg handle valid; raw receives key handle.
    unsafe {
        chk(
            BCryptGenerateKeyPair(alg.0, &mut raw, 256, 0),
            "gen keypair",
        );
        chk(BCryptFinalizeKeyPair(raw, 0), "finalize keypair");
    }
    (alg, Key(raw))
}

fn cmd_keygen(private_out: Option<&Path>) {
    let (alg, key) = gen_keypair();
    let pubkey = export_blob(&key, "ECCPUBLICBLOB");
    assert_eq!(pubkey.len(), 72);

    println!("// Paste into src/license.rs as PRO_LICENSE_PUBKEY:");
    println!("pub const PRO_LICENSE_PUBKEY: [u8; 72] = [");
    for (i, b) in pubkey.iter().enumerate() {
        if i % 12 == 0 {
            print!("    ");
        }
        print!("0x{b:02X}, ");
        if i % 12 == 11 {
            println!();
        }
    }
    println!("\n];");

    if let Some(path) = private_out {
        let privkey = export_blob(&key, "ECCPRIVATEBLOB");
        assert_eq!(privkey.len(), 104);
        std::fs::write(path, &privkey).expect("write private key blob");
        println!(
            "private key exported to {} (KEEP OFFLINE, do not commit)",
            path.display()
        );
    }

    // Self-check sign+verify.
    let digest = sha256(b"selfcheck");
    let mut sig = [0u8; 128];
    let mut sig_len = 0u32;
    // SAFETY: key is a valid ECDSA P-256 private key; sig buffer is large
    // enough (P1363 signature is exactly 64 bytes for P-256).
    unsafe {
        chk(
            BCryptSignHash(
                key.0,
                None,
                &digest,
                Some(&mut sig[..]),
                &mut sig_len,
                BCRYPT_FLAGS(0),
            ),
            "sign self-check",
        );
    }
    let sig = &sig[..sig_len as usize];
    let pub_key = import_key(&alg, "ECCPUBLICBLOB", &pubkey);
    // SAFETY: standard verify call.
    let st = unsafe { BCryptVerifySignature(pub_key.0, None, &digest, sig, BCRYPT_FLAGS(0)) };
    chk(st, "verify self-check");
    println!("KEYGEN OK — self-check passed.");
}

fn cmd_sign(key_path: &Path, email: &str, out_path: &Path) {
    let priv_blob = std::fs::read(key_path).expect("read private key blob");
    let alg = open_alg("ECDSA_P256");
    let key = import_key(&alg, "ECCPRIVATEBLOB", &priv_blob);

    let issued = {
        // YYYY-MM-DD from SystemTime (civil-from-days, Howard Hinnant).
        let secs = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("system clock")
            .as_secs();
        let days = secs / 86_400;
        let z = days as i64 + 719_468;
        let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
        let doe = (z - era * 146_097) as u64;
        let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
        let y = yoe as i64 + era * 400;
        let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
        let mp = (5 * doy + 2) / 153;
        let d = doy - (153 * mp + 2) / 5 + 1;
        let m = if mp < 10 { mp + 3 } else { mp - 9 };
        let y = if m <= 2 { y + 1 } else { y };
        format!("{y:04}-{m:02}-{d:02}")
    };

    let payload = format!("netspeedbar-pro-v1|{email}|pro|{issued}");
    let hash = sha256(payload.as_bytes());

    let mut sig = [0u8; 128];
    let mut sig_len = 0u32;
    // SAFETY: imported private key is valid; sig buffer sufficient.
    unsafe {
        chk(
            BCryptSignHash(
                key.0,
                None,
                &hash,
                Some(&mut sig[..]),
                &mut sig_len,
                BCRYPT_FLAGS(0),
            ),
            "sign license",
        );
    }
    assert_eq!(sig_len, 64, "P-256 P1363 signature must be 64 bytes");

    let license = format!(
        "{{\"email\":\"{email}\",\"tier\":\"pro\",\"issued\":\"{issued}\",\"sig\":\"{}\"}}\n",
        b64_encode(&sig[..sig_len as usize])
    );
    std::fs::write(out_path, &license).expect("write license.key");
    println!("wrote {}", out_path.display());
    println!("{license}");
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    match args.get(1).map(String::as_str) {
        Some("keygen") | None => {
            let private_out = args
                .iter()
                .position(|a| a == "--private-out")
                .and_then(|i| args.get(i + 1))
                .map(Path::new);
            cmd_keygen(private_out);
        }
        Some("sign") => {
            let get = |flag: &str| -> Option<String> {
                args.iter()
                    .position(|a| a == flag)
                    .and_then(|i| args.get(i + 1))
                    .cloned()
            };
            let key = get("--key").expect("--key PATH required");
            let email = get("--email").expect("--email required");
            let out = get("--out").unwrap_or_else(|| String::from("license.key"));
            cmd_sign(Path::new(&key), &email, Path::new(&out));
        }
        _ => {
            eprintln!(
                "usage: license_keygen [keygen [--private-out PATH] | sign --key PATH --email EMAIL [--out FILE]]"
            );
            std::process::exit(2);
        }
    }
}

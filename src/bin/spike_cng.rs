//! Spike: ECDSA P-256 sign/verify via Windows CNG (`BCrypt`*).
//! Proves the license-verification path needs zero new crates.
//! Generates a keypair, exports the public blob, re-imports it (public-only,
//! like a shipped binary would), signs a 32-byte "hash", verifies it.

#![allow(clippy::all)]

use windows::Win32::Foundation::NTSTATUS;
use windows::Win32::Security::Cryptography::{
    BCRYPT_ALG_HANDLE, BCRYPT_FLAGS, BCRYPT_KEY_HANDLE, BCRYPT_OPEN_ALGORITHM_PROVIDER_FLAGS,
    BCryptCloseAlgorithmProvider, BCryptDestroyKey, BCryptExportKey, BCryptFinalizeKeyPair,
    BCryptGenerateKeyPair, BCryptImportKeyPair, BCryptOpenAlgorithmProvider, BCryptSignHash,
    BCryptVerifySignature,
};
use windows::core::{PCWSTR, w};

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

fn chk(s: NTSTATUS, what: &str) {
    if let Err(e) = s.ok() {
        eprintln!("FAIL {what}: {e}");
        std::process::exit(1);
    }
}

fn main() {
    unsafe {
        let mut alg = BCRYPT_ALG_HANDLE::default();
        chk(
            BCryptOpenAlgorithmProvider(
                &mut alg,
                w!("ECDSA_P256"),
                PCWSTR::null(),
                BCRYPT_OPEN_ALGORITHM_PROVIDER_FLAGS(0),
            ),
            "open ECDSA_P256 provider",
        );
        let alg = Alg(alg);

        let mut raw_key = BCRYPT_KEY_HANDLE::default();
        chk(
            BCryptGenerateKeyPair(alg.0, &mut raw_key, 256, 0),
            "gen keypair",
        );
        chk(BCryptFinalizeKeyPair(raw_key, 0), "finalize keypair");
        let key = Key(raw_key);

        // Export public blob (72 bytes: 8-byte header + X 32 + Y 32)
        let mut blob = [0u8; 128];
        let mut cb = 0u32;
        chk(
            BCryptExportKey(
                key.0,
                None,
                w!("ECCPUBLICBLOB"),
                Some(&mut blob[..]),
                &mut cb,
                0,
            ),
            "export public blob",
        );
        println!("public blob: {cb} bytes");
        assert_eq!(cb, 72);
        let blob = &blob[..cb as usize];

        // Import public-only key — this is what a shipped binary does
        let mut pub_key = BCRYPT_KEY_HANDLE::default();
        chk(
            BCryptImportKeyPair(alg.0, None, w!("ECCPUBLICBLOB"), &mut pub_key, blob, 0),
            "import public key",
        );
        let pub_key = Key(pub_key);

        // Sign a 32-byte digest with the private key (ECDSA: NULL padding info)
        let digest = [0x42u8; 32];
        let mut sig = [0u8; 128];
        let mut sig_len = 0u32;
        chk(
            BCryptSignHash(
                key.0,
                None,
                &digest,
                Some(&mut sig[..]),
                &mut sig_len,
                BCRYPT_FLAGS(0),
            ),
            "sign",
        );
        println!("signature: {sig_len} bytes");
        let sig = &sig[..sig_len as usize];

        // Verify with the public-only key
        chk(
            BCryptVerifySignature(pub_key.0, None, &digest, sig, BCRYPT_FLAGS(0)),
            "verify",
        );
        println!("VERIFY OK");

        // Negative test: tampered digest must fail
        let bad = [0x43u8; 32];
        let st = BCryptVerifySignature(pub_key.0, None, &bad, sig, BCRYPT_FLAGS(0));
        if st.is_ok() {
            eprintln!("FAIL: tampered digest verified!");
            std::process::exit(1);
        }
        println!("tamper correctly rejected (NTSTATUS 0x{:08X})", st.0 as u32);
    }
    println!("SPIKE OK");
}

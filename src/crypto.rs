use crate::PublicKey;

#[cfg(not(any(feature = "rust-p256", feature = "compact-p256")))]
compile_error!("enable a P-256 signature verification backend");

#[cfg(feature = "compact-p256")]
pub(crate) fn verify(key: &PublicKey, message: &[u8], signature: &[u8; 64]) -> bool {
    use sha2::{Digest, Sha256};

    unsafe extern "C" {
        fn p256_ecdsa_verify(sig: *const u8, pubkey: *const u8, hash: *const u8, len: usize)
        -> i32;
    }

    let digest = Sha256::digest(message);
    // The C verifier reads exactly two 64-byte inputs and the supplied hash length.
    unsafe {
        p256_ecdsa_verify(
            signature.as_ptr(),
            key.as_ptr(),
            digest.as_ptr(),
            digest.len(),
        ) == 0
    }
}

#[cfg(all(feature = "rust-p256", not(feature = "compact-p256")))]
pub(crate) fn verify(key: &PublicKey, message: &[u8], signature: &[u8; 64]) -> bool {
    use p256::ecdsa::{Signature, VerifyingKey, signature::Verifier};

    let mut encoded = [0x04; 65];
    encoded[1..].copy_from_slice(key);
    let (Ok(key), Ok(signature)) = (
        VerifyingKey::from_sec1_bytes(&encoded),
        Signature::from_slice(signature),
    ) else {
        return false;
    };
    key.verify(message, &signature).is_ok()
}

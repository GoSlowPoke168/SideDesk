//! Windows' own cryptography (CNG).

use windows::Win32::Foundation::{HLOCAL, LocalFree};
use windows::Win32::Security::Cryptography::{
    BCRYPT_AES_GCM_ALG_HANDLE, BCRYPT_AUTHENTICATED_CIPHER_MODE_INFO, BCRYPT_FLAGS, BCRYPT_HMAC_SHA256_ALG_HANDLE, BCRYPT_KEY_HANDLE,
    BCRYPT_PAD_PKCS1, BCRYPT_PKCS1_PADDING_INFO, BCRYPT_SHA256_ALG_HANDLE, BCRYPT_SHA256_ALGORITHM, BCRYPT_USE_SYSTEM_PREFERRED_RNG, BCryptDecrypt,
    BCryptDestroyKey, BCryptEncrypt, BCryptGenRandom, BCryptGenerateSymmetricKey, BCryptHash, BCryptVerifySignature, CERT_PUBLIC_KEY_INFO,
    CRYPT_DECODE_ALLOC_FLAG, CRYPT_IMPORT_PUBLIC_KEY_FLAGS, CryptDecodeObjectEx, CryptImportPublicKeyInfoEx2, X509_ASN_ENCODING,
    X509_PUBLIC_KEY_INFO, szOID_RSA_RSA,
};

/// Bytes nobody can guess.
pub fn random(bytes: &mut [u8]) {
    // SAFETY: fills the slice it is given.
    let status = unsafe { BCryptGenRandom(None, bytes, BCRYPT_USE_SYSTEM_PREFERRED_RNG) };
    // Never hand out bytes that were not filled.
    assert!(status.is_ok(), "no random numbers: {status:?}");
}

pub fn hmac_sha256(key: &[u8], data: &[u8]) -> [u8; 32] {
    let mut out = [0; 32];
    // SAFETY: a pseudo handle for HMAC, and slices.
    let status = unsafe { BCryptHash(BCRYPT_HMAC_SHA256_ALG_HANDLE, Some(key), data, &mut out) };
    assert!(status.is_ok(), "HMAC failed: {status:?}");
    out
}

/// AES-256-GCM in place; returns the tag.
pub fn seal(key: &[u8; 32], nonce: &[u8; 12], extra: &[u8], text: &mut [u8]) -> [u8; 16] {
    let mut tag = [0; 16];
    assert!(gcm(key, nonce, extra, text, &mut tag, true), "encryption failed");
    tag
}

/// AES-256-GCM in place. False, with the text zeroed, when anything was changed.
pub fn open(key: &[u8; 32], nonce: &[u8; 12], extra: &[u8], text: &mut [u8], tag: &[u8; 16]) -> bool {
    let mut tag = *tag;
    let opened = gcm(key, nonce, extra, text, &mut tag, false);
    if !opened {
        wipe(text);
    }
    opened
}

/// A symmetric key, destroyed when dropped.
struct Key(BCRYPT_KEY_HANDLE);

impl Drop for Key {
    fn drop(&mut self) {
        // SAFETY: a key of ours that is not used again.
        let _ = unsafe { BCryptDestroyKey(self.0) };
    }
}

fn gcm(key: &[u8; 32], nonce: &[u8; 12], extra: &[u8], text: &mut [u8], tag: &mut [u8; 16], sealing: bool) -> bool {
    let mut handle = BCRYPT_KEY_HANDLE::default();
    // SAFETY: the AES-GCM pseudo handle; CNG keeps its own copy of the key.
    if unsafe { BCryptGenerateSymmetricKey(BCRYPT_AES_GCM_ALG_HANDLE, &mut handle, None, key, 0) }.is_err() {
        return false;
    }
    let handle = Key(handle);
    // CNG only reads the nonce and the extra data, although the fields are mutable pointers.
    let info = BCRYPT_AUTHENTICATED_CIPHER_MODE_INFO {
        cbSize: size_of::<BCRYPT_AUTHENTICATED_CIPHER_MODE_INFO>() as u32,
        dwInfoVersion: 1,
        pbNonce: nonce.as_ptr().cast_mut(),
        cbNonce: nonce.len() as u32,
        pbAuthData: extra.as_ptr().cast_mut(),
        cbAuthData: extra.len().try_into().expect("too much extra data"),
        pbTag: tag.as_mut_ptr(),
        cbTag: tag.len() as u32,
        ..Default::default()
    };
    // A copy, because one buffer can't be lent as both input and output.
    let mut input = text.to_vec();
    let mut done = 0;
    let info = Some((&raw const info).cast());
    let flags = BCRYPT_FLAGS(0);
    // SAFETY: the info and everything it points to live through the call, and the tag is not touched meanwhile.
    let status = unsafe {
        if sealing {
            BCryptEncrypt(handle.0, Some(&input), info, None, Some(text), &mut done, flags)
        } else {
            BCryptDecrypt(handle.0, Some(&input), info, None, Some(text), &mut done, flags)
        }
    };
    wipe(&mut input);
    status.is_ok() && done as usize == text.len()
}

/// Whether an RSA key (SubjectPublicKeyInfo, DER) made this PKCS #1 v1.5 signature over the data's SHA-256.
pub fn rsa_pkcs1_verifies(public_key: &[u8], data: &[u8], signature: &[u8]) -> bool {
    let Some(key) = rsa_key(public_key) else { return false };
    if signature.len() > 2048 {
        return false;
    }
    let mut hash = [0; 32];
    // SAFETY: the SHA-256 pseudo handle, and slices.
    if unsafe { BCryptHash(BCRYPT_SHA256_ALG_HANDLE, None, data, &mut hash) }.is_err() {
        return false;
    }
    let padding = BCRYPT_PKCS1_PADDING_INFO { pszAlgId: BCRYPT_SHA256_ALGORITHM };
    // SAFETY: an imported key, and the padding info that the flag says.
    unsafe { BCryptVerifySignature(key.0, Some((&raw const padding).cast()), &hash, signature, BCRYPT_PAD_PKCS1) }.is_ok()
}

fn rsa_key(der: &[u8]) -> Option<Key> {
    if u32::try_from(der.len()).is_err() {
        return None;
    }
    let mut info: *mut CERT_PUBLIC_KEY_INFO = std::ptr::null_mut();
    let mut size = 0;
    // SAFETY: with ALLOC_FLAG the place receives a pointer to a new block, freed below.
    unsafe {
        CryptDecodeObjectEx(X509_ASN_ENCODING, X509_PUBLIC_KEY_INFO, der, CRYPT_DECODE_ALLOC_FLAG, None, Some((&raw mut info).cast()), &mut size)
    }
    .ok()?;
    let mut handle = BCRYPT_KEY_HANDLE::default();
    // SAFETY: the decoded structure, valid until it is freed; its object id is a terminated string.
    let imported = unsafe {
        (*info).Algorithm.pszObjId.as_bytes() == szOID_RSA_RSA.as_bytes()
            && CryptImportPublicKeyInfoEx2(X509_ASN_ENCODING, info, CRYPT_IMPORT_PUBLIC_KEY_FLAGS(0), None, &mut handle).is_ok()
    };
    // SAFETY: allocated by the decoding and not used again.
    unsafe { LocalFree(Some(HLOCAL(info.cast()))) };
    imported.then(|| Key(handle))
}

/// Overwrites memory in a way the compiler keeps.
pub fn wipe(bytes: &mut [u8]) {
    for byte in bytes {
        // SAFETY: a valid place, from a reference.
        unsafe { std::ptr::write_volatile(byte, 0) };
    }
}

pub fn wipe_text(text: &mut [u16]) {
    for unit in text {
        // SAFETY: as above.
        unsafe { std::ptr::write_volatile(unit, 0) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hex(text: &str) -> Vec<u8> {
        (0..text.len()).step_by(2).map(|i| u8::from_str_radix(&text[i..i + 2], 16).unwrap()).collect()
    }

    // RFC 4231, test cases 1, 2 and 6.
    #[test]
    fn hmac_vectors() {
        let cases: [(&[u8], &[u8], &str); 3] = [
            (&[0x0b; 20], b"Hi There", "b0344c61d8db38535ca8afceaf0bf12b881dc200c9833da726e9376c2e32cff7"),
            (b"Jefe", b"what do ya want for nothing?", "5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843"),
            (
                &[0xaa; 131],
                b"Test Using Larger Than Block-Size Key - Hash Key First",
                "60e431591ee0b67f0d8a26aacbf5b77f8e0bc6213728c5140546040f0ee37f54",
            ),
        ];
        for (key, data, expected) in cases {
            assert_eq!(hmac_sha256(key, data).to_vec(), hex(expected));
        }
        assert_eq!(hmac_sha256(b"", b"").to_vec(), hex("b613679a0814d9ec772f95d778c35fc5ff1697c493715653c6c712144292c5ad"));
    }

    // Test case 16 of the GCM specification.
    #[test]
    fn gcm_vector() {
        let key: [u8; 32] = hex("feffe9928665731c6d6a8f9467308308feffe9928665731c6d6a8f9467308308").try_into().unwrap();
        let nonce: [u8; 12] = hex("cafebabefacedbaddecaf888").try_into().unwrap();
        let extra = hex("feedfacedeadbeeffeedfacedeadbeefabaddad2");
        let plain = hex(concat!(
            "d9313225f88406e5a55909c5aff5269a86a7a9531534f7da2e4c303d8a318a72",
            "1c3c0c95956809532fcf0e2449a6b525b16aedf5aa0de657ba637b39"
        ));
        let mut text = plain.clone();
        let tag = seal(&key, &nonce, &extra, &mut text);
        assert_eq!(
            text,
            hex(concat!(
                "522dc1f099567d07f47f37a32a84427d643a8cdcbfe5c0c97598a2bd2555d1aa",
                "8cb08e48590dbb3da7b08b1056828838c5f61e6393ba7a0abcc9f662"
            ))
        );
        assert_eq!(tag.to_vec(), hex("76fc6ece0f4e1768cddf8853bb2d551b"));
        let sealed = text.clone();
        assert!(open(&key, &nonce, &extra, &mut text, &tag));
        assert_eq!(text, plain);

        let mut bad_tag = tag;
        bad_tag[0] ^= 1;
        let mut bad_text = sealed.clone();
        bad_text[5] ^= 1;
        for (mut text, extra, tag) in [(sealed.clone(), &extra[..], bad_tag), (bad_text, &extra[..], tag), (sealed, &extra[1..], tag)] {
            assert!(!open(&key, &nonce, extra, &mut text, &tag));
            assert!(text.iter().all(|&b| b == 0));
        }
    }

    #[test]
    fn gcm_with_no_text() {
        let tag = seal(&[1; 32], &[2; 12], b"", &mut []);
        assert!(open(&[1; 32], &[2; 12], b"", &mut [], &tag));
        assert!(!open(&[1; 32], &[2; 12], b"x", &mut [], &tag));
    }

    #[test]
    fn random_differs() {
        let (mut a, mut b) = ([0; 32], [0; 32]);
        random(&mut a);
        random(&mut b);
        assert_ne!(a, b);
        random(&mut []);
    }

    #[test]
    fn rsa_vector() {
        let (key, signature) = (hex(RSA_KEY), hex(RSA_SIGNATURE));
        assert!(rsa_pkcs1_verifies(&key, b"SideDesk test", &signature));
        assert!(!rsa_pkcs1_verifies(&key, b"SideDesk tesT", &signature));
        assert!(!rsa_pkcs1_verifies(&key, b"SideDesk test", &hex(RSA_PSS_SIGNATURE)));
        assert!(!rsa_pkcs1_verifies(&hex(EC_KEY), b"SideDesk test", &signature));
        assert!(!rsa_pkcs1_verifies(&key[..40], b"SideDesk test", &signature));
        assert!(!rsa_pkcs1_verifies(b"", b"", b""));
        assert!(!rsa_pkcs1_verifies(&key, b"SideDesk test", b""));
    }

    const RSA_KEY: &str = concat!(
        "30820122300d06092a864886f70d01010105000382010f003082010a0282010100d06911eb2aee24a31df814ca6f1f3629477740de669002ce9aee7ea1ba108d",
        "8144a9a08762399c94d4f045d5b6b1922a0f98d417e5adbe0cac410d050603bede30e3a229e361d1b97c0aba84fef3575acf3d969bbeefe87cd1102b66128f1d",
        "1d55994abe2c49eb5bd59b8c7c9e46ea990fa80056a6d17362028741d8a23da5044e85cb6fa4ae72fe202701dcc840775cee5995f408eacd8f215d3cc69c1303",
        "b0b4ae1f3d31425c51b527e57377ae372224b0b91c0d5e76d109bfdbb7a3f0ca9d6c220bde7b8de57eb1b9a6a23821e219d28c05e26f8fa63b4b812a807385b1",
        "8f26c9e2214aa089483182f218ac0b8af3a68d41066d14570e0894da66344cbd6d0203010001",
    );

    const RSA_SIGNATURE: &str = concat!(
        "8087fb31f2c0475fec412b14a7d3020e3346f5b8314614489f632d4eba44d568ff3f57c61c179915743939c1ea6a8e980fe05e18008092acc50095309584fa3c",
        "1e41327b82b41421d4852d35faaea9c23667a369cdd275bc992596329b4ebd905caf2d55596ac9d0bee960f87cc4c93504dd0d3cca5bbdf6e0683bf2164d3f8c",
        "2c65f49ca99fa42c7dcec5ef45af836028e58e07ccfee5815e23da851abe672dcd8004a12f2a9744381b119897079379c7f2ec10c9e83683a6af1efe4f771a0a",
        "c8353693fae5c51c31d1ee8113911cdaa57f019d9e9b78c34d276387d8145ed8c21cf415e54d77469cf622190a9b2f10da4fb611459c3d415c0a1376c22d8abb",
    );

    const RSA_PSS_SIGNATURE: &str = concat!(
        "a53ab84f24fcdc7bf23391ab669d7bbebde09fd6ae0ea50d178a5c00409c3199c27a34743404a279e9562d2bd19c80bfc810a817b7be1edcd4f1eef272a100a3",
        "35de5913620dd82baf9fbfb68b97a284459300d3168347c4536360f7541348e97fd20adbd35293415daba5eba58bf0e2cb53242ac9269026a5c49da344ae9b07",
        "3bdb63786d915eb420e2e2c37ebb82f57811f1bb33f387dc8e8c73a6de35aa72ca013df0b16435b4a31c6a66e3f2e7f61422fdd0a2eb856b37e39b4167911ff0",
        "a5fd74427dc1404d0fffbd09732c8cbebb5817b4c2f6b40c90e405a6321b4b1d02c0fb24aa5023f3cce93662e360415db61680c4f3855608a4fd1a17351088fb",
    );

    const EC_KEY: &str = concat!(
        "30819b301006072a8648ce3d020106052b810400230381860004013921135f65955bfdc3d54d9f51ee09ba7000969902313082e3c2e7bb8f6ad22fe1469313bc",
        "5ffefcd160aa63850cd88d1fbe10f49bdf6d3e7b92a30a1fbb96731100ce367c388c187217fe8a3d819417b951204c5ae262443c8b7fe6fa96d5165f7d3250b8",
        "1571e289e97f6449114f8cc0e3bfb60bf157b4017e0ab18eee243494e264",
    );
}

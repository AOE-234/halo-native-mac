//! `bcrypt`'s check of an RSA signature, done by macOS' own Security framework.
use hn_abi::{HostFunction, host_fn, host_table, loud_stop};
use std::{
    collections::BTreeMap,
    ffi::c_void,
    ptr::{null, null_mut},
    sync::{Mutex, MutexGuard, PoisonError},
};

const INVALID_HANDLE: u32 = 0xC000_0008;
const INVALID_PARAMETER: u32 = 0xC000_000D;
const NOT_SUPPORTED: u32 = 0xC000_00BB;
const INVALID_SIGNATURE: u32 = 0xC000_A000;

type CfRef = *const c_void;
#[repr(C)]
struct Callbacks {
    _private: [u8; 0],
}
unsafe extern "C" {
    static kCFTypeDictionaryKeyCallBacks: Callbacks;
    static kCFTypeDictionaryValueCallBacks: Callbacks;
    static kSecAttrKeyType: CfRef;
    static kSecAttrKeyTypeRSA: CfRef;
    static kSecAttrKeyClass: CfRef;
    static kSecAttrKeyClassPublic: CfRef;
    static kSecKeyAlgorithmRSASignatureDigestPKCS1v15SHA1: CfRef;
    static kSecKeyAlgorithmRSASignatureDigestPKCS1v15SHA256: CfRef;
    fn CFDataCreate(allocator: CfRef, bytes: *const u8, length: isize) -> CfRef;
    fn CFDictionaryCreate(
        allocator: CfRef,
        keys: *const CfRef,
        values: *const CfRef,
        count: isize,
        key_callbacks: *const Callbacks,
        value_callbacks: *const Callbacks,
    ) -> CfRef;
    fn CFRelease(object: CfRef);
    fn SecKeyCreateWithData(data: CfRef, attributes: CfRef, error: *mut CfRef) -> CfRef;
    fn SecKeyVerifySignature(
        key: CfRef,
        algorithm: CfRef,
        data: CfRef,
        signature: CfRef,
        error: *mut CfRef,
    ) -> u8;
}

/// A Core Foundation object that we own. Null is allowed and means there is none.
struct Owned(CfRef);
impl Drop for Owned {
    fn drop(&mut self) {
        if !self.0.is_null() {
            // SAFETY: made by a "Create" function, released once.
            unsafe { CFRelease(self.0) };
        }
    }
}
// SAFETY: keys and data never change once made.
unsafe impl Send for Owned {}

fn data(bytes: &[u8]) -> Owned {
    // SAFETY: copies a live slice.
    Owned(unsafe { CFDataCreate(null(), bytes.as_ptr(), bytes.len() as isize) })
}

/// One element of DER: a tag, the length, the content.
fn der(tag: u8, content: &[u8]) -> Vec<u8> {
    let length = content.len().to_be_bytes();
    let length = &length[length.iter().take_while(|&&b| b == 0).count()..];
    let mut out = vec![tag];
    if content.len() < 0x80 {
        out.push(content.len() as u8);
    } else {
        out.push(0x80 | length.len() as u8);
        out.extend_from_slice(length);
    }
    out.extend_from_slice(content);
    out
}
/// A positive number, most significant byte first.
fn number(bytes: &[u8]) -> Vec<u8> {
    let digits = &bytes[bytes.iter().take_while(|&&b| b == 0).count()..];
    let mut content = Vec::with_capacity(digits.len() + 1);
    if digits.first().is_none_or(|&b| b >= 0x80) {
        content.push(0);
    }
    content.extend_from_slice(digits);
    der(2, &content)
}

/// From the two numbers of a public key.
fn public_key(modulus: &[u8], exponent: &[u8]) -> Owned {
    let bytes = data(&der(0x30, &[number(modulus), number(exponent)].concat()));
    // SAFETY: constants of macOS, live arrays of two, and objects that live until the end of the block.
    unsafe {
        let keys = [kSecAttrKeyType, kSecAttrKeyClass];
        let values = [kSecAttrKeyTypeRSA, kSecAttrKeyClassPublic];
        let kinds = Owned(CFDictionaryCreate(
            null(),
            keys.as_ptr(),
            values.as_ptr(),
            2,
            &raw const kCFTypeDictionaryKeyCallBacks,
            &raw const kCFTypeDictionaryValueCallBacks,
        ));
        Owned(SecKeyCreateWithData(bytes.0, kinds.0, null_mut()))
    }
}

fn verify(key: &Owned, digest: &[u8], signature: &[u8]) -> Option<bool> {
    // SAFETY: constants of macOS.
    let algorithm = unsafe {
        match digest.len() {
            20 => kSecKeyAlgorithmRSASignatureDigestPKCS1v15SHA1,
            32 => kSecKeyAlgorithmRSASignatureDigestPKCS1v15SHA256,
            _ => return None,
        }
    };
    let (digest, signature) = (data(digest), data(signature));
    // SAFETY: live objects of the right kinds.
    Some(unsafe { SecKeyVerifySignature(key.0, algorithm, digest.0, signature.0, null_mut()) } != 0)
}

struct Keys {
    last: u64,
    keys: BTreeMap<u64, Owned>,
}
static KEYS: Mutex<Keys> = Mutex::new(Keys {
    last: 0,
    keys: BTreeMap::new(),
});
fn keys() -> MutexGuard<'static, Keys> {
    KEYS.lock().unwrap_or_else(PoisonError::into_inner)
}

/// # Safety
/// The game's own bytes; null only with length 0.
unsafe fn bytes<'a>(at: *const u8, length: u32) -> &'a [u8] {
    if at.is_null() {
        return &[];
    }
    // SAFETY: the caller's promise.
    unsafe { std::slice::from_raw_parts(at, length as usize) }
}

/// Exponent and modulus of a `BCRYPT_RSAKEY_BLOB` with a public key.
fn read_blob(blob: &[u8]) -> Option<(&[u8], &[u8])> {
    const PUBLIC: u32 = 0x3141_5352; // "RSA1"
    let word = |i: usize| {
        Some(u32::from_le_bytes(
            blob.get(4 * i..4 * i + 4)?.try_into().ok()?,
        ))
    };
    let (exponent, modulus) = (word(2)? as usize, word(3)? as usize);
    let rest = blob.get(24..)?;
    let whole = word(0)? == PUBLIC && rest.len() == exponent.checked_add(modulus)?;
    whole.then(|| rest.split_at(exponent))
}

host_fn! {
    fn BCryptImportKeyPair(
        algorithm: u64, _import_key: u64, kind: *const u16, key: *mut u64, blob: *const u8, size: u32, _flags: u32
    ) -> u32 {
        if !crate::bcrypt::is_rsa(algorithm) {
            return INVALID_HANDLE;
        }
        if kind.is_null() || key.is_null() || blob.is_null() {
            return INVALID_PARAMETER;
        }
        // SAFETY: the game's string, read up to the first difference.
        let public = "RSAPUBLICBLOB\0".encode_utf16().enumerate().all(|(i, c)| unsafe { kind.add(i).read() } == c);
        if !public {
            return NOT_SUPPORTED;
        }
        // SAFETY: the game's bytes.
        let Some((exponent, modulus)) = read_blob(unsafe { bytes(blob, size) }) else {
            return INVALID_PARAMETER;
        };
        let new = public_key(modulus, exponent);
        if new.0.is_null() {
            return INVALID_PARAMETER;
        }
        let mut keys = keys();
        keys.last += 16;
        let handle = keys.last;
        keys.keys.insert(handle, new);
        // SAFETY: the game's variable.
        unsafe { key.write(handle) };
        0
    }
}
host_fn! {
    fn BCryptVerifySignature(
        key: u64, _padding: u64, digest: *const u8, digest_size: u32, signature: *const u8, size: u32, flags: u32
    ) -> u32 {
        const PKCS1: u32 = 2;
        let keys = keys();
        let Some(key) = keys.keys.get(&key) else { return INVALID_HANDLE };
        if flags != PKCS1 {
            loud_stop(&format!("unfinished: BCryptVerifySignature with flags {flags:#x}"));
        }
        // SAFETY: the game's bytes.
        match unsafe { verify(key, bytes(digest, digest_size), bytes(signature, size)) } {
            Some(true) => 0,
            Some(false) => INVALID_SIGNATURE,
            None => loud_stop(&format!("unfinished: a signature over {digest_size} bytes")),
        }
    }
}
host_fn! {
    fn BCryptDestroyKey(key: u64) -> u32 {
        if keys().keys.remove(&key).is_some() { 0 } else { INVALID_HANDLE }
    }
}

pub static BCRYPT: &[HostFunction] = host_table! {
    "bcrypt.dll": BCryptImportKeyPair, BCryptVerifySignature, BCryptDestroyKey
};

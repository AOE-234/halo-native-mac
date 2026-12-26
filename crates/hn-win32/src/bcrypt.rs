//! Windows hash and RNG calls backed by macOS CommonCrypto. Handles are
//! integers in a private namespace, never addresses supplied by the guest.
use hn_abi::{HostFunction, host_fn, host_table};
use std::{
    collections::BTreeMap,
    sync::{
        Arc, Mutex, MutexGuard, PoisonError,
        atomic::{AtomicU64, Ordering::Relaxed},
    },
};

const INVALID_HANDLE: u32 = 0xc000_0008;
const INVALID_PARAMETER: u32 = 0xc000_000d;
const NOT_FOUND: u32 = 0xc000_0225;
const INVALID_STATE: u32 = 0xc000_0184;

// CCHmacContext is 96 u32 words. All CommonDigest contexts fit in
// that space and need at most 8-byte alignment.
#[repr(C, align(8))]
struct Context([u32; 96]);
type Init = unsafe extern "C" fn(*mut Context) -> i32;
type Update = unsafe extern "C" fn(*mut Context, *const u8, u32) -> i32;
type Final = unsafe extern "C" fn(*mut u8, *mut Context) -> i32;
struct Digest {
    len: u32,
    hmac: u32,
    init: Init,
    update: Update,
    finish: Final,
}

macro_rules! digest {
    ($name:ident,$len:literal,$mac:literal,$init:ident,$update:ident,$finish:ident) => {
        unsafe extern "C" {
            fn $init(ctx: *mut Context) -> i32;
            fn $update(ctx: *mut Context, data: *const u8, n: u32) -> i32;
            fn $finish(out: *mut u8, ctx: *mut Context) -> i32;
        }
        static $name: Digest = Digest {
            len: $len,
            hmac: $mac,
            init: $init,
            update: $update,
            finish: $finish,
        };
    };
}
digest!(MD5, 16, 1, CC_MD5_Init, CC_MD5_Update, CC_MD5_Final);
digest!(SHA1, 20, 0, CC_SHA1_Init, CC_SHA1_Update, CC_SHA1_Final);
digest!(
    SHA256,
    32,
    2,
    CC_SHA256_Init,
    CC_SHA256_Update,
    CC_SHA256_Final
);
digest!(
    SHA384,
    48,
    3,
    CC_SHA384_Init,
    CC_SHA384_Update,
    CC_SHA384_Final
);
digest!(
    SHA512,
    64,
    4,
    CC_SHA512_Init,
    CC_SHA512_Update,
    CC_SHA512_Final
);
unsafe extern "C" {
    fn CCHmacInit(ctx: *mut Context, kind: u32, secret: *const u8, len: usize);
    fn CCHmacUpdate(ctx: *mut Context, data: *const u8, n: usize);
    fn CCHmacFinal(ctx: *mut Context, out: *mut u8);
    fn arc4random_buf(out: *mut u8, n: usize);
}
#[derive(Clone, Copy)]
enum Kind {
    Hash(&'static Digest),
    Rsa,
    Aes,
    Rng,
}
#[derive(Clone, Copy)]
struct Provider {
    kind: Kind,
    hmac: bool,
}
struct Hash {
    kind: &'static Digest,
    hmac: bool,
    ctx: Context,
    finished: bool,
}

type Handles<T> = Mutex<BTreeMap<u64, T>>;
static PROVIDERS: Handles<Provider> = Mutex::new(BTreeMap::new());
static HASHES: Handles<Arc<Mutex<Hash>>> = Mutex::new(BTreeMap::new());
fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}
fn insert<T>(table: &Handles<T>, value: T) -> u64 {
    // RSA key handles are multiples of sixteen.
    static NEXT: AtomicU64 = AtomicU64::new(0x1000_0001);
    let id = NEXT.fetch_add(16, Relaxed);
    lock(table).insert(id, value);
    id
}
pub fn is_rsa(id: u64) -> bool {
    matches!(lock(&PROVIDERS).get(&id).map(|p| p.kind), Some(Kind::Rsa))
}

host_fn! {
    fn BCryptOpenAlgorithmProvider(
        out: *mut u64,
        name: *const u16,
        _implementation: u64,
        flags: u32,
    ) -> u32 {
        if out.is_null() || name.is_null() {
            return INVALID_PARAMETER;
        }
        for (label, kind) in [
            ("MD5", Kind::Hash(&MD5)),
            ("SHA1", Kind::Hash(&SHA1)),
            ("SHA256", Kind::Hash(&SHA256)),
            ("SHA384", Kind::Hash(&SHA384)),
            ("SHA512", Kind::Hash(&SHA512)),
            ("RSA", Kind::Rsa),
            ("AES", Kind::Aes),
            ("RNG", Kind::Rng),
        ] {
            if !label.bytes().chain([0]).enumerate().all(|(i, b)| {
                let c = unsafe { name.add(i).read_unaligned() };
                c < 128 && (c as u8).eq_ignore_ascii_case(&b)
            }) {
                continue;
            }
            let hmac = flags & 8 != 0;
            if hmac && !matches!(kind, Kind::Hash(_)) {
                return NOT_FOUND;
            }
            unsafe { out.write_unaligned(insert(&PROVIDERS, Provider { kind, hmac })) };
            return 0;
        }
        NOT_FOUND
    }
}
host_fn! {
    fn BCryptCloseAlgorithmProvider(id: u64, _flags: u32) -> u32 {
        if lock(&PROVIDERS).remove(&id).is_some() {
            0
        } else {
            INVALID_HANDLE
        }
    }
}
host_fn! {
    fn BCryptGenRandom(id: u64, out: *mut u8, n: u32, flags: u32) -> u32 {
        if flags & 2 == 0 && !lock(&PROVIDERS).contains_key(&id) {
            return INVALID_HANDLE;
        }
        if n != 0 {
            if out.is_null() {
                return INVALID_PARAMETER;
            }
            unsafe { arc4random_buf(out, n as usize) };
        }
        0
    }
}
host_fn! {
    fn BCryptCreateHash(
        id: u64,
        out: *mut u64,
        _object: u64,
        _size: u32,
        secret: *const u8,
        len: u32,
        _flags: u32,
    ) -> u32 {
        let Some(Provider {
            kind: Kind::Hash(kind),
            hmac,
        }) = lock(&PROVIDERS).get(&id).copied()
        else {
            return INVALID_HANDLE;
        };
        if out.is_null() || (len != 0 && (secret.is_null() || !hmac)) {
            return INVALID_PARAMETER;
        }
        let mut hash = Hash {
            kind,
            hmac,
            ctx: Context([0; 96]),
            finished: false,
        };
        unsafe {
            if hmac {
                CCHmacInit(&mut hash.ctx, kind.hmac, secret, len as usize);
            } else {
                (kind.init)(&mut hash.ctx);
            }
            out.write_unaligned(insert(&HASHES, Arc::new(Mutex::new(hash))));
        }
        0
    }
}
host_fn! {
    fn BCryptHashData(id: u64, data: *const u8, n: u32, _flags: u32) -> u32 {
        let Some(hash) = lock(&HASHES).get(&id).cloned() else {
            return INVALID_HANDLE;
        };
        if data.is_null() && n != 0 {
            return INVALID_PARAMETER;
        }
        let mut status = 0;
        // The Arc pins the context if a second thread destroys the handle.
        // Drop its mutex before asking for the turn again.
        let mut update = || {
            let mut h = lock(&hash);
            if h.finished {
                status = INVALID_STATE;
                return;
            }
            if n == 0 {
                return;
            }
            unsafe {
                if h.hmac {
                    CCHmacUpdate(&mut h.ctx, data, n as usize);
                } else {
                    (h.kind.update)(&mut h.ctx, data, n);
                }
            }
        };
        if n >= 16384 {
            hn_turn::outside(&mut update);
        } else {
            update();
        }
        status
    }
}
host_fn! {
    fn BCryptFinishHash(id: u64, out: *mut u8, n: u32, _flags: u32) -> u32 {
        let Some(hash) = lock(&HASHES).get(&id).cloned() else {
            return INVALID_HANDLE;
        };
        let mut h = lock(&hash);
        if h.finished {
            return INVALID_STATE;
        }
        if out.is_null() || n != h.kind.len {
            return INVALID_PARAMETER;
        }
        unsafe {
            if h.hmac {
                CCHmacFinal(&mut h.ctx, out);
            } else {
                (h.kind.finish)(out, &mut h.ctx);
            }
        }
        h.finished = true;
        0
    }
}
host_fn! {
    fn BCryptDestroyHash(id: u64) -> u32 {
        if lock(&HASHES).remove(&id).is_some() {
            0
        } else {
            INVALID_HANDLE
        }
    }
}
pub static BCRYPT: &[HostFunction] = host_table! {
 "bcrypt.dll": BCryptOpenAlgorithmProvider,BCryptCloseAlgorithmProvider,BCryptCreateHash,BCryptGenRandom,
 BCryptHashData,BCryptFinishHash,BCryptDestroyHash
};

//! The two release file/buffer checks at 73d05d and 73d192 use
//! PROV_RSA_AES, CALG_SHA_256 and HP_HASHVAL. Delegate the streaming hash
//! to the existing Windows service, which uses Apple's CommonCrypto.
use crate::imports::{call, k};
use hn_abi::{GuestCtx, HostFunction, host_fn, host_table};
use std::{collections::BTreeMap, sync::Mutex};
struct Digest {
    provider: u64,
    value: Option<[u8; 32]>,
}
static HASHES: Mutex<BTreeMap<u64, Digest>> = Mutex::new(BTreeMap::new());
macro_rules! bcrypt {
    ($ctx:expr, $name:literal, $args:expr $(,)?) => {
        call!($ctx, "bcrypt.dll", $name, $args) as u32 == 0
    };
}
fn fail(ctx: *mut GuestCtx, e: u32) -> u32 {
    k!(ctx, "SetLastError", &[e.into()]);
    0
}
host_fn! {
    fn CryptAcquireContextW[ctx](out: *mut u64, container: u64, _name: u64, kind: u32, flags: u32) -> u32 {
        if out.is_null() || container != 0 || kind != 24 || flags & !0x40 != 0xf0000000 {
            return fail(ctx, 87);
        }
        let alg: Vec<_> = "SHA256\0".encode_utf16().collect();
        if !bcrypt!(
            ctx,
            "BCryptOpenAlgorithmProvider",
            &[out as u64, alg.as_ptr() as u64, 0, 0],
        ) {
            return fail(ctx, 0x80090008);
        }
        PROVIDERS
            .lock()
            .unwrap()
            .insert(unsafe { out.read_unaligned() }, 0);
        1
    }
}
static PROVIDERS: Mutex<BTreeMap<u64, usize>> = Mutex::new(BTreeMap::new());
host_fn! {
    fn CryptCreateHash[ctx](provider: u64, alg: u32, key: u64, flags: u32, out: *mut u64) -> u32 {
        if alg != 0x800c || key != 0 || flags != 0 || out.is_null() {
            return fail(ctx, 87);
        }
        let mut owners = PROVIDERS.lock().unwrap();
        let Some(count) = owners.get_mut(&provider) else {
            return fail(ctx, 6);
        };
        if !bcrypt!(
            ctx,
            "BCryptCreateHash",
            &[provider, out as u64, 0, 0, 0, 0, 0],
        ) {
            return fail(ctx, 8);
        }
        *count += 1;
        HASHES.lock().unwrap().insert(
            unsafe { out.read_unaligned() },
            Digest {
                provider,
                value: None,
            },
        );
        1
    }
}
host_fn! {
    fn CryptHashData[ctx](h: u64, buf: u64, len: u32, flags: u32) -> u32 {
        if flags != 0 || (buf == 0 && len != 0) {
            return fail(ctx, 87);
        }
        let hashes = HASHES.lock().unwrap();
        let Some(d) = hashes.get(&h) else {
            return fail(ctx, 6);
        };
        if d.value.is_some() {
            return fail(ctx, 0x8009000c);
        }
        u32::from(bcrypt!(ctx, "BCryptHashData", &[h, buf, len.into(), 0]))
    }
}
host_fn! {
    fn CryptGetHashParam[ctx](h: u64, param: u32, out: *mut u8, size: *mut u32, flags: u32) -> u32 {
        if flags != 0 || size.is_null() {
            return fail(ctx, 87);
        }
        let mut hashes = HASHES.lock().unwrap();
        let Some(d) = hashes.get_mut(&h) else {
            return fail(ctx, 6);
        };
        let n = match param {
            1 | 4 => 4,
            2 => 32,
            _ => return fail(ctx, 87),
        };
        let room = unsafe { size.read_unaligned() };
        unsafe { size.write_unaligned(n) };
        if out.is_null() {
            return 1;
        }
        if room < n {
            return fail(ctx, 234);
        }
        if param != 2 {
            unsafe {
                out.cast::<u32>()
                    .write_unaligned(if param == 1 { 0x800c } else { 32 })
            };
            return 1;
        }
        if d.value.is_none() {
            let mut buf = [0; 32];
            if !bcrypt!(
                ctx,
                "BCryptFinishHash",
                &[h, buf.as_mut_ptr() as u64, 32, 0],
            ) {
                return fail(ctx, 87);
            }
            d.value = Some(buf);
        }
        unsafe { out.copy_from_nonoverlapping(d.value.as_ref().unwrap().as_ptr(), 32) };
        1
    }
}
host_fn! {
    fn CryptDestroyHash[ctx](h: u64) -> u32 {
        let mut owners = PROVIDERS.lock().unwrap();
        let Some(d) = HASHES.lock().unwrap().remove(&h) else {
            return fail(ctx, 6);
        };
        *owners.get_mut(&d.provider).unwrap() -= 1;
        u32::from(bcrypt!(ctx, "BCryptDestroyHash", &[h]))
    }
}
host_fn! {
    fn CryptReleaseContext[ctx](h: u64, flags: u32) -> u32 {
        let mut owners = PROVIDERS.lock().unwrap();
        if flags != 0 || owners.get(&h) != Some(&0) {
            return fail(ctx, 87);
        }
        owners.remove(&h);
        u32::from(bcrypt!(ctx, "BCryptCloseAlgorithmProvider", &[h, 0]))
    }
}
pub const FUNCTIONS: &[HostFunction] = host_table! {"advapi32.dll":CryptAcquireContextW,CryptCreateHash,CryptHashData,CryptGetHashParam,CryptDestroyHash,CryptReleaseContext};
#[test]
fn release_hash() {
    crate::imports::provide();
    let mut stack = [0u64; 512];
    let mut ctx = GuestCtx::new();
    ctx.rsp = stack.as_mut_ptr().wrapping_add(stack.len()) as u64;
    let mut run = |name: &str, args: &[u64]| {
        assert_eq!(
            crate::imports::named(&raw mut ctx, "advapi32.dll", name, args),
            1
        )
    };
    let (mut p, mut h) = (0u64, 0u64);
    run(
        "CryptAcquireContextW",
        &[&raw mut p as u64, 0, 0, 24, 0xf0000040],
    );
    run("CryptCreateHash", &[p, 0x800c, 0, 0, &raw mut h as u64]);
    for s in [&b"a"[..], b"bc"] {
        run("CryptHashData", &[h, s.as_ptr() as u64, s.len() as u64, 0]);
    }
    for _ in 0..2 {
        let mut buf = [0u8; 32];
        let mut n = 32u32;
        run(
            "CryptGetHashParam",
            &[h, 2, buf.as_mut_ptr() as u64, &raw mut n as u64, 0],
        );
        assert_eq!(buf, hn_shaders::sha256::sha256(b"abc").0);
    }
    run("CryptDestroyHash", &[h]);
    run("CryptReleaseContext", &[p, 0]);
}

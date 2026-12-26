//! Absolute x64 security descriptors for the private, single-user guest.
//! Guest ACLs never change permissions on this Mac.
use super::*;
use std::ffi::CStr;
#[repr(C)]
struct Descriptor {
    revision: u8,
    pad: u8,
    control: u16,
    owner: u64,
    group: u64,
    sacl: u64,
    dacl: u64,
}
const _: () = assert!(std::mem::size_of::<Descriptor>() == 40);
fn sid_size(p: *const u8) -> Option<usize> {
    if p.is_null() {
        return None;
    }
    unsafe {
        let n = p.add(1).read() as usize;
        (p.read() == 1 && n <= 15).then_some(8 + 4 * n)
    }
}
fn valid_acl(p: *const u8) -> Option<(usize, u16)> {
    if p.is_null() {
        return None;
    }
    unsafe {
        if !matches!(p.read(), 2 | 4) {
            return None;
        }
        let len = p.add(2).cast::<u16>().read_unaligned() as usize;
        let n = p.add(4).cast::<u16>().read_unaligned();
        let mut used = 8;
        if len < used {
            return None;
        }
        for _ in 0..n {
            if used + 4 > len {
                return None;
            }
            let size = p.add(used + 2).cast::<u16>().read_unaligned() as usize;
            if size < 4 || !size.is_multiple_of(4) || used + size > len {
                return None;
            }
            used += size;
        }
        Some((used, n))
    }
}
host_fn! {fn InitializeAcl[ctx](p:*mut u8,len:u32,rev:u32)->u32{
 if p.is_null()||!(8..=65535).contains(&len)||!matches!(rev,2|4){return fail(ctx,87)}
 unsafe{p.write_bytes(0,8);p.write(rev as u8);p.add(2).cast::<u16>().write_unaligned(len as u16)};1
}}
host_fn! {fn AddAccessAllowedAce[ctx](acl:*mut u8,rev:u32,mask:u32,sid:*const u8)->u32{
 let Some(size)=sid_size(sid)else{return fail(ctx,1337)};
 let Some((used,n))=valid_acl(acl)else{return fail(ctx,1336)};
 if !matches!(rev,2|4){return fail(ctx,1306)}
 unsafe{
 let cap=acl.add(2).cast::<u16>().read_unaligned()as usize;
 if used+8+size>cap{return fail(ctx,1344)}
 let p=acl.add(used);
 std::ptr::copy(sid,p.add(8),size);
 p.cast::<u32>().write_unaligned(((8+size)as u32)<<16);
 p.add(4).cast::<u32>().write_unaligned(mask);
 acl.add(4).cast::<u16>().write_unaligned(n+1);
 acl.write(acl.read().max(rev as u8));
 }1
}}
host_fn! {fn InitializeSecurityDescriptor[ctx](d:*mut Descriptor,rev:u32)->u32{
 if d.is_null()||rev!=1{return fail(ctx,1305)}
 unsafe{d.write_bytes(0,1);(*d).revision=1}1
}}
fn absolute(p: *const Descriptor) -> bool {
    !p.is_null() && unsafe { (*p).revision == 1 && (*p).control & 0x8000 == 0 }
}
host_fn! {fn IsValidSecurityDescriptor(p:*const Descriptor)->u32{
 if !absolute(p){return 0}
 unsafe{
 let d=&*p;
 u32::from([d.owner,d.group].iter().all(|&s|s==0||sid_size(s as *const u8).is_some())&&
 [(4,d.dacl),(16,d.sacl)].iter().all(|&(bit,a)|d.control&bit==0||a==0||valid_acl(a as *const u8).is_some()))
 }
}}
host_fn! {fn SetSecurityDescriptorOwner[ctx](p:*mut Descriptor,owner:u64,defaulted:u32)->u32{
 if !absolute(p){return fail(ctx,1338)}
 if owner!=0&&sid_size(owner as *const u8).is_none(){return fail(ctx,1337)}
 unsafe{(*p).owner=owner;(*p).control=((*p).control&!1)|u16::from(defaulted!=0)}1
}}
host_fn! {fn SetSecurityDescriptorSacl[ctx](p:*mut Descriptor,present:u32,sacl:u64,defaulted:u32)->u32{
 if !absolute(p){return fail(ctx,1338)}
 if present!=0&&sacl!=0&&valid_acl(sacl as *const u8).is_none(){return fail(ctx,1336)}
 unsafe{(*p).sacl=if present!=0{sacl}else{0};
 (*p).control=((*p).control&!48)|(u16::from(present!=0)<<4)|(u16::from(defaulted!=0&&present!=0)<<5)}1
}}
host_fn! {fn LookupAccountNameA[ctx](system:*const i8,name:*const i8,sid:*mut u8,size:*mut u32,domain:*mut u8,n:*mut u32,kind:*mut u32)->u32{
 if name.is_null()||size.is_null()||n.is_null()||kind.is_null(){return fail(ctx,87)}
 if !system.is_null()&&!matches!(unsafe{CStr::from_ptr(system)}.to_bytes(),b""|b"."|b"HALO-NATIVE"){return fail(ctx,53)}
 let s=unsafe{CStr::from_ptr(name)}.to_string_lossy().to_ascii_lowercase();
 let (authority,subs,dom,ty):(u8,&[u32],&[u8],u32)=match s.as_str(){
 "everyone"=>(1,&[0],b"",5),
 "system"|"nt authority\\system"=>(5,&[18],b"NT AUTHORITY",5),
 "users"|"builtin\\users"=>(5,&[32,545],b"BUILTIN",4),
 "administrators"|"builtin\\administrators"=>(5,&[32,544],b"BUILTIN",4),
 "player"|"halo-native\\player"=>(5,&[21,1,1,1,1000],b"HALO-NATIVE",1),
 _=>return fail(ctx,1332)
 };
 let len=8+4*subs.len();
 unsafe{
 if sid.is_null()||domain.is_null()||size.read_unaligned()<len as u32||n.read_unaligned()<=dom.len()as u32{
 size.write_unaligned(len as u32);n.write_unaligned(dom.len()as u32+1);return fail(ctx,122)
 }
 sid.write_bytes(0,8);sid.write(1);sid.add(1).write(subs.len()as u8);sid.add(7).write(authority);
 sid.add(8).copy_from_nonoverlapping(subs.as_ptr().cast(),len-8);
 domain.copy_from_nonoverlapping(dom.as_ptr(),dom.len());domain.add(dom.len()).write(0);
 size.write_unaligned(len as u32);n.write_unaligned(dom.len()as u32);kind.write_unaligned(ty);
 }1
}}
host_fn! {fn SetFileSecurityA[ctx](path:u64,info:u32,_desc:u64)->u32{
 if path==0||info==0{return fail(ctx,87)}
 if kernel!(ctx,"GetFileAttributesA",&[path]) as u32==u32::MAX{return 0}
 // The virtual account has neither ownership nor security privileges.
 fail(ctx,if info&8!=0{1314}else{5})
}}
pub(super) static ADV: &[HostFunction] = host_table! {"advapi32.dll":InitializeAcl,AddAccessAllowedAce,InitializeSecurityDescriptor,IsValidSecurityDescriptor,SetSecurityDescriptorOwner,SetSecurityDescriptorSacl,LookupAccountNameA,SetFileSecurityA};

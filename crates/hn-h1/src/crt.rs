//! Windows uses 16-bit wchar_t and 32-bit long. Never pass a wide string to Darwin's wchar_t APIs.
use hn_abi::{HostFunction, host_fn, host_table};
use std::{ffi::CStr, ptr::null_mut};
unsafe extern "C" {
    #[link_name = "frexp"]
    fn mac_frexp(v: f64, e: *mut i32) -> f64;
    #[link_name = "modf"]
    fn mac_modf(v: f64, e: *mut f64) -> f64;
    #[link_name = "modff"]
    fn mac_modff(v: f32, e: *mut f32) -> f32;
}
macro_rules! unary{($($name:ident),*)=>{$(host_fn!{fn $name(x:f64)->f64{x.$name()}})*};}
unary!(acos, asin, atan, ceil, cos, exp, log10, tan);
host_fn! {fn atan2(y:f64,x:f64)->f64{y.atan2(x)}}
host_fn! {fn log2f(x:f32)->f32{x.log2()}}
host_fn! {fn _isnan(x:f64)->i32{i32::from(x.is_nan())}}
host_fn! {fn lroundf(x:f32)->i32{let y=x.round();if (-2147483648.0..2147483648.0).contains(&y){y as i32}else{i32::MIN}}}
host_fn! {fn frexp(x:f64,e:*mut i32)->f64{unsafe{mac_frexp(x,e)}}}
host_fn! {fn modf(x:f64,e:*mut f64)->f64{unsafe{mac_modf(x,e)}}}
host_fn! {fn modff(x:f32,e:*mut f32)->f32{unsafe{mac_modff(x,e)}}}
pub static MATH: &[HostFunction] = host_table! {"api-ms-win-crt-math-l1-1-0.dll":acos,asin,atan,atan2,ceil,cos,exp,log10,tan,log2f,_isnan,lroundf,frexp,modf,modff};
host_fn! {fn _difftime64(a:i64,b:i64)->f64{(i128::from(a)-i128::from(b)) as f64}}
pub static TIME: &[HostFunction] = host_table! {"api-ms-win-crt-time-l1-1-0.dll":_difftime64};
/// SAFETY: the caller supplies a readable zero-terminated UTF-16 sequence.
pub(crate) unsafe fn wide<'a>(s: *const u16) -> &'a [u16] {
    let mut n = 0;
    unsafe {
        while *s.add(n) != 0 {
            n += 1
        }
        std::slice::from_raw_parts(s, n)
    }
}
fn digits(mut n: u64, negative: bool, radix: i32) -> Option<Vec<u8>> {
    if !(2..=36).contains(&radix) {
        return None;
    }
    let mut out = Vec::new();
    loop {
        out.push(b"0123456789abcdefghijklmnopqrstuvwxyz"[(n % radix as u64) as usize]);
        n /= radix as u64;
        if n == 0 {
            break;
        }
    }
    if negative {
        out.push(b'-');
    }
    out.reverse();
    out.push(0);
    Some(out)
}
fn signed(n: i32, r: i32) -> Option<Vec<u8>> {
    if n < 0 && r == 10 {
        digits(n.unsigned_abs() as u64, true, r)
    } else {
        digits(n as u32 as u64, false, r)
    }
}
fn store<T: From<u8>>(out: *mut T, cap: usize, s: Option<Vec<u8>>) -> i32 {
    if out.is_null() || cap == 0 {
        return 22;
    }
    unsafe { out.write(T::from(0)) };
    let Some(s) = s else { return 22 };
    if s.len() > cap {
        return 34;
    }
    for (i, b) in s.into_iter().enumerate() {
        unsafe { out.add(i).write(T::from(b)) }
    }
    0
}
host_fn! {fn _itoa(n:i32,out:*mut u8,r:i32)->*mut u8{if store(out,usize::MAX,signed(n,r))==0{out}else{null_mut()}}}
host_fn! {fn _itoa_s(n:i32,out:*mut u8,cap:usize,r:i32)->i32{store(out,cap,signed(n,r))}}
host_fn! {fn _itow(n:i32,out:*mut u16,r:i32)->*mut u16{if store(out,usize::MAX,signed(n,r))==0{out}else{null_mut()}}}
host_fn! {fn _ui64tow_s(n:u64,out:*mut u16,cap:usize,r:i32)->i32{store(out,cap,digits(n,false,r))}}
host_fn! {fn _strtoi64(s:*const i8,end:*mut *mut i8,r:i32)->i64{unsafe{libc::strtoll(s,end,r)}}}
host_fn! {fn _strtoui64(s:*const i8,end:*mut *mut i8,r:i32)->u64{unsafe{libc::strtoull(s,end,r)}}}
fn numeric<T>(
    s: *const u16,
    end: *mut *const u16,
    parse: impl FnOnce(*const i8, *mut *mut i8) -> T,
) -> T {
    let mut b: Vec<_> = unsafe { wide(s) }
        .iter()
        .map(|v| if *v < 128 { *v as u8 } else { 0 })
        .collect();
    b.push(0);
    let mut tail = null_mut();
    let start = b.as_ptr().cast::<i8>();
    let n = parse(start, &mut tail);
    if !end.is_null() {
        unsafe { end.write(s.add(tail.offset_from(start) as usize)) }
    }
    n
}
host_fn! {fn _wcstoui64(s:*const u16,end:*mut *const u16,r:i32)->u64{numeric(s,end,|a,b|unsafe{libc::strtoull(a,b,r)})}}
host_fn! {fn wcstod(s:*const u16,end:*mut *const u16)->f64{numeric(s,end,|a,b|unsafe{libc::strtod(a,b)})}}
host_fn! {fn _wtoi(s:*const u16)->i32{numeric(s,null_mut(),|a,b|unsafe{libc::strtoll(a,b,10).clamp(i32::MIN as i64,i32::MAX as i64) as i32})}}
pub static CONVERT: &[HostFunction] = host_table! {"api-ms-win-crt-convert-l1-1-0.dll":wcstombs_s,_itoa,_itoa_s,_itow,_ui64tow_s,_strtoi64,_strtoui64,_wcstoui64,wcstod,_wtoi};
fn c_locale(x: u16) -> u8 {
    u8::try_from(x).unwrap_or(255)
}
host_fn! {fn isprint(x:i32)->i32{i32::from((32..127).contains(&x))}}
host_fn! {fn isxdigit(x:i32)->i32{i32::from(u8::try_from(x).is_ok_and(|c|c.is_ascii_hexdigit()))}}
macro_rules! classify{($($name:ident=>$f:ident),*)=>{$(host_fn!{fn $name(x:u16)->i32{i32::from(c_locale(x).$f())}})*};}
classify!(iswlower=>is_ascii_lowercase,iswupper=>is_ascii_uppercase,iswpunct=>is_ascii_punctuation,iswgraph=>is_ascii_graphic,iswcntrl=>is_ascii_control,iswxdigit=>is_ascii_hexdigit);
host_fn! {fn iswprint(x:u16)->i32{i32::from((32..127).contains(&x))}}
fn change(c: u16, up: bool) -> u16 {
    if c > 127 {
        c
    } else if up {
        (c as u8).to_ascii_uppercase() as u16
    } else {
        (c as u8).to_ascii_lowercase() as u16
    }
}
host_fn! {fn towupper(x:u16)->u16{change(x,true)}}
fn lower(s: *mut u16, up: bool) -> *mut u16 {
    if !s.is_null() {
        unsafe {
            let mut p = s;
            while *p != 0 {
                *p = change(*p, up);
                p = p.add(1);
            }
        }
    }
    s
}
host_fn! {fn _wcslwr(s:*mut u16)->*mut u16{lower(s,false)}}
host_fn! {fn _wcsupr(s:*mut u16)->*mut u16{lower(s,true)}}
host_fn! {fn _strlwr(s:*mut u8)->*mut u8{if !s.is_null(){unsafe{let mut p=s;while *p!=0{*p=(*p).to_ascii_lowercase();p=p.add(1);}}}s}}
host_fn! {fn wcscspn(s:*const u16,t:*const u16)->usize{unsafe{let t=wide(t);wide(s).iter().take_while(|x|!t.contains(x)).count()}}}
host_fn! {fn wcsspn(s:*const u16,t:*const u16)->usize{unsafe{let t=wide(t);wide(s).iter().take_while(|x|t.contains(x)).count()}}}
host_fn! {fn wcspbrk(s:*mut u16,t:*const u16)->*mut u16{unsafe{let t=wide(t);wide(s).iter().position(|c|t.contains(c)).map_or(null_mut(),|n|s.add(n))}}}
host_fn! {fn wcsrchr(s:*mut u16,x:u16)->*mut u16{unsafe{let b=wide(s);if x==0{s.add(b.len())}else{b.iter().rposition(|&v|v==x).map_or(null_mut(),|i|s.add(i))}}}}
host_fn! {fn wcscoll(s:*const u16,t:*const u16)->i32{unsafe{wide(s).cmp(wide(t)) as i32}}}
host_fn! {fn _wcsicoll(s:*const u16,t:*const u16)->i32{unsafe{wide(s).iter().map(|x|change(*x,false)).cmp(wide(t).iter().map(|x|change(*x,false))) as i32}}}
host_fn! {fn wcsncpy(out:*mut u16,s:*const u16,n:usize)->*mut u16{
 unsafe{let mut done=false;for i in 0..n{let c=if done{0}else{*s.add(i)};done=c==0;out.add(i).write(c)}}out
}}
host_fn! {fn wcsncat(out:*mut u16,s:*const u16,n:usize)->*mut u16{
 unsafe{let p=out.add(wide(out).len());let mut i=0;while i<n&&*s.add(i)!=0{p.add(i).write(*s.add(i));i+=1}p.add(i).write(0);}out
}}
fn append<T: Copy + Default + PartialEq>(out: *mut T, n: usize, src: &[T]) -> i32 {
    if n == 0 || out.is_null() {
        return 22;
    }
    let end = T::default();
    unsafe {
        let Some(i) = (0..n).find(|&k| out.add(k).read() == end) else {
            out.write(end);
            return 22;
        };
        if src.len() >= n - i {
            out.write(end);
            return 34;
        }
        out.add(i).copy_from_nonoverlapping(src.as_ptr(), src.len());
        out.add(i + src.len()).write(end);
    }
    0
}
host_fn! {fn strcat_s(out:*mut u8,n:usize,s:*const i8)->i32{if s.is_null(){return 22}append(out,n,unsafe{CStr::from_ptr(s)}.to_bytes())}}
host_fn! {fn wcscat_s(out:*mut u16,n:usize,s:*const u16)->i32{if s.is_null(){return 22}append(out,n,unsafe{wide(s)})}}
pub static VCRT: &[HostFunction] = host_table! {"vcruntime140.dll":wcsrchr};
pub static STR: &[HostFunction] = host_table! {"api-ms-win-crt-string-l1-1-0.dll":wcstok,wcsxfrm,isprint,isxdigit,iswlower,iswupper,iswpunct,iswgraph,iswcntrl,iswxdigit,iswprint,towupper,_wcslwr,_wcsupr,_strlwr,wcscspn,wcsspn,wcspbrk,wcscoll,_wcsicoll,wcsncpy,wcsncat,strcat_s,wcscat_s};
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn conversion() {
        assert_eq!(signed(-1, 16).unwrap(), b"ffffffff\0");
        assert_eq!(signed(i32::MIN, 10).unwrap(), b"-2147483648\0");
        assert!(signed(1, 42).is_none());
        let mut out = [7u16; 4];
        assert_eq!(store(out.as_mut_ptr(), 4, signed(1000, 10)), 34);
        assert_eq!(out, [0, 7, 7, 7]);
    }
}

// UCRT wcstok keeps its continuation on the calling thread. Windows wide
// strings are sequences of code units, including unmatched surrogates.
thread_local! {static TOKEN:std::cell::Cell<*mut u16>=const{std::cell::Cell::new(std::ptr::null_mut())};}
host_fn! {fn wcstok(s:*mut u16,delim:*const u16)->*mut u16{
 let mut p=if s.is_null(){TOKEN.get()}else{s};
 if p.is_null()||delim.is_null(){return null_mut()}
 unsafe{
 let set=wide(delim);
 while *p!=0&&set.contains(&*p){p=p.add(1)}
 if *p==0{TOKEN.set(null_mut());return null_mut()}
 let start=p;
 while *p!=0&&!set.contains(&*p){p=p.add(1)}
 if *p==0{TOKEN.set(null_mut());}else{p.write(0);TOKEN.set(p.add(1));}
 start
 }
}}
host_fn! {fn wcsxfrm(out:*mut u16,src:*const u16,cap:usize)->usize{
 // In the C locale wcscoll compares the code units directly.
 let n=unsafe{wide(src)}.len();
 if n<cap&&!out.is_null(){unsafe{out.copy_from_nonoverlapping(src,n+1)}}
 n
}}
host_fn! {fn wcstombs_s(count:*mut usize,dest:*mut u8,cap:usize,s:*const u16,max:usize)->i32{
 if !count.is_null(){unsafe{count.write_unaligned(0)}}
 if s.is_null()||dest.is_null()!=(cap==0){return 22}
 if !dest.is_null(){unsafe{dest.write(0)}}
 let units=unsafe{wide(s)};
 let truncate=max==usize::MAX;
 let n=if dest.is_null(){units.len()}else if truncate{units.len().min(cap-1)}else{units.len().min(max)};
 if !dest.is_null()&&n>=cap{return 34}
 // Initial CRT locale is C, a one-byte encoding.
 if units[..n].iter().any(|&c|c>255){return 42}
 if !dest.is_null(){unsafe{for (i,&c) in units[..n].iter().enumerate(){dest.add(i).write(c as u8)}dest.add(n).write(0);}}
 if !count.is_null(){unsafe{count.write_unaligned(n+1)}}
 if truncate&&n<units.len(){80}else{0}
}}

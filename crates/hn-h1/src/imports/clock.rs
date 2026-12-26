//! SYSTEMTIME is eight WORDs. A Windows tm ends after nine ints, before
//! Darwin's timezone fields. Never let libc read past the guest structure.
use super::*;
use std::ffi::CStr;
type SystemTime = [u16; 8];
fn calendar(seconds: i64, local: bool) -> Option<libc::tm> {
    let mut t = std::mem::MaybeUninit::uninit();
    unsafe {
        let p = if local {
            libc::localtime_r(&seconds, t.as_mut_ptr())
        } else {
            libc::gmtime_r(&seconds, t.as_mut_ptr())
        };
        if p.is_null() {
            None
        } else {
            Some(t.assume_init())
        }
    }
}
fn system(t: &libc::tm, ms: u16) -> SystemTime {
    [
        (t.tm_year + 1900) as u16,
        (t.tm_mon + 1) as u16,
        t.tm_wday as u16,
        t.tm_mday as u16,
        t.tm_hour as u16,
        t.tm_min as u16,
        t.tm_sec as u16,
        ms,
    ]
}
fn seconds(ft: u64) -> i64 {
    (ft / 10_000_000) as i64 - 11_644_473_600
}
host_fn! {fn FileTimeToSystemTime[ctx](p:*const u64,out:*mut SystemTime)->u32{
 if p.is_null()||out.is_null(){return fail(ctx,87)}
 let ft=unsafe{p.read_unaligned()};
 if ft>>63!=0{return fail(ctx,87)}
 let Some(tm)=calendar(seconds(ft),false)else{return fail(ctx,87)};
 unsafe{out.write_unaligned(system(&tm,((ft/10000)%1000)as u16))};1
}}
host_fn! {fn SystemTimeToTzSpecificLocalTime[ctx](zone:u64,input:*const SystemTime,out:*mut SystemTime)->u32{
 if input.is_null()||out.is_null(){return fail(ctx,87)}
 if zone!=0{loud_stop("SystemTimeToTzSpecificLocalTime: custom zone")}
 let mut ft=0u64;
 if kernel!(ctx,"SystemTimeToFileTime",&[input as u64,&raw mut ft as u64])==0{return 0}
 let Some(tm)=calendar(seconds(ft),true)else{return fail(ctx,87)};
 unsafe{out.write_unaligned(system(&tm,((ft/10000)%1000)as u16))};1
}}
unsafe extern "C" {
    fn tzset();
}
host_fn! {fn _tzset(){unsafe{tzset()}}}
host_fn! {fn strftime(out:*mut i8,n:usize,fmt:*const i8,t:*const [i32;9])->usize{
 if out.is_null()||n==0||fmt.is_null()||t.is_null(){return 0}
 let [sec,min,hour,day,mon,year,wd,yd,dst]=unsafe{t.read_unaligned()};
 let mut tm=libc::tm{tm_sec:sec,tm_min:min,tm_hour:hour,tm_mday:day,tm_mon:mon,tm_year:year,tm_wday:wd,tm_yday:yd,tm_isdst:dst,tm_gmtoff:0,tm_zone:std::ptr::null_mut()};
 unsafe{let mut normalized=tm;libc::mktime(&mut normalized);tm.tm_gmtoff=normalized.tm_gmtoff;tm.tm_zone=normalized.tm_zone;
 libc::strftime(out,n,fmt,&tm)}
}}
// Determine this year's recurring standard and daylight changes from the
// system zone. Windows expresses each change in the clock before it jumps.
fn zone(now: i64) -> Option<([u32; 43], u32)> {
    let local = calendar(now, true)?;
    let mut jan = local;
    jan.tm_mon = 0;
    jan.tm_mday = 1;
    jan.tm_hour = 0;
    jan.tm_min = 0;
    jan.tm_sec = 0;
    jan.tm_isdst = -1;
    let start = unsafe { libc::mktime(&mut jan) };
    let mut result = [0u32; 43];
    let mut offsets = [None; 2];
    let mut prev = calendar(start, true)?;
    for day in 0..=367 {
        let at = start + day * 86400;
        let t = calendar(at, true)?;
        if t.tm_year != local.tm_year {
            break;
        }
        let dst = usize::from(t.tm_isdst > 0);
        let base = if dst == 0 { 1 } else { 22 };
        if offsets[dst].is_none() {
            offsets[dst] = Some(t.tm_gmtoff);
            if !t.tm_zone.is_null() {
                let name = unsafe { CStr::from_ptr(t.tm_zone) }.to_string_lossy();
                for (i, u) in name.encode_utf16().take(31).enumerate() {
                    result[base + i / 2] |= u32::from(u) << (16 * (i % 2));
                }
            }
        }
        if prev.tm_isdst != t.tm_isdst {
            let (mut a, mut b) = (at - 86400, at);
            while b - a > 1 {
                let m = (a + b) / 2;
                if calendar(m, true)?.tm_isdst == t.tm_isdst {
                    b = m
                } else {
                    a = m
                }
            }
            let wall = calendar(b + prev.tm_gmtoff, false)?;
            let mut date = system(&wall, 0);
            date[0] = 0;
            date[3] = if calendar(b + prev.tm_gmtoff + 604800, false)?.tm_mon != wall.tm_mon {
                5
            } else {
                (date[3] - 1) / 7 + 1
            };
            for (i, pair) in date.as_chunks::<2>().0.iter().enumerate() {
                result[base + 16 + i] = u32::from(pair[0]) | (u32::from(pair[1]) << 16);
            }
        }
        prev = t;
    }
    let standard = offsets[0].unwrap_or(local.tm_gmtoff);
    result[0] = (-standard / 60) as u32;
    result[42] = ((standard - offsets[1].unwrap_or(standard)) / 60) as u32;
    Some((
        result,
        if offsets.contains(&None) {
            0
        } else {
            1 + u32::from(local.tm_isdst > 0)
        },
    ))
}
host_fn! {fn GetTimeZoneInformation[ctx](out:*mut [u32;43])->u32{
 if out.is_null(){fail(ctx,87);return u32::MAX}
 let Some((z,id))=zone(unsafe{libc::time(std::ptr::null_mut())})else{fail(ctx,87);return u32::MAX};
 unsafe{out.write_unaligned(z)};id
}}
fn format(t: SystemTime, fmt: &str) -> Option<String> {
    let [year, month, weekday, day, hour, min, sec, _] = t;
    if !(1..=12).contains(&month) || !(1..=31).contains(&day) || hour > 23 || min > 59 || sec > 59 {
        return None;
    }
    let mut chars = fmt.chars().peekable();
    let mut output = String::new();
    let mut quote = false;
    while let Some(c) = chars.next() {
        if c == '\'' {
            if chars.next_if_eq(&c).is_some() {
                output.push(c)
            } else {
                quote = !quote
            }
            continue;
        }
        if quote || !c.is_ascii_alphabetic() {
            output.push(c);
            continue;
        }
        let mut n = 1;
        while chars.next_if_eq(&c).is_some() {
            n += 1
        }
        let v = match c {
            'y' => {
                if n <= 2 {
                    year % 100
                } else {
                    year
                }
            }
            'M' | 'd' if n >= 3 => {
                let name = if c == 'M' {
                    [
                        "January",
                        "February",
                        "March",
                        "April",
                        "May",
                        "June",
                        "July",
                        "August",
                        "September",
                        "October",
                        "November",
                        "December",
                    ][month as usize - 1]
                } else {
                    *[
                        "Sunday",
                        "Monday",
                        "Tuesday",
                        "Wednesday",
                        "Thursday",
                        "Friday",
                        "Saturday",
                    ]
                    .get(weekday as usize)?
                };
                output.push_str(if n == 3 { &name[..3] } else { name });
                continue;
            }
            'M' => month,
            'd' => day,
            'H' => hour,
            'h' => (hour + 11) % 12 + 1,
            'm' => min,
            's' => sec,
            't' => {
                output.push(if hour >= 12 { 'P' } else { 'A' });
                if n > 1 {
                    output.push('M')
                }
                continue;
            }
            _ => return None,
        };
        output.push_str(&format!("{v:0width$}", width = n.min(4)));
    }
    Some(output)
}
fn render(ctx: *mut GuestCtx, wide: bool, date: bool, args: [u64; 6]) -> u32 {
    let [lcid, flags, input, fmt, out, cap] = args;
    let mut t = [0u16; 8];
    if input == 0 {
        kernel!(ctx, "GetLocalTime", &[t.as_mut_ptr() as u64]);
    } else {
        t = unsafe { (input as *const SystemTime).read_unaligned() };
    }
    if !date {
        t[..4].copy_from_slice(&[2000, 1, 6, 1])
    } else {
        t[4..].fill(0)
    }
    let pattern = if fmt != 0 {
        if wide {
            String::from_utf16_lossy(unsafe { crate::crt::wide(fmt as *const u16) })
        } else {
            unsafe { CStr::from_ptr(fmt as *const i8) }
                .to_string_lossy()
                .into_owned()
        }
    } else {
        let mut buf = [0i8; 128];
        let kind = if !date {
            0x1003
        } else if flags & 2 != 0 {
            0x20
        } else {
            0x1f
        };
        if kernel!(
            ctx,
            "GetLocaleInfoA",
            &[lcid, kind, buf.as_mut_ptr() as u64, 128],
        ) == 0
        {
            return 0;
        }
        let mut s = unsafe { CStr::from_ptr(buf.as_ptr()) }
            .to_string_lossy()
            .into_owned();
        if !date {
            if flags & 3 != 0 {
                s = s.replace(":ss", "")
            }
            if flags & 1 != 0 {
                s = s.replace(":mm", "")
            }
            if flags & 4 != 0 {
                s = s.replace("tt", "").trim().to_owned()
            }
            if flags & 8 != 0 {
                s = s.replace('h', "H")
            }
        }
        s
    };
    let Some(s) = format(t, &pattern) else {
        return fail(ctx, 87);
    };
    let n = s.len() + 1;
    if cap == 0 {
        return n as u32;
    }
    if out == 0 || cap < n as u64 {
        return fail(ctx, 122);
    }
    for (i, b) in s.bytes().chain([0]).enumerate() {
        unsafe {
            if wide {
                (out as *mut u16).add(i).write_unaligned(b as u16)
            } else {
                (out as *mut u8).add(i).write(b)
            }
        }
    }
    n as u32
}
macro_rules! formatter{($name:ident,$wide:expr,$date:expr)=>{host_fn!{fn $name[ctx](id:u32,f:u32,t:u64,fmt:u64,p:u64,n:u32)->u32{render(ctx,$wide,$date,[id.into(),f.into(),t,fmt,p,n.into()])}}};}
formatter!(GetDateFormatA, false, true);
formatter!(GetDateFormatW, true, true);
formatter!(GetTimeFormatA, false, false);
formatter!(GetTimeFormatW, true, false);
pub(super) static KERNEL: &[HostFunction] = host_table! {"kernel32.dll":GetTimeZoneInformation,FileTimeToSystemTime,SystemTimeToTzSpecificLocalTime,GetDateFormatA,GetTimeFormatA,GetDateFormatW,GetTimeFormatW};
pub(super) static TIME: &[HostFunction] =
    host_table! {"api-ms-win-crt-time-l1-1-0.dll":_tzset,strftime};
#[test]
fn calendar_shapes() {
    let t = system(&calendar(seconds(116444736000000000), false).unwrap(), 0);
    assert_eq!(
        format(t, "ddd, MMM d yyyy h:mm:ss tt").unwrap(),
        "Thu, Jan 1 1970 12:00:00 AM"
    );
    assert!(zone(1704067200).is_some());
}

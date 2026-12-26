//! Synchronous D3DX path at 9585b4 and 958627. The offsets at b5df98
//! leave a 128-byte header on each slice. Accept only validated 2D DDS
//! data, in its original format, with the mip levels already supplied.
use hn_abi::{HostFunction, host_fn, host_table, loud_stop};
const INVALID: u32 = 0x80070057;
#[repr(C)]
#[derive(Clone, Copy)]
struct Level {
    data: u64,
    row: u32,
    slice: u32,
}
struct Image {
    info: [u32; 9],
    levels: Vec<Level>,
}
fn parse(bytes: &[u8]) -> Option<Image> {
    if bytes.len() < 128 || bytes.get(..4)? != b"DDS " {
        return None;
    }
    let word = |n: usize| u32::from_le_bytes(bytes[n..n + 4].try_into().unwrap());
    let (w, h, mips) = (word(16), word(12), word(28).max(1));
    if word(4) != 124
        || word(76) != 32
        || word(112) != 0
        || word(24) > 1
        || !(1..=16384).contains(&w)
        || !(1..=16384).contains(&h)
        || mips > w.max(h).ilog2() + 1
    {
        return None;
    }
    let (format, side, size) = if word(80) & 4 != 0 {
        match &bytes[84..88] {
            b"DXT1" => (71, 4, 8),
            b"DXT3" => (74, 4, 16),
            b"DXT5" => (77, 4, 16),
            _ => return None,
        }
    } else if word(80) & 64 != 0 && word(88) == 32 && word(96) == 0xff00 {
        match (word(92), word(100), word(104)) {
            (0xff0000, 0xff, 0xff000000) => (87, 1, 4),
            (0xff0000, 0xff, 0) => (88, 1, 4),
            (0xff, 0xff0000, 0xff000000) => (28, 1, 4),
            _ => return None,
        }
    } else {
        return None;
    };
    let mut levels = Vec::new();
    let mut payload = &bytes[128..];
    for i in 0..mips {
        let row = (w >> i).max(1).div_ceil(side) * size;
        if i == 0 && side == 1 && word(8) & 8 != 0 && word(20) != row {
            return None;
        }
        let slice = row * (h >> i).max(1).div_ceil(side);
        let (mip, rest) = payload.split_at_checked(slice as usize)?;
        levels.push(Level {
            data: mip.as_ptr() as u64,
            row,
            slice,
        });
        payload = rest;
    }
    Some(Image {
        info: [w, h, 1, 1, mips, 0, format, 3, 4],
        levels,
    })
}
fn image(p: *const u8, n: usize) -> Option<Image> {
    if p.is_null() || n > 512 << 20 {
        return None;
    }
    // SAFETY: the synchronous caller retains its n-byte file slice until return.
    parse(unsafe { std::slice::from_raw_parts(p, n) })
}
fn result(out: *mut u32, status: u32) -> u32 {
    if !out.is_null() {
        unsafe { out.write_unaligned(status) }
    }
    status
}
host_fn! {
    fn D3DX11GetImageInfoFromMemory(p:*const u8,n:usize,pump:u64,out:*mut [u32;9],hr:*mut u32)->u32 {
        if pump!=0 {loud_stop("D3DX11GetImageInfoFromMemory: asynchronous request")}
        if out.is_null(){return result(hr,INVALID)}
        let Some(img)=image(p,n) else {
            // The game reads MipLevels even on failure.
            unsafe{out.write_unaligned([0;9])};
            loud_stop("D3DX11GetImageInfoFromMemory: unsupported loading image")
        };
        unsafe{out.write_unaligned(img.info)};
        result(hr,0)
    }
}
host_fn! {
    fn D3DX11CreateTextureFromMemory[ctx](device:u64,p:*const u8,n:usize,load:*const [u32;12],pump:u64,out:*mut u64,hr:*mut u32)->u32{
        if out.is_null() || device==0{return result(hr,INVALID)}
        unsafe{out.write_unaligned(0)};
        let img=image(p,n).unwrap_or_else(||loud_stop("D3DX11CreateTextureFromMemory: unsupported loading image"));
        let [w,h,_,_,mips,_,format,_,_]=img.info;
        // 9585b9 copies MipLevels, sets Format to FROM_FILE, and
        // leaves all other options at D3DX11_DEFAULT.
        let mut options=[u32::MAX;12];
        options[4]=mips;
        options[9]=u32::MAX-2;
        if pump!=0 || load.is_null() || unsafe{load.read_unaligned()}!=options {
            loud_stop("D3DX11CreateTextureFromMemory: unexpected loading options")
        }
        let desc=[w,h,mips,1,format,1,0,0,8,0,0];
        let status=crate::graphics::method(ctx,device,5,&[desc.as_ptr() as u64,img.levels.as_ptr() as u64,out as u64]);
        result(hr,status)
    }
}
pub const SCOPED: &[HostFunction] =
    host_table! {"d3dx11_43.dll":D3DX11GetImageInfoFromMemory,D3DX11CreateTextureFromMemory};

#[test]
fn loading_mips() {
    let mut data = [0u8; 128 + 64 + 16 + 16];
    data[..4].copy_from_slice(b"DDS ");
    for (i, v) in [(4, 124u32), (12, 8), (16, 8), (28, 3), (76, 32), (80, 4)] {
        data[i..i + 4].copy_from_slice(&v.to_le_bytes());
    }
    data[84..88].copy_from_slice(b"DXT5");
    let img = parse(&data).unwrap();
    assert_eq!(img.info, [8, 8, 1, 1, 3, 0, 77, 3, 4]);
    let offsets: Vec<_> = img
        .levels
        .iter()
        .map(|l| (l.data - data.as_ptr() as u64, l.row, l.slice))
        .collect();
    assert_eq!(offsets, [(128, 32, 64), (192, 16, 16), (208, 16, 16)]);
    assert!(parse(&data[..223]).is_none());
    data[112] = 1;
    assert!(parse(&data).is_none());
}

#[test]
fn synchronous_device_call() {
    use hn_abi::{ImageLoader, Win32Host, call_guest};
    // The test device rejects the upload with a distinctive HRESULT.
    // Check the exact D3D11 ABI and propagation of the failure.
    host_fn! {
        fn inspect(_device:u64,desc:*const [u32;11],level:*const Level,_out:u64)->u32{
            assert_eq!(unsafe{desc.read_unaligned()},[4,4,1,1,71,1,0,0,8,0,0]);
            let mip=unsafe{level.read_unaligned()};
            assert_eq!((mip.row,mip.slice),(8,8));
            assert_eq!(unsafe{(mip.data as *const [u8;8]).read()},[42;8]);
            0x80004005
        }
    }
    let mut table = [0u64; 6];
    table[5] = hn_image::Loader.address_of(&HostFunction {
        dll: "test",
        name: "inspect",
        call: inspect,
        finished: true,
    });
    let device = table.as_ptr();
    let mut data = [0u8; 136];
    data[..4].copy_from_slice(b"DDS ");
    for (i, v) in [(4, 124u32), (12, 4), (16, 4), (28, 1), (76, 32), (80, 4)] {
        data[i..i + 4].copy_from_slice(&v.to_le_bytes());
    }
    data[84..88].copy_from_slice(b"DXT1");
    data[128..].fill(42);
    let mut ctx = hn_abi::GuestCtx::new();
    let mut stack = [0u64; 256];
    ctx.rsp = stack.as_mut_ptr().wrapping_add(stack.len()) as u64;
    let mut invoke = |name, args: &[u64]| {
        let f = crate::host::Host(&hn_win32::Windows)
            .function("d3dx11_43.dll", name)
            .unwrap();
        unsafe { call_guest(&raw mut ctx, f.call, args) as u32 }
    };
    let p = data.as_ptr() as u64;
    let mut info = [0u32; 9];
    let mut hr = 9u32;
    let status = &raw mut hr as u64;
    assert_eq!(
        invoke(
            "D3DX11GetImageInfoFromMemory",
            &[p, 136, 0, info.as_mut_ptr() as u64, status]
        ),
        0
    );
    assert_eq!(info, [4, 4, 1, 1, 1, 0, 71, 3, 4]);
    assert_eq!(hr, 0);
    let mut options = [u32::MAX; 12];
    options[4] = 1;
    options[9] = u32::MAX - 2;
    let mut out = 1u64;
    assert_eq!(
        invoke(
            "D3DX11CreateTextureFromMemory",
            &[
                &raw const device as u64,
                p,
                136,
                options.as_ptr() as u64,
                0,
                &raw mut out as u64,
                status
            ]
        ),
        0x80004005
    );
    assert_eq!(out, 0);
    assert_eq!(hr, 0x80004005);
}

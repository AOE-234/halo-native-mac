//! Route the old DXGI entry points through hn-d3d11's registered guest
//! functions. Never synthesize a device, factory or COM address.
use super::*;
const INVALID: u32 = 0x80070057;
const FACTORY: [u32; 4] = [0x7b7166ec, 0x44ae21c7, 0xaec91ab2, 0x69e31a32];

fn method(c: *mut GuestCtx, object: u64, index: usize, args: &[u64]) -> u64 {
    // SAFETY: Only reached with a live object returned from hn-d3d11.
    unsafe {
        let table = (object as *const *const u64).read_unaligned();
        let target = table.add(index).read_unaligned();
        let args = [&[object], args].concat();
        y0_guest_call(c, target, args.len() as i32, args.as_ptr())
    }
}
host_fn! {fn CreateDXGIFactory[ctx](id:u64,out:u64)->u32{
 if out==0||id==0{return INVALID}
 shared!(ctx,"dxgi.dll","CreateDXGIFactory1",&[id,out])as u32
}}
host_fn! {fn D3D11CreateDeviceAndSwapChain[ctx](adapter:u64,kind:u32,software:u64,flags:u32,levels:*const u32,n:u32,sdk:u32,desc:u64,chain:*mut u64,device:*mut u64,level:*mut u32,context:*mut u64)->u32{
 if !device.is_null(){unsafe{device.write_unaligned(0)}}
 if !context.is_null(){unsafe{context.write_unaligned(0)}}
 if !chain.is_null(){unsafe{chain.write_unaligned(0)}}
 if sdk!=7||(!chain.is_null()&&desc==0)||(n!=0&&levels.is_null())||n>32{return INVALID}
 if n>0&&!unsafe{std::slice::from_raw_parts(levels,n as usize)}.contains(&0xb000){return 0x887a0004}
 let mut d=0u64;
 let mut c=0u64;
 let mut feature=0u32;
 let result=shared!(ctx,"d3d11.dll","D3D11CreateDevice",&[adapter,kind.into(),software,flags.into(),levels as u64,n.into(),sdk.into(),&raw mut d as u64,&raw mut feature as u64,&raw mut c as u64])as u32;
 if result>>31!=0{return result}
 if d==0||c==0{loud_stop("D3D11CreateDeviceAndSwapChain: missing device or context")}
 let mut hr=0;
 if !chain.is_null(){
 let mut factory=0u64;
 hr=shared!(ctx,"dxgi.dll","CreateDXGIFactory1",&[FACTORY.as_ptr()as u64,&raw mut factory as u64])as u32;
 if hr>>31==0{
 if factory==0{loud_stop("D3D11CreateDeviceAndSwapChain: missing DXGI factory")}
 hr=method(ctx,factory,10,&[d,desc,chain as u64])as u32;
 method(ctx,factory,2,&[]);
 }
 }
 for (out,value) in [(device,d),(context,c)]{
 if out.is_null()||hr>>31!=0{method(ctx,value,2,&[]);}else{unsafe{out.write_unaligned(value)}}
 }
 if hr>>31==0&&!level.is_null(){unsafe{level.write_unaligned(feature)}}
 hr
}}
pub(super) static DXGI: &[HostFunction] = host_table! {"dxgi.dll":CreateDXGIFactory};
pub(super) static D3D: &[HostFunction] = host_table! {"d3d11.dll":D3D11CreateDeviceAndSwapChain};

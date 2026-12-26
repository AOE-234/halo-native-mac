// Default module for a classic title. Only intercept imports of its own images.
fn module(h: u64) -> u64 {
    if h == 0 { ENGINE_BASE } else { h }
}
macro_rules! handle {
    ($name:ident, $text:literal) => {
        host_fn! {fn $name[ctx](name:u64)->u64{
           if name==0{module(0)}else{k!(ctx,$text,&[name])}
        }}
    };
}
handle!(GetModuleHandleA, "GetModuleHandleA");
handle!(GetModuleHandleW, "GetModuleHandleW");
host_fn! {
    fn GetModuleHandleExW[ctx](flags: u32, name: u64, out: *mut u64) -> u32 {
        if name == 0 && flags & !3 == 0 && !out.is_null() {
            unsafe { out.write_unaligned(module(0)) };
            return 1;
        }
        k!(ctx, "GetModuleHandleExW", &[flags.into(), name, out as u64]) as u32
    }
}
macro_rules! filename {
    ($name:ident, $text:literal) => {
        host_fn! {fn $name[ctx](handle:u64,buf:u64,n:u32)->u32{
           k!(ctx,$text,&[module(handle),buf,n.into()]) as u32
        }}
    };
}
filename!(GetModuleFileNameA, "GetModuleFileNameA");
filename!(GetModuleFileNameW, "GetModuleFileNameW");
host_fn! {
    fn GetProcAddress[ctx](handle: u64, name: u64) -> u64 {
        k!(ctx, "GetProcAddress", &[module(handle), name])
    }
}
const MODULE: &[HostFunction] = host_table! {"kernel32.dll":GetModuleHandleA,GetModuleHandleW,GetModuleHandleExW,GetModuleFileNameA,GetModuleFileNameW,GetProcAddress};

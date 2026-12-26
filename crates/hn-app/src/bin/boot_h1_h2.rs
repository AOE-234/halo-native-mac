//! Separate, offline CE / Halo 2 runner. checks/BOOT-H1-H2.zsh supplies the
//! two engine crates and converted images for this binary alone.

include!("../../../hn-h1/boot/runtime.rs");

fn main() {
    hn_eh::install_net();
    hn_abi::install_fault_net();
    match objc2::rc::autoreleasepool(|_| run()) {
        Ok(()) => hn_abi::stop(0, "completed"),
        Err(e) => hn_abi::stop(1, &e.0),
    }
}

//! Alone in its own program, because the net replaces the test runner's panic message. Nothing is raised here.
#[test]
fn the_net_is_in_place_for_all_five_signals() {
    assert!(!hn_abi::net_is_installed());
    hn_abi::install_fault_net();
    assert!(hn_abi::net_is_installed());
}

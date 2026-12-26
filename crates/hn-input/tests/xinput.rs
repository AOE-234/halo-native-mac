//! The XInput functions called the way converted game code calls them: arguments in registers, results in memory.
//! One test, because the installed input belongs to the whole process.
use hn_abi::{GuestCtx, GuestFn, HostFunction, InputHost, call_guest, services::PadState};
use hn_input::{
    Input, Motors,
    xinput::{self, XINPUT1_4, XINPUT9_1_0},
};
use std::sync::Arc;

fn find(table: &[HostFunction], name: &str) -> GuestFn {
    table
        .iter()
        .find(|f| f.name == name && f.finished)
        .unwrap_or_else(|| panic!("{name}"))
        .call
}

struct Game {
    ctx: Box<GuestCtx>,
    _stack: Vec<u64>,
}
impl Game {
    fn new() -> Self {
        let mut stack = vec![0u64; 512];
        let mut ctx = Box::new(GuestCtx::default());
        ctx.rsp = (&raw mut stack[400] as u64) & !15;
        Self { ctx, _stack: stack }
    }
    fn call(&mut self, function: GuestFn, args: &[u64]) -> u32 {
        // SAFETY: a register block and stack of this thread's own, and arguments that fit the function.
        unsafe { call_guest(&mut *self.ctx, function, args) as u32 }
    }
}

#[test]
fn game_code_gets_its_controllers() {
    let input = Arc::new(Input::new());
    xinput::install(input.clone());
    let mut game = Game::new();
    // Upper halves of 32-bit arguments may hold anything.
    let junk = 0xdead_beef_0000_0000u64;
    for table in [XINPUT1_4, XINPUT9_1_0] {
        let [get, set, caps] = ["XInputGetState", "XInputSetState", "XInputGetCapabilities"]
            .map(|name| find(table, name));
        // An odd address: game structures need not line up.
        let mut memory = [0xaau8; 40];
        let at = memory[1..].as_mut_ptr() as u64;

        for user in 0..4u64 {
            assert_eq!(game.call(get, &[junk | user, at]), 1167);
            assert_eq!(game.call(set, &[user, at]), 1167);
            assert_eq!(game.call(caps, &[user, 0, at]), 1167);
        }
        assert_eq!(memory, [0xaa; 40]);

        for user in 0..4usize {
            input.publish(
                user,
                Some(PadState {
                    buttons: 0x1000 << user,
                    left_trigger: 1,
                    right_trigger: 2,
                    left_x: -2,
                    left_y: 3,
                    right_x: -32768,
                    right_y: 32767,
                }),
            );
            input.set_can_rumble(user, user != 3);
        }
        for user in 0..4usize {
            assert_eq!(game.call(get, &[junk | user as u64, at]), 0);
            let packet = u32::from_le_bytes(memory[1..5].try_into().unwrap());
            assert_ne!(packet, 0);
            let [low, high] = (0x1000u16 << user).to_le_bytes();
            assert_eq!(
                memory[5..17],
                [low, high, 1, 2, 0xfe, 0xff, 3, 0, 0, 0x80, 0xff, 0x7f]
            );
            assert_eq!(memory[17..], [0xaa; 23]);
            // Nothing changed, so the packet number stays.
            game.call(get, &[user as u64, at]);
            assert_eq!(packet, u32::from_le_bytes(memory[1..5].try_into().unwrap()));
            memory.fill(0xaa);
        }

        for (user, motor) in [(0, 0xffff), (3, 0)] {
            assert_eq!(game.call(caps, &[user, 1, at]), 0);
            let [a, b] = u16::to_le_bytes(motor);
            assert_eq!(memory[1..5], [1, 1, 0, 0]);
            assert_eq!(
                memory[5..17],
                [
                    0xff, 0xf3, 0xff, 0xff, 255, 255, 255, 255, 255, 255, 255, 255
                ]
            );
            assert_eq!(memory[17..22], [a, b, a, b, 0xaa]);
            memory.fill(0xaa);
        }

        // Left, the first number, is the heavy motor.
        memory[1..5].copy_from_slice(&[0x34, 0x12, 0x78, 0x56]);
        assert_eq!(game.call(set, &[1, at]), 0);
        assert_eq!(game.call(set, &[3, at]), 0);
        let running = [0, 1, 2, 3].map(|user| input.running_motors(user));
        let asked = Motors {
            low: 0x1234,
            high: 0x5678,
        };
        assert_eq!(
            running,
            [
                Motors::default(),
                asked,
                Motors::default(),
                Motors::default()
            ]
        );

        for (function, args) in [
            (get, vec![4, at]),
            (get, vec![0, 0]),
            (set, vec![u64::from(u32::MAX), at]),
            (set, vec![0, 0]),
            (caps, vec![4, 0, at]),
            (caps, vec![0, 2, at]),
            (caps, vec![0, 0, 0]),
        ] {
            assert_eq!(game.call(function, &args), 160, "{args:x?}");
        }
        (0..4).for_each(|user| input.publish(user, None));
    }

    // Only the newer file has XInputEnable.
    input.publish(
        0,
        Some(PadState {
            buttons: 1,
            ..PadState::default()
        }),
    );
    let (get, enable) = (
        find(XINPUT1_4, "XInputGetState"),
        find(XINPUT1_4, "XInputEnable"),
    );
    assert!(XINPUT9_1_0.iter().all(|f| f.name != "XInputEnable"));
    let mut state = xinput::State::default();
    for (on, buttons) in [(0, 0), (1, 1)] {
        game.call(enable, &[on]);
        let at = &raw mut state as u64;
        assert_eq!(game.call(get, &[0, at]), 0);
        assert_eq!(state.gamepad.buttons, buttons);
        assert_eq!(input.pad(0).unwrap().buttons, 1);
    }
}

//! Single-player controller snapshots from Windows.Gaming.Input.
use super::{Button, Connection, Device, GlyphStyle, PadState, Pads};
use windows::Gaming::Input::{Gamepad, GamepadButtons};

pub(super) fn read(pads: &mut Pads) -> PadState {
    let reading = Gamepad::Gamepads()
        .and_then(|gamepads| gamepads.GetAt(0))
        .and_then(|gamepad| gamepad.GetCurrentReading());
    let Ok(reading) = reading else {
        if pads.device.take().is_some() {
            pads.connections
                .push(Connection::Disconnected { active: true });
        }
        pads.style = GlyphStyle::Auto;
        pads.peaks = [[0.0; 2]; 2];
        return PadState::default();
    };

    if pads.device.is_none() {
        pads.device = Some(Device {
            name: "Xbox Wireless Controller".into(),
            vendor: None,
            product: None,
        });
        pads.connections
            .push(Connection::Connected(GlyphStyle::Xbox));
    }
    pads.style = GlyphStyle::Xbox;

    let mut state = PadState {
        left: [
            reading.LeftThumbstickX as f32,
            reading.LeftThumbstickY as f32,
        ],
        right: [
            reading.RightThumbstickX as f32,
            reading.RightThumbstickY as f32,
        ],
        triggers: [reading.LeftTrigger as f32, reading.RightTrigger as f32],
        ..PadState::default()
    };
    for (button, flag) in [
        (Button::South, GamepadButtons::A),
        (Button::East, GamepadButtons::B),
        (Button::West, GamepadButtons::X),
        (Button::North, GamepadButtons::Y),
        (Button::LeftBumper, GamepadButtons::LeftShoulder),
        (Button::RightBumper, GamepadButtons::RightShoulder),
        (Button::Select, GamepadButtons::View),
        (Button::Start, GamepadButtons::Menu),
        (Button::LeftStick, GamepadButtons::LeftThumbstick),
        (Button::RightStick, GamepadButtons::RightThumbstick),
        (Button::DPadUp, GamepadButtons::DPadUp),
        (Button::DPadDown, GamepadButtons::DPadDown),
        (Button::DPadLeft, GamepadButtons::DPadLeft),
        (Button::DPadRight, GamepadButtons::DPadRight),
    ] {
        state.set(button, reading.Buttons.0 & flag.0 != 0);
    }
    pads.peaks = [state.left, state.right];
    state
}

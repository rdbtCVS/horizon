//! Translate WinRT callbacks on the view into ordered input consumed between frames.
use std::sync::mpsc::{self, Receiver};
use windows::{
    Devices::Input::{MouseDevice, MouseEventArgs},
    Foundation::TypedEventHandler,
    UI::{
        Core::{CharacterReceivedEventArgs, CoreWindow, KeyEventArgs, PointerEventArgs},
        Input::PointerUpdateKind as Update,
    },
    core::Result,
};
use winit::{
    event::{DeviceId, ElementState, MouseButton, MouseScrollDelta, TouchPhase, WindowEvent},
    keyboard::{KeyCode, PhysicalKey},
    platform::scancode::PhysicalKeyExtScancode,
};

pub(crate) enum Input {
    Window(WindowEvent),
    Position(f64, f64),
    Motion(f64, f64),
    Key(KeyCode, bool, bool),
}

pub(crate) struct Reader {
    pub events: Receiver<Input>,
    remove: Vec<Box<dyn FnOnce()>>,
}

impl Reader {
    pub fn new(window: &CoreWindow) -> Result<Self> {
        let (sender, events) = mpsc::channel();
        let mut reader = Self {
            events,
            remove: Vec::new(),
        };
        macro_rules! bind {
            ($source:expr, $add:ident, $remove:ident, $handler:expr) => {{
                let token = $source.$add(&$handler)?;
                let source = $source.clone();
                reader.remove.push(Box::new(move || {
                    let _ = source.$remove(token);
                }));
            }};
        }
        let key = |pressed| {
            let sender = sender.clone();
            TypedEventHandler::<CoreWindow, KeyEventArgs>::new(move |_, args| {
                let status = args.ok()?.KeyStatus()?;
                let scan = status.ScanCode | if status.IsExtendedKey { 0xe000 } else { 0 };
                if let PhysicalKey::Code(code) = PhysicalKey::from_scancode(scan) {
                    let _ = sender.send(Input::Key(code, pressed, pressed && status.WasKeyDown));
                }
                Ok(())
            })
        };
        bind!(window, KeyDown, RemoveKeyDown, key(true));
        bind!(window, KeyUp, RemoveKeyUp, key(false));

        let text = sender.clone();
        bind!(
            window,
            CharacterReceived,
            RemoveCharacterReceived,
            TypedEventHandler::<CoreWindow, CharacterReceivedEventArgs>::new(move |_, args| {
                if let Some(c) = char::from_u32(args.ok()?.KeyCode()?).filter(|c| !c.is_control()) {
                    let _ = text.send(Input::Window(WindowEvent::Ime(winit::event::Ime::Commit(
                        c.to_string(),
                    ))));
                }
                Ok(())
            })
        );

        let pointer = |wheel: bool| {
            let sender = sender.clone();
            TypedEventHandler::<CoreWindow, PointerEventArgs>::new(move |_, args| {
                let point = args.ok()?.CurrentPoint()?;
                let position = point.Position()?;
                let _ = sender.send(Input::Position(position.X.into(), position.Y.into()));
                let props = point.Properties()?;
                let device_id = DeviceId::dummy();
                let event = if wheel {
                    let delta = props.MouseWheelDelta()? as f32 / 120.0;
                    let (x, y) = if props.IsHorizontalMouseWheel()? {
                        (delta, 0.0)
                    } else {
                        (0.0, delta)
                    };
                    WindowEvent::MouseWheel {
                        device_id,
                        delta: MouseScrollDelta::LineDelta(x, y),
                        phase: TouchPhase::Moved,
                    }
                } else {
                    let (button, down) = match props.PointerUpdateKind()? {
                        Update::LeftButtonPressed => (MouseButton::Left, true),
                        Update::LeftButtonReleased => (MouseButton::Left, false),
                        Update::RightButtonPressed => (MouseButton::Right, true),
                        Update::RightButtonReleased => (MouseButton::Right, false),
                        Update::MiddleButtonPressed => (MouseButton::Middle, true),
                        Update::MiddleButtonReleased => (MouseButton::Middle, false),
                        Update::XButton1Pressed => (MouseButton::Back, true),
                        Update::XButton1Released => (MouseButton::Back, false),
                        Update::XButton2Pressed => (MouseButton::Forward, true),
                        Update::XButton2Released => (MouseButton::Forward, false),
                        _ => return Ok(()),
                    };
                    WindowEvent::MouseInput {
                        device_id,
                        button,
                        state: if down {
                            ElementState::Pressed
                        } else {
                            ElementState::Released
                        },
                    }
                };
                let _ = sender.send(Input::Window(event));
                Ok(())
            })
        };
        bind!(window, PointerPressed, RemovePointerPressed, pointer(false));
        bind!(
            window,
            PointerReleased,
            RemovePointerReleased,
            pointer(false)
        );
        bind!(window, PointerMoved, RemovePointerMoved, pointer(false));
        bind!(
            window,
            PointerWheelChanged,
            RemovePointerWheelChanged,
            pointer(true)
        );
        if let Ok(mouse) = MouseDevice::GetForCurrentView() {
            bind!(
                mouse,
                MouseMoved,
                RemoveMouseMoved,
                TypedEventHandler::<MouseDevice, MouseEventArgs>::new(move |_, args| {
                    let delta = args.ok()?.MouseDelta()?;
                    let _ = sender.send(Input::Motion(delta.X.into(), delta.Y.into()));
                    Ok(())
                })
            );
        }
        Ok(reader)
    }
}

impl Drop for Reader {
    fn drop(&mut self) {
        for remove in self.remove.drain(..).rev() {
            remove();
        }
    }
}

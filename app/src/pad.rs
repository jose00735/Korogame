//! Controllers for the interface. During a game the emulator reads them itself.
use crate::Event;
use gilrs::{Axis, Button, EventType, Gilrs};
use std::time::Duration;
use winit::event_loop::EventLoopProxy;

pub fn start(proxy: EventLoopProxy<Event>) {
    std::thread::spawn(move || {
        let mut pads = match Gilrs::new() {
            Ok(p) => p,
            Err(e) => return eprintln!("controllers: {e}"),
        };
        let mut stick = [0i8; 2];
        loop {
            let Some(e) = pads.next_event_blocking(Some(Duration::from_millis(500))) else { continue };
            let name = match e.event {
                EventType::ButtonPressed(b, _) => match b {
                    Button::South => "a",
                    Button::East => "b",
                    Button::West => "x",
                    Button::North => "y",
                    Button::LeftTrigger => "lb",
                    Button::RightTrigger => "rb",
                    Button::DPadLeft => "left",
                    Button::DPadRight => "right",
                    Button::DPadUp => "up",
                    Button::DPadDown => "down",
                    Button::Mode => "guide",
                    Button::Start => "start",
                    _ => continue,
                },
                EventType::AxisChanged(a @ (Axis::LeftStickX | Axis::LeftStickY), v, _) => {
                    let i = (a == Axis::LeftStickY) as usize;
                    let now = if v > 0.6 { 1 } else if v < -0.6 { -1 } else if v.abs() < 0.4 { 0 } else { stick[i] };
                    if std::mem::replace(&mut stick[i], now) == now || now == 0 {
                        continue;
                    }
                    [["left", "right"], ["down", "up"]][i][(now > 0) as usize]
                }
                _ => continue,
            };
            if proxy.send_event(Event::Button(name.into())).is_err() {
                return;
            }
        }
    });
}

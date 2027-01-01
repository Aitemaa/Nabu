//! A mouse for the window test, moved by lines on standard input:
//! `move <x> <y> <width> <height>`, `press <button>`, `release <button>` and `wheel <steps>`.

#[cfg(target_os = "linux")]
fn main() -> Result<(), Box<dyn std::error::Error>> {
    use wayrs_client::protocol::wl_pointer::{Axis, AxisSource, ButtonState};
    use wayrs_client::{Connection, Fixed, IoMode};
    use wayrs_protocols::wlr_virtual_pointer_unstable_v1::ZwlrVirtualPointerManagerV1;

    let mut conn = Connection::<()>::connect()?;
    conn.blocking_roundtrip()?;
    let manager: ZwlrVirtualPointerManagerV1 = conn.bind_singleton(1..=2)?;
    let mouse = manager.create_virtual_pointer(&mut conn, None);
    conn.flush(IoMode::Blocking)?;
    let start = std::time::Instant::now();
    for line in std::io::stdin().lines() {
        let line = line?;
        let time = start.elapsed().as_millis() as u32;
        let (what, numbers) = line.split_once(' ').ok_or("a word and numbers")?;
        let numbers = numbers.split(' ').map(str::parse::<i32>);
        let numbers = numbers.collect::<Result<Vec<_>, _>>()?;
        match (what, &numbers[..]) {
            ("move", &[x, y, width, height]) => {
                let [x, y, width, height] = [x, y, width, height].map(|n| n as u32);
                mouse.motion_absolute(&mut conn, time, x, y, width, height);
            }
            ("press", &[button]) => {
                mouse.button(&mut conn, time, button as u32, ButtonState::Pressed);
            }
            ("release", &[button]) => {
                mouse.button(&mut conn, time, button as u32, ButtonState::Released);
            }
            ("wheel", &[steps]) => {
                mouse.axis_source(&mut conn, AxisSource::Wheel);
                let way = Axis::VerticalScroll;
                mouse.axis_discrete(&mut conn, time, way, Fixed::from(steps * 15), steps);
            }
            _ => return Err(format!("unknown: {line}").into()),
        }
        mouse.frame(&mut conn);
        conn.flush(IoMode::Blocking)?;
    }
    Ok(())
}

#[cfg(not(target_os = "linux"))]
fn main() {}

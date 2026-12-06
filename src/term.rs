// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 MuaraAI

//! Cross-platform raw terminal mode, dimensions, alternate screen, and key/mouse event parsing.

use std::collections::BTreeMap;
use std::io::{IsTerminal, Write};
use std::sync::Mutex;

#[cfg(unix)]
#[repr(C)]
#[derive(Clone, Copy)]
struct Termios {
    c_iflag: u32,
    c_oflag: u32,
    c_cflag: u32,
    c_lflag: u32,
    c_line: u8,
    c_cc: [u8; 32],
    c_ispeed: u32,
    c_ospeed: u32,
}

#[cfg(unix)]
static SAVED_TERMIOS: Mutex<Option<Termios>> = Mutex::new(None);

#[cfg(not(unix))]
static SAVED_TERMIOS: Mutex<Option<()>> = Mutex::new(None);

#[cfg(unix)]
#[repr(C)]
struct WinSize {
    ws_row: u16,
    ws_col: u16,
    ws_xpixel: u16,
    ws_ypixel: u16,
}

#[cfg(unix)]
#[repr(C)]
struct PollFd {
    fd: i32,
    events: i16,
    revents: i16,
}

#[cfg(unix)]
extern "C" {
    fn tcgetattr(fd: i32, termios_p: *mut Termios) -> i32;
    fn tcsetattr(fd: i32, optional_actions: i32, termios_p: *const Termios) -> i32;
    fn ioctl(fd: std::ffi::c_int, request: std::ffi::c_ulong, ...) -> std::ffi::c_int;
    fn poll(fds: *mut PollFd, nfds: usize, timeout: i32) -> i32;
    fn read(fd: i32, buf: *mut std::ffi::c_void, count: usize) -> isize;
}

pub fn is_tty() -> bool {
    std::io::stdin().is_terminal() && std::io::stdout().is_terminal()
}

pub fn term_size() -> (i64, i64) {
    #[cfg(target_os = "linux")]
    {
        const TIOCGWINSZ: std::ffi::c_ulong = 0x5413;
        let mut ws = WinSize {
            ws_row: 0,
            ws_col: 0,
            ws_xpixel: 0,
            ws_ypixel: 0,
        };
        if unsafe { ioctl(1, TIOCGWINSZ, &mut ws) } == 0 && ws.ws_col > 0 && ws.ws_row > 0 {
            return (ws.ws_col as i64, ws.ws_row as i64);
        }
    }
    #[cfg(target_os = "macos")]
    {
        const TIOCGWINSZ: std::ffi::c_ulong = 0x4008_7468;
        let mut ws = WinSize {
            ws_row: 0,
            ws_col: 0,
            ws_xpixel: 0,
            ws_ypixel: 0,
        };
        if unsafe { ioctl(1, TIOCGWINSZ, &mut ws) } == 0 && ws.ws_col > 0 && ws.ws_row > 0 {
            return (ws.ws_col as i64, ws.ws_row as i64);
        }
    }
    (80, 24)
}

pub fn enable_raw() -> bool {
    #[cfg(unix)]
    {
        const TCSANOW: i32 = 0;
        const BRKINT: u32 = 0o000002;
        const ICRNL: u32 = 0o000400;
        const INPCK: u32 = 0o000020;
        const ISTRIP: u32 = 0o000040;
        const IXON: u32 = 0o002000;
        const OPOST: u32 = 0o000001;
        const CS8: u32 = 0o000060;
        const ECHO: u32 = 0o000010;
        const ICANON: u32 = 0o000002;
        const IEXTEN: u32 = 0o100000;
        const ISIG: u32 = 0o000001;

        if !std::io::stdin().is_terminal() {
            return false;
        }
        let mut orig = Termios {
            c_iflag: 0,
            c_oflag: 0,
            c_cflag: 0,
            c_lflag: 0,
            c_line: 0,
            c_cc: [0; 32],
            c_ispeed: 0,
            c_ospeed: 0,
        };
        if unsafe { tcgetattr(0, &mut orig) } != 0 {
            return false;
        }
        if let Ok(mut guard) = SAVED_TERMIOS.lock() {
            if guard.is_none() {
                *guard = Some(orig);
            }
        }
        let mut raw = orig;
        raw.c_iflag &= !(BRKINT | ICRNL | INPCK | ISTRIP | IXON);
        raw.c_oflag &= !OPOST;
        raw.c_cflag |= CS8;
        raw.c_lflag &= !(ECHO | ICANON | IEXTEN | ISIG);
        raw.c_cc[6] = 0; // VMIN = 0
        raw.c_cc[5] = 1; // VTIME = 1
        unsafe { tcsetattr(0, TCSANOW, &raw) == 0 }
    }
    #[cfg(not(unix))]
    {
        let _ = &SAVED_TERMIOS;
        false
    }
}

pub fn disable_raw() {
    #[cfg(unix)]
    {
        const TCSANOW: i32 = 0;
        if let Ok(mut guard) = SAVED_TERMIOS.lock() {
            if let Some(orig) = guard.take() {
                unsafe {
                    let _ = tcsetattr(0, TCSANOW, &orig);
                }
            }
        }
    }
}

pub fn enter_alt_screen() {
    let mut out = std::io::stdout();
    let _ = out.write_all(b"\x1b[?1049h\x1b[2J\x1b[H");
    let _ = out.flush();
}

pub fn leave_alt_screen() {
    let mut out = std::io::stdout();
    let _ = out.write_all(b"\x1b[?1049l");
    let _ = out.flush();
}

pub fn parse_term_event(bytes: &[u8]) -> Option<BTreeMap<String, String>> {
    if bytes.is_empty() {
        return None;
    }
    let mut ev = BTreeMap::new();
    if bytes.starts_with(b"\x1b[<") {
        let term_pos = bytes[3..].iter().position(|&b| b == b'M' || b == b'm')?;
        let action = if bytes[3 + term_pos] == b'm' {
            "release"
        } else {
            "press"
        };
        let body = std::str::from_utf8(&bytes[3..3 + term_pos]).ok()?;
        let mut parts = body.split(';');
        let btn = parts.next()?.parse::<u32>().ok()?;
        let x = parts.next()?.parse::<u32>().ok()?;
        let y = parts.next()?.parse::<u32>().ok()?;
        let button = match btn & 3 {
            0 => "left",
            1 => "middle",
            2 => "right",
            _ => "other",
        };
        ev.insert("kind".to_string(), "mouse".to_string());
        ev.insert("button".to_string(), button.to_string());
        ev.insert("x".to_string(), x.to_string());
        ev.insert("y".to_string(), y.to_string());
        ev.insert("action".to_string(), action.to_string());
        return Some(ev);
    }
    if bytes.starts_with(b"\x1b[") && bytes.len() >= 3 {
        let key = match bytes[2] {
            b'A' => Some("Up"),
            b'B' => Some("Down"),
            b'C' => Some("Right"),
            b'D' => Some("Left"),
            b'H' => Some("Home"),
            b'F' => Some("End"),
            b'3' if bytes.get(3) == Some(&b'~') => Some("Delete"),
            b'5' if bytes.get(3) == Some(&b'~') => Some("PageUp"),
            b'6' if bytes.get(3) == Some(&b'~') => Some("PageDown"),
            _ => None,
        };
        if let Some(k) = key {
            ev.insert("kind".to_string(), "key".to_string());
            ev.insert("key".to_string(), k.to_string());
            return Some(ev);
        }
    }
    let b0 = bytes[0];
    let key = match b0 {
        b'\r' | b'\n' => "Enter".to_string(),
        0x1b => "Esc".to_string(),
        b'\t' => "Tab".to_string(),
        0x7f | 0x08 => "Backspace".to_string(),
        0x01..=0x1a => format!("Ctrl+{}", (b'a' + (b0 - 1)) as char),
        _ => {
            if let Ok(s) = std::str::from_utf8(bytes) {
                s.chars().next()?.to_string()
            } else {
                return None;
            }
        }
    };
    ev.insert("kind".to_string(), "key".to_string());
    ev.insert("key".to_string(), key);
    Some(ev)
}

pub fn read_event(timeout_ms: i64) -> Option<BTreeMap<String, String>> {
    #[cfg(unix)]
    {
        const POLLIN: i16 = 0x0001;
        let to = if timeout_ms < 0 {
            -1
        } else {
            timeout_ms.min(i32::MAX as i64) as i32
        };
        let mut pfd = PollFd {
            fd: 0,
            events: POLLIN,
            revents: 0,
        };
        let rc = unsafe { poll(&mut pfd, 1, to) };
        if rc <= 0 || (pfd.revents & POLLIN) == 0 {
            return None;
        }
        let mut buf = [0u8; 32];
        let n = unsafe { read(0, buf.as_mut_ptr().cast(), buf.len()) };
        if n <= 0 {
            return None;
        }
        parse_term_event(&buf[..n as usize])
    }
    #[cfg(not(unix))]
    {
        let _ = timeout_ms;
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_key_and_mouse_events() {
        let up = parse_term_event(b"\x1b[A").unwrap();
        assert_eq!(up.get("kind").map(String::as_str), Some("key"));
        assert_eq!(up.get("key").map(String::as_str), Some("Up"));

        let ctrl_c = parse_term_event(&[0x03]).unwrap();
        assert_eq!(ctrl_c.get("key").map(String::as_str), Some("Ctrl+c"));

        let enter = parse_term_event(b"\r").unwrap();
        assert_eq!(enter.get("key").map(String::as_str), Some("Enter"));

        let esc = parse_term_event(b"\x1b").unwrap();
        assert_eq!(esc.get("key").map(String::as_str), Some("Esc"));

        let ch = parse_term_event("é".as_bytes()).unwrap();
        assert_eq!(ch.get("key").map(String::as_str), Some("é"));

        let mouse = parse_term_event(b"\x1b[<0;12;34M").unwrap();
        assert_eq!(mouse.get("kind").map(String::as_str), Some("mouse"));
        assert_eq!(mouse.get("button").map(String::as_str), Some("left"));
        assert_eq!(mouse.get("x").map(String::as_str), Some("12"));
        assert_eq!(mouse.get("y").map(String::as_str), Some("34"));
        assert_eq!(mouse.get("action").map(String::as_str), Some("press"));

        let (cols, rows) = term_size();
        assert!(cols > 0 && rows > 0);
    }
}

// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 MuaraAI

//! Cross-platform pseudo-terminal (`pty.*`) management with POSIX `posix_openpt` / `fork` and child-process inspection.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

#[cfg(unix)]
struct PtyEntry {
    master_fd: i32,
    pid: i32,
    exited: bool,
    exit_code: i64,
}

#[cfg(not(unix))]
struct PtyEntry {
    pid: i64,
}

struct PtyTable {
    next_id: i64,
    entries: HashMap<i64, PtyEntry>,
}

static PTY_TABLE: Mutex<Option<PtyTable>> = Mutex::new(None);

fn with_pty_table<T, F: FnOnce(&mut PtyTable) -> T>(f: F) -> T {
    let mut guard = PTY_TABLE.lock().unwrap();
    let table = guard.get_or_insert_with(|| PtyTable {
        next_id: 1,
        entries: HashMap::new(),
    });
    f(table)
}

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
    fn posix_openpt(flags: i32) -> i32;
    fn grantpt(fd: i32) -> i32;
    fn unlockpt(fd: i32) -> i32;
    fn ptsname(fd: i32) -> *const std::ffi::c_char;
    fn open(path: *const std::ffi::c_char, oflag: i32, ...) -> i32;
    fn dup(oldfd: i32) -> i32;
    fn dup2(oldfd: i32, newfd: i32) -> i32;
    fn close(fd: i32) -> i32;
    fn fork() -> i32;
    fn setsid() -> i32;
    fn execvp(file: *const std::ffi::c_char, argv: *const *const std::ffi::c_char) -> i32;
    fn _exit(status: i32) -> !;
    fn ioctl(fd: std::ffi::c_int, request: std::ffi::c_ulong, ...) -> std::ffi::c_int;
    fn poll(fds: *mut PollFd, nfds: usize, timeout: i32) -> i32;
    fn read(fd: i32, buf: *mut std::ffi::c_void, count: usize) -> isize;
    fn write(fd: i32, buf: *const std::ffi::c_void, count: usize) -> isize;
    fn waitpid(pid: i32, status: *mut i32, options: i32) -> i32;
    fn kill(pid: i32, sig: i32) -> i32;
}

#[cfg(unix)]
fn tiocswinsz() -> std::ffi::c_ulong {
    #[cfg(target_os = "macos")]
    {
        0x8008_7467
    }
    #[cfg(not(target_os = "macos"))]
    {
        0x5414
    }
}

#[cfg(unix)]
fn tiocsctty() -> std::ffi::c_ulong {
    #[cfg(target_os = "macos")]
    {
        0x2000_7461
    }
    #[cfg(not(target_os = "macos"))]
    {
        0x540E
    }
}

pub fn pty_spawn(cmd: &str, args: &[String], cols: i64, rows: i64) -> Result<i64, String> {
    #[cfg(unix)]
    {
        use std::ffi::CString;
        const O_RDWR: i32 = 2;
        #[cfg(target_os = "macos")]
        const O_NOCTTY: i32 = 0x20000;
        #[cfg(not(target_os = "macos"))]
        const O_NOCTTY: i32 = 0o400;

        let c_cmd = CString::new(cmd).map_err(|_| "cmd pty.spawn mengandung NUL".to_string())?;
        let mut c_args = Vec::with_capacity(args.len() + 1);
        c_args.push(c_cmd.clone());
        for a in args {
            c_args.push(
                CString::new(a.as_str()).map_err(|_| "arg pty.spawn mengandung NUL".to_string())?,
            );
        }
        let mut argv_ptrs: Vec<*const std::ffi::c_char> =
            c_args.iter().map(|s| s.as_ptr()).collect();
        argv_ptrs.push(std::ptr::null());

        let master = unsafe { posix_openpt(O_RDWR | O_NOCTTY) };
        if master < 0 {
            return Err("gagal membuka PTY master (posix_openpt)".to_string());
        }
        if unsafe { grantpt(master) } != 0 || unsafe { unlockpt(master) } != 0 {
            unsafe {
                let _ = close(master);
            }
            return Err("gagal menginisialisasi PTY slave (grantpt/unlockpt)".to_string());
        }
        let slave_ptr = unsafe { ptsname(master) };
        if slave_ptr.is_null() {
            unsafe {
                let _ = close(master);
            }
            return Err("gagal mendapatkan nama PTY slave (ptsname)".to_string());
        }
        let slave_name = unsafe { std::ffi::CStr::from_ptr(slave_ptr) }.to_owned();

        let ws = WinSize {
            ws_row: rows.clamp(1, u16::MAX as i64) as u16,
            ws_col: cols.clamp(1, u16::MAX as i64) as u16,
            ws_xpixel: 0,
            ws_ypixel: 0,
        };
        unsafe {
            let _ = ioctl(master, tiocswinsz(), &ws);
        }

        let pid = unsafe { fork() };
        if pid < 0 {
            unsafe {
                let _ = close(master);
            }
            return Err("fork() pty.spawn gagal".to_string());
        }
        if pid == 0 {
            unsafe {
                let _ = close(master);
                let _ = setsid();
                let slave = open(slave_name.as_ptr(), O_RDWR);
                if slave < 0 {
                    _exit(127);
                }
                let _ = ioctl(slave, tiocsctty(), 0i32);
                let _ = ioctl(slave, tiocswinsz(), &ws);
                let _ = dup2(slave, 0);
                let _ = dup2(slave, 1);
                let _ = dup2(slave, 2);
                if slave > 2 {
                    let _ = close(slave);
                }
                execvp(c_cmd.as_ptr(), argv_ptrs.as_ptr());
                _exit(127);
            }
        }

        let id = with_pty_table(|t| {
            let id = t.next_id;
            t.next_id += 1;
            t.entries.insert(
                id,
                PtyEntry {
                    master_fd: master,
                    pid,
                    exited: false,
                    exit_code: 0,
                },
            );
            id
        });
        Ok(id)
    }
    #[cfg(not(unix))]
    {
        let _ = (cmd, args, cols, rows);
        Err("pty.spawn belum didukung di platform non-POSIX".to_string())
    }
}

pub fn pty_read(id: i64, max_bytes: usize, timeout_ms: i64) -> Result<Option<Vec<u8>>, String> {
    #[cfg(unix)]
    {
        const POLLIN: i16 = 0x0001;
        let fd = with_pty_table(|t| {
            t.entries
                .get(&id)
                .map(|e| e.master_fd)
                .ok_or_else(|| format!("PTY handle {} tidak ditemukan", id))
        })?;
        if fd < 0 {
            return Ok(None);
        }
        let to = if timeout_ms < 0 {
            -1
        } else {
            timeout_ms.min(i32::MAX as i64) as i32
        };
        let mut pfd = PollFd {
            fd,
            events: POLLIN,
            revents: 0,
        };
        let rc = unsafe { poll(&mut pfd, 1, to) };
        if rc <= 0 || (pfd.revents & POLLIN) == 0 {
            return Ok(None);
        }
        let cap = max_bytes.clamp(1, 1024 * 1024);
        let mut buf = vec![0u8; cap];
        let n = unsafe { read(fd, buf.as_mut_ptr().cast(), cap) };
        if n <= 0 {
            return Ok(None);
        }
        buf.truncate(n as usize);
        Ok(Some(buf))
    }
    #[cfg(not(unix))]
    {
        let _ = (id, max_bytes, timeout_ms);
        Err("pty.read belum didukung di platform non-POSIX".to_string())
    }
}

pub fn pty_write(id: i64, data: &[u8]) -> Result<i64, String> {
    #[cfg(unix)]
    {
        let fd = with_pty_table(|t| {
            t.entries
                .get(&id)
                .map(|e| e.master_fd)
                .ok_or_else(|| format!("PTY handle {} tidak ditemukan", id))
        })?;
        if fd < 0 {
            return Err("PTY handle sudah ditutup".to_string());
        }
        let n = unsafe { write(fd, data.as_ptr().cast(), data.len()) };
        if n < 0 {
            return Err("gagal menulis ke PTY".to_string());
        }
        Ok(n as i64)
    }
    #[cfg(not(unix))]
    {
        let _ = (id, data);
        Err("pty.write belum didukung di platform non-POSIX".to_string())
    }
}

pub fn pty_resize(id: i64, cols: i64, rows: i64) -> Result<bool, String> {
    #[cfg(unix)]
    {
        const SIGWINCH: i32 = 28;
        let (fd, pid) = with_pty_table(|t| {
            t.entries
                .get(&id)
                .map(|e| (e.master_fd, e.pid))
                .ok_or_else(|| format!("PTY handle {} tidak ditemukan", id))
        })?;
        if fd < 0 {
            return Ok(false);
        }
        let ws = WinSize {
            ws_row: rows.clamp(1, u16::MAX as i64) as u16,
            ws_col: cols.clamp(1, u16::MAX as i64) as u16,
            ws_xpixel: 0,
            ws_ypixel: 0,
        };
        let rc = unsafe { ioctl(fd, tiocswinsz(), &ws) };
        if pid > 0 {
            unsafe {
                let _ = kill(-pid, SIGWINCH);
            }
        }
        Ok(rc == 0)
    }
    #[cfg(not(unix))]
    {
        let _ = (id, cols, rows);
        Ok(false)
    }
}

pub fn pty_pid(id: i64) -> Result<i64, String> {
    with_pty_table(|t| {
        t.entries
            .get(&id)
            .map(|e| e.pid as i64)
            .ok_or_else(|| format!("PTY handle {} tidak ditemukan", id))
    })
}

pub fn pty_is_alive(id: i64) -> Result<bool, String> {
    #[cfg(unix)]
    {
        const WNOHANG: i32 = 1;
        with_pty_table(|t| {
            let e = t
                .entries
                .get_mut(&id)
                .ok_or_else(|| format!("PTY handle {} tidak ditemukan", id))?;
            if e.exited {
                return Ok(false);
            }
            let mut st = 0i32;
            let rc = unsafe { waitpid(e.pid, &mut st, WNOHANG) };
            if rc == e.pid {
                e.exited = true;
                e.exit_code = ((st >> 8) & 0xff) as i64;
                Ok(false)
            } else {
                Ok(true)
            }
        })
    }
    #[cfg(not(unix))]
    {
        let _ = id;
        Ok(false)
    }
}

pub fn pty_child_pids(id: i64) -> Result<Vec<i64>, String> {
    let parent_pid = pty_pid(id)?;
    let mut out = Vec::new();
    #[cfg(target_os = "linux")]
    if let Ok(entries) = std::fs::read_dir("/proc") {
        for entry in entries.flatten() {
            let name = entry.file_name();
            let s = name.to_string_lossy();
            let Ok(pid) = s.parse::<i64>() else {
                continue;
            };
            if let Ok(stat_raw) = std::fs::read_to_string(entry.path().join("stat")) {
                if let Some(rp) = stat_raw.rfind(')') {
                    let rest = stat_raw[rp + 1..].trim();
                    let mut parts = rest.split_whitespace();
                    let _state = parts.next();
                    if let Some(ppid_str) = parts.next() {
                        if ppid_str.parse::<i64>().ok() == Some(parent_pid) {
                            out.push(pid);
                        }
                    }
                }
            }
        }
    }
    #[cfg(not(target_os = "linux"))]
    let _ = parent_pid;
    out.sort_unstable();
    Ok(out)
}

pub fn pty_wait(id: i64, timeout_ms: Option<i64>) -> Result<i64, String> {
    #[cfg(unix)]
    {
        const WNOHANG: i32 = 1;
        let pid = with_pty_table(|t| {
            let e = t
                .entries
                .get(&id)
                .ok_or_else(|| format!("PTY handle {} tidak ditemukan", id))?;
            if e.exited {
                return Ok::<Result<i32, i64>, String>(Err(e.exit_code));
            }
            Ok(Ok(e.pid))
        })?;
        let pid = match pid {
            Ok(p) => p,
            Err(code) => return Ok(code),
        };
        let deadline = timeout_ms.map(|ms| {
            std::time::Instant::now() + std::time::Duration::from_millis(ms.max(0) as u64)
        });
        loop {
            let mut st = 0i32;
            let rc = unsafe { waitpid(pid, &mut st, if deadline.is_some() { WNOHANG } else { 0 }) };
            if rc == pid {
                let code = ((st >> 8) & 0xff) as i64;
                with_pty_table(|t| {
                    if let Some(e) = t.entries.get_mut(&id) {
                        e.exited = true;
                        e.exit_code = code;
                    }
                });
                return Ok(code);
            }
            if let Some(dl) = deadline {
                if std::time::Instant::now() >= dl {
                    return Err("pty.wait timeout".to_string());
                }
                std::thread::sleep(std::time::Duration::from_millis(5));
            } else if rc < 0 {
                return Err("waitpid pty.wait gagal".to_string());
            }
        }
    }
    #[cfg(not(unix))]
    {
        let _ = (id, timeout_ms);
        Err("pty.wait belum didukung di platform non-POSIX".to_string())
    }
}

pub fn pty_kill(id: i64) -> Result<(), String> {
    #[cfg(unix)]
    {
        const SIGKILL: i32 = 9;
        let (pid, fd) = with_pty_table(|t| {
            let e = t
                .entries
                .get_mut(&id)
                .ok_or_else(|| format!("PTY handle {} tidak ditemukan", id))?;
            let fd = e.master_fd;
            e.master_fd = -1;
            Ok::<(i32, i32), String>((e.pid, fd))
        })?;
        if pid > 0 {
            unsafe {
                let _ = kill(-pid, SIGKILL);
                let mut st = 0i32;
                let _ = waitpid(pid, &mut st, 0);
            }
            with_pty_table(|t| {
                if let Some(e) = t.entries.get_mut(&id) {
                    e.exited = true;
                    e.exit_code = -1;
                }
            });
        }
        if fd >= 0 {
            unsafe {
                let _ = close(fd);
            }
        }
        Ok(())
    }
    #[cfg(not(unix))]
    {
        let _ = id;
        Ok(())
    }
}

pub fn pty_close(id: i64) -> Result<(), String> {
    #[cfg(unix)]
    {
        let entry = with_pty_table(|t| t.entries.remove(&id));
        if let Some(e) = entry {
            if e.master_fd >= 0 {
                unsafe {
                    let _ = close(e.master_fd);
                }
            }
        }
        Ok(())
    }
    #[cfg(not(unix))]
    {
        with_pty_table(|t| t.entries.remove(&id));
        Ok(())
    }
}

pub fn pty_spawn_reader(
    id: i64,
    tx: tokio::sync::mpsc::UnboundedSender<Vec<u8>>,
    stop: Arc<AtomicBool>,
) -> Result<(), String> {
    #[cfg(unix)]
    {
        const POLLIN: i16 = 0x0001;
        const POLLHUP: i16 = 0x0010;
        let dup_fd = with_pty_table(|t| {
            let e = t
                .entries
                .get(&id)
                .ok_or_else(|| format!("PTY handle {} tidak ditemukan", id))?;
            if e.master_fd < 0 {
                return Err("PTY handle sudah ditutup".to_string());
            }
            let d = unsafe { dup(e.master_fd) };
            if d < 0 {
                Err("gagal menduplikasi PTY fd".to_string())
            } else {
                Ok(d)
            }
        })?;

        std::thread::spawn(move || {
            let mut buf = [0u8; 4096];
            while !stop.load(Ordering::Relaxed) {
                let mut pfd = PollFd {
                    fd: dup_fd,
                    events: POLLIN,
                    revents: 0,
                };
                let rc = unsafe { poll(&mut pfd, 1, 50) };
                if rc < 0 {
                    break;
                }
                if rc == 0 {
                    continue;
                }
                if (pfd.revents & POLLIN) != 0 {
                    let n = unsafe { read(dup_fd, buf.as_mut_ptr().cast(), buf.len()) };
                    if n <= 0 {
                        break;
                    }
                    if tx.send(buf[..n as usize].to_vec()).is_err() {
                        break;
                    }
                } else if (pfd.revents & POLLHUP) != 0 {
                    break;
                }
            }
            unsafe {
                let _ = close(dup_fd);
            }
        });
        Ok(())
    }
    #[cfg(not(unix))]
    {
        let _ = (id, tx, stop);
        Err("pty.output belum didukung di platform non-POSIX".to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    #[test]
    fn pty_spawn_read_and_wait() {
        let id = pty_spawn(
            "sh",
            &["-c".to_string(), "echo pty-hi; sleep 0.3; exit 0".to_string()],
            80,
            24,
        )
        .unwrap();
        assert!(pty_pid(id).unwrap() > 0);
        let mut collected = Vec::new();
        for _ in 0..40 {
            if let Some(chunk) = pty_read(id, 1024, 50).unwrap() {
                collected.extend_from_slice(&chunk);
                if String::from_utf8_lossy(&collected).contains("pty-hi") {
                    break;
                }
            }
        }
        assert!(
            String::from_utf8_lossy(&collected).contains("pty-hi"),
            "got: {:?}",
            String::from_utf8_lossy(&collected)
        );
        assert!(pty_resize(id, 100, 30).unwrap());
        let code = pty_wait(id, Some(2000)).unwrap();
        assert_eq!(code, 0);
        pty_close(id).unwrap();
    }
}

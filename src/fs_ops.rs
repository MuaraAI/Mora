// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 MuaraAI

//! Cross-platform native OS file watcher (`fs.watch`) and parallel directory walker (`fs.walk_parallel`).

use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};

pub fn walk_parallel(root: &str, threads: usize) -> Result<Vec<String>, String> {
    let root_path = Path::new(root);
    if !root_path.exists() {
        return Err(format!("path '{}' tidak ditemukan", root));
    }
    if root_path.is_file() {
        return Ok(vec![root.replace('\\', "/")]);
    }

    let n_workers = threads.clamp(1, 16);
    struct QueueState {
        dirs: VecDeque<PathBuf>,
        active: usize,
        done: bool,
    }
    let state = Arc::new((
        Mutex::new(QueueState {
            dirs: VecDeque::from([root_path.to_path_buf()]),
            active: 0,
            done: false,
        }),
        Condvar::new(),
    ));
    let files = Arc::new(Mutex::new(Vec::<String>::new()));

    let mut handles = Vec::with_capacity(n_workers);
    for _ in 0..n_workers {
        let st = state.clone();
        let fl = files.clone();
        handles.push(std::thread::spawn(move || loop {
            let dir = {
                let (lock, cv) = &*st;
                let mut guard = lock.lock().unwrap();
                loop {
                    if guard.done {
                        return;
                    }
                    if let Some(d) = guard.dirs.pop_front() {
                        guard.active += 1;
                        break d;
                    }
                    if guard.active == 0 {
                        guard.done = true;
                        cv.notify_all();
                        return;
                    }
                    guard = cv.wait(guard).unwrap();
                }
            };

            let mut local_files = Vec::new();
            let mut local_dirs = Vec::new();
            if let Ok(entries) = std::fs::read_dir(&dir) {
                for entry in entries.flatten() {
                    let p = entry.path();
                    if let Ok(ft) = entry.file_type() {
                        if ft.is_dir() {
                            local_dirs.push(p);
                        } else if ft.is_file() {
                            local_files.push(p.to_string_lossy().replace('\\', "/"));
                        }
                    }
                }
            }

            if !local_files.is_empty() {
                fl.lock().unwrap().extend(local_files);
            }
            let (lock, cv) = &*st;
            let mut guard = lock.lock().unwrap();
            for d in local_dirs {
                guard.dirs.push_back(d);
            }
            guard.active -= 1;
            if guard.dirs.is_empty() && guard.active == 0 {
                guard.done = true;
            }
            cv.notify_all();
        }));
    }

    for h in handles {
        let _ = h.join();
    }
    let mut out = files.lock().unwrap().clone();
    out.sort();
    Ok(out)
}

#[cfg(target_os = "linux")]
#[repr(C)]
struct InotifyEvent {
    wd: i32,
    mask: u32,
    cookie: u32,
    len: u32,
}

#[cfg(target_os = "linux")]
#[repr(C)]
struct PollFd {
    fd: i32,
    events: i16,
    revents: i16,
}

#[cfg(target_os = "linux")]
extern "C" {
    fn inotify_init1(flags: i32) -> i32;
    fn inotify_add_watch(fd: i32, pathname: *const std::ffi::c_char, mask: u32) -> i32;
    fn poll(fds: *mut PollFd, nfds: usize, timeout: i32) -> i32;
    fn read(fd: i32, buf: *mut std::ffi::c_void, count: usize) -> isize;
    fn close(fd: i32) -> i32;
}

pub fn spawn_fs_watch(
    path: &str,
    tx: tokio::sync::mpsc::UnboundedSender<(String, String)>,
    stop: Arc<AtomicBool>,
) -> Result<(), String> {
    let target = Path::new(path);
    if !target.exists() {
        return Err(format!("path fs.watch '{}' tidak ditemukan", path));
    }
    let watch_path = path.to_string();

    #[cfg(target_os = "linux")]
    {
        use std::ffi::CString;
        const IN_NONBLOCK: i32 = 0o4000;
        const IN_CLOEXEC: i32 = 0o2000000;
        const IN_MODIFY: u32 = 0x0000_0002;
        const IN_CLOSE_WRITE: u32 = 0x0000_0008;
        const IN_MOVED_FROM: u32 = 0x0000_0040;
        const IN_MOVED_TO: u32 = 0x0000_0080;
        const IN_CREATE: u32 = 0x0000_0100;
        const IN_DELETE: u32 = 0x0000_0200;
        const POLLIN: i16 = 0x0001;

        let c_path = CString::new(watch_path.as_str())
            .map_err(|_| "path fs.watch mengandung byte NUL".to_string())?;
        let ifd = unsafe { inotify_init1(IN_NONBLOCK | IN_CLOEXEC) };
        if ifd < 0 {
            return Err("gagal menginisialisasi inotify".to_string());
        }
        let mask = IN_CREATE | IN_MODIFY | IN_CLOSE_WRITE | IN_DELETE | IN_MOVED_FROM | IN_MOVED_TO;
        let wd = unsafe { inotify_add_watch(ifd, c_path.as_ptr(), mask) };
        if wd < 0 {
            unsafe {
                let _ = close(ifd);
            }
            return Err(format!("gagal mendaftarkan inotify watch pada '{}'", watch_path));
        }

        std::thread::spawn(move || {
            let mut buf = [0u8; 4096];
            let hdr_sz = std::mem::size_of::<InotifyEvent>();
            while !stop.load(Ordering::Relaxed) {
                let mut pfd = PollFd {
                    fd: ifd,
                    events: POLLIN,
                    revents: 0,
                };
                let prc = unsafe { poll(&mut pfd, 1, 50) };
                if prc < 0 {
                    break;
                }
                if prc == 0 || (pfd.revents & POLLIN) == 0 {
                    continue;
                }
                let n = unsafe { read(ifd, buf.as_mut_ptr().cast(), buf.len()) };
                if n <= 0 {
                    continue;
                }
                let mut off = 0usize;
                let total = n as usize;
                while off + hdr_sz <= total {
                    let ev = unsafe { &*(buf.as_ptr().add(off) as *const InotifyEvent) };
                    let name_start = off + hdr_sz;
                    let name_end = (name_start + ev.len as usize).min(total);
                    let name_bytes = &buf[name_start..name_end];
                    let nul = name_bytes.iter().position(|&b| b == 0).unwrap_or(name_bytes.len());
                    let rel = String::from_utf8_lossy(&name_bytes[..nul]);
                    let full = if rel.is_empty() {
                        watch_path.clone()
                    } else {
                        Path::new(&watch_path)
                            .join(rel.as_ref())
                            .to_string_lossy()
                            .replace('\\', "/")
                    };
                    let kind = if (ev.mask & IN_CREATE) != 0 {
                        "create"
                    } else if (ev.mask & IN_DELETE) != 0 {
                        "delete"
                    } else if (ev.mask & (IN_MOVED_FROM | IN_MOVED_TO)) != 0 {
                        "rename"
                    } else {
                        "modify"
                    };
                    if tx.send((kind.to_string(), full)).is_err() {
                        unsafe {
                            let _ = close(ifd);
                        }
                        return;
                    }
                    off += hdr_sz + ev.len as usize;
                }
            }
            unsafe {
                let _ = close(ifd);
            }
        });
        Ok(())
    }

    #[cfg(not(target_os = "linux"))]
    {
        use std::collections::BTreeMap;
        fn snapshot(root: &Path) -> BTreeMap<String, (u64, std::time::SystemTime)> {
            let mut map = BTreeMap::new();
            if let Ok(entries) = std::fs::read_dir(root) {
                for e in entries.flatten() {
                    if let Ok(meta) = e.metadata() {
                        let mtime = meta.modified().unwrap_or(std::time::UNIX_EPOCH);
                        map.insert(
                            e.path().to_string_lossy().replace('\\', "/"),
                            (meta.len(), mtime),
                        );
                    }
                }
            }
            map
        }
        std::thread::spawn(move || {
            let root = PathBuf::from(&watch_path);
            let mut prev = snapshot(&root);
            while !stop.load(Ordering::Relaxed) {
                std::thread::sleep(std::time::Duration::from_millis(50));
                let cur = snapshot(&root);
                for (k, v) in &cur {
                    match prev.get(k) {
                        None => {
                            if tx.send(("create".to_string(), k.clone())).is_err() {
                                return;
                            }
                        }
                        Some(old) if old != v => {
                            if tx.send(("modify".to_string(), k.clone())).is_err() {
                                return;
                            }
                        }
                        _ => {}
                    }
                }
                for k in prev.keys() {
                    if !cur.contains_key(k) && tx.send(("delete".to_string(), k.clone())).is_err() {
                        return;
                    }
                }
                prev = cur;
            }
        });
        Ok(())
    }
}

/// Blocks until one of `paths` (or their parent directory) changes via native OS `inotify` on Linux.
/// Returns `Ok(true)` when a change occurred, or `Ok(false)` on platforms without native blocking wait.
pub fn wait_for_paths_change(paths: &[PathBuf]) -> Result<bool, String> {
    #[cfg(target_os = "linux")]
    {
        use std::collections::BTreeSet;
        use std::ffi::CString;
        const IN_CLOEXEC: i32 = 0o2000000;
        const IN_MODIFY: u32 = 0x0000_0002;
        const IN_CLOSE_WRITE: u32 = 0x0000_0008;
        const IN_MOVED_TO: u32 = 0x0000_0080;
        const IN_CREATE: u32 = 0x0000_0100;
        const IN_DELETE: u32 = 0x0000_0200;
        const POLLIN: i16 = 0x0001;

        let ifd = unsafe { inotify_init1(IN_CLOEXEC) };
        if ifd < 0 {
            return Ok(false);
        }
        let mut dirs = BTreeSet::new();
        for p in paths {
            let target = if p.is_dir() {
                p.to_path_buf()
            } else {
                p.parent()
                    .filter(|d| !d.as_os_str().is_empty())
                    .map(|d| d.to_path_buf())
                    .unwrap_or_else(|| PathBuf::from("."))
            };
            dirs.insert(target);
        }
        let mask = IN_MODIFY | IN_CLOSE_WRITE | IN_CREATE | IN_DELETE | IN_MOVED_TO;
        let mut added = 0usize;
        for d in dirs {
            if let Ok(cstr) = CString::new(d.to_string_lossy().as_ref()) {
                if unsafe { inotify_add_watch(ifd, cstr.as_ptr(), mask) } >= 0 {
                    added += 1;
                }
            }
        }
        if added == 0 {
            unsafe {
                let _ = close(ifd);
            }
            return Ok(false);
        }
        let mut pfd = PollFd {
            fd: ifd,
            events: POLLIN,
            revents: 0,
        };
        let rc = unsafe { poll(&mut pfd, 1, -1) };
        if rc > 0 && (pfd.revents & POLLIN) != 0 {
            let mut buf = [0u8; 4096];
            let _ = unsafe { read(ifd, buf.as_mut_ptr().cast(), buf.len()) };
        }
        unsafe {
            let _ = close(ifd);
        }
        Ok(rc > 0)
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = paths;
        Ok(false)
    }
}

#[cfg(unix)]
extern "C" {
    fn mmap(
        addr: *mut std::ffi::c_void,
        len: usize,
        prot: i32,
        flags: i32,
        fd: i32,
        offset: isize,
    ) -> *mut std::ffi::c_void;
    fn munmap(addr: *mut std::ffi::c_void, len: usize) -> i32;
}

pub fn mmap_read(path: &str) -> Result<Vec<u8>, String> {
    #[cfg(unix)]
    {
        use std::os::unix::io::AsRawFd;
        const PROT_READ: i32 = 1;
        const MAP_PRIVATE: i32 = 2;
        let f = std::fs::File::open(path)
            .map_err(|e| format!("gagal membuka '{}' untuk fs.mmap: {}", path, e))?;
        let meta = f
            .metadata()
            .map_err(|e| format!("gagal membaca metadata '{}': {}", path, e))?;
        let len = meta.len() as usize;
        if len == 0 {
            return Ok(Vec::new());
        }
        let ptr = unsafe { mmap(std::ptr::null_mut(), len, PROT_READ, MAP_PRIVATE, f.as_raw_fd(), 0) };
        if ptr.is_null() || ptr == usize::MAX as *mut std::ffi::c_void {
            return std::fs::read(path)
                .map_err(|e| format!("gagal membaca '{}': {}", path, e));
        }
        let slice = unsafe { std::slice::from_raw_parts(ptr.cast::<u8>(), len) };
        let out = slice.to_vec();
        unsafe {
            let _ = munmap(ptr, len);
        }
        Ok(out)
    }
    #[cfg(not(unix))]
    {
        std::fs::read(path).map_err(|e| format!("gagal membaca '{}': {}", path, e))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn walk_parallel_and_fs_watch_work() {
        let base = std::env::temp_dir().join(format!("mora_fs_ops_{}", std::process::id()));
        let sub = base.join("nested");
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&sub).unwrap();
        std::fs::write(base.join("a.txt"), "1").unwrap();
        std::fs::write(sub.join("b.txt"), "2").unwrap();

        let walked = walk_parallel(base.to_str().unwrap(), 4).unwrap();
        assert_eq!(walked.len(), 2);
        assert!(walked[0].ends_with("/a.txt"));
        assert!(walked[1].ends_with("/nested/b.txt"));

        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let stop = Arc::new(AtomicBool::new(false));
        spawn_fs_watch(base.to_str().unwrap(), tx, stop.clone()).unwrap();
        std::thread::sleep(std::time::Duration::from_millis(20));
        std::fs::write(base.join("c.txt"), "3").unwrap();

        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_time()
            .build()
            .unwrap();
        let ev = rt.block_on(async {
            tokio::time::timeout(std::time::Duration::from_secs(2), rx.recv())
                .await
                .unwrap()
        });
        stop.store(true, Ordering::Relaxed);
        let (kind, path) = ev.unwrap();
        assert_eq!(kind, "create");
        assert!(path.ends_with("/c.txt"));
        let _ = std::fs::remove_dir_all(&base);
    }
}

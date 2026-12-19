// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 MuaraAI

use std::cell::{Cell, RefCell};
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU64, Ordering};
use std::collections::{BTreeMap, VecDeque};
use std::fmt;
use std::rc::Rc;

use tokio::task::JoinHandle;

use crate::autograd::GradRef;
use crate::diagnostic::RuntimeError;
use crate::tensor::Tensor;

pub type TaskHandle = Rc<RefCell<Option<JoinHandle<Result<Value, RuntimeError>>>>>;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HttpRequest {
    pub method: String,
    pub path: String,
    pub query: String,
    pub body: String,
    pub headers: BTreeMap<String, String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HttpResponse {
    pub status: i64,
    pub content_type: String,
    pub body: String,
    pub headers: BTreeMap<String, String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProcOutput {
    pub status: i64,
    pub stdout: String,
    pub stderr: String,
}

pub fn kill_child_process_group(pid: i64, child: &mut std::process::Child) {
    #[cfg(unix)]
    if pid > 0 {
        let _ = std::process::Command::new("kill")
            .args(["-KILL", "--", &format!("-{}", pid)])
            .status();
    }
    let _ = child.kill();
    let _ = child.wait();
}

pub struct ChildProcInner {
    pub pid: i64,
    pub child: RefCell<Option<std::process::Child>>,
    pub stdin: RefCell<Option<std::process::ChildStdin>>,
    pub stdout_rx: tokio::sync::Mutex<tokio::sync::mpsc::UnboundedReceiver<String>>,
    pub stderr_rx: tokio::sync::Mutex<tokio::sync::mpsc::UnboundedReceiver<String>>,
    pub exit_status: RefCell<Option<i64>>,
}

impl Drop for ChildProcInner {
    fn drop(&mut self) {
        if let Ok(mut sin) = self.stdin.try_borrow_mut() {
            let _ = sin.take();
        }
        if let Ok(mut ch) = self.child.try_borrow_mut() {
            if let Some(ref mut c) = *ch {
                if matches!(c.try_wait(), Ok(None)) {
                    kill_child_process_group(self.pid, c);
                }
            }
        }
    }
}

pub type ChildProcHandle = Rc<ChildProcInner>;

#[derive(Debug)]
pub struct ChanState {
    pub buf: VecDeque<Value>,
    pub capacity: Option<usize>,
    pub closed: bool,
}

#[derive(Debug)]
pub struct ChanInner {
    pub state: RefCell<ChanState>,
    pub recv_notify: tokio::sync::Notify,
    pub send_notify: tokio::sync::Notify,
}

impl ChanInner {
    pub fn new(capacity: Option<usize>) -> ChanHandle {
        Rc::new(Self {
            state: RefCell::new(ChanState {
                buf: VecDeque::new(),
                capacity,
                closed: false,
            }),
            recv_notify: tokio::sync::Notify::new(),
            send_notify: tokio::sync::Notify::new(),
        })
    }
}

pub type ChanHandle = Rc<ChanInner>;

#[derive(Debug)]
pub struct MutexInner {
    pub value: RefCell<Value>,
    pub owner: Cell<Option<Option<tokio::task::Id>>>,
    pub depth: Cell<usize>,
    pub notify: tokio::sync::Notify,
}

impl MutexInner {
    pub fn new(initial: Value) -> MutexHandle {
        Rc::new(Self {
            value: RefCell::new(initial),
            owner: Cell::new(None),
            depth: Cell::new(0),
            notify: tokio::sync::Notify::new(),
        })
    }
}

pub type MutexHandle = Rc<MutexInner>;

#[derive(Debug)]
pub struct RwLockInner {
    pub value: RefCell<Value>,
    pub writer: Cell<Option<Option<tokio::task::Id>>>,
    pub readers: Cell<usize>,
    pub notify: tokio::sync::Notify,
}

impl RwLockInner {
    pub fn new(initial: Value) -> RwLockHandle {
        Rc::new(Self {
            value: RefCell::new(initial),
            writer: Cell::new(None),
            readers: Cell::new(0),
            notify: tokio::sync::Notify::new(),
        })
    }
}

pub type RwLockHandle = Rc<RwLockInner>;

#[derive(Debug)]
pub struct AtomicI64Inner {
    pub value: AtomicI64,
}

#[derive(Debug)]
pub struct AtomicBoolInner {
    pub value: AtomicBool,
}

#[derive(Debug)]
pub struct AtomicF64Inner {
    pub value: AtomicU64,
}

impl AtomicF64Inner {
    pub fn load(&self) -> f64 {
        f64::from_bits(self.value.load(Ordering::SeqCst))
    }
    pub fn store(&self, v: f64) {
        self.value.store(v.to_bits(), Ordering::SeqCst);
    }
    pub fn swap(&self, v: f64) -> f64 {
        f64::from_bits(self.value.swap(v.to_bits(), Ordering::SeqCst))
    }
    pub fn compare_exchange(&self, current: f64, new: f64) -> Result<f64, f64> {
        self.value
            .compare_exchange(current.to_bits(), new.to_bits(), Ordering::SeqCst, Ordering::SeqCst)
            .map(f64::from_bits)
            .map_err(f64::from_bits)
    }
}

pub type AtomicI64Handle = Rc<AtomicI64Inner>;
pub type AtomicBoolHandle = Rc<AtomicBoolInner>;
pub type AtomicF64Handle = Rc<AtomicF64Inner>;

pub struct UnixListenerInner {
    pub path: String,
    pub closed: Cell<bool>,
    pub closed_notify: tokio::sync::Notify,
    #[cfg(unix)]
    pub listener: RefCell<Option<Rc<tokio::net::UnixListener>>>,
}

impl UnixListenerInner {
    pub fn close(&self) {
        self.closed.set(true);
        #[cfg(unix)]
        {
            let taken = self
                .listener
                .try_borrow_mut()
                .ok()
                .and_then(|mut g| g.take());
            if taken.is_some() {
                drop(taken);
                let _ = std::fs::remove_file(&self.path);
            }
        }
        self.closed_notify.notify_waiters();
    }
}

impl Drop for UnixListenerInner {
    fn drop(&mut self) {
        self.close();
    }
}

pub type UnixListenerHandle = Rc<UnixListenerInner>;

#[cfg(unix)]
pub struct UnixReaderState {
    pub reader: tokio::io::BufReader<tokio::net::unix::OwnedReadHalf>,
    pub buf: String,
}

pub struct UnixStreamInner {
    pub path: String,
    #[cfg(unix)]
    pub reader: tokio::sync::Mutex<Option<UnixReaderState>>,
    #[cfg(unix)]
    pub writer: tokio::sync::Mutex<Option<tokio::net::unix::OwnedWriteHalf>>,
}

pub type UnixStreamHandle = Rc<UnixStreamInner>;

pub struct TcpListenerInner {
    pub local_addr: String,
    pub closed: Cell<bool>,
    pub closed_notify: tokio::sync::Notify,
    pub listener: RefCell<Option<Rc<tokio::net::TcpListener>>>,
}

impl TcpListenerInner {
    pub fn close(&self) {
        self.closed.set(true);
        if let Ok(mut g) = self.listener.try_borrow_mut() {
            let _ = g.take();
        }
        self.closed_notify.notify_waiters();
    }
}

impl Drop for TcpListenerInner {
    fn drop(&mut self) {
        self.close();
    }
}

pub type TcpListenerHandle = Rc<TcpListenerInner>;

/// Boxed so net.tls_upgrade can swap a plain socket half for a TLS half in place.
pub type TcpRead = Box<dyn tokio::io::AsyncRead + Unpin>;
pub type TcpWrite = Box<dyn tokio::io::AsyncWrite + Unpin>;

pub struct TcpReaderState {
    pub reader: tokio::io::BufReader<TcpRead>,
    pub buf: String,
}

pub struct TcpStreamInner {
    pub local_addr: String,
    pub peer_addr: String,
    pub timeout_ms: i64,
    pub reader: tokio::sync::Mutex<Option<TcpReaderState>>,
    pub writer: tokio::sync::Mutex<Option<TcpWrite>>,
}

pub type TcpStreamHandle = Rc<TcpStreamInner>;

pub struct UdpSocketInner {
    pub local_addr: String,
    pub last_peer: RefCell<String>,
    pub socket: RefCell<Option<Rc<tokio::net::UdpSocket>>>,
}

pub type UdpSocketHandle = Rc<UdpSocketInner>;

pub struct WsListenerInner {
    pub local_addr: String,
    pub closed: Cell<bool>,
    pub closed_notify: tokio::sync::Notify,
    pub listener: RefCell<Option<Rc<tokio::net::TcpListener>>>,
}

impl WsListenerInner {
    pub fn close(&self) {
        self.closed.set(true);
        if let Ok(mut g) = self.listener.try_borrow_mut() {
            let _ = g.take();
        }
        self.closed_notify.notify_waiters();
    }
}

impl Drop for WsListenerInner {
    fn drop(&mut self) {
        self.close();
    }
}

pub type WsListenerHandle = Rc<WsListenerInner>;

pub struct WsConnInner {
    pub peer_addr: String,
    pub is_client: bool,
    pub closed: Cell<bool>,
    pub reader: tokio::sync::Mutex<Option<tokio::io::BufReader<tokio::net::tcp::OwnedReadHalf>>>,
    pub writer: tokio::sync::Mutex<Option<tokio::net::tcp::OwnedWriteHalf>>,
}

pub type WsConnHandle = Rc<WsConnInner>;

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum MapKey {
    Str(String),
    Int(i64),
    Bool(bool),
}

impl fmt::Display for MapKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            MapKey::Str(s) => write!(f, "{}", s),
            MapKey::Int(v) => write!(f, "{}", v),
            MapKey::Bool(b) => write!(f, "{}", b),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct CalibratedValue {
    pub value: Value,
    pub confidence: f64,
    pub probs: Vec<(String, f64)>,
    pub logits: Vec<f64>,
    pub temperature: f64,
}

#[derive(Clone)]
pub enum Value {
    Int(i64),
    Float(f32, Option<GradRef>),
    F64(f64),
    Bool(bool),
    Str(Rc<String>),
    Bytes(Rc<Vec<u8>>),
    List(Rc<Vec<Value>>),
    Map(Rc<BTreeMap<MapKey, Value>>),
    Tensor(Rc<Tensor>),
    Schema {
        name: String,
        fields: Rc<BTreeMap<String, Value>>,
    },
    Option(Option<Box<Value>>),
    Result(Result<Box<Value>, Box<Value>>),
    Enum {
        enum_name: String,
        variant: String,
        fields: Rc<Vec<Value>>,
    },
    Error {
        kind: String,
        message: String,
    },
    Request(Rc<HttpRequest>),
    Response(Rc<HttpResponse>),
    ProcResult(Rc<ProcOutput>),
    ChildProc(ChildProcHandle),
    Chan(ChanHandle),
    Mutex(MutexHandle),
    RwLock(RwLockHandle),
    AtomicI64(AtomicI64Handle),
    AtomicBool(AtomicBoolHandle),
    AtomicF64(AtomicF64Handle),
    Calibrated(Rc<CalibratedValue>),
    UnixListener(UnixListenerHandle),
    UnixStream(UnixStreamHandle),
    TcpListener(TcpListenerHandle),
    TcpStream(TcpStreamHandle),
    UdpSocket(UdpSocketHandle),
    WsListener(WsListenerHandle),
    WsConn(WsConnHandle),
    Closure {
        params: Vec<String>,
        body: crate::ast::LambdaBody,
        env: Rc<Vec<(String, Value)>>,
    },
    FnRef(String),
    Ptr(usize),
    Task(TaskHandle),
    Void,
}

impl Value {
    pub fn float(v: f32) -> Self {
        Value::Float(v, None)
    }
}

impl fmt::Debug for Value {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Value::Int(v) => write!(f, "Int({})", v),
            Value::Float(v, _) => write!(f, "Float({})", v),
            Value::F64(v) => write!(f, "F64({})", v),
            Value::Bool(v) => write!(f, "Bool({})", v),
            Value::Str(s) => write!(f, "Str({:?})", s),
            Value::Bytes(b) => write!(f, "Bytes(len={})", b.len()),
            Value::List(xs) => write!(f, "List({:?})", xs),
            Value::Map(m) => write!(f, "Map({:?})", m),
            Value::Tensor(t) => write!(f, "Tensor({:?})", t.shape),
            Value::Schema { name, fields } => write!(f, "{}({:?})", name, fields),
            Value::Option(opt) => write!(f, "Option({:?})", opt),
            Value::Closure { .. } => write!(f, "<closure>"),
            Value::FnRef(name) => write!(f, "<fn {}>", name),
            Value::Result(res) => write!(f, "Result({:?})", res),
            Value::Enum {
                enum_name,
                variant,
                fields,
            } => write!(f, "{}::{}({:?})", enum_name, variant, fields),
            Value::Error { kind, message } => write!(f, "Error({}: {})", kind, message),
            Value::Request(r) => write!(f, "Request({} {})", r.method, r.path),
            Value::Response(r) => write!(f, "Response({} {})", r.status, r.content_type),
            Value::ProcResult(p) => write!(f, "ProcResult(status={})", p.status),
            Value::ChildProc(p) => write!(f, "ChildProc(pid={})", p.pid),
            Value::Chan(c) => write!(
                f,
                "<Chan len={}>",
                c.state.try_borrow().map(|s| s.buf.len()).unwrap_or(0)
            ),
            Value::Mutex(_) => write!(f, "<Mutex>"),
            Value::RwLock(_) => write!(f, "<RwLock>"),
            Value::AtomicI64(_) => write!(f, "<AtomicI64>"),
            Value::AtomicBool(_) => write!(f, "<AtomicBool>"),
            Value::AtomicF64(_) => write!(f, "<AtomicF64>"),
            Value::Calibrated(c) => {
                write!(f, "Calibrated({:?}, conf={:.4})", c.value, c.confidence)
            }
            Value::UnixListener(u) => write!(f, "UnixListener({})", u.path),
            Value::UnixStream(u) => write!(f, "UnixStream({})", u.path),
            Value::TcpListener(t) => write!(f, "TcpListener({})", t.local_addr),
            Value::TcpStream(t) => write!(f, "TcpStream({} -> {})", t.local_addr, t.peer_addr),
            Value::UdpSocket(u) => write!(f, "UdpSocket({})", u.local_addr),
            Value::WsListener(w) => write!(f, "WsListener({})", w.local_addr),
            Value::WsConn(w) => write!(f, "WsConn({})", w.peer_addr),
            Value::Ptr(addr) => {
                if *addr == 0 {
                    write!(f, "null")
                } else {
                    write!(f, "0x{:x}", addr)
                }
            }
            Value::Task(_) => write!(f, "<Task>"),
            Value::Void => write!(f, "Void"),
        }
    }
}

impl fmt::Display for Value {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Value::Int(v) => write!(f, "{}", v),
            Value::Float(v, _) => write!(f, "{}", v),
            Value::F64(v) => write!(f, "{}", v),
            Value::Bool(v) => write!(f, "{}", v),
            Value::Str(s) => write!(f, "{}", s),
            Value::Bytes(b) => write!(f, "Bytes({})", b.len()),
            Value::Closure { .. } => write!(f, "<closure>"),
            Value::FnRef(name) => write!(f, "<fn {}>", name),
            Value::List(xs) => {
                write!(f, "[")?;
                for (i, item) in xs.iter().enumerate() {
                    if i > 0 {
                        write!(f, ", ")?;
                    }
                    match item {
                        Value::Str(s) => write!(f, "{:?}", s.as_str())?,
                        other => write!(f, "{}", other)?,
                    }
                }
                write!(f, "]")
            }
            Value::Map(m) => {
                write!(f, "{{")?;
                for (i, (k, v)) in m.iter().enumerate() {
                    if i > 0 {
                        write!(f, ", ")?;
                    }
                    match k {
                        MapKey::Str(s) => write!(f, "{:?}: ", s)?,
                        other => write!(f, "{}: ", other)?,
                    }
                    match v {
                        Value::Str(s) => write!(f, "{:?}", s.as_str())?,
                        other => write!(f, "{}", other)?,
                    }
                }
                write!(f, "}}")
            }
            Value::Tensor(t) => {
                let dims: Vec<String> = t.shape.iter().map(|d| d.to_string()).collect();
                let preview_len = t.data.len().min(6);
                let preview: Vec<String> = t.data[..preview_len]
                    .iter()
                    .map(|v| format!("{:.4}", v))
                    .collect();
                let ellipsis = if t.data.len() > preview_len { ", ..." } else { "" };
                write!(
                    f,
                    "f32[{}]([{}{}])",
                    dims.join(", "),
                    preview.join(", "),
                    ellipsis
                )
            }
            Value::Schema { name, fields } => {
                write!(f, "{} {{ ", name)?;
                for (i, (k, v)) in fields.iter().enumerate() {
                    if i > 0 {
                        write!(f, ", ")?;
                    }
                    match v {
                        Value::Str(s) => write!(f, "{}: {:?}", k, s.as_str())?,
                        other => write!(f, "{}: {}", k, other)?,
                    }
                }
                write!(f, " }}")
            }
            Value::Option(opt) => match opt {
                Some(v) => match v.as_ref() {
                    Value::Str(s) => write!(f, "Some({:?})", s.as_str()),
                    other => write!(f, "Some({})", other),
                },
                None => write!(f, "None"),
            },
            Value::Result(res) => match res {
                Ok(v) => match v.as_ref() {
                    Value::Str(s) => write!(f, "Ok({:?})", s.as_str()),
                    other => write!(f, "Ok({})", other),
                },
                Err(e) => match e.as_ref() {
                    Value::Str(s) => write!(f, "Err({:?})", s.as_str()),
                    other => write!(f, "Err({})", other),
                },
            },
            Value::Enum {
                enum_name,
                variant,
                fields,
            } => {
                if fields.is_empty() {
                    write!(f, "{}::{}", enum_name, variant)
                } else {
                    write!(f, "{}::{}(", enum_name, variant)?;
                    for (i, v) in fields.iter().enumerate() {
                        if i > 0 {
                            write!(f, ", ")?;
                        }
                        match v {
                            Value::Str(s) => write!(f, "{:?}", s.as_str())?,
                            other => write!(f, "{}", other)?,
                        }
                    }
                    write!(f, ")")
                }
            }
            Value::Error { kind, message } => write!(f, "error[{}]: {}", kind, message),
            Value::Request(r) => write!(f, "Request({} {})", r.method, r.path),
            Value::Response(r) => write!(f, "Response({}: {})", r.status, r.body),
            Value::ProcResult(p) => write!(f, "ProcResult(status={})", p.status),
            Value::ChildProc(p) => write!(f, "ChildProc(pid={})", p.pid),
            Value::Chan(_) => write!(f, "<Chan>"),
            Value::Mutex(_) => write!(f, "<Mutex>"),
            Value::RwLock(_) => write!(f, "<RwLock>"),
            Value::AtomicI64(_) => write!(f, "<AtomicI64>"),
            Value::AtomicBool(_) => write!(f, "<AtomicBool>"),
            Value::AtomicF64(_) => write!(f, "<AtomicF64>"),
            Value::Calibrated(c) => {
                write!(f, "Calibrated({}, confidence={:.4})", c.value, c.confidence)
            }
            Value::UnixListener(u) => write!(f, "UnixListener({})", u.path),
            Value::UnixStream(u) => write!(f, "UnixStream({})", u.path),
            Value::TcpListener(t) => write!(f, "TcpListener({})", t.local_addr),
            Value::TcpStream(t) => write!(f, "TcpStream({} -> {})", t.local_addr, t.peer_addr),
            Value::UdpSocket(u) => write!(f, "UdpSocket({})", u.local_addr),
            Value::WsListener(w) => write!(f, "WsListener({})", w.local_addr),
            Value::WsConn(w) => write!(f, "WsConn({})", w.peer_addr),
            Value::Ptr(addr) => {
                if *addr == 0 {
                    write!(f, "null")
                } else {
                    write!(f, "0x{:x}", addr)
                }
            }
            Value::Task(_) => write!(f, "<Task>"),
            Value::Void => write!(f, "()"),
        }
    }
}

impl PartialEq for Value {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (Value::Int(a), Value::Int(b)) => a == b,
            (Value::Float(a, _), Value::Float(b, _)) => a == b,
            (Value::F64(a), Value::F64(b)) => a == b,
            (Value::Bool(a), Value::Bool(b)) => a == b,
            (Value::Str(a), Value::Str(b)) => a == b,
            (Value::Bytes(a), Value::Bytes(b)) => a == b,
            (Value::List(a), Value::List(b)) => a == b,
            (Value::Map(a), Value::Map(b)) => a == b,
            (Value::Tensor(a), Value::Tensor(b)) => a == b,
            (Value::FnRef(a), Value::FnRef(b)) => a == b,
            (
                Value::Schema {
                    name: na,
                    fields: fa,
                },
                Value::Schema {
                    name: nb,
                    fields: fb,
                },
            ) => na == nb && fa == fb,
            (Value::Option(a), Value::Option(b)) => a == b,
            (Value::Result(a), Value::Result(b)) => a == b,
            (
                Value::Enum {
                    enum_name: ea,
                    variant: va,
                    fields: fa,
                },
                Value::Enum {
                    enum_name: eb,
                    variant: vb,
                    fields: fb,
                },
            ) => ea == eb && va == vb && fa == fb,
            (
                Value::Error {
                    kind: ka,
                    message: ma,
                },
                Value::Error {
                    kind: kb,
                    message: mb,
                },
            ) => ka == kb && ma == mb,
            (Value::Request(a), Value::Request(b)) => a == b,
            (Value::Response(a), Value::Response(b)) => a == b,
            (Value::ProcResult(a), Value::ProcResult(b)) => a == b,
            (Value::ChildProc(a), Value::ChildProc(b)) => Rc::ptr_eq(a, b),
            (Value::Chan(a), Value::Chan(b)) => Rc::ptr_eq(a, b),
            (Value::Mutex(a), Value::Mutex(b)) => Rc::ptr_eq(a, b),
            (Value::RwLock(a), Value::RwLock(b)) => Rc::ptr_eq(a, b),
            (Value::AtomicI64(a), Value::AtomicI64(b)) => Rc::ptr_eq(a, b),
            (Value::AtomicBool(a), Value::AtomicBool(b)) => Rc::ptr_eq(a, b),
            (Value::AtomicF64(a), Value::AtomicF64(b)) => Rc::ptr_eq(a, b),
            (Value::Calibrated(a), Value::Calibrated(b)) => a == b,
            (Value::UnixListener(a), Value::UnixListener(b)) => Rc::ptr_eq(a, b),
            (Value::UnixStream(a), Value::UnixStream(b)) => Rc::ptr_eq(a, b),
            (Value::TcpListener(a), Value::TcpListener(b)) => Rc::ptr_eq(a, b),
            (Value::TcpStream(a), Value::TcpStream(b)) => Rc::ptr_eq(a, b),
            (Value::UdpSocket(a), Value::UdpSocket(b)) => Rc::ptr_eq(a, b),
            (Value::WsListener(a), Value::WsListener(b)) => Rc::ptr_eq(a, b),
            (Value::WsConn(a), Value::WsConn(b)) => Rc::ptr_eq(a, b),
            (Value::Ptr(a), Value::Ptr(b)) => a == b,
            (Value::Void, Value::Void) => true,
            _ => false,
        }
    }
}

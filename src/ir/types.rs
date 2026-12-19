// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 MuaraAI

use std::fmt;

use crate::ast::{BinaryOp, UnaryOp};
use crate::span::Span;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Reg(pub usize);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct VarId(pub usize);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct LabelId(pub usize);

impl fmt::Display for Reg {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "r{}", self.0)
    }
}

impl fmt::Display for VarId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "v{}", self.0)
    }
}

impl fmt::Display for LabelId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "L{}", self.0)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ArenaRegion {
    Frame,
    Caller,
}

impl fmt::Display for ArenaRegion {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ArenaRegion::Frame => write!(f, "frame"),
            ArenaRegion::Caller => write!(f, "caller"),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GpuActivation {
    None,
    Relu,
    Silu,
    Tanh,
    Sigmoid,
}

impl GpuActivation {
    pub fn code(self) -> u32 {
        match self {
            GpuActivation::None => 0,
            GpuActivation::Relu => 1,
            GpuActivation::Silu => 2,
            GpuActivation::Tanh => 3,
            GpuActivation::Sigmoid => 4,
        }
    }
}

impl fmt::Display for GpuActivation {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            GpuActivation::None => write!(f, "none"),
            GpuActivation::Relu => write!(f, "relu"),
            GpuActivation::Silu => write!(f, "silu"),
            GpuActivation::Tanh => write!(f, "tanh"),
            GpuActivation::Sigmoid => write!(f, "sigmoid"),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum IrType {
    I64,
    F32,
    F64,
    Bool,
    Str,
    Bytes,
    Void,
    Ptr,
    Tensor { rank: usize },
    ShapeList,
    List(Box<IrType>),
    Map(Box<IrType>, Box<IrType>),
    Schema(String),
    ProcResult,
    Request,
    Response,
    Option(Box<IrType>),
    Result(Box<IrType>, Box<IrType>),
    Enum(String),
    Task(Box<IrType>),
    Chan(Box<IrType>),
    Mutex(Box<IrType>),
    RwLock(Box<IrType>),
    AtomicI64,
    AtomicBool,
    AtomicF64,
    UnixListener,
    UnixStream,
    TcpListener,
    TcpStream,
    UdpSocket,
    WsListener,
    WsConn,
    ChildProc,
    Fn(Vec<IrType>, Box<IrType>),
}

impl fmt::Display for IrType {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            IrType::I64 => write!(f, "i64"),
            IrType::F32 => write!(f, "f32"),
            IrType::F64 => write!(f, "f64"),
            IrType::Bool => write!(f, "bool"),
            IrType::Str => write!(f, "str"),
            IrType::Bytes => write!(f, "bytes"),
            IrType::Void => write!(f, "void"),
            IrType::Ptr => write!(f, "ptr"),
            IrType::Tensor { rank } => write!(f, "tensor<{}>", rank),
            IrType::ShapeList => write!(f, "shape"),
            IrType::List(inner) => write!(f, "list<{}>", inner),
            IrType::Map(k, v) => write!(f, "map<{}, {}>", k, v),
            IrType::Schema(name) => write!(f, "schema<{}>", name),
            IrType::ProcResult => write!(f, "proc_result"),
            IrType::Request => write!(f, "request"),
            IrType::Response => write!(f, "response"),
            IrType::Option(inner) => write!(f, "option<{}>", inner),
            IrType::Result(ok, err) => write!(f, "result<{}, {}>", ok, err),
            IrType::Enum(name) => write!(f, "enum<{}>", name),
            IrType::Task(inner) => write!(f, "task<{}>", inner),
            IrType::Chan(inner) => write!(f, "chan<{}>", inner),
            IrType::Mutex(inner) => write!(f, "mutex<{}>", inner),
            IrType::RwLock(inner) => write!(f, "rwlock<{}>", inner),
            IrType::AtomicI64 => write!(f, "atomic_i64"),
            IrType::AtomicBool => write!(f, "atomic_bool"),
            IrType::AtomicF64 => write!(f, "atomic_f64"),
            IrType::UnixListener => write!(f, "unix_listener"),
            IrType::UnixStream => write!(f, "unix_stream"),
            IrType::TcpListener => write!(f, "tcp_listener"),
            IrType::TcpStream => write!(f, "tcp_stream"),
            IrType::UdpSocket => write!(f, "udp_socket"),
            IrType::WsListener => write!(f, "ws_listener"),
            IrType::WsConn => write!(f, "ws_conn"),
            IrType::ChildProc => write!(f, "child_proc"),
            IrType::Fn(params, ret) => {
                let ps: Vec<String> = params.iter().map(|p| p.to_string()).collect();
                write!(f, "fn({}) -> {}", ps.join(", "), ret)
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MutexOpKind {
    Get,
    Set,
    Swap,
    Lock,
    Unlock,
    TryLock,
}

impl fmt::Display for MutexOpKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            MutexOpKind::Get => write!(f, "GET"),
            MutexOpKind::Set => write!(f, "SET"),
            MutexOpKind::Swap => write!(f, "SWAP"),
            MutexOpKind::Lock => write!(f, "LOCK"),
            MutexOpKind::Unlock => write!(f, "UNLOCK"),
            MutexOpKind::TryLock => write!(f, "TRY_LOCK"),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RwLockOpKind {
    Get,
    Set,
    Swap,
    ReadLock,
    ReadUnlock,
    WriteLock,
    WriteUnlock,
    WriteTryLock,
    ReadTryLock,
}

impl fmt::Display for RwLockOpKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            RwLockOpKind::Get => write!(f, "GET"),
            RwLockOpKind::Set => write!(f, "SET"),
            RwLockOpKind::Swap => write!(f, "SWAP"),
            RwLockOpKind::ReadLock => write!(f, "READ_LOCK"),
            RwLockOpKind::ReadUnlock => write!(f, "READ_UNLOCK"),
            RwLockOpKind::WriteLock => write!(f, "WRITE_LOCK"),
            RwLockOpKind::WriteUnlock => write!(f, "WRITE_UNLOCK"),
            RwLockOpKind::WriteTryLock => write!(f, "WRITE_TRY_LOCK"),
            RwLockOpKind::ReadTryLock => write!(f, "READ_TRY_LOCK"),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AtomicKind {
    I64,
    Bool,
    F64,
}

impl fmt::Display for AtomicKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            AtomicKind::I64 => write!(f, "i64"),
            AtomicKind::Bool => write!(f, "bool"),
            AtomicKind::F64 => write!(f, "f64"),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AtomicOpKind {
    Load,
    Store,
    Swap,
    CompareExchange,
    FetchAdd,
    FetchSub,
    FetchAnd,
    FetchOr,
    FetchXor,
}

impl fmt::Display for AtomicOpKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            AtomicOpKind::Load => write!(f, "LOAD"),
            AtomicOpKind::Store => write!(f, "STORE"),
            AtomicOpKind::Swap => write!(f, "SWAP"),
            AtomicOpKind::CompareExchange => write!(f, "CAS"),
            AtomicOpKind::FetchAdd => write!(f, "FETCH_ADD"),
            AtomicOpKind::FetchSub => write!(f, "FETCH_SUB"),
            AtomicOpKind::FetchAnd => write!(f, "FETCH_AND"),
            AtomicOpKind::FetchOr => write!(f, "FETCH_OR"),
            AtomicOpKind::FetchXor => write!(f, "FETCH_XOR"),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UnixOpKind {
    Accept,
    CloseListener,
    PathListener,
    ReadLine,
    Write,
    WriteLine,
    CloseStream,
    PathStream,
}

impl fmt::Display for UnixOpKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            UnixOpKind::Accept => write!(f, "ACCEPT"),
            UnixOpKind::CloseListener => write!(f, "CLOSE_LISTENER"),
            UnixOpKind::PathListener => write!(f, "PATH_LISTENER"),
            UnixOpKind::ReadLine => write!(f, "READ_LINE"),
            UnixOpKind::Write => write!(f, "WRITE"),
            UnixOpKind::WriteLine => write!(f, "WRITE_LINE"),
            UnixOpKind::CloseStream => write!(f, "CLOSE_STREAM"),
            UnixOpKind::PathStream => write!(f, "PATH_STREAM"),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NetOpKind {
    TcpListen,
    TcpConnect,
    TcpConnectTimeout,
    TcpTlsUpgrade,
    UdpBind,
    TcpAccept,
    TcpCloseListener,
    TcpListenerLocalAddr,
    TcpRead,
    TcpReadExact,
    TcpReadLine,
    TcpWriteStr,
    TcpWriteBytes,
    TcpStreamLocalAddr,
    TcpStreamPeerAddr,
    TcpCloseStream,
    UdpSendTo,
    UdpRecv,
    UdpLastPeer,
    UdpLocalAddr,
    UdpClose,
    WsListen,
    WsConnect,
    WsAccept,
    WsCloseListener,
    WsListenerLocalAddr,
    WsSendText,
    WsSendBytes,
    WsRecv,
    WsRecvText,
    WsPing,
    WsCloseConn,
}

impl fmt::Display for NetOpKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let name = match self {
            NetOpKind::TcpListen => "TCP_LISTEN",
            NetOpKind::TcpConnect => "TCP_CONNECT",
            NetOpKind::TcpConnectTimeout => "TCP_CONNECT_TIMEOUT",
            NetOpKind::TcpTlsUpgrade => "TCP_TLS_UPGRADE",
            NetOpKind::UdpBind => "UDP_BIND",
            NetOpKind::TcpAccept => "TCP_ACCEPT",
            NetOpKind::TcpCloseListener => "TCP_CLOSE_LISTENER",
            NetOpKind::TcpListenerLocalAddr => "TCP_LISTENER_LOCAL_ADDR",
            NetOpKind::TcpRead => "TCP_READ",
            NetOpKind::TcpReadExact => "TCP_READ_EXACT",
            NetOpKind::TcpReadLine => "TCP_READ_LINE",
            NetOpKind::TcpWriteStr => "TCP_WRITE_STR",
            NetOpKind::TcpWriteBytes => "TCP_WRITE_BYTES",
            NetOpKind::TcpStreamLocalAddr => "TCP_STREAM_LOCAL_ADDR",
            NetOpKind::TcpStreamPeerAddr => "TCP_STREAM_PEER_ADDR",
            NetOpKind::TcpCloseStream => "TCP_CLOSE_STREAM",
            NetOpKind::UdpSendTo => "UDP_SEND_TO",
            NetOpKind::UdpRecv => "UDP_RECV",
            NetOpKind::UdpLastPeer => "UDP_LAST_PEER",
            NetOpKind::UdpLocalAddr => "UDP_LOCAL_ADDR",
            NetOpKind::UdpClose => "UDP_CLOSE",
            NetOpKind::WsListen => "WS_LISTEN",
            NetOpKind::WsConnect => "WS_CONNECT",
            NetOpKind::WsAccept => "WS_ACCEPT",
            NetOpKind::WsCloseListener => "WS_CLOSE_LISTENER",
            NetOpKind::WsListenerLocalAddr => "WS_LISTENER_LOCAL_ADDR",
            NetOpKind::WsSendText => "WS_SEND_TEXT",
            NetOpKind::WsSendBytes => "WS_SEND_BYTES",
            NetOpKind::WsRecv => "WS_RECV",
            NetOpKind::WsRecvText => "WS_RECV_TEXT",
            NetOpKind::WsPing => "WS_PING",
            NetOpKind::WsCloseConn => "WS_CLOSE_CONN",
        };
        write!(f, "{}", name)
    }
}

#[derive(Debug, Clone)]
pub enum IrSelectArm {
    ChanRecv {
        chan: Reg,
        out_dst: Reg,
        elem_ty: IrType,
    },
    UnixAccept {
        listener: Reg,
        out_dst: Reg,
    },
    UnixReadLine {
        stream: Reg,
        out_dst: Reg,
    },
    TcpAccept {
        listener: Reg,
        out_dst: Reg,
    },
    TcpReadLine {
        stream: Reg,
        out_dst: Reg,
    },
    WsAccept {
        listener: Reg,
        out_dst: Reg,
    },
    WsRecv {
        conn: Reg,
        out_dst: Reg,
    },
    ChildReadLine {
        proc: Reg,
        is_stderr: bool,
        out_dst: Reg,
    },
    Timeout {
        ms: Reg,
    },
    Default,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum IrLValueStep {
    Field {
        owner_schema: String,
        field: String,
    },
    Index {
        idx: Reg,
        elem_ty: IrType,
    },
    MapIndex {
        key: Reg,
        key_ty: IrType,
        val_ty: IrType,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FsOpKind {
    Read,
    Write,
    ReadBytes,
    WriteBytes,
    Exists,
    ListDir,
    Mkdir,
    Remove,
    IsDir,
    FileSize,
    Rename,
    AtomicWrite,
    Watch,
    WalkParallel,
    Mmap,
}

impl fmt::Display for FsOpKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            FsOpKind::Read => write!(f, "READ"),
            FsOpKind::Write => write!(f, "WRITE"),
            FsOpKind::ReadBytes => write!(f, "READ_BYTES"),
            FsOpKind::WriteBytes => write!(f, "WRITE_BYTES"),
            FsOpKind::Exists => write!(f, "EXISTS"),
            FsOpKind::ListDir => write!(f, "LIST_DIR"),
            FsOpKind::Mkdir => write!(f, "MKDIR"),
            FsOpKind::Remove => write!(f, "REMOVE"),
            FsOpKind::IsDir => write!(f, "IS_DIR"),
            FsOpKind::FileSize => write!(f, "FILE_SIZE"),
            FsOpKind::Rename => write!(f, "RENAME"),
            FsOpKind::AtomicWrite => write!(f, "ATOMIC_WRITE"),
            FsOpKind::Watch => write!(f, "WATCH"),
            FsOpKind::WalkParallel => write!(f, "WALK_PARALLEL"),
            FsOpKind::Mmap => write!(f, "MMAP"),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SysAiOpKind {
    Hardware,
    SafetensorsReadHeader,
    SafetensorsLoadBytes,
    SafetensorsSave,
    TokEncode,
    TokDecode,
}

impl fmt::Display for SysAiOpKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            SysAiOpKind::Hardware => write!(f, "SYS_HARDWARE"),
            SysAiOpKind::SafetensorsReadHeader => write!(f, "SAFETENSORS_READ_HEADER"),
            SysAiOpKind::SafetensorsLoadBytes => write!(f, "SAFETENSORS_LOAD_BYTES"),
            SysAiOpKind::SafetensorsSave => write!(f, "SAFETENSORS_SAVE"),
            SysAiOpKind::TokEncode => write!(f, "TOK_ENCODE"),
            SysAiOpKind::TokDecode => write!(f, "TOK_DECODE"),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TermOpKind {
    IsTty,
    Size,
    EnableRaw,
    DisableRaw,
    EnterAltScreen,
    LeaveAltScreen,
    ReadEvent,
}

impl fmt::Display for TermOpKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            TermOpKind::IsTty => write!(f, "IS_TTY"),
            TermOpKind::Size => write!(f, "SIZE"),
            TermOpKind::EnableRaw => write!(f, "ENABLE_RAW"),
            TermOpKind::DisableRaw => write!(f, "DISABLE_RAW"),
            TermOpKind::EnterAltScreen => write!(f, "ENTER_ALT_SCREEN"),
            TermOpKind::LeaveAltScreen => write!(f, "LEAVE_ALT_SCREEN"),
            TermOpKind::ReadEvent => write!(f, "READ_EVENT"),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PtyOpKind {
    Spawn,
    Read,
    Write,
    WriteStr,
    Output,
    Resize,
    Pid,
    IsAlive,
    ChildPids,
    Wait,
    Kill,
    Close,
}

impl fmt::Display for PtyOpKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            PtyOpKind::Spawn => write!(f, "SPAWN"),
            PtyOpKind::Read => write!(f, "READ"),
            PtyOpKind::Write => write!(f, "WRITE"),
            PtyOpKind::WriteStr => write!(f, "WRITE_STR"),
            PtyOpKind::Output => write!(f, "OUTPUT"),
            PtyOpKind::Resize => write!(f, "RESIZE"),
            PtyOpKind::Pid => write!(f, "PID"),
            PtyOpKind::IsAlive => write!(f, "IS_ALIVE"),
            PtyOpKind::ChildPids => write!(f, "CHILD_PIDS"),
            PtyOpKind::Wait => write!(f, "WAIT"),
            PtyOpKind::Kill => write!(f, "KILL"),
            PtyOpKind::Close => write!(f, "CLOSE"),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BytesOpKind {
    Alloc,
    FromStr,
    FromList,
    FromHex,
    FromBase64,
    FromBase64Url,
    Len,
    Index,
    Get,
    Slice,
    Concat,
    ToStr,
    ToHex,
    ToBase64,
    ToBase64Url,
    ToList,
    WriteVarint,
    WriteVarlong,
    ReadVarint,
    ReadVarlong,
    ReadU8,
    ReadU16Le,
    ReadU16Be,
    ReadU32Le,
    ReadU32Be,
    ReadU64Le,
    ReadU64Be,
    WriteU16Le,
    WriteU16Be,
    WriteU32Le,
    WriteU32Be,
    WriteU64Le,
    WriteU64Be,
}

impl fmt::Display for BytesOpKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            BytesOpKind::Alloc => write!(f, "ALLOC"),
            BytesOpKind::FromStr => write!(f, "FROM_STR"),
            BytesOpKind::FromList => write!(f, "FROM_LIST"),
            BytesOpKind::FromHex => write!(f, "FROM_HEX"),
            BytesOpKind::FromBase64 => write!(f, "FROM_BASE64"),
            BytesOpKind::FromBase64Url => write!(f, "FROM_BASE64URL"),
            BytesOpKind::Len => write!(f, "LEN"),
            BytesOpKind::Index => write!(f, "INDEX"),
            BytesOpKind::Get => write!(f, "GET"),
            BytesOpKind::Slice => write!(f, "SLICE"),
            BytesOpKind::Concat => write!(f, "CONCAT"),
            BytesOpKind::ToStr => write!(f, "TO_STR"),
            BytesOpKind::ToHex => write!(f, "TO_HEX"),
            BytesOpKind::ToBase64 => write!(f, "TO_BASE64"),
            BytesOpKind::ToBase64Url => write!(f, "TO_BASE64URL"),
            BytesOpKind::ToList => write!(f, "TO_LIST"),
            BytesOpKind::WriteVarint => write!(f, "WRITE_VARINT"),
            BytesOpKind::WriteVarlong => write!(f, "WRITE_VARLONG"),
            BytesOpKind::ReadVarint => write!(f, "READ_VARINT"),
            BytesOpKind::ReadVarlong => write!(f, "READ_VARLONG"),
            BytesOpKind::ReadU8 => write!(f, "READ_U8"),
            BytesOpKind::ReadU16Le => write!(f, "READ_U16_LE"),
            BytesOpKind::ReadU16Be => write!(f, "READ_U16_BE"),
            BytesOpKind::ReadU32Le => write!(f, "READ_U32_LE"),
            BytesOpKind::ReadU32Be => write!(f, "READ_U32_BE"),
            BytesOpKind::ReadU64Le => write!(f, "READ_U64_LE"),
            BytesOpKind::ReadU64Be => write!(f, "READ_U64_BE"),
            BytesOpKind::WriteU16Le => write!(f, "WRITE_U16_LE"),
            BytesOpKind::WriteU16Be => write!(f, "WRITE_U16_BE"),
            BytesOpKind::WriteU32Le => write!(f, "WRITE_U32_LE"),
            BytesOpKind::WriteU32Be => write!(f, "WRITE_U32_BE"),
            BytesOpKind::WriteU64Le => write!(f, "WRITE_U64_LE"),
            BytesOpKind::WriteU64Be => write!(f, "WRITE_U64_BE"),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BytesMutOpKind {
    Push,
    Append,
    Clear,
}

impl fmt::Display for BytesMutOpKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            BytesMutOpKind::Push => write!(f, "PUSH"),
            BytesMutOpKind::Append => write!(f, "APPEND"),
            BytesMutOpKind::Clear => write!(f, "CLEAR"),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StrOpKind {
    Split,
    Contains,
    StartsWith,
    EndsWith,
    Lower,
    Upper,
    Trim,
    Replace,
    Slice,
    Join,
    ByteAt,
    FromByte,
    ToUtf16Bytes,
    FromUtf16Bytes,
}

impl fmt::Display for StrOpKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            StrOpKind::Split => write!(f, "SPLIT"),
            StrOpKind::Contains => write!(f, "CONTAINS"),
            StrOpKind::StartsWith => write!(f, "STARTS_WITH"),
            StrOpKind::EndsWith => write!(f, "ENDS_WITH"),
            StrOpKind::Lower => write!(f, "LOWER"),
            StrOpKind::Upper => write!(f, "UPPER"),
            StrOpKind::Trim => write!(f, "TRIM"),
            StrOpKind::Replace => write!(f, "REPLACE"),
            StrOpKind::Slice => write!(f, "SLICE"),
            StrOpKind::Join => write!(f, "JOIN"),
            StrOpKind::ByteAt => write!(f, "BYTE_AT"),
            StrOpKind::FromByte => write!(f, "FROM_BYTE"),
            StrOpKind::ToUtf16Bytes => write!(f, "TO_UTF16_BYTES"),
            StrOpKind::FromUtf16Bytes => write!(f, "FROM_UTF16_BYTES"),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MathOpKind {
    Pi,
    E,
    Sin,
    Cos,
    Tan,
    Asin,
    Acos,
    Atan,
    Atan2,
    Sqrt,
    Pow,
    Floor,
    Ceil,
    Round,
    Abs,
    Exp,
    Ln,
    Min,
    Max,
    Clamp,
}

impl fmt::Display for MathOpKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            MathOpKind::Pi => write!(f, "PI"),
            MathOpKind::E => write!(f, "E"),
            MathOpKind::Sin => write!(f, "SIN"),
            MathOpKind::Cos => write!(f, "COS"),
            MathOpKind::Tan => write!(f, "TAN"),
            MathOpKind::Asin => write!(f, "ASIN"),
            MathOpKind::Acos => write!(f, "ACOS"),
            MathOpKind::Atan => write!(f, "ATAN"),
            MathOpKind::Atan2 => write!(f, "ATAN2"),
            MathOpKind::Sqrt => write!(f, "SQRT"),
            MathOpKind::Pow => write!(f, "POW"),
            MathOpKind::Floor => write!(f, "FLOOR"),
            MathOpKind::Ceil => write!(f, "CEIL"),
            MathOpKind::Round => write!(f, "ROUND"),
            MathOpKind::Abs => write!(f, "ABS"),
            MathOpKind::Exp => write!(f, "EXP"),
            MathOpKind::Ln => write!(f, "LN"),
            MathOpKind::Min => write!(f, "MIN"),
            MathOpKind::Max => write!(f, "MAX"),
            MathOpKind::Clamp => write!(f, "CLAMP"),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TimeOpKind {
    NowMs,
    NowIso,
    SleepMs,
}

impl fmt::Display for TimeOpKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            TimeOpKind::NowMs => write!(f, "NOW_MS"),
            TimeOpKind::NowIso => write!(f, "NOW_ISO"),
            TimeOpKind::SleepMs => write!(f, "SLEEP_MS"),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FfiOpKind {
    Null,
    IsNull,
    ToInt,
    FromInt,
    DlOpen,
    DlSym,
    DlClose,
    BytesPtr,
    BytesFromPtr,
    Alloc,
    Free,
    ReadI64,
    WriteI64,
    ReadF32,
    WriteF32,
    ReadU32,
    WriteU32,
    ReadU8,
    WriteU8,
    ReadPtr,
    WritePtr,
}

impl fmt::Display for FfiOpKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            FfiOpKind::Null => write!(f, "NULL"),
            FfiOpKind::IsNull => write!(f, "IS_NULL"),
            FfiOpKind::ToInt => write!(f, "TO_INT"),
            FfiOpKind::FromInt => write!(f, "FROM_INT"),
            FfiOpKind::DlOpen => write!(f, "DLOPEN"),
            FfiOpKind::DlSym => write!(f, "DLSYM"),
            FfiOpKind::DlClose => write!(f, "DLCLOSE"),
            FfiOpKind::BytesPtr => write!(f, "BYTES_PTR"),
            FfiOpKind::BytesFromPtr => write!(f, "BYTES_FROM_PTR"),
            FfiOpKind::Alloc => write!(f, "ALLOC"),
            FfiOpKind::Free => write!(f, "FREE"),
            FfiOpKind::ReadI64 => write!(f, "READ_I64"),
            FfiOpKind::WriteI64 => write!(f, "WRITE_I64"),
            FfiOpKind::ReadF32 => write!(f, "READ_F32"),
            FfiOpKind::WriteF32 => write!(f, "WRITE_F32"),
            FfiOpKind::ReadU32 => write!(f, "READ_U32"),
            FfiOpKind::WriteU32 => write!(f, "WRITE_U32"),
            FfiOpKind::ReadU8 => write!(f, "READ_U8"),
            FfiOpKind::WriteU8 => write!(f, "WRITE_U8"),
            FfiOpKind::ReadPtr => write!(f, "READ_PTR"),
            FfiOpKind::WritePtr => write!(f, "WRITE_PTR"),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CryptoOpKind {
    Sha256,
    Keccak256,
    Sha1,
    HmacSha256,
    JwtSign,
    JwtVerify,
    AesGcmEncrypt,
    AesGcmDecrypt,
    AesCbcEncrypt,
    AesCbcDecrypt,
    AesCfb8Encrypt,
    AesCfb8Decrypt,
    HkdfSha256,
    Blake2b,
    HmacSha256Bytes,
    Sha256Bytes,
    Pbkdf2Sha256,
    Scrypt,
    Argon2id,
    P256Keypair,
    P256Sign,
    P256Verify,
    P256Ecdh,
    P256PubValid,
    X25519Keypair,
    X25519Dh,
    CtEq,
    RandomHex,
    Uuid4,
}

impl fmt::Display for CryptoOpKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            CryptoOpKind::Sha256 => write!(f, "SHA256"),
            CryptoOpKind::Keccak256 => write!(f, "KECCAK256"),
            CryptoOpKind::Sha1 => write!(f, "SHA1"),
            CryptoOpKind::HmacSha256 => write!(f, "HMAC_SHA256"),
            CryptoOpKind::JwtSign => write!(f, "JWT_SIGN"),
            CryptoOpKind::JwtVerify => write!(f, "JWT_VERIFY"),
            CryptoOpKind::AesGcmEncrypt => write!(f, "AES_GCM_ENCRYPT"),
            CryptoOpKind::AesGcmDecrypt => write!(f, "AES_GCM_DECRYPT"),
            CryptoOpKind::AesCbcEncrypt => write!(f, "AES_CBC_ENCRYPT"),
            CryptoOpKind::AesCbcDecrypt => write!(f, "AES_CBC_DECRYPT"),
            CryptoOpKind::AesCfb8Encrypt => write!(f, "AES_CFB8_ENCRYPT"),
            CryptoOpKind::AesCfb8Decrypt => write!(f, "AES_CFB8_DECRYPT"),
            CryptoOpKind::HkdfSha256 => write!(f, "HKDF_SHA256"),
            CryptoOpKind::Blake2b => write!(f, "BLAKE2B"),
            CryptoOpKind::HmacSha256Bytes => write!(f, "HMAC_SHA256_BYTES"),
            CryptoOpKind::Sha256Bytes => write!(f, "SHA256_BYTES"),
            CryptoOpKind::Pbkdf2Sha256 => write!(f, "PBKDF2_SHA256"),
            CryptoOpKind::Scrypt => write!(f, "SCRYPT"),
            CryptoOpKind::Argon2id => write!(f, "ARGON2ID"),
            CryptoOpKind::P256Keypair => write!(f, "P256_KEYPAIR"),
            CryptoOpKind::P256Sign => write!(f, "P256_SIGN"),
            CryptoOpKind::P256Verify => write!(f, "P256_VERIFY"),
            CryptoOpKind::P256Ecdh => write!(f, "P256_ECDH"),
            CryptoOpKind::P256PubValid => write!(f, "P256_PUB_VALID"),
            CryptoOpKind::X25519Keypair => write!(f, "X25519_KEYPAIR"),
            CryptoOpKind::X25519Dh => write!(f, "X25519_DH"),
            CryptoOpKind::CtEq => write!(f, "CT_EQ"),
            CryptoOpKind::RandomHex => write!(f, "RANDOM_HEX"),
            CryptoOpKind::Uuid4 => write!(f, "UUID4"),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConfigFormat {
    Toml,
    Yaml,
}

impl fmt::Display for ConfigFormat {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ConfigFormat::Toml => write!(f, "TOML"),
            ConfigFormat::Yaml => write!(f, "YAML"),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RegexOpKind {
    IsMatch,
    Find,
    FindAll,
    Replace,
    Captures,
}

impl fmt::Display for RegexOpKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            RegexOpKind::IsMatch => write!(f, "IS_MATCH"),
            RegexOpKind::Find => write!(f, "FIND"),
            RegexOpKind::FindAll => write!(f, "FIND_ALL"),
            RegexOpKind::Replace => write!(f, "REPLACE"),
            RegexOpKind::Captures => write!(f, "CAPTURES"),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChildProcOpKind {
    Pid,
    IsAlive,
    Write,
    WriteLine,
    CloseStdin,
    ReadLine,
    ReadStderrLine,
    TryReadLine,
    Wait,
    Kill,
}

impl fmt::Display for ChildProcOpKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ChildProcOpKind::Pid => write!(f, "PID"),
            ChildProcOpKind::IsAlive => write!(f, "IS_ALIVE"),
            ChildProcOpKind::Write => write!(f, "WRITE"),
            ChildProcOpKind::WriteLine => write!(f, "WRITE_LINE"),
            ChildProcOpKind::CloseStdin => write!(f, "CLOSE_STDIN"),
            ChildProcOpKind::ReadLine => write!(f, "READ_LINE"),
            ChildProcOpKind::ReadStderrLine => write!(f, "READ_STDERR_LINE"),
            ChildProcOpKind::TryReadLine => write!(f, "TRY_READ_LINE"),
            ChildProcOpKind::Wait => write!(f, "WAIT"),
            ChildProcOpKind::Kill => write!(f, "KILL"),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HttpBinaryOpKind {
    Download,
    GetBytes,
    PostBytes,
    MultipartEncode,
    MultipartParse,
    Sse,
    RequestEx,
    ParseCookies,
    CookieHeader,
}

impl fmt::Display for HttpBinaryOpKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            HttpBinaryOpKind::Download => write!(f, "DOWNLOAD"),
            HttpBinaryOpKind::GetBytes => write!(f, "GET_BYTES"),
            HttpBinaryOpKind::PostBytes => write!(f, "POST_BYTES"),
            HttpBinaryOpKind::MultipartEncode => write!(f, "MULTIPART_ENCODE"),
            HttpBinaryOpKind::MultipartParse => write!(f, "MULTIPART_PARSE"),
            HttpBinaryOpKind::Sse => write!(f, "SSE"),
            HttpBinaryOpKind::RequestEx => write!(f, "REQUEST_EX"),
            HttpBinaryOpKind::ParseCookies => write!(f, "PARSE_COOKIES"),
            HttpBinaryOpKind::CookieHeader => write!(f, "COOKIE_HEADER"),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ArchiveOpKind {
    GzipCompress,
    GzipDecompress,
    ZipCreate,
    ZipExtract,
    ZipList,
}

impl fmt::Display for ArchiveOpKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ArchiveOpKind::GzipCompress => write!(f, "GZIP_COMPRESS"),
            ArchiveOpKind::GzipDecompress => write!(f, "GZIP_DECOMPRESS"),
            ArchiveOpKind::ZipCreate => write!(f, "ZIP_CREATE"),
            ArchiveOpKind::ZipExtract => write!(f, "ZIP_EXTRACT"),
            ArchiveOpKind::ZipList => write!(f, "ZIP_LIST"),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DbOpKind {
    Exec,
    ExecParams,
    TryExec,
    TryExecParams,
    Query,
    QueryParams,
    PutVec,
    GetVec,
    LoadVecs,
    LoadVecsByKeys,
    VecKeys,
    DeleteVec,
}

impl fmt::Display for DbOpKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            DbOpKind::Exec => write!(f, "EXEC"),
            DbOpKind::ExecParams => write!(f, "EXEC_PARAMS"),
            DbOpKind::TryExec => write!(f, "TRY_EXEC"),
            DbOpKind::TryExecParams => write!(f, "TRY_EXEC_PARAMS"),
            DbOpKind::Query => write!(f, "QUERY"),
            DbOpKind::QueryParams => write!(f, "QUERY_PARAMS"),
            DbOpKind::PutVec => write!(f, "PUT_VEC"),
            DbOpKind::GetVec => write!(f, "GET_VEC"),
            DbOpKind::LoadVecs => write!(f, "LOAD_VECS"),
            DbOpKind::LoadVecsByKeys => write!(f, "LOAD_VECS_BY_KEYS"),
            DbOpKind::VecKeys => write!(f, "VEC_KEYS"),
            DbOpKind::DeleteVec => write!(f, "DELETE_VEC"),
        }
    }
}

#[derive(Debug, Clone)]
pub struct IrSchema {
    pub name: String,
    pub fields: Vec<(String, IrType)>,
}

#[derive(Debug, Clone)]
pub struct IrEnum {
    pub name: String,
    pub variants: Vec<(String, Vec<IrType>)>,
}

#[derive(Debug, Clone)]
pub struct IrVar {
    pub id: VarId,
    pub name: String,
    pub ty: IrType,
}

#[derive(Debug, Clone)]
pub struct IrFn {
    pub name: String,
    pub mut_self: bool,
    pub params: Vec<(VarId, IrType)>,
    pub locals: Vec<IrVar>,
    pub ret_ty: IrType,
    pub instrs: Vec<IrInstr>,
    pub instr_spans: Vec<Option<Span>>,
    pub num_regs: usize,
    pub is_closure: bool,
    pub closure_captures: Vec<(VarId, IrType)>,
}

#[derive(Debug, Clone)]
pub struct IrExternFn {
    pub name: String,
    pub params: Vec<IrType>,
    pub ret_ty: IrType,
}

#[derive(Debug, Clone)]
pub struct IrProgram {
    pub schemas: Vec<IrSchema>,
    pub enums: Vec<IrEnum>,
    pub extern_fns: Vec<IrExternFn>,
    pub functions: Vec<IrFn>,
}

#[derive(Debug, Clone)]
pub enum IrInstr {
    ArenaMark {
        id: usize,
        region: ArenaRegion,
    },
    ArenaReset {
        id: usize,
        region: ArenaRegion,
    },
    PromoteTensor {
        dst: Reg,
        src: Reg,
    },
    PromoteStr {
        dst: Reg,
        src: Reg,
    },
    ConstInt {
        dst: Reg,
        val: i64,
    },
    ConstFloat {
        dst: Reg,
        val: f32,
    },
    ConstF64 {
        dst: Reg,
        val: f64,
    },
    ConstBool {
        dst: Reg,
        val: bool,
    },
    ConstStr {
        dst: Reg,
        val: String,
    },
    LoadVar {
        dst: Reg,
        var: VarId,
        ty: IrType,
    },
    StoreVar {
        var: VarId,
        src: Reg,
        ty: IrType,
    },
    Unary {
        dst: Reg,
        op: UnaryOp,
        src: Reg,
        ty: IrType,
        region: ArenaRegion,
    },
    Binary {
        dst: Reg,
        op: BinaryOp,
        lhs: Reg,
        rhs: Reg,
        lhs_ty: IrType,
        rhs_ty: IrType,
        out_ty: IrType,
        region: ArenaRegion,
    },
    TensorZeros {
        dst: Reg,
        dims: Vec<Reg>,
        region: ArenaRegion,
    },
    TensorOnes {
        dst: Reg,
        dims: Vec<Reg>,
        region: ArenaRegion,
    },
    TensorRand {
        dst: Reg,
        dims: Vec<Reg>,
        region: ArenaRegion,
    },
    TensorRelu {
        dst: Reg,
        src: Reg,
        region: ArenaRegion,
    },
    TensorTranspose {
        dst: Reg,
        src: Reg,
        region: ArenaRegion,
    },
    TensorReshape {
        dst: Reg,
        src: Reg,
        dims: Vec<Reg>,
        region: ArenaRegion,
    },
    TensorPermute {
        dst: Reg,
        src: Reg,
        axes: Vec<Reg>,
        region: ArenaRegion,
    },
    TensorConcat {
        dst: Reg,
        a: Reg,
        b: Reg,
        axis: Reg,
        region: ArenaRegion,
    },
    TensorSplit {
        dst: Reg,
        src: Reg,
        axis: Reg,
        chunks: Reg,
        region: ArenaRegion,
    },
    TensorExp {
        dst: Reg,
        src: Reg,
        region: ArenaRegion,
    },
    TensorLog {
        dst: Reg,
        src: Reg,
        region: ArenaRegion,
    },
    TensorSigmoid {
        dst: Reg,
        src: Reg,
        region: ArenaRegion,
    },
    TensorTanh {
        dst: Reg,
        src: Reg,
        region: ArenaRegion,
    },
    TensorSoftmax {
        dst: Reg,
        src: Reg,
        region: ArenaRegion,
    },
    TensorSilu {
        dst: Reg,
        src: Reg,
        region: ArenaRegion,
    },
    GpuMatmulFused {
        dst: Reg,
        lhs: Reg,
        rhs: Reg,
        bias: Option<Reg>,
        act: GpuActivation,
        region: ArenaRegion,
    },
    TensorRmsNorm {
        dst: Reg,
        x: Reg,
        weight: Reg,
        eps: Reg,
        region: ArenaRegion,
    },
    TensorEmbed {
        dst: Reg,
        table: Reg,
        id: Reg,
        region: ArenaRegion,
    },
    TensorRope {
        dst: Reg,
        x: Reg,
        pos: Reg,
        theta: Reg,
        region: ArenaRegion,
    },
    TensorCacheWrite {
        dst: Reg,
        cache: Reg,
        pos: Reg,
        row: Reg,
        region: ArenaRegion,
    },
    TensorKvAttention {
        dst: Reg,
        q: Reg,
        k_cache: Reg,
        v_cache: Reg,
        kv_len: Reg,
        region: ArenaRegion,
    },
    TensorCausalAttention {
        dst: Reg,
        q: Reg,
        k: Reg,
        v: Reg,
        region: ArenaRegion,
    },
    TensorArgmax {
        dst: Reg,
        src: Reg,
    },
    TensorSum {
        dst: Reg,
        src: Reg,
    },
    TensorMean {
        dst: Reg,
        src: Reg,
    },
    TensorMseLoss {
        dst: Reg,
        pred: Reg,
        target: Reg,
    },
    TensorCrossEntropy {
        dst: Reg,
        logits: Reg,
        targets: Reg,
    },
    TensorShape {
        dst: Reg,
        src: Reg,
    },
    ShapeLen {
        dst: Reg,
        src: Reg,
    },
    ShapeIndex {
        dst: Reg,
        src: Reg,
        idx: Reg,
    },
    StrLen {
        dst: Reg,
        src: Reg,
    },
    EnvGet {
        dst: Reg,
        key: Reg,
        region: ArenaRegion,
    },
    EnvGetOr {
        dst: Reg,
        key: Reg,
        default: Reg,
        region: ArenaRegion,
    },
    GgufMeta {
        dst: Reg,
        path: Reg,
        key: Reg,
        region: ArenaRegion,
    },
    GgufLoad {
        dst: Reg,
        path: Reg,
        name: Reg,
        region: ArenaRegion,
    },
    GgufSave {
        path: Reg,
        name: Reg,
        tensor: Reg,
        quant: Option<Reg>,
    },
    GgufSetMeta {
        path: Reg,
        key: Reg,
        value: Reg,
    },
    TensorConst {
        dst: Reg,
        shape: Vec<usize>,
        data: Vec<f32>,
        region: ArenaRegion,
    },
    AutogradReset,
    AutogradTrack {
        dst: Reg,
        src: Reg,
        region: ArenaRegion,
    },
    AutogradDetach {
        dst: Reg,
        src: Reg,
        region: ArenaRegion,
    },
    AutogradBackward {
        loss: Reg,
    },
    AutogradGrad {
        dst: Reg,
        src: Reg,
        region: ArenaRegion,
    },
    AssertTensorShape {
        src: Reg,
        expected_dims: Vec<Option<usize>>,
    },
    Assert {
        cond: Reg,
        message: Option<Reg>,
    },
    AssertEq {
        lhs: Reg,
        rhs: Reg,
        lhs_ty: IrType,
        rhs_ty: IrType,
    },
    AssertNear {
        lhs: Reg,
        rhs: Reg,
        tol: Reg,
    },
    CastInt {
        dst: Reg,
        src: Reg,
        src_ty: IrType,
    },
    CastFloat {
        dst: Reg,
        src: Reg,
        src_ty: IrType,
    },
    CastF64 {
        dst: Reg,
        src: Reg,
        src_ty: IrType,
    },
    ToStr {
        dst: Reg,
        src: Reg,
        src_ty: IrType,
        region: ArenaRegion,
    },
    StructInit {
        dst: Reg,
        schema: String,
        fields: Vec<(String, Reg, IrType)>,
    },
    FieldGet {
        dst: Reg,
        obj: Reg,
        schema: String,
        field: String,
        ty: IrType,
    },
    FieldSet {
        var: VarId,
        root_schema: String,
        path: Vec<IrLValueStep>,
        val: Reg,
        ty: IrType,
    },
    ListNew {
        dst: Reg,
        elem_ty: IrType,
        items: Vec<Reg>,
    },
    ListLen {
        dst: Reg,
        src: Reg,
    },
    ListGet {
        dst: Reg,
        list: Reg,
        idx: Reg,
        elem_ty: IrType,
    },
    ListSet {
        var: VarId,
        path: Vec<IrLValueStep>,
        idx: Reg,
        val: Reg,
        elem_ty: IrType,
    },
    ListPush {
        var: VarId,
        path: Vec<IrLValueStep>,
        val: Reg,
        elem_ty: IrType,
    },
    ListAppend {
        dst: Reg,
        list: Reg,
        val: Reg,
        elem_ty: IrType,
    },
    ShapeToList {
        dst: Reg,
        src: Reg,
    },
    StrOp {
        dst: Reg,
        op: StrOpKind,
        args: Vec<Reg>,
        out_ty: IrType,
        region: ArenaRegion,
    },
    MapNew {
        dst: Reg,
        key_ty: IrType,
        val_ty: IrType,
        entries: Vec<(Reg, Reg)>,
    },
    MapLen {
        dst: Reg,
        src: Reg,
    },
    MapGet {
        dst: Reg,
        map: Reg,
        key: Reg,
        key_ty: IrType,
        val_ty: IrType,
    },
    MapGetOr {
        dst: Reg,
        map: Reg,
        key: Reg,
        default: Reg,
        key_ty: IrType,
        val_ty: IrType,
    },
    MapHas {
        dst: Reg,
        map: Reg,
        key: Reg,
        key_ty: IrType,
    },
    MapSet {
        var: VarId,
        path: Vec<IrLValueStep>,
        key: Reg,
        val: Reg,
        key_ty: IrType,
        val_ty: IrType,
    },
    MapRemove {
        dst: Reg,
        var: VarId,
        path: Vec<IrLValueStep>,
        key: Reg,
        key_ty: IrType,
        val_ty: IrType,
    },
    MapKeys {
        dst: Reg,
        map: Reg,
        key_ty: IrType,
    },
    MapValues {
        dst: Reg,
        map: Reg,
        val_ty: IrType,
    },
    FsOp {
        dst: Reg,
        op: FsOpKind,
        args: Vec<Reg>,
        out_ty: IrType,
        region: ArenaRegion,
    },
    TermOp {
        dst: Reg,
        op: TermOpKind,
        args: Vec<Reg>,
        out_ty: IrType,
        region: ArenaRegion,
    },
    PtyOp {
        dst: Reg,
        op: PtyOpKind,
        args: Vec<Reg>,
        out_ty: IrType,
        region: ArenaRegion,
    },
    SysAiOp {
        dst: Reg,
        op: SysAiOpKind,
        args: Vec<Reg>,
        out_ty: IrType,
        region: ArenaRegion,
    },
    OsArgs {
        dst: Reg,
    },
    OsExit {
        code: Reg,
    },
    OsPid {
        dst: Reg,
    },
    OsChmod {
        path: Reg,
        mode: Reg,
    },
    OsSignalChan {
        dst: Reg,
        signals: Reg,
        region: ArenaRegion,
    },
    ProcRun {
        dst: Reg,
        cmd: Reg,
        args: Reg,
        env: Option<Reg>,
        region: ArenaRegion,
    },
    ProcSpawn {
        dst: Reg,
        cmd: Reg,
        args: Reg,
        env: Option<Reg>,
        region: ArenaRegion,
    },
    ChildProcOp {
        dst: Reg,
        proc: Reg,
        op: ChildProcOpKind,
        arg: Option<Reg>,
        out_ty: IrType,
        region: ArenaRegion,
    },
    Eprint {
        src: Reg,
        ty: IrType,
    },
    IoReadLine {
        dst: Reg,
        region: ArenaRegion,
    },
    IoReadExact {
        dst: Reg,
        len: Reg,
        region: ArenaRegion,
    },
    IoWriteBytes {
        dst: Reg,
        data: Reg,
    },
    OptionSome {
        dst: Reg,
        val: Reg,
        inner_ty: IrType,
    },
    OptionNone {
        dst: Reg,
        inner_ty: IrType,
    },
    ResultOk {
        dst: Reg,
        val: Reg,
        ok_ty: IrType,
        err_ty: IrType,
    },
    ResultErr {
        dst: Reg,
        val: Reg,
        ok_ty: IrType,
        err_ty: IrType,
    },
    EnumInit {
        dst: Reg,
        enum_name: String,
        tag: usize,
        fields: Vec<(Reg, IrType)>,
    },
    SumTag {
        dst: Reg,
        src: Reg,
        sum_ty: IrType,
    },
    SumField {
        dst: Reg,
        src: Reg,
        sum_ty: IrType,
        tag: usize,
        field_idx: usize,
        field_ty: IrType,
    },
    Call {
        dst: Reg,
        func: String,
        args: Vec<(Reg, IrType)>,
        ret_ty: IrType,
        region: ArenaRegion,
    },
    MakeClosure {
        dst: Reg,
        fn_name: String,
        captures: Vec<(Reg, IrType)>,
        fn_ty: IrType,
    },
    CallClosure {
        dst: Reg,
        callee: Reg,
        args: Vec<(Reg, IrType)>,
        ret_ty: IrType,
    },
    CallMutSelf {
        dst: Reg,
        func: String,
        target_var: VarId,
        target_path: Vec<IrLValueStep>,
        target_ty: IrType,
        args: Vec<(Reg, IrType)>,
        ret_ty: IrType,
        region: ArenaRegion,
    },
    ExternCall {
        dst: Reg,
        func: String,
        args: Vec<(Reg, IrType)>,
        ret_ty: IrType,
    },
    FfiOp {
        dst: Reg,
        op: FfiOpKind,
        arg: Option<Reg>,
        arg2: Option<Reg>,
        arg3: Option<Reg>,
    },
    FfiCallback {
        dst: Reg,
        func: String,
        params: Vec<IrType>,
        ret_ty: IrType,
    },
    TimeOp {
        dst: Reg,
        op: TimeOpKind,
        args: Vec<Reg>,
        out_ty: IrType,
        region: ArenaRegion,
    },
    MathOp {
        dst: Reg,
        op: MathOpKind,
        args: Vec<Reg>,
        out_ty: IrType,
        region: ArenaRegion,
    },
    CryptoOp {
        dst: Reg,
        op: CryptoOpKind,
        args: Vec<Reg>,
        out_ty: IrType,
        region: ArenaRegion,
    },
    RegexOp {
        dst: Reg,
        op: RegexOpKind,
        args: Vec<Reg>,
        out_ty: IrType,
        region: ArenaRegion,
    },
    ArchiveOp {
        dst: Reg,
        op: ArchiveOpKind,
        arg: Reg,
        out_ty: IrType,
        region: ArenaRegion,
    },
    HttpQueryParam {
        dst: Reg,
        query: Reg,
        key: Reg,
        region: ArenaRegion,
    },
    HttpBinaryOp {
        dst: Reg,
        op: HttpBinaryOpKind,
        args: Vec<Reg>,
        out_ty: IrType,
        region: ArenaRegion,
    },
    TensorCosineSim {
        dst: Reg,
        a: Reg,
        b: Reg,
        out_ty: IrType,
        region: ArenaRegion,
    },
    TensorL2Norm {
        dst: Reg,
        src: Reg,
        out_ty: IrType,
        region: ArenaRegion,
    },
    TensorTopk {
        dst: Reg,
        scores: Reg,
        k: Reg,
        region: ArenaRegion,
    },
    JsonStringify {
        dst: Reg,
        src: Reg,
        src_ty: IrType,
        region: ArenaRegion,
    },
    ConfigToJson {
        dst: Reg,
        format: ConfigFormat,
        raw: Reg,
        region: ArenaRegion,
    },
    JsonParse {
        dst: Reg,
        raw: Reg,
        target_ty: IrType,
        expected_dims: Vec<i64>,
        /// `json.try_parse`: `dst` is `Result[target_ty, str]` and a bad document is an `Err`, not a fatal error.
        try_mode: bool,
        region: ArenaRegion,
    },
    DbOp {
        dst: Reg,
        op: DbOpKind,
        args: Vec<Reg>,
        schema: Option<String>,
        out_ty: IrType,
        region: ArenaRegion,
    },
    TensorIndex {
        dst: Reg,
        src: Reg,
        idx: Reg,
    },
    HttpHeaderGet {
        dst: Reg,
        src: Reg,
        is_response: bool,
        all: bool,
        name: Reg,
        region: ArenaRegion,
    },
    HttpMakeResponse {
        dst: Reg,
        status: Reg,
        content_type: Option<Reg>,
        body: Reg,
        body_json_ty: Option<IrType>,
        headers: Option<Reg>,
        region: ArenaRegion,
    },
    HttpSseResponse {
        dst: Reg,
        events: Reg,
        status: Option<Reg>,
        headers: Option<Reg>,
        region: ArenaRegion,
    },
    HttpServe {
        addr: Reg,
        handler_fn: String,
        workers: Option<Reg>,
    },
    McpRegisterTool {
        name: Reg,
        description: Reg,
        handler_fn: String,
        input_schema: Option<String>,
        input_json_schema: String,
        ret_ty: IrType,
    },
    McpDispatchJsonrpc {
        dst: Reg,
        body: Reg,
        server_name: Reg,
        server_version: Reg,
        region: ArenaRegion,
    },
    McpServeStdio {
        server_name: Reg,
        server_version: Reg,
    },
    McpServeHttp {
        addr: Reg,
        server_name: Reg,
        server_version: Reg,
        workers: Option<Reg>,
    },
    Spawn {
        dst: Reg,
        func_name: String,
        args: Vec<Reg>,
        arg_tys: Vec<IrType>,
        ret_ty: IrType,
    },
    Join {
        dst: Reg,
        task: Reg,
        ret_ty: IrType,
    },
    ChanNew {
        dst: Reg,
        elem_ty: IrType,
        cap: Option<Reg>,
    },
    ChanSend {
        dst: Reg,
        chan: Reg,
        val: Reg,
        elem_ty: IrType,
        try_only: bool,
    },
    ChanRecv {
        dst: Reg,
        chan: Reg,
        elem_ty: IrType,
        timeout_ms: Option<Reg>,
        try_only: bool,
    },
    ChanClose {
        chan: Reg,
    },
    ChanIsClosed {
        dst: Reg,
        chan: Reg,
    },
    ChanLen {
        dst: Reg,
        chan: Reg,
    },
    MutexNew {
        dst: Reg,
        init: Reg,
        elem_ty: IrType,
    },
    MutexOp {
        dst: Reg,
        mutex: Reg,
        op: MutexOpKind,
        arg: Option<Reg>,
        elem_ty: IrType,
    },
    RwLockNew {
        dst: Reg,
        init: Reg,
        elem_ty: IrType,
    },
    RwLockOp {
        dst: Reg,
        rwlock: Reg,
        op: RwLockOpKind,
        arg: Option<Reg>,
        elem_ty: IrType,
    },
    AtomicNew {
        dst: Reg,
        init: Reg,
        kind: AtomicKind,
    },
    AtomicOp {
        dst: Reg,
        atomic: Reg,
        op: AtomicOpKind,
        arg: Option<Reg>,
        arg2: Option<Reg>,
        kind: AtomicKind,
    },
    SelectWait {
        winner_dst: Reg,
        arms: Vec<IrSelectArm>,
    },
    UnixListen {
        dst: Reg,
        path: Reg,
        mode: Option<Reg>,
    },
    UnixConnect {
        dst: Reg,
        path: Reg,
    },
    UnixOp {
        dst: Reg,
        target: Reg,
        op: UnixOpKind,
        arg: Option<Reg>,
        out_ty: IrType,
        region: ArenaRegion,
    },
    NetOp {
        dst: Reg,
        op: NetOpKind,
        args: Vec<Reg>,
        out_ty: IrType,
        region: ArenaRegion,
    },
    HttpClientRequest {
        dst: Reg,
        method: Reg,
        url: Reg,
        headers: Option<Reg>,
        body: Option<Reg>,
        timeout_ms: Option<Reg>,
        check_status: bool,
        return_response: bool,
        auto_json_ct: bool,
        region: ArenaRegion,
    },
    BytesOp {
        dst: Reg,
        op: BytesOpKind,
        args: Vec<Reg>,
        out_ty: IrType,
        region: ArenaRegion,
    },
    BytesSet {
        var: VarId,
        path: Vec<IrLValueStep>,
        idx: Reg,
        val: Reg,
    },
    BytesMutOp {
        var: VarId,
        path: Vec<IrLValueStep>,
        op: BytesMutOpKind,
        arg: Option<Reg>,
    },
    Print {
        src: Reg,
        ty: IrType,
    },
    LoopStart {
        id: usize,
        header: LabelId,
        cont: LabelId,
        exit: LabelId,
    },
    LoopEnd {
        id: usize,
    },
    Label(LabelId),
    Jump(LabelId),
    JumpIfFalse {
        cond: Reg,
        target: LabelId,
    },
    Return(Option<(Reg, IrType)>),
    PushDefer(LabelId),
    PopDefer,
    HandlerEnd,
}

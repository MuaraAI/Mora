// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 MuaraAI

//! Pure-Rust RFC 6455 WebSocket handshake & framing helpers.

use tokio::io::{AsyncReadExt, AsyncWriteExt};

const WS_GUID: &str = "258EAFA5-E914-47DA-95CA-C5AB0DC85B11";

pub fn sha1_raw(msg: &[u8]) -> [u8; 20] {
    let mut h0: u32 = 0x67452301;
    let mut h1: u32 = 0xEFCDAB89;
    let mut h2: u32 = 0x98BADCFE;
    let mut h3: u32 = 0x10325476;
    let mut h4: u32 = 0xC3D2E1F0;

    let mut data = msg.to_vec();
    let bit_len = (msg.len() as u64) * 8;
    data.push(0x80);
    while (data.len() % 64) != 56 {
        data.push(0);
    }
    data.extend_from_slice(&bit_len.to_be_bytes());

    for chunk in data.as_chunks::<64>().0 {
        let mut w = [0u32; 80];
        for (i, wc) in chunk.as_chunks::<4>().0.iter().enumerate() {
            w[i] = u32::from_be_bytes(*wc);
        }
        for i in 16..80 {
            w[i] = (w[i - 3] ^ w[i - 8] ^ w[i - 14] ^ w[i - 16]).rotate_left(1);
        }
        let (mut a, mut b, mut c, mut d, mut e) = (h0, h1, h2, h3, h4);
        for (i, &wi) in w.iter().enumerate() {
            let (f, k) = match i {
                0..=19 => ((b & c) | ((!b) & d), 0x5A827999u32),
                20..=39 => (b ^ c ^ d, 0x6ED9EBA1u32),
                40..=59 => ((b & c) | (b & d) | (c & d), 0x8F1BBCDCu32),
                _ => (b ^ c ^ d, 0xCA62C1D6u32),
            };
            let temp = a
                .rotate_left(5)
                .wrapping_add(f)
                .wrapping_add(e)
                .wrapping_add(k)
                .wrapping_add(wi);
            e = d;
            d = c;
            c = b.rotate_left(30);
            b = a;
            a = temp;
        }
        h0 = h0.wrapping_add(a);
        h1 = h1.wrapping_add(b);
        h2 = h2.wrapping_add(c);
        h3 = h3.wrapping_add(d);
        h4 = h4.wrapping_add(e);
    }
    let mut out = [0u8; 20];
    out[0..4].copy_from_slice(&h0.to_be_bytes());
    out[4..8].copy_from_slice(&h1.to_be_bytes());
    out[8..12].copy_from_slice(&h2.to_be_bytes());
    out[12..16].copy_from_slice(&h3.to_be_bytes());
    out[16..20].copy_from_slice(&h4.to_be_bytes());
    out
}

pub fn base64_encode(bytes: &[u8]) -> String {
    const TBL: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    let mut i = 0;
    while i + 3 <= bytes.len() {
        let n = ((bytes[i] as u32) << 16) | ((bytes[i + 1] as u32) << 8) | (bytes[i + 2] as u32);
        out.push(TBL[((n >> 18) & 63) as usize] as char);
        out.push(TBL[((n >> 12) & 63) as usize] as char);
        out.push(TBL[((n >> 6) & 63) as usize] as char);
        out.push(TBL[(n & 63) as usize] as char);
        i += 3;
    }
    match bytes.len() - i {
        1 => {
            let n = (bytes[i] as u32) << 16;
            out.push(TBL[((n >> 18) & 63) as usize] as char);
            out.push(TBL[((n >> 12) & 63) as usize] as char);
            out.push('=');
            out.push('=');
        }
        2 => {
            let n = ((bytes[i] as u32) << 16) | ((bytes[i + 1] as u32) << 8);
            out.push(TBL[((n >> 18) & 63) as usize] as char);
            out.push(TBL[((n >> 12) & 63) as usize] as char);
            out.push(TBL[((n >> 6) & 63) as usize] as char);
            out.push('=');
        }
        _ => {}
    }
    out
}

pub fn compute_accept_key(client_key: &str) -> String {
    let mut buf = Vec::with_capacity(client_key.len() + WS_GUID.len());
    buf.extend_from_slice(client_key.trim().as_bytes());
    buf.extend_from_slice(WS_GUID.as_bytes());
    base64_encode(&sha1_raw(&buf))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WsOpcode {
    Cont = 0x0,
    Text = 0x1,
    Binary = 0x2,
    Close = 0x8,
    Ping = 0x9,
    Pong = 0xA,
}

impl WsOpcode {
    pub fn from_u8(v: u8) -> Option<Self> {
        match v & 0x0F {
            0x0 => Some(WsOpcode::Cont),
            0x1 => Some(WsOpcode::Text),
            0x2 => Some(WsOpcode::Binary),
            0x8 => Some(WsOpcode::Close),
            0x9 => Some(WsOpcode::Ping),
            0xA => Some(WsOpcode::Pong),
            _ => None,
        }
    }
}

pub fn encode_frame(opcode: WsOpcode, payload: &[u8], masked: bool, mask_key: [u8; 4]) -> Vec<u8> {
    let mut out = Vec::with_capacity(payload.len() + 14);
    out.push(0x80u8 | (opcode as u8));
    let mask_bit = if masked { 0x80u8 } else { 0x00u8 };
    let len = payload.len();
    if len <= 125 {
        out.push(mask_bit | (len as u8));
    } else if len <= 65535 {
        out.push(mask_bit | 126u8);
        out.extend_from_slice(&(len as u16).to_be_bytes());
    } else {
        out.push(mask_bit | 127u8);
        out.extend_from_slice(&(len as u64).to_be_bytes());
    }
    if masked {
        out.extend_from_slice(&mask_key);
        for (i, &b) in payload.iter().enumerate() {
            out.push(b ^ mask_key[i % 4]);
        }
    } else {
        out.extend_from_slice(payload);
    }
    out
}

pub fn parse_ws_url(url: &str) -> Result<(String, String), String> {
    let rest = url
        .strip_prefix("ws://")
        .ok_or_else(|| format!("URL WebSocket harus diawali 'ws://': '{}'", url))?;
    let (host_port, path) = match rest.find('/') {
        Some(idx) => (&rest[..idx], &rest[idx..]),
        None => (rest, "/"),
    };
    let addr = if host_port.contains(':') {
        host_port.to_string()
    } else {
        format!("{}:80", host_port)
    };
    Ok((addr, path.to_string()))
}

pub async fn server_handshake<S>(stream: &mut S) -> Result<(), String>
where
    S: AsyncReadExt + AsyncWriteExt + Unpin,
{
    let mut buf = Vec::with_capacity(1024);
    let mut tmp = [0u8; 512];
    loop {
        let n = stream
            .read(&mut tmp)
            .await
            .map_err(|e| format!("gagal membaca handshake WS: {}", e))?;
        if n == 0 {
            return Err("EOF sebelum handshake WS selesai".to_string());
        }
        buf.extend_from_slice(&tmp[..n]);
        if buf.windows(4).any(|w| w == b"\r\n\r\n") {
            break;
        }
        if buf.len() > 65536 {
            return Err("header handshake WS terlalu besar".to_string());
        }
    }
    let req_str = String::from_utf8_lossy(&buf);
    let mut ws_key = None;
    for line in req_str.lines() {
        if let Some((k, v)) = line.split_once(':') {
            if k.trim().eq_ignore_ascii_case("sec-websocket-key") {
                ws_key = Some(v.trim().to_string());
                break;
            }
        }
    }
    let key = ws_key.ok_or_else(|| "header Sec-WebSocket-Key tidak ditemukan".to_string())?;
    let accept = compute_accept_key(&key);
    let resp = format!(
        "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: {}\r\n\r\n",
        accept
    );
    stream
        .write_all(resp.as_bytes())
        .await
        .map_err(|e| format!("gagal menulis 101 Switching Protocols: {}", e))?;
    stream
        .flush()
        .await
        .map_err(|e| format!("gagal flush 101 Switching Protocols: {}", e))?;
    Ok(())
}

pub async fn client_handshake<S>(
    stream: &mut S,
    host_hdr: &str,
    path: &str,
    extra_headers: &[(String, String)],
) -> Result<(), String>
where
    S: AsyncReadExt + AsyncWriteExt + Unpin,
{
    let nonce_seed = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0x123456789abcdef0);
    let mut raw_key = [0u8; 16];
    raw_key[..16].copy_from_slice(&nonce_seed.to_le_bytes());
    let key_b64 = base64_encode(&raw_key);
    let expected_accept = compute_accept_key(&key_b64);

    let mut req = format!(
        "GET {} HTTP/1.1\r\nHost: {}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: {}\r\nSec-WebSocket-Version: 13\r\n",
        path, host_hdr, key_b64
    );
    for (k, v) in extra_headers {
        req.push_str(k);
        req.push_str(": ");
        req.push_str(v);
        req.push_str("\r\n");
    }
    req.push_str("\r\n");
    stream
        .write_all(req.as_bytes())
        .await
        .map_err(|e| format!("gagal mengirim handshake WS client: {}", e))?;
    stream
        .flush()
        .await
        .map_err(|e| format!("gagal flush handshake WS client: {}", e))?;

    let mut buf = Vec::with_capacity(1024);
    let mut tmp = [0u8; 512];
    loop {
        let n = stream
            .read(&mut tmp)
            .await
            .map_err(|e| format!("gagal membaca response handshake WS: {}", e))?;
        if n == 0 {
            return Err("EOF saat menunggu 101 Switching Protocols".to_string());
        }
        buf.extend_from_slice(&tmp[..n]);
        if buf.windows(4).any(|w| w == b"\r\n\r\n") {
            break;
        }
        if buf.len() > 65536 {
            return Err("header response handshake WS terlalu besar".to_string());
        }
    }
    let resp_str = String::from_utf8_lossy(&buf);
    let first_line = resp_str.lines().next().unwrap_or("");
    if !first_line.contains(" 101 ") {
        return Err(format!("handshake WS ditolak: {}", first_line));
    }
    let mut got_accept = None;
    for line in resp_str.lines().skip(1) {
        if let Some((k, v)) = line.split_once(':') {
            if k.trim().eq_ignore_ascii_case("sec-websocket-accept") {
                got_accept = Some(v.trim().to_string());
                break;
            }
        }
    }
    if got_accept.as_deref() != Some(expected_accept.as_str()) {
        return Err("Sec-WebSocket-Accept tidak cocok".to_string());
    }
    Ok(())
}

pub async fn read_raw_frame<R: AsyncReadExt + Unpin>(
    rd: &mut R,
) -> Result<Option<(bool, WsOpcode, Vec<u8>)>, String> {
    let mut hdr = [0u8; 2];
    match rd.read_exact(&mut hdr).await {
        Ok(_) => {}
        Err(e) if e.kind() == std::io::ErrorKind::UnexpectedEof => return Ok(None),
        Err(e) => return Err(format!("gagal membaca header frame WS: {}", e)),
    }
    let fin = (hdr[0] & 0x80) != 0;
    let opcode = WsOpcode::from_u8(hdr[0])
        .ok_or_else(|| format!("opcode WS tidak dikenal: 0x{:02x}", hdr[0] & 0x0F))?;
    let masked = (hdr[1] & 0x80) != 0;
    let len7 = (hdr[1] & 0x7F) as u64;
    let payload_len: usize = if len7 <= 125 {
        len7 as usize
    } else if len7 == 126 {
        let mut ext = [0u8; 2];
        rd.read_exact(&mut ext)
            .await
            .map_err(|e| format!("gagal membaca panjang 16-bit WS: {}", e))?;
        u16::from_be_bytes(ext) as usize
    } else {
        let mut ext = [0u8; 8];
        rd.read_exact(&mut ext)
            .await
            .map_err(|e| format!("gagal membaca panjang 64-bit WS: {}", e))?;
        u64::from_be_bytes(ext) as usize
    };
    if payload_len > 64 * 1024 * 1024 {
        return Err(format!("payload frame WS terlalu besar: {} byte", payload_len));
    }
    let mask_key = if masked {
        let mut mk = [0u8; 4];
        rd.read_exact(&mut mk)
            .await
            .map_err(|e| format!("gagal membaca mask WS: {}", e))?;
        Some(mk)
    } else {
        None
    };
    let mut payload = vec![0u8; payload_len];
    if payload_len > 0 {
        rd.read_exact(&mut payload)
            .await
            .map_err(|e| format!("gagal membaca payload WS: {}", e))?;
    }
    if let Some(mk) = mask_key {
        for (i, b) in payload.iter_mut().enumerate() {
            *b ^= mk[i % 4];
        }
    }
    Ok(Some((fin, opcode, payload)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rfc_6455_accept_key_and_frame_roundtrip() {
        assert_eq!(
            compute_accept_key("dGhlIHNhbXBsZSBub25jZQ=="),
            "s3pPLMBiTxaQ9kYGzzhZRbK+xOo="
        );
        let frame = encode_frame(WsOpcode::Binary, b"\x00hi\xff", true, [0x12, 0x34, 0x56, 0x78]);
        assert_eq!(frame[0], 0x82);
        assert_eq!(frame[1], 0x84);
    }
}

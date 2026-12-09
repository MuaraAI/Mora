// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 MuaraAI

use std::collections::BTreeMap;
use std::net::{Ipv4Addr, Ipv6Addr};
use std::time::Duration;

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpStream, UdpSocket};

use crate::kdf::sha256_raw;

// ---------------------------------------------------------------------------
// URL parsing & percent-encoding (RFC 3986)
// ---------------------------------------------------------------------------

pub fn url_encode(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for b in input.as_bytes() {
        let unreserved = b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~');
        if unreserved {
            out.push(*b as char);
        } else {
            out.push('%');
            out.push(hex_upper(b >> 4));
            out.push(hex_upper(b & 0x0f));
        }
    }
    out
}

fn hex_upper(nibble: u8) -> char {
    match nibble {
        0..=9 => (b'0' + nibble) as char,
        10..=15 => (b'A' + (nibble - 10)) as char,
        _ => '0',
    }
}

pub fn url_decode(input: &str) -> Result<String, String> {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            if i + 2 >= bytes.len() {
                return Err("persen-encoding URL tidak lengkap di akhir string".to_string());
            }
            let hi = from_hex(bytes[i + 1])
                .ok_or_else(|| "karakter hex URL tidak valid".to_string())?;
            let lo = from_hex(bytes[i + 2])
                .ok_or_else(|| "karakter hex URL tidak valid".to_string())?;
            out.push((hi << 4) | lo);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(out).map_err(|e| format!("URL bukan UTF-8 valid setelah decode: {}", e))
}

fn from_hex(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

pub fn url_build_query(params: &BTreeMap<String, String>) -> String {
    params
        .iter()
        .map(|(k, v)| format!("{}={}", url_encode(k), url_encode(v)))
        .collect::<Vec<_>>()
        .join("&")
}

pub fn url_parse(raw: &str) -> Result<BTreeMap<String, String>, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("URL kosong tidak valid".to_string());
    }
    let Some(scheme_pos) = trimmed.find("://") else {
        return Err(format!("URL '{}' harus menyertakan scheme (mis. https://)", raw));
    };
    let scheme = &trimmed[..scheme_pos];
    if scheme.is_empty()
        || !scheme.as_bytes()[0].is_ascii_alphabetic()
        || !scheme
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'-' | b'.'))
    {
        return Err(format!("scheme URL '{}' tidak valid", scheme));
    }

    let after_scheme = &trimmed[scheme_pos + 3..];
    let (before_frag, fragment) = match after_scheme.split_once('#') {
        Some((b, f)) => (b, f),
        None => (after_scheme, ""),
    };
    let (before_query, query) = match before_frag.split_once('?') {
        Some((b, q)) => (b, q),
        None => (before_frag, ""),
    };
    let (authority, path) = match before_query.find('/') {
        Some(idx) => (&before_query[..idx], &before_query[idx..]),
        None => (before_query, ""),
    };
    if authority.is_empty() {
        return Err(format!("host URL kosong pada '{}'", raw));
    }

    let (userinfo, hostport) = match authority.rsplit_once('@') {
        Some((u, hp)) => (u, hp),
        None => ("", authority),
    };
    if hostport.is_empty() {
        return Err(format!("host URL kosong pada '{}'", raw));
    }

    let (host, port) = if hostport.starts_with('[') {
        let Some(end_bracket) = hostport.find(']') else {
            return Err(format!("host IPv6 tidak ditutup ']' pada '{}'", raw));
        };
        let h = &hostport[1..end_bracket];
        let rest = &hostport[end_bracket + 1..];
        let p = if rest.is_empty() {
            ""
        } else if let Some(stripped) = rest.strip_prefix(':') {
            stripped
        } else {
            return Err(format!("port IPv6 tidak valid pada '{}'", raw));
        };
        (h, p)
    } else if let Some((h, p)) = hostport.rsplit_once(':') {
        (h, p)
    } else {
        (hostport, "")
    };

    if host.is_empty() {
        return Err(format!("host URL kosong pada '{}'", raw));
    }
    if !port.is_empty() && port.parse::<u16>().is_err() {
        return Err(format!("port URL '{}' tidak valid", port));
    }

    let mut out = BTreeMap::new();
    out.insert("scheme".to_string(), scheme.to_ascii_lowercase());
    out.insert("userinfo".to_string(), userinfo.to_string());
    out.insert("host".to_string(), host.to_string());
    out.insert("port".to_string(), port.to_string());
    out.insert("path".to_string(), path.to_string());
    out.insert("query".to_string(), query.to_string());
    out.insert("fragment".to_string(), fragment.to_string());
    Ok(out)
}

// ---------------------------------------------------------------------------
// RFC 1035 DNS-over-UDP Lookup (A, AAAA, CNAME, TXT, MX, NS)
// ---------------------------------------------------------------------------

fn dns_qtype_code(rtype: &str) -> Result<u16, String> {
    match rtype.to_ascii_uppercase().as_str() {
        "A" => Ok(1),
        "NS" => Ok(2),
        "CNAME" => Ok(5),
        "MX" => Ok(15),
        "TXT" => Ok(16),
        "AAAA" => Ok(28),
        other => Err(format!(
            "tipe record DNS '{}' tidak didukung (pilih: A, AAAA, CNAME, TXT, MX, NS)",
            other
        )),
    }
}

pub fn build_dns_query(txid: u16, host: &str, qtype: u16) -> Result<Vec<u8>, String> {
    let mut pkt = Vec::with_capacity(64);
    pkt.extend_from_slice(&txid.to_be_bytes());
    pkt.extend_from_slice(&0x0100u16.to_be_bytes()); // standard query, RD=1
    pkt.extend_from_slice(&1u16.to_be_bytes()); // QDCOUNT=1
    pkt.extend_from_slice(&0u16.to_be_bytes()); // ANCOUNT=0
    pkt.extend_from_slice(&0u16.to_be_bytes()); // NSCOUNT=0
    pkt.extend_from_slice(&0u16.to_be_bytes()); // ARCOUNT=0

    let clean = host.trim_end_matches('.');
    if clean.is_empty() {
        return Err("nama host DNS kosong".to_string());
    }
    for label in clean.split('.') {
        let lb = label.as_bytes();
        if lb.is_empty() || lb.len() > 63 {
            return Err(format!("label DNS '{}' tidak valid", label));
        }
        pkt.push(lb.len() as u8);
        pkt.extend_from_slice(lb);
    }
    pkt.push(0); // root label
    pkt.extend_from_slice(&qtype.to_be_bytes());
    pkt.extend_from_slice(&1u16.to_be_bytes()); // QCLASS=IN
    Ok(pkt)
}

fn read_dns_name(pkt: &[u8], start: usize) -> Result<(String, usize), String> {
    let mut labels = Vec::new();
    let mut pos = start;
    let mut end_pos = None;
    let mut jumps = 0usize;

    loop {
        if pos >= pkt.len() {
            return Err("nama DNS terpotong".to_string());
        }
        let len = pkt[pos];
        if len & 0xC0 == 0xC0 {
            if pos + 1 >= pkt.len() {
                return Err("pointer kompresi DNS terpotong".to_string());
            }
            if end_pos.is_none() {
                end_pos = Some(pos + 2);
            }
            let offset = (((len & 0x3F) as usize) << 8) | (pkt[pos + 1] as usize);
            pos = offset;
            jumps += 1;
            if jumps > 16 {
                return Err("loop pointer kompresi DNS terdeteksi".to_string());
            }
        } else if len == 0 {
            if end_pos.is_none() {
                end_pos = Some(pos + 1);
            }
            break;
        } else {
            let l = len as usize;
            if pos + 1 + l > pkt.len() {
                return Err("label DNS melebihi batas paket".to_string());
            }
            let s = String::from_utf8_lossy(&pkt[pos + 1..pos + 1 + l]).into_owned();
            labels.push(s);
            pos += 1 + l;
        }
    }

    Ok((labels.join("."), end_pos.unwrap_or(pos)))
}

pub fn parse_dns_response(pkt: &[u8], expected_txid: u16, want_qtype: u16) -> Result<Vec<String>, String> {
    if pkt.len() < 12 {
        return Err("respons DNS terlalu pendek".to_string());
    }
    let txid = u16::from_be_bytes([pkt[0], pkt[1]]);
    if txid != expected_txid {
        return Err("transaction ID DNS tidak cocok".to_string());
    }
    let qdcount = u16::from_be_bytes([pkt[4], pkt[5]]) as usize;
    let ancount = u16::from_be_bytes([pkt[6], pkt[7]]) as usize;

    let mut pos = 12usize;
    for _ in 0..qdcount {
        let (_, next_pos) = read_dns_name(pkt, pos)?;
        pos = next_pos + 4;
        if pos > pkt.len() {
            return Err("question DNS terpotong".to_string());
        }
    }

    let mut results = Vec::new();
    for _ in 0..ancount {
        let (_, next_pos) = read_dns_name(pkt, pos)?;
        pos = next_pos;
        if pos + 10 > pkt.len() {
            return Err("resource record DNS terpotong".to_string());
        }
        let rtype = u16::from_be_bytes([pkt[pos], pkt[pos + 1]]);
        let rdlength = u16::from_be_bytes([pkt[pos + 8], pkt[pos + 9]]) as usize;
        pos += 10;
        if pos + rdlength > pkt.len() {
            return Err("rdata DNS terpotong".to_string());
        }
        let rdata = &pkt[pos..pos + rdlength];
        if rtype == want_qtype {
            match rtype {
                1 if rdata.len() == 4 => {
                    results.push(Ipv4Addr::new(rdata[0], rdata[1], rdata[2], rdata[3]).to_string());
                }
                28 if rdata.len() == 16 => {
                    let arr: [u8; 16] = rdata.try_into().unwrap();
                    results.push(Ipv6Addr::from(arr).to_string());
                }
                2 | 5 => {
                    let (name, _) = read_dns_name(pkt, pos)?;
                    results.push(name);
                }
                15 if rdata.len() >= 3 => {
                    let pref = u16::from_be_bytes([rdata[0], rdata[1]]);
                    let (exch, _) = read_dns_name(pkt, pos + 2)?;
                    results.push(format!("{} {}", pref, exch));
                }
                16 => {
                    let mut tp = 0usize;
                    let mut txt_parts = String::new();
                    while tp < rdata.len() {
                        let seg_len = rdata[tp] as usize;
                        tp += 1;
                        if tp + seg_len > rdata.len() {
                            break;
                        }
                        txt_parts.push_str(&String::from_utf8_lossy(&rdata[tp..tp + seg_len]));
                        tp += seg_len;
                    }
                    results.push(txt_parts);
                }
                _ => {}
            }
        }
        pos += rdlength;
    }
    Ok(results)
}

fn system_dns_servers() -> Vec<String> {
    let mut servers = Vec::new();
    if let Ok(content) = std::fs::read_to_string("/etc/resolv.conf") {
        for line in content.lines() {
            let trimmed = line.trim();
            if let Some(rest) = trimmed.strip_prefix("nameserver") {
                let ip = rest.trim();
                if !ip.is_empty() && !ip.starts_with('#') {
                    if ip.contains(':') {
                        servers.push(format!("[{}]:53", ip));
                    } else {
                        servers.push(format!("{}:53", ip));
                    }
                }
            }
        }
    }
    if servers.is_empty() {
        servers.push("1.1.1.1:53".to_string());
        servers.push("8.8.8.8:53".to_string());
    }
    servers
}

pub async fn dns_lookup(host: &str, rtype: &str) -> Result<Vec<String>, String> {
    let qtype = dns_qtype_code(rtype)?;
    let upper = rtype.to_ascii_uppercase();

    // For A / AAAA, try OS resolver first so /etc/hosts & localhost work offline too.
    if upper == "A" || upper == "AAAA" {
        if let Ok(addrs) = tokio::net::lookup_host((host, 0)).await {
            let mut out = Vec::new();
            for addr in addrs {
                match (&upper[..], addr.ip()) {
                    ("A", std::net::IpAddr::V4(v4)) => {
                        let s = v4.to_string();
                        if !out.contains(&s) {
                            out.push(s);
                        }
                    }
                    ("AAAA", std::net::IpAddr::V6(v6)) => {
                        let s = v6.to_string();
                        if !out.contains(&s) {
                            out.push(s);
                        }
                    }
                    _ => {}
                }
            }
            if !out.is_empty() {
                return Ok(out);
            }
        }
    }

    let txid = 0x4D52u16; // "MR"
    let query = build_dns_query(txid, host, qtype)?;
    let sock = UdpSocket::bind("0.0.0.0:0")
        .await
        .map_err(|e| format!("gagal bind UDP DNS socket: {}", e))?;

    let mut last_err = String::from("tidak ada server DNS yang merespons");
    for ns in system_dns_servers() {
        if let Err(e) = sock.send_to(&query, &ns).await {
            last_err = e.to_string();
            continue;
        }
        let mut buf = [0u8; 2048];
        match tokio::time::timeout(Duration::from_secs(4), sock.recv_from(&mut buf)).await {
            Ok(Ok((n, _))) => {
                return parse_dns_response(&buf[..n], txid, qtype);
            }
            Ok(Err(e)) => last_err = e.to_string(),
            Err(_) => last_err = format!("timeout DNS ke {}", ns),
        }
    }
    Err(last_err)
}

// ---------------------------------------------------------------------------
// TLS Handshake & X.509 Certificate Inspector (Zero external TLS crate)
// ---------------------------------------------------------------------------

pub fn build_tls_client_hello(sni: &str, alpn: &[String]) -> Vec<u8> {
    let mut exts = Vec::new();

    // SNI extension (0x0000)
    if !sni.is_empty() {
        let sb = sni.as_bytes();
        let entry_len = 1 + 2 + sb.len();
        let list_len = entry_len;
        exts.extend_from_slice(&0x0000u16.to_be_bytes());
        exts.extend_from_slice(&((list_len + 2) as u16).to_be_bytes());
        exts.extend_from_slice(&(list_len as u16).to_be_bytes());
        exts.push(0x00); // host_name
        exts.extend_from_slice(&(sb.len() as u16).to_be_bytes());
        exts.extend_from_slice(sb);
    }

    // ALPN extension (0x0010)
    if !alpn.is_empty() {
        let mut proto_list = Vec::new();
        for p in alpn {
            let pb = p.as_bytes();
            if !pb.is_empty() && pb.len() <= 255 {
                proto_list.push(pb.len() as u8);
                proto_list.extend_from_slice(pb);
            }
        }
        if !proto_list.is_empty() {
            exts.extend_from_slice(&0x0010u16.to_be_bytes());
            exts.extend_from_slice(&((proto_list.len() + 2) as u16).to_be_bytes());
            exts.extend_from_slice(&(proto_list.len() as u16).to_be_bytes());
            exts.extend_from_slice(&proto_list);
        }
    }

    // supported_versions (0x002b) -> TLS 1.3 (0x0304) & TLS 1.2 (0x0303)
    exts.extend_from_slice(&0x002bu16.to_be_bytes());
    exts.extend_from_slice(&5u16.to_be_bytes());
    exts.push(4);
    exts.extend_from_slice(&0x0304u16.to_be_bytes());
    exts.extend_from_slice(&0x0303u16.to_be_bytes());

    // signature_algorithms (0x000d)
    exts.extend_from_slice(&0x000du16.to_be_bytes());
    exts.extend_from_slice(&8u16.to_be_bytes());
    exts.extend_from_slice(&6u16.to_be_bytes());
    exts.extend_from_slice(&0x0403u16.to_be_bytes()); // ecdsa_secp256r1_sha256
    exts.extend_from_slice(&0x0804u16.to_be_bytes()); // rsa_pss_rsae_sha256
    exts.extend_from_slice(&0x0401u16.to_be_bytes()); // rsa_pkcs1_sha256

    // supported_groups (0x000a)
    exts.extend_from_slice(&0x000au16.to_be_bytes());
    exts.extend_from_slice(&6u16.to_be_bytes());
    exts.extend_from_slice(&4u16.to_be_bytes());
    exts.extend_from_slice(&0x001du16.to_be_bytes()); // x25519
    exts.extend_from_slice(&0x0017u16.to_be_bytes()); // secp256r1

    let mut body = Vec::new();
    body.extend_from_slice(&0x0303u16.to_be_bytes()); // legacy_version TLS 1.2
    body.extend_from_slice(&[0x4d; 32]); // client random
    body.push(0); // session_id_len = 0
    // cipher_suites
    let suites: [u16; 4] = [0x1301, 0x1302, 0xc02f, 0xc02b];
    body.extend_from_slice(&((suites.len() * 2) as u16).to_be_bytes());
    for s in suites {
        body.extend_from_slice(&s.to_be_bytes());
    }
    body.push(1); // compression_methods_len
    body.push(0); // null compression
    body.extend_from_slice(&(exts.len() as u16).to_be_bytes());
    body.extend_from_slice(&exts);

    // Handshake header (type 1 = ClientHello)
    let mut hs = Vec::new();
    hs.push(0x01);
    let len = body.len() as u32;
    hs.push(((len >> 16) & 0xff) as u8);
    hs.push(((len >> 8) & 0xff) as u8);
    hs.push((len & 0xff) as u8);
    hs.extend_from_slice(&body);

    // TLS record header (type 22 = Handshake, legacy TLS 1.0 0x0301)
    let mut rec = Vec::new();
    rec.push(0x16);
    rec.extend_from_slice(&0x0301u16.to_be_bytes());
    rec.extend_from_slice(&(hs.len() as u16).to_be_bytes());
    rec.extend_from_slice(&hs);
    rec
}

fn tls_version_name(v: u16) -> String {
    match v {
        0x0301 => "TLSv1.0".to_string(),
        0x0302 => "TLSv1.1".to_string(),
        0x0303 => "TLSv1.2".to_string(),
        0x0304 => "TLSv1.3".to_string(),
        other => format!("0x{:04x}", other),
    }
}

fn tls_cipher_name(c: u16) -> String {
    match c {
        0x1301 => "TLS_AES_128_GCM_SHA256".to_string(),
        0x1302 => "TLS_AES_256_GCM_SHA384".to_string(),
        0x1303 => "TLS_CHACHA20_POLY1305_SHA256".to_string(),
        0xc02b => "TLS_ECDHE_ECDSA_WITH_AES_128_GCM_SHA256".to_string(),
        0xc02f => "TLS_ECDHE_RSA_WITH_AES_128_GCM_SHA256".to_string(),
        other => format!("0x{:04x}", other),
    }
}

pub fn parse_tls_server_records(buf: &[u8]) -> Result<BTreeMap<String, String>, String> {
    let mut pos = 0usize;
    let mut hs_bytes = Vec::new();

    while pos + 5 <= buf.len() {
        let rec_type = buf[pos];
        let rec_len = u16::from_be_bytes([buf[pos + 3], buf[pos + 4]]) as usize;
        pos += 5;
        if pos + rec_len > buf.len() {
            hs_bytes.extend_from_slice(&buf[pos..]);
            break;
        }
        if rec_type == 0x16 {
            hs_bytes.extend_from_slice(&buf[pos..pos + rec_len]);
        } else if rec_type == 0x15 && rec_len >= 2 {
            return Err(format!(
                "TLS alert diterima dari server (level={}, desc={})",
                buf[pos],
                buf[pos + 1]
            ));
        }
        pos += rec_len;
    }

    let mut info = BTreeMap::new();
    let mut hpos = 0usize;
    let mut cert_count = 0usize;
    let mut leaf_sha256 = String::new();

    while hpos + 4 <= hs_bytes.len() {
        let hs_type = hs_bytes[hpos];
        let hs_len = ((hs_bytes[hpos + 1] as usize) << 16)
            | ((hs_bytes[hpos + 2] as usize) << 8)
            | (hs_bytes[hpos + 3] as usize);
        hpos += 4;
        if hpos + hs_len > hs_bytes.len() {
            break;
        }
        let body = &hs_bytes[hpos..hpos + hs_len];

        if hs_type == 0x02 && body.len() >= 38 {
            // ServerHello
            let mut negotiated_ver = u16::from_be_bytes([body[0], body[1]]);
            let sid_len = body[34] as usize;
            let after_sid = 35 + sid_len;
            if after_sid + 3 <= body.len() {
                let cipher = u16::from_be_bytes([body[after_sid], body[after_sid + 1]]);
                info.insert("cipher_suite".to_string(), tls_cipher_name(cipher));
                let mut ext_pos = after_sid + 3;
                if ext_pos + 2 <= body.len() {
                    let ext_total = u16::from_be_bytes([body[ext_pos], body[ext_pos + 1]]) as usize;
                    ext_pos += 2;
                    let ext_end = (ext_pos + ext_total).min(body.len());
                    while ext_pos + 4 <= ext_end {
                        let etype = u16::from_be_bytes([body[ext_pos], body[ext_pos + 1]]);
                        let elen = u16::from_be_bytes([body[ext_pos + 2], body[ext_pos + 3]]) as usize;
                        ext_pos += 4;
                        if ext_pos + elen > ext_end {
                            break;
                        }
                        let edata = &body[ext_pos..ext_pos + elen];
                        if etype == 0x002b && elen == 2 {
                            negotiated_ver = u16::from_be_bytes([edata[0], edata[1]]);
                        } else if etype == 0x0010 && elen >= 4 {
                            let plen = edata[2] as usize;
                            if 3 + plen <= elen {
                                let proto = String::from_utf8_lossy(&edata[3..3 + plen]).into_owned();
                                info.insert("alpn".to_string(), proto);
                            }
                        }
                        ext_pos += elen;
                    }
                }
            }
            info.insert("version".to_string(), tls_version_name(negotiated_ver));
        } else if hs_type == 0x0b && body.len() >= 3 {
            // Certificate (TLS 1.2 plain X.509 chain)
            let total_len = ((body[0] as usize) << 16) | ((body[1] as usize) << 8) | (body[2] as usize);
            let mut cp = 3usize;
            let cend = (3 + total_len).min(body.len());
            while cp + 3 <= cend {
                let clen = ((body[cp] as usize) << 16) | ((body[cp + 1] as usize) << 8) | (body[cp + 2] as usize);
                cp += 3;
                if cp + clen > cend {
                    break;
                }
                if cert_count == 0 {
                    let digest = sha256_raw(&body[cp..cp + clen]);
                    leaf_sha256 = digest.iter().map(|b| format!("{:02x}", b)).collect();
                }
                cert_count += 1;
                cp += clen;
            }
        }
        hpos += hs_len;
    }

    if !info.contains_key("version") {
        return Err("ServerHello TLS tidak ditemukan dalam respons server".to_string());
    }
    info.entry("alpn".to_string()).or_default();
    info.insert("cert_count".to_string(), cert_count.to_string());
    info.insert("cert_sha256".to_string(), leaf_sha256);
    Ok(info)
}

pub async fn tls_connect_inspect(
    host: &str,
    port: i64,
    sni: Option<&str>,
    alpn: &[String],
) -> Result<BTreeMap<String, String>, String> {
    if !(1..=65535).contains(&port) {
        return Err(format!("port TLS '{}' harus di antara 1..=65535", port));
    }
    let addr = format!("{}:{}", host, port);
    let mut stream = tokio::time::timeout(Duration::from_secs(6), TcpStream::connect(&addr))
        .await
        .map_err(|_| format!("timeout koneksi TCP ke {}", addr))?
        .map_err(|e| format!("gagal koneksi TCP ke {}: {}", addr, e))?;

    let peer_addr = stream
        .peer_addr()
        .map(|a| a.to_string())
        .unwrap_or_else(|_| addr.clone());
    let effective_sni = sni.unwrap_or(host);
    let ch = build_tls_client_hello(effective_sni, alpn);
    stream
        .write_all(&ch)
        .await
        .map_err(|e| format!("gagal mengirim TLS ClientHello: {}", e))?;

    let mut resp = Vec::with_capacity(8192);
    let mut tmp = [0u8; 4096];
    let deadline = tokio::time::Instant::now() + Duration::from_secs(3);
    loop {
        let now = tokio::time::Instant::now();
        if now >= deadline || resp.len() >= 65536 {
            break;
        }
        let rem = deadline - now;
        match tokio::time::timeout(rem, stream.read(&mut tmp)).await {
            Ok(Ok(0)) => break,
            Ok(Ok(n)) => {
                resp.extend_from_slice(&tmp[..n]);
                if parse_tls_server_records(&resp).is_ok() && resp.len() >= 128 {
                    // Brief read window for trailing Certificate record if already buffered
                    tokio::time::sleep(Duration::from_millis(20)).await;
                    if let Ok(Ok(n2)) = tokio::time::timeout(Duration::from_millis(20), stream.read(&mut tmp)).await {
                        if n2 > 0 {
                            resp.extend_from_slice(&tmp[..n2]);
                        }
                    }
                    break;
                }
            }
            Ok(Err(_)) | Err(_) => break,
        }
    }

    let mut out = parse_tls_server_records(&resp)?;
    out.insert("sni".to_string(), effective_sni.to_string());
    out.insert("peer_addr".to_string(), peer_addr);
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn url_parse_encode_decode_roundtrip() {
        let parsed = url_parse("https://user:pass@[::1]:8443/v1/search?q=hello%20world#sec").unwrap();
        assert_eq!(parsed.get("scheme").unwrap(), "https");
        assert_eq!(parsed.get("userinfo").unwrap(), "user:pass");
        assert_eq!(parsed.get("host").unwrap(), "::1");
        assert_eq!(parsed.get("port").unwrap(), "8443");
        assert_eq!(parsed.get("path").unwrap(), "/v1/search");
        assert_eq!(parsed.get("query").unwrap(), "q=hello%20world");
        assert_eq!(parsed.get("fragment").unwrap(), "sec");

        let enc = url_encode("hello world/a&b=1");
        assert_eq!(enc, "hello%20world%2Fa%26b%3D1");
        assert_eq!(url_decode(&enc).unwrap(), "hello world/a&b=1");

        let mut qp = BTreeMap::new();
        qp.insert("a".to_string(), "1".to_string());
        qp.insert("q".to_string(), "hi there".to_string());
        assert_eq!(url_build_query(&qp), "a=1&q=hi%20there");
    }

    #[test]
    fn dns_query_and_compressed_response_roundtrip() {
        let q = build_dns_query(0x1234, "example.com", 16).unwrap();
        assert_eq!(u16::from_be_bytes([q[0], q[1]]), 0x1234);

        // Build synthetic DNS TXT response with 0xC00C name compression pointer
        let mut resp = q.clone();
        resp[2] = 0x81;
        resp[3] = 0x80;
        resp[6] = 0x00;
        resp[7] = 0x01; // ANCOUNT = 1
        resp.extend_from_slice(&[0xC0, 0x0C]); // pointer to question QNAME
        resp.extend_from_slice(&16u16.to_be_bytes()); // TXT
        resp.extend_from_slice(&1u16.to_be_bytes()); // IN
        resp.extend_from_slice(&60u32.to_be_bytes()); // TTL
        let txt = b"v=spf1 -all";
        resp.extend_from_slice(&((txt.len() + 1) as u16).to_be_bytes());
        resp.push(txt.len() as u8);
        resp.extend_from_slice(txt);

        let parsed = parse_dns_response(&resp, 0x1234, 16).unwrap();
        assert_eq!(parsed, vec!["v=spf1 -all".to_string()]);
    }

    #[test]
    fn tls_client_hello_and_server_hello_parser() {
        let ch = build_tls_client_hello("example.com", &["h2".to_string(), "http/1.1".to_string()]);
        assert_eq!(ch[0], 0x16);

        // Synthetic TLS 1.2 ServerHello + ALPN ("h2") + 1-byte Certificate
        let mut sh_body = Vec::new();
        sh_body.extend_from_slice(&0x0303u16.to_be_bytes()); // TLS 1.2
        sh_body.extend_from_slice(&[0x11; 32]); // random
        sh_body.push(0); // session_id len
        sh_body.extend_from_slice(&0xc02fu16.to_be_bytes()); // TLS_ECDHE_RSA_WITH_AES_128_GCM_SHA256
        sh_body.push(0); // compression
        // Extensions: ALPN (0x0010) -> "h2" (2+2+2+1+2 = 9 bytes)
        sh_body.extend_from_slice(&9u16.to_be_bytes());
        sh_body.extend_from_slice(&0x0010u16.to_be_bytes());
        sh_body.extend_from_slice(&5u16.to_be_bytes());
        sh_body.extend_from_slice(&3u16.to_be_bytes());
        sh_body.push(2);
        sh_body.extend_from_slice(b"h2");

        let mut hs = Vec::new();
        hs.push(0x02); // ServerHello
        hs.push(0);
        hs.push(0);
        hs.push(sh_body.len() as u8);
        hs.extend_from_slice(&sh_body);

        // Certificate handshake message with 1 synthetic DER cert [0x30, 0x00]
        hs.push(0x0b);
        hs.push(0);
        hs.push(0);
        hs.push(8);
        hs.extend_from_slice(&[0, 0, 5]); // total certs len
        hs.extend_from_slice(&[0, 0, 2]); // cert 0 len
        hs.extend_from_slice(&[0x30, 0x00]);

        let mut rec = Vec::new();
        rec.push(0x16);
        rec.extend_from_slice(&0x0303u16.to_be_bytes());
        rec.extend_from_slice(&(hs.len() as u16).to_be_bytes());
        rec.extend_from_slice(&hs);

        let info = parse_tls_server_records(&rec).unwrap();
        assert_eq!(info.get("version").unwrap(), "TLSv1.2");
        assert_eq!(info.get("cipher_suite").unwrap(), "TLS_ECDHE_RSA_WITH_AES_128_GCM_SHA256");
        assert_eq!(info.get("alpn").unwrap(), "h2");
        assert_eq!(info.get("cert_count").unwrap(), "1");
        assert_eq!(info.get("cert_sha256").unwrap().len(), 64);
    }
}

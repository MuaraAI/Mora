//! In-place TLS client upgrade of an open TcpStream (interpreter side of `net.tls_upgrade`).
use crate::value::TcpStreamHandle;

#[cfg(not(feature = "tls"))]
pub async fn upgrade(_ts: &TcpStreamHandle, _host: &str, _ca_file: &str) -> Result<(), String> {
    Err("TLS support was not compiled in".to_string())
}

/// Verifies the chain and the host name. `ca_file` (PEM) replaces the built-in web roots when non-empty.
#[cfg(feature = "tls")]
pub async fn upgrade(ts: &TcpStreamHandle, host: &str, ca_file: &str) -> Result<(), String> {
    use crate::value::{TcpRead, TcpReaderState};
    use std::sync::Arc;
    use tokio_rustls::rustls::{
        self,
        pki_types::{pem::PemObject, CertificateDer, ServerName},
    };
    if host.parse::<std::net::IpAddr>().is_ok() {
        return Err("server name must be a DNS name, not an IP address".to_string());
    }
    let name = ServerName::try_from(host.to_string()).map_err(|e| format!("bad server name: {e}"))?;
    let mut roots = rustls::RootCertStore::empty();
    if ca_file.is_empty() {
        roots.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
    } else {
        let pem = std::fs::read(ca_file).map_err(|e| format!("could not read ca_file: {e}"))?;
        for cert in CertificateDer::pem_slice_iter(&pem) {
            let cert = cert.map_err(|e| format!("bad ca_file: {e}"))?;
            roots.add(cert).map_err(|e| format!("bad ca_file: {e}"))?;
        }
    }
    let config = rustls::ClientConfig::builder_with_provider(Arc::new(rustls::crypto::ring::default_provider()))
        .with_safe_default_protocol_versions()
        .map_err(|e| e.to_string())?
        .with_root_certificates(roots)
        .with_no_client_auth();

    let mut rd_guard = ts.reader.lock().await;
    let mut wr_guard = ts.writer.lock().await;
    let (Some(state), Some(_)) = (rd_guard.as_ref(), wr_guard.as_ref()) else {
        return Err("stream is closed".to_string());
    };
    if !state.reader.buffer().is_empty() || !state.buf.is_empty() {
        return Err("unread plaintext is buffered, refusing to start TLS".to_string());
    }
    let (Some(state), Some(writer)) = (rd_guard.take(), wr_guard.take()) else {
        return Err("stream is closed".to_string());
    };
    let io = tokio::io::join(state.reader.into_inner(), writer);
    let wait = std::time::Duration::from_millis(if ts.timeout_ms > 0 { ts.timeout_ms as u64 } else { 30_000 });
    let connect = tokio_rustls::TlsConnector::from(Arc::new(config)).connect(name, io);
    let tls = tokio::time::timeout(wait, connect)
        .await
        .map_err(|_| "TLS handshake timed out".to_string())?
        .map_err(|e| format!("TLS handshake failed: {e}"))?;
    let (r, w) = tokio::io::split(tls);
    *rd_guard = Some(TcpReaderState {
        reader: tokio::io::BufReader::new(Box::new(r) as TcpRead),
        buf: String::new(),
    });
    *wr_guard = Some(Box::new(w));
    Ok(())
}

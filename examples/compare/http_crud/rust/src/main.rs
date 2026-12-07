use rusqlite::{params, Connection};
use serde::{Deserialize, Serialize};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex};
use std::thread;

#[derive(Serialize)]
struct HealthOut {
    ok: bool,
}

#[derive(Deserialize)]
struct CreateItem {
    name: String,
    value: i64,
}

#[derive(Serialize)]
struct ItemRow {
    id: i64,
    name: String,
    value: i64,
}

#[derive(Serialize)]
struct ItemsOut {
    items: Vec<ItemRow>,
}

#[derive(Serialize)]
struct CountRow {
    cnt: i64,
}

fn write_response(stream: &mut TcpStream, status: &str, ctype: &str, body: &[u8]) -> std::io::Result<()> {
    let header = format!(
        "HTTP/1.1 {}\r\nContent-Type: {}\r\nContent-Length: {}\r\nConnection: keep-alive\r\n\r\n",
        status,
        ctype,
        body.len()
    );
    stream.write_all(header.as_bytes())?;
    stream.write_all(body)?;
    stream.flush()
}

fn handle_client(mut stream: TcpStream, db: Arc<Mutex<Connection>>) {
    let _ = stream.set_nodelay(true);
    let mut reader = BufReader::new(stream.try_clone().unwrap());
    loop {
        let mut req_line = String::new();
        match reader.read_line(&mut req_line) {
            Ok(0) | Err(_) => break,
            Ok(_) => {}
        }
        let parts: Vec<&str> = req_line.trim_end().split_whitespace().collect();
        if parts.len() < 2 {
            break;
        }
        let method = parts[0];
        let path = parts[1].split('?').next().unwrap_or(parts[1]);

        let mut content_length: usize = 0;
        let mut close_conn = false;
        loop {
            let mut hline = String::new();
            match reader.read_line(&mut hline) {
                Ok(0) | Err(_) => return,
                Ok(_) => {}
            }
            let trimmed = hline.trim();
            if trimmed.is_empty() {
                break;
            }
            if let Some((k, v)) = trimmed.split_once(':') {
                if k.eq_ignore_ascii_case("content-length") {
                    content_length = v.trim().parse().unwrap_or(0);
                } else if k.eq_ignore_ascii_case("connection") && v.trim().eq_ignore_ascii_case("close") {
                    close_conn = true;
                }
            }
        }

        let mut body_buf = vec![0u8; content_length];
        if content_length > 0 && reader.read_exact(&mut body_buf).is_err() {
            break;
        }

        let res = match (method, path) {
            ("GET", "/health") => {
                let b = serde_json::to_vec(&HealthOut { ok: true }).unwrap();
                write_response(&mut stream, "200 OK", "application/json", &b)
            }
            ("POST", "/items") => {
                if let Ok(item) = serde_json::from_slice::<CreateItem>(&body_buf) {
                    let conn = db.lock().unwrap();
                    let _ = conn.execute(
                        "INSERT INTO items (name, value) VALUES (?1, ?2)",
                        params![item.name, item.value],
                    );
                    let b = serde_json::to_vec(&HealthOut { ok: true }).unwrap();
                    write_response(&mut stream, "201 Created", "application/json", &b)
                } else {
                    write_response(&mut stream, "400 Bad Request", "text/plain", b"bad json")
                }
            }
            ("GET", "/items") => {
                let conn = db.lock().unwrap();
                let mut stmt = conn
                    .prepare_cached("SELECT id, name, value FROM items ORDER BY id DESC LIMIT 20")
                    .unwrap();
                let rows: Vec<ItemRow> = stmt
                    .query_map([], |r| {
                        Ok(ItemRow {
                            id: r.get(0)?,
                            name: r.get(1)?,
                            value: r.get(2)?,
                        })
                    })
                    .unwrap()
                    .filter_map(|r| r.ok())
                    .collect();
                let b = serde_json::to_vec(&ItemsOut { items: rows }).unwrap();
                write_response(&mut stream, "200 OK", "application/json", &b)
            }
            ("GET", "/items/count") => {
                let conn = db.lock().unwrap();
                let cnt: i64 = conn
                    .query_row("SELECT COUNT(*) FROM items", [], |r| r.get(0))
                    .unwrap_or(0);
                let b = serde_json::to_vec(&CountRow { cnt }).unwrap();
                write_response(&mut stream, "200 OK", "application/json", &b)
            }
            _ => write_response(&mut stream, "404 Not Found", "text/plain", b"not found"),
        };

        if res.is_err() || close_conn {
            break;
        }
    }
}

fn main() {
    let db_path = std::env::var("DB_PATH").unwrap_or_else(|_| "/tmp/rust_crud.db".to_string());
    let port = std::env::var("PORT").unwrap_or_else(|_| "18080".to_string());
    let conn = Connection::open(&db_path).expect("open sqlite");
    conn.execute_batch(
        "PRAGMA journal_mode=WAL;
         PRAGMA synchronous=NORMAL;
         PRAGMA busy_timeout=5000;
         CREATE TABLE IF NOT EXISTS items (id INTEGER PRIMARY KEY AUTOINCREMENT, name TEXT NOT NULL, value INTEGER NOT NULL);",
    )
    .expect("init schema");

    let db = Arc::new(Mutex::new(conn));
    let listener = TcpListener::bind(format!("127.0.0.1:{}", port)).expect("bind");
    for stream in listener.incoming() {
        if let Ok(s) = stream {
            let db_c = Arc::clone(&db);
            thread::spawn(move || handle_client(s, db_c));
        }
    }
}

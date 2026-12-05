// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 MuaraAI

#[cfg(feature = "sqlite")]
mod sqlite_impl {
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::Path;
use std::rc::Rc;
use std::time::{SystemTime, UNIX_EPOCH};

use rusqlite::{params_from_iter, types::ValueRef, Connection};

use crate::checker::SchemaDef;
use crate::diagnostic::RuntimeError;
use crate::tensor::Tensor;
use crate::types::Type;
use crate::value::Value;

pub struct DbPool {
    conns: HashMap<String, Connection>,
    known_vec_tables: HashSet<(String, String)>,
}

impl Default for DbPool {
    fn default() -> Self {
        Self::new()
    }
}

impl DbPool {
    pub fn new() -> Self {
        Self {
            conns: HashMap::new(),
            known_vec_tables: HashSet::new(),
        }
    }

    fn ensure_vec_table_cached(&mut self, path: &str, table: &str) -> Result<(), RuntimeError> {
        let key = (path.to_string(), table.to_string());
        if self.known_vec_tables.contains(&key) {
            return Ok(());
        }
        let conn = self.connection(path)?;
        ensure_vec_table(conn, table)?;
        self.known_vec_tables.insert(key);
        Ok(())
    }

    fn has_vec_table_cached(&mut self, path: &str, table: &str) -> Result<bool, RuntimeError> {
        let key = (path.to_string(), table.to_string());
        if self.known_vec_tables.contains(&key) {
            return Ok(true);
        }
        let conn = self.connection(path)?;
        if vec_table_exists(conn, table)? {
            self.known_vec_tables.insert(key);
            return Ok(true);
        }
        Ok(false)
    }

    fn connection(&mut self, path: &str) -> Result<&mut Connection, RuntimeError> {
        if !self.conns.contains_key(path) {
            let conn = if path == ":memory:" {
                Connection::open_in_memory().map_err(|e| {
                    RuntimeError::new("db", format!("gagal membuka SQLite ':memory:': {}", e))
                })?
            } else {
                let p = Path::new(path);
                if let Some(parent) = p.parent() {
                    if !parent.as_os_str().is_empty() {
                        std::fs::create_dir_all(parent).map_err(|e| {
                            RuntimeError::new(
                                "db",
                                format!("gagal membuat direktori database '{}': {}", parent.display(), e),
                            )
                        })?;
                    }
                }
                Connection::open(p).map_err(|e| {
                    RuntimeError::new("db", format!("gagal membuka database SQLite '{}': {}", path, e))
                })?
            };
            conn.execute_batch(
                "PRAGMA journal_mode = WAL; PRAGMA synchronous = NORMAL; PRAGMA foreign_keys = ON; PRAGMA busy_timeout = 5000;",
            )
            .map_err(|e| RuntimeError::new("db", format!("gagal menginisialisasi PRAGMA SQLite: {}", e)))?;
            self.conns.insert(path.to_string(), conn);
        }
        Ok(self.conns.get_mut(path).expect("connection cached"))
    }

    pub fn exec(&mut self, path: &str, sql: &str) -> Result<i64, RuntimeError> {
        if sql.to_ascii_lowercase().contains("drop") {
            self.known_vec_tables.retain(|(p, _)| p != path);
        }
        let conn = self.connection(path)?;
        let stmts = split_sql_statements(sql);
        if stmts.is_empty() {
            return Ok(0);
        }
        if stmts.len() > 1 || stmts[0].trim_start().to_ascii_uppercase().starts_with("PRAGMA") {
            conn.execute_batch(sql)
                .map_err(|e| RuntimeError::new("db", format!("gagal mengeksekusi SQL batch: {}", e)))?;
            return Ok(0);
        }
        let affected = conn
            .execute(&stmts[0], [])
            .map_err(|e| RuntimeError::new("db", format!("gagal mengeksekusi SQL: {}", e)))?;
        Ok(affected as i64)
    }

    pub fn exec_params(
        &mut self,
        path: &str,
        sql: &str,
        params: &[String],
    ) -> Result<i64, RuntimeError> {
        let conn = self.connection(path)?;
        let mut stmt = conn.prepare_cached(sql).map_err(|e| {
            RuntimeError::new("db", format!("gagal mengeksekusi SQL berparameter: {}", e))
        })?;
        let affected = stmt
            .execute(params_from_iter(params.iter()))
            .map_err(|e| {
                RuntimeError::new("db", format!("gagal mengeksekusi SQL berparameter: {}", e))
            })?;
        Ok(affected as i64)
    }

    pub fn query_schema(
        &mut self,
        path: &str,
        sql: &str,
        params: &[String],
        schema_name: &str,
        schemas: &HashMap<String, SchemaDef>,
    ) -> Result<Value, RuntimeError> {
        let def = schemas
            .get(schema_name)
            .ok_or_else(|| RuntimeError::new("db", format!("schema '{}' tidak ditemukan", schema_name)))?
            .clone();

        for (fname, fty) in &def.fields {
            if !matches!(fty, Type::I64 | Type::F32 | Type::Bool | Type::Str) {
                return Err(RuntimeError::new(
                    "db",
                    format!(
                        "field '{}.{}' bertipe {} belum didukung untuk hasil query SQLite (gunakan i64, f32, bool, atau str)",
                        schema_name, fname, fty
                    ),
                ));
            }
        }

        let conn = self.connection(path)?;
        let mut stmt = conn
            .prepare_cached(sql)
            .map_err(|e| RuntimeError::new("db", format!("gagal menyiapkan query SQLite: {}", e)))?;

        let col_names: Vec<String> = stmt
            .column_names()
            .into_iter()
            .map(|c| c.to_string())
            .collect();
        let col_index: HashMap<String, usize> = col_names
            .iter()
            .enumerate()
            .map(|(i, name)| (name.clone(), i))
            .collect();

        for (fname, _) in &def.fields {
            if !col_index.contains_key(fname) {
                return Err(RuntimeError::new(
                    "db",
                    format!(
                        "kolom '{}' untuk schema '{}' tidak ditemukan di hasil query (kolom tersedia: {:?})",
                        fname, schema_name, col_names
                    ),
                ));
            }
        }

        let mut rows = stmt
            .query(params_from_iter(params.iter()))
            .map_err(|e| RuntimeError::new("db", format!("gagal menjalankan query SQLite: {}", e)))?;

        let mut out = Vec::new();
        while let Some(row) = rows
            .next()
            .map_err(|e| RuntimeError::new("db", format!("gagal membaca baris SQLite: {}", e)))?
        {
            let mut fields_map = BTreeMap::new();
            for (fname, fty) in &def.fields {
                let idx = col_index[fname];
                let raw = row.get_ref(idx).map_err(|e| {
                    RuntimeError::new("db", format!("gagal membaca kolom '{}': {}", fname, e))
                })?;
                let val = sqlite_ref_to_mora(raw, fty, fname)?;
                fields_map.insert(fname.clone(), val);
            }
            out.push(Value::Schema {
                name: schema_name.to_string(),
                fields: Rc::new(fields_map),
            });
        }

        Ok(Value::List(Rc::new(out)))
    }

    pub fn put_vec(
        &mut self,
        path: &str,
        table: &str,
        key: &str,
        vec: &Tensor,
    ) -> Result<(), RuntimeError> {
        validate_table_ident(table)?;
        if vec.shape.len() != 1 || vec.data.is_empty() {
            return Err(RuntimeError::new(
                "db",
                format!(
                    "db.put_vec mengharapkan vektor 1D non-kosong, ditemukan shape {:?}",
                    vec.shape
                ),
            ));
        }
        let dim = vec.shape[0] as i64;
        let mut blob = Vec::with_capacity(vec.data.len() * 4);
        for &v in &vec.data {
            blob.extend_from_slice(&v.to_le_bytes());
        }
        let updated_at = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0);

        self.ensure_vec_table_cached(path, table)?;
        let conn = self.connection(path)?;
        let insert_sql = format!(
            "INSERT OR REPLACE INTO \"{}\" (key, dim, vec, updated_at) VALUES (?1, ?2, ?3, ?4)",
            table
        );
        let mut stmt = conn
            .prepare_cached(&insert_sql)
            .map_err(|e| RuntimeError::new("db", format!("gagal menyiapkan simpan vektor '{}': {}", key, e)))?;
        stmt.execute(rusqlite::params![key, dim, blob, updated_at])
            .map_err(|e| RuntimeError::new("db", format!("gagal menyimpan vektor '{}': {}", key, e)))?;
        Ok(())
    }

    pub fn get_vec(
        &mut self,
        path: &str,
        table: &str,
        key: &str,
    ) -> Result<Tensor, RuntimeError> {
        validate_table_ident(table)?;
        if !self.has_vec_table_cached(path, table)? {
            return Err(RuntimeError::new(
                "db",
                format!("tabel vektor '{}' tidak ditemukan di '{}'", table, path),
            ));
        }
        let conn = self.connection(path)?;
        let sql = format!("SELECT dim, vec FROM \"{}\" WHERE key = ?1", table);
        let mut stmt = conn
            .prepare_cached(&sql)
            .map_err(|e| RuntimeError::new("db", format!("gagal menyiapkan get_vec: {}", e)))?;
        let mut rows = stmt
            .query(rusqlite::params![key])
            .map_err(|e| RuntimeError::new("db", format!("gagal menjalankan get_vec: {}", e)))?;
        let Some(r) = rows
            .next()
            .map_err(|e| RuntimeError::new("db", format!("gagal membaca get_vec: {}", e)))?
        else {
            return Err(RuntimeError::new(
                "db",
                format!("key vektor '{}' tidak ditemukan di tabel '{}'", key, table),
            ));
        };
        let dim_i64: i64 = r
            .get(0)
            .map_err(|e| RuntimeError::new("db", format!("gagal membaca dim vektor: {}", e)))?;
        let blob_ref = r
            .get_ref(1)
            .map_err(|e| RuntimeError::new("db", format!("gagal membaca BLOB vektor: {}", e)))?;
        let blob = match blob_ref {
            ValueRef::Blob(b) => b,
            _ => {
                return Err(RuntimeError::new(
                    "db",
                    format!("kolom vec untuk '{}.{}' bukan BLOB", table, key),
                ));
            }
        };
        let mut data = Vec::new();
        let dim = decode_vec_blob_into(table, key, dim_i64, blob, &mut data)?;
        Tensor::from_vec(vec![dim], data)
    }

    pub fn vec_keys(&mut self, path: &str, table: &str) -> Result<Vec<String>, RuntimeError> {
        validate_table_ident(table)?;
        if !self.has_vec_table_cached(path, table)? {
            return Ok(Vec::new());
        }
        let conn = self.connection(path)?;
        let sql = format!("SELECT key FROM \"{}\" ORDER BY key ASC", table);
        let mut stmt = conn
            .prepare_cached(&sql)
            .map_err(|e| RuntimeError::new("db", format!("gagal menyiapkan vec_keys: {}", e)))?;
        let mut rows = stmt
            .query([])
            .map_err(|e| RuntimeError::new("db", format!("gagal membaca vec_keys: {}", e)))?;
        let mut keys = Vec::new();
        while let Some(r) = rows
            .next()
            .map_err(|e| RuntimeError::new("db", format!("gagal iterasi vec_keys: {}", e)))?
        {
            let k: String = r
                .get(0)
                .map_err(|e| RuntimeError::new("db", format!("gagal membaca key: {}", e)))?;
            keys.push(k);
        }
        Ok(keys)
    }

    pub fn load_vecs(&mut self, path: &str, table: &str) -> Result<Tensor, RuntimeError> {
        validate_table_ident(table)?;
        if !self.has_vec_table_cached(path, table)? {
            return Err(RuntimeError::new(
                "db",
                format!("tabel vektor '{}' tidak ditemukan di '{}'", table, path),
            ));
        }
        let conn = self.connection(path)?;
        let sql = format!("SELECT key, dim, vec FROM \"{}\" ORDER BY key ASC", table);
        let mut stmt = conn
            .prepare_cached(&sql)
            .map_err(|e| RuntimeError::new("db", format!("gagal menyiapkan load_vecs: {}", e)))?;
        let mut rows = stmt
            .query([])
            .map_err(|e| RuntimeError::new("db", format!("gagal membaca load_vecs: {}", e)))?;

        let mut expected_dim: Option<usize> = None;
        let mut flat = Vec::new();
        let mut row_count = 0usize;
        while let Some(r) = rows
            .next()
            .map_err(|e| RuntimeError::new("db", format!("gagal iterasi load_vecs: {}", e)))?
        {
            let key = match r.get_ref(0).map_err(|e| {
                RuntimeError::new("db", format!("gagal membaca key vektor: {}", e))
            })? {
                ValueRef::Text(b) => std::str::from_utf8(b).unwrap_or(""),
                _ => "",
            };
            let dim_i64: i64 = r
                .get(1)
                .map_err(|e| RuntimeError::new("db", format!("gagal membaca dim vektor: {}", e)))?;
            let blob = match r.get_ref(2).map_err(|e| {
                RuntimeError::new("db", format!("gagal membaca BLOB vektor: {}", e))
            })? {
                ValueRef::Blob(b) => b,
                _ => {
                    return Err(RuntimeError::new(
                        "db",
                        format!("kolom vec untuk '{}.{}' bukan BLOB", table, key),
                    ));
                }
            };
            let prev_len = flat.len();
            let dim = decode_vec_blob_into(table, key, dim_i64, blob, &mut flat)?;
            match expected_dim {
                Some(d) if d != dim => {
                    flat.truncate(prev_len);
                    return Err(RuntimeError::new(
                        "db",
                        format!(
                            "dimensi vektor tidak seragam di tabel '{}': '{}' berdimensi {}, mengharapkan {}",
                            table, key, dim, d
                        ),
                    ));
                }
                None => expected_dim = Some(dim),
                _ => {}
            }
            row_count += 1;
        }

        let Some(dim) = expected_dim else {
            return Err(RuntimeError::new(
                "db",
                format!("tabel vektor '{}' kosong di '{}'", table, path),
            ));
        };
        Tensor::from_vec(vec![row_count, dim], flat)
    }

    pub fn load_vecs_by_keys(
        &mut self,
        path: &str,
        table: &str,
        keys: &[String],
    ) -> Result<Tensor, RuntimeError> {
        validate_table_ident(table)?;
        if keys.is_empty() {
            return Err(RuntimeError::new(
                "db",
                "argumen keys 'db.load_vecs_by_keys' tidak boleh kosong",
            ));
        }
        if !self.has_vec_table_cached(path, table)? {
            return Err(RuntimeError::new(
                "db",
                format!("tabel vektor '{}' tidak ditemukan di '{}'", table, path),
            ));
        }
        let conn = self.connection(path)?;

        let mut by_key: HashMap<String, usize> = HashMap::with_capacity(keys.len());
        let mut scratch = Vec::new();
        let mut expected_dim: Option<usize> = None;

        for chunk in keys.chunks(900) {
            let placeholders: Vec<String> =
                (1..=chunk.len()).map(|i| format!("?{}", i)).collect();
            let sql = format!(
                "SELECT key, dim, vec FROM \"{}\" WHERE key IN ({})",
                table,
                placeholders.join(", ")
            );
            let mut stmt = conn.prepare_cached(&sql).map_err(|e| {
                RuntimeError::new("db", format!("gagal menyiapkan load_vecs_by_keys: {}", e))
            })?;
            let mut rows = stmt
                .query(params_from_iter(chunk.iter()))
                .map_err(|e| {
                    RuntimeError::new("db", format!("gagal membaca load_vecs_by_keys: {}", e))
                })?;
            while let Some(r) = rows.next().map_err(|e| {
                RuntimeError::new("db", format!("gagal iterasi load_vecs_by_keys: {}", e))
            })? {
                let key: String = r.get(0).map_err(|e| {
                    RuntimeError::new("db", format!("gagal membaca key vektor: {}", e))
                })?;
                let dim_i64: i64 = r.get(1).map_err(|e| {
                    RuntimeError::new("db", format!("gagal membaca dim vektor: {}", e))
                })?;
                let blob = match r.get_ref(2).map_err(|e| {
                    RuntimeError::new("db", format!("gagal membaca BLOB vektor: {}", e))
                })? {
                    ValueRef::Blob(b) => b,
                    _ => {
                        return Err(RuntimeError::new(
                            "db",
                            format!("kolom vec untuk '{}.{}' bukan BLOB", table, key),
                        ));
                    }
                };
                let offset = scratch.len();
                let dim = decode_vec_blob_into(table, &key, dim_i64, blob, &mut scratch)?;
                match expected_dim {
                    Some(d) if d != dim => {
                        return Err(RuntimeError::new(
                            "db",
                            format!(
                                "dimensi vektor tidak seragam di tabel '{}': '{}' berdimensi {}, mengharapkan {}",
                                table, key, dim, d
                            ),
                        ));
                    }
                    None => expected_dim = Some(dim),
                    _ => {}
                }
                by_key.insert(key, offset);
            }
        }

        let Some(dim) = expected_dim else {
            return Err(RuntimeError::new(
                "db",
                format!(
                    "tidak ada vektor yang cocok untuk keys pada tabel '{}'",
                    table
                ),
            ));
        };

        let mut flat = Vec::with_capacity(keys.len() * dim);
        for key in keys {
            let Some(&offset) = by_key.get(key) else {
                return Err(RuntimeError::new(
                    "db",
                    format!("vektor key '{}' tidak ditemukan di tabel '{}'", key, table),
                ));
            };
            flat.extend_from_slice(&scratch[offset..offset + dim]);
        }
        Tensor::from_vec(vec![keys.len(), dim], flat)
    }

    pub fn delete_vec(
        &mut self,
        path: &str,
        table: &str,
        key: &str,
    ) -> Result<bool, RuntimeError> {
        validate_table_ident(table)?;
        if !self.has_vec_table_cached(path, table)? {
            return Ok(false);
        }
        let conn = self.connection(path)?;
        let sql = format!("DELETE FROM \"{}\" WHERE key = ?1", table);
        let mut stmt = conn
            .prepare_cached(&sql)
            .map_err(|e| RuntimeError::new("db", format!("gagal menghapus vektor '{}': {}", key, e)))?;
        let affected = stmt
            .execute(rusqlite::params![key])
            .map_err(|e| RuntimeError::new("db", format!("gagal menghapus vektor '{}': {}", key, e)))?;
        Ok(affected > 0)
    }
}

fn validate_table_ident(table: &str) -> Result<(), RuntimeError> {
    let mut chars = table.chars();
    let valid_start = chars
        .next()
        .is_some_and(|c| c.is_ascii_alphabetic() || c == '_');
    let valid_rest = chars.all(|c| c.is_ascii_alphanumeric() || c == '_');
    if !(valid_start && valid_rest) {
        return Err(RuntimeError::new(
            "db",
            format!(
                "nama tabel '{}' tidak valid (gunakan huruf ASCII, angka, atau '_')",
                table
            ),
        ));
    }
    Ok(())
}

fn vec_table_exists(conn: &Connection, table: &str) -> Result<bool, RuntimeError> {
    let exists: i64 = conn
        .query_row(
            "SELECT COUNT(1) FROM sqlite_master WHERE type = 'table' AND name = ?1",
            rusqlite::params![table],
            |r| r.get(0),
        )
        .map_err(|e| RuntimeError::new("db", format!("gagal memeriksa tabel '{}': {}", table, e)))?;
    Ok(exists > 0)
}

fn ensure_vec_table(conn: &Connection, table: &str) -> Result<(), RuntimeError> {
    let ddl = format!(
        "CREATE TABLE IF NOT EXISTS \"{}\" (key TEXT PRIMARY KEY, dim INTEGER NOT NULL, vec BLOB NOT NULL, updated_at INTEGER NOT NULL)",
        table
    );
    conn.execute(&ddl, [])
        .map_err(|e| RuntimeError::new("db", format!("gagal membuat tabel vektor '{}': {}", table, e)))?;
    Ok(())
}

fn decode_vec_blob_into(
    table: &str,
    key: &str,
    dim_i64: i64,
    blob: &[u8],
    out: &mut Vec<f32>,
) -> Result<usize, RuntimeError> {
    if dim_i64 <= 0 {
        return Err(RuntimeError::new(
            "db",
            format!("dimensi vektor rusak ({}) untuk '{}.{}'", dim_i64, table, key),
        ));
    }
    let dim = dim_i64 as usize;
    if blob.len() != dim.saturating_mul(4) {
        return Err(RuntimeError::new(
            "db",
            format!(
                "panjang BLOB vektor rusak untuk '{}.{}': {} byte (diharapkan {} byte untuk dim={})",
                table,
                key,
                blob.len(),
                dim * 4,
                dim
            ),
        ));
    }
    out.reserve(dim);
    for &b in blob.as_chunks::<4>().0 {
        out.push(f32::from_le_bytes(b));
    }
    Ok(dim)
}

fn sqlite_ref_to_mora(
    raw: ValueRef<'_>,
    expected: &Type,
    field: &str,
) -> Result<Value, RuntimeError> {
    match expected {
        Type::I64 => match raw {
            ValueRef::Integer(n) => Ok(Value::Int(n)),
            ValueRef::Real(r) => Ok(Value::Int(r as i64)),
            ValueRef::Text(b) => {
                let s = std::str::from_utf8(b).unwrap_or("");
                s.trim().parse::<i64>().map(Value::Int).map_err(|_| {
                    RuntimeError::new("db", format!("kolom '{}' bukan i64 valid: '{}'", field, s))
                })
            }
            other => Err(RuntimeError::new(
                "db",
                format!("kolom '{}' mengharapkan INTEGER (i64), ditemukan {:?}", field, other),
            )),
        },
        Type::F32 => match raw {
            ValueRef::Real(r) => Ok(Value::float(r as f32)),
            ValueRef::Integer(n) => Ok(Value::float(n as f32)),
            ValueRef::Text(b) => {
                let s = std::str::from_utf8(b).unwrap_or("");
                s.trim().parse::<f32>().map(Value::float).map_err(|_| {
                    RuntimeError::new("db", format!("kolom '{}' bukan f32 valid: '{}'", field, s))
                })
            }
            other => Err(RuntimeError::new(
                "db",
                format!("kolom '{}' mengharapkan REAL (f32), ditemukan {:?}", field, other),
            )),
        },
        Type::Bool => match raw {
            ValueRef::Integer(n) => Ok(Value::Bool(n != 0)),
            ValueRef::Text(b) => match std::str::from_utf8(b).unwrap_or("").trim() {
                "true" | "1" => Ok(Value::Bool(true)),
                "false" | "0" => Ok(Value::Bool(false)),
                other => Err(RuntimeError::new(
                    "db",
                    format!("kolom '{}' bukan bool valid: '{}'", field, other),
                )),
            },
            other => Err(RuntimeError::new(
                "db",
                format!("kolom '{}' mengharapkan bool/INTEGER, ditemukan {:?}", field, other),
            )),
        },
        Type::Str => match raw {
            ValueRef::Text(b) => {
                Ok(Value::Str(Rc::new(String::from_utf8_lossy(b).into_owned())))
            }
            ValueRef::Integer(n) => Ok(Value::Str(Rc::new(n.to_string()))),
            ValueRef::Real(r) => Ok(Value::Str(Rc::new(r.to_string()))),
            ValueRef::Null => Ok(Value::Str(Rc::new(String::new()))),
            ValueRef::Blob(_) => Err(RuntimeError::new(
                "db",
                format!("kolom '{}' bertipe BLOB tidak dapat dibaca sebagai str", field),
            )),
        },
        other => Err(RuntimeError::new(
            "db",
            format!("tipe kolom '{}' ({}) tidak didukung untuk SQLite query", field, other),
        )),
    }
}

// Track quotes and SQL line comments so a semicolon inside a literal does not trigger batch mode.
fn split_sql_statements(sql: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let bytes = sql.as_bytes();
    let mut i = 0usize;
    let mut in_single = false;
    let mut in_double = false;
    let mut in_comment = false;

    while i < bytes.len() {
        let b = bytes[i];
        if in_comment {
            cur.push(b as char);
            if b == b'\n' {
                in_comment = false;
            }
            i += 1;
            continue;
        }
        if !in_single && !in_double && b == b'-' && i + 1 < bytes.len() && bytes[i + 1] == b'-' {
            in_comment = true;
            cur.push_str("--");
            i += 2;
            continue;
        }
        if b == b'\'' && !in_double {
            in_single = !in_single;
            cur.push('\'');
            i += 1;
            continue;
        }
        if b == b'"' && !in_single {
            in_double = !in_double;
            cur.push('"');
            i += 1;
            continue;
        }
        if b == b';' && !in_single && !in_double {
            let trimmed = cur.trim();
            if !trimmed.is_empty() {
                out.push(trimmed.to_string());
            }
            cur.clear();
            i += 1;
            continue;
        }
        let Some(ch) = sql[i..].chars().next() else {
            break;
        };
        cur.push(ch);
        i += ch.len_utf8();
    }

    let trimmed = cur.trim();
    if !trimmed.is_empty() {
        out.push(trimmed.to_string());
    }
    out
}
} // mod sqlite_impl

#[cfg(feature = "sqlite")]
pub use sqlite_impl::DbPool;

#[cfg(not(feature = "sqlite"))]
mod slim_stub {
    use std::collections::HashMap;

    use crate::checker::SchemaDef;
    use crate::diagnostic::RuntimeError;
    use crate::tensor::Tensor;
    use crate::value::Value;

    pub struct DbPool;

    impl Default for DbPool {
        fn default() -> Self {
            Self::new()
        }
    }

    fn slim_err() -> RuntimeError {
        RuntimeError::new(
            "db",
            "SQLite (db.*) tidak tersedia pada runtime slim mora-rt; build ulang tanpa --slim",
        )
    }

    impl DbPool {
        pub fn new() -> Self {
            Self
        }

        pub fn exec(&mut self, _path: &str, _sql: &str) -> Result<i64, RuntimeError> {
            Err(slim_err())
        }

        pub fn exec_params(
            &mut self,
            _path: &str,
            _sql: &str,
            _params: &[String],
        ) -> Result<i64, RuntimeError> {
            Err(slim_err())
        }

        pub fn query_schema(
            &mut self,
            _path: &str,
            _sql: &str,
            _params: &[String],
            _schema_name: &str,
            _schemas: &HashMap<String, SchemaDef>,
        ) -> Result<Value, RuntimeError> {
            Err(slim_err())
        }

        pub fn put_vec(
            &mut self,
            _path: &str,
            _table: &str,
            _key: &str,
            _vec: &Tensor,
        ) -> Result<(), RuntimeError> {
            Err(slim_err())
        }

        pub fn get_vec(
            &mut self,
            _path: &str,
            _table: &str,
            _key: &str,
        ) -> Result<Tensor, RuntimeError> {
            Err(slim_err())
        }

        pub fn vec_keys(
            &mut self,
            _path: &str,
            _table: &str,
        ) -> Result<Vec<String>, RuntimeError> {
            Err(slim_err())
        }

        pub fn load_vecs(
            &mut self,
            _path: &str,
            _table: &str,
        ) -> Result<Tensor, RuntimeError> {
            Err(slim_err())
        }

        pub fn load_vecs_by_keys(
            &mut self,
            _path: &str,
            _table: &str,
            _keys: &[String],
        ) -> Result<Tensor, RuntimeError> {
            Err(slim_err())
        }

        pub fn delete_vec(
            &mut self,
            _path: &str,
            _table: &str,
            _key: &str,
        ) -> Result<bool, RuntimeError> {
            Err(slim_err())
        }
    }
}

#[cfg(not(feature = "sqlite"))]
pub use slim_stub::DbPool;

#[cfg(all(test, feature = "sqlite"))]
mod tests {
    use super::*;
    use std::collections::HashMap;
    use std::rc::Rc;
    use std::time::UNIX_EPOCH;

    use crate::checker::SchemaDef;
    use crate::tensor::Tensor;
    use crate::types::Type;
    use crate::value::Value;

    fn test_schemas() -> HashMap<String, SchemaDef> {
        let mut schemas = HashMap::new();
        let mut field_map = HashMap::new();
        field_map.insert("id".to_string(), Type::I64);
        field_map.insert("title".to_string(), Type::Str);
        field_map.insert("score".to_string(), Type::F32);
        field_map.insert("pinned".to_string(), Type::Bool);
        schemas.insert(
            "NoteRow".to_string(),
            SchemaDef {
                name: "NoteRow".to_string(),
                fields: vec![
                    ("id".to_string(), Type::I64),
                    ("title".to_string(), Type::Str),
                    ("score".to_string(), Type::F32),
                    ("pinned".to_string(), Type::Bool),
                ],
                field_map,
            },
        );
        schemas
    }

    #[test]
    fn sqlite_memory_and_file_persistence_plus_injection_safety() {
        let mut pool = DbPool::new();
        let schemas = test_schemas();

        pool.exec(
            ":memory:",
            "CREATE TABLE notes (id INTEGER PRIMARY KEY, title TEXT NOT NULL, score REAL NOT NULL, pinned INTEGER NOT NULL);",
        )
        .unwrap();

        let tricky = "a'; DROP TABLE notes; --";
        let changed = pool
            .exec_params(
                ":memory:",
                "INSERT INTO notes (id, title, score, pinned) VALUES (?1, ?2, ?3, ?4)",
                &[
                    "1".to_string(),
                    tricky.to_string(),
                    "0.95".to_string(),
                    "1".to_string(),
                ],
            )
            .unwrap();
        assert_eq!(changed, 1);

        let res = pool
            .query_schema(
                ":memory:",
                "SELECT id, title, score, pinned FROM notes WHERE title = ?1",
                &[tricky.to_string()],
                "NoteRow",
                &schemas,
            )
            .unwrap();
        let Value::List(rows) = res else {
            panic!("expected list");
        };
        assert_eq!(rows.len(), 1);
        let Value::Schema { name, fields } = &rows[0] else {
            panic!("expected schema row");
        };
        assert_eq!(name, "NoteRow");
        assert_eq!(fields["id"], Value::Int(1));
        assert_eq!(fields["title"], Value::Str(Rc::new(tricky.to_string())));
        assert_eq!(fields["pinned"], Value::Bool(true));

        let temp_dir = std::env::temp_dir().join(format!(
            "mora_db_unit_{}",
            std::time::SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let db_path = temp_dir.join("brain.db");
        let db_str = db_path.to_str().unwrap();
        pool.exec(
            db_str,
            "CREATE TABLE kv (k TEXT PRIMARY KEY, v TEXT NOT NULL); INSERT INTO kv VALUES ('k1', 'v1');",
        )
        .unwrap();
        drop(pool);

        let mut pool2 = DbPool::new();
        let mut kv_schemas = HashMap::new();
        let mut fmap = HashMap::new();
        fmap.insert("k".to_string(), Type::Str);
        fmap.insert("v".to_string(), Type::Str);
        kv_schemas.insert(
            "KvRow".to_string(),
            SchemaDef {
                name: "KvRow".to_string(),
                fields: vec![("k".to_string(), Type::Str), ("v".to_string(), Type::Str)],
                field_map: fmap,
            },
        );
        let persisted = pool2
            .query_schema(db_str, "SELECT k, v FROM kv", &[], "KvRow", &kv_schemas)
            .unwrap();
        let Value::List(krows) = persisted else {
            panic!("expected list");
        };
        assert_eq!(krows.len(), 1);
        let _ = std::fs::remove_dir_all(temp_dir);
    }

    #[test]
    fn sqlite_vector_blob_lifecycle() {
        let mut pool = DbPool::new();
        assert_eq!(pool.vec_keys(":memory:", "note_vecs").unwrap(), Vec::<String>::new());
        assert!(!pool.delete_vec(":memory:", "note_vecs", "missing").unwrap());
        assert!(pool.load_vecs(":memory:", "note_vecs").is_err());

        let v2 = Tensor::from_vec(vec![3], vec![0.0, 1.0, 0.0]).unwrap();
        let v1 = Tensor::from_vec(vec![3], vec![1.0, 0.0, 0.0]).unwrap();
        pool.put_vec(":memory:", "note_vecs", "note_b", &v2).unwrap();
        pool.put_vec(":memory:", "note_vecs", "note_a", &v1).unwrap();

        assert_eq!(
            pool.vec_keys(":memory:", "note_vecs").unwrap(),
            vec!["note_a".to_string(), "note_b".to_string()]
        );
        let got_a = pool.get_vec(":memory:", "note_vecs", "note_a").unwrap();
        assert_eq!(got_a.shape, vec![3]);
        assert_eq!(got_a.data, vec![1.0, 0.0, 0.0]);

        let mat = pool.load_vecs(":memory:", "note_vecs").unwrap();
        assert_eq!(mat.shape, vec![2, 3]);
        assert_eq!(mat.data, vec![1.0, 0.0, 0.0, 0.0, 1.0, 0.0]);

        assert!(pool.delete_vec(":memory:", "note_vecs", "note_a").unwrap());
        assert!(!pool.delete_vec(":memory:", "note_vecs", "note_a").unwrap());
        assert_eq!(
            pool.vec_keys(":memory:", "note_vecs").unwrap(),
            vec!["note_b".to_string()]
        );
        assert!(pool.get_vec(":memory:", "note_vecs", "note_a").is_err());
        assert!(pool.put_vec(":memory:", "bad;name", "k", &v1).is_err());
    }

    #[test]
    fn db_vec_table_cache_invalidation_on_drop() {
        let mut pool = DbPool::new();
        let v1 = Tensor::from_vec(vec![3], vec![1.0, 2.0, 3.0]).unwrap();
        pool.put_vec(":memory:", "note_vecs", "k1", &v1).unwrap();
        assert_eq!(
            pool.vec_keys(":memory:", "note_vecs").unwrap(),
            vec!["k1".to_string()]
        );
        let m1 = pool.load_vecs(":memory:", "note_vecs").unwrap();
        assert_eq!(m1.data, vec![1.0, 2.0, 3.0]);

        pool.exec(":memory:", "DROP TABLE note_vecs").unwrap();
        assert_eq!(pool.vec_keys(":memory:", "note_vecs").unwrap(), Vec::<String>::new());

        let v2 = Tensor::from_vec(vec![3], vec![4.0, 5.0, 6.0]).unwrap();
        pool.put_vec(":memory:", "note_vecs", "k2", &v2).unwrap();
        assert_eq!(
            pool.vec_keys(":memory:", "note_vecs").unwrap(),
            vec!["k2".to_string()]
        );
        let m2 = pool.load_vecs(":memory:", "note_vecs").unwrap();
        assert_eq!(m2.shape, vec![1, 3]);
        assert_eq!(m2.data, vec![4.0, 5.0, 6.0]);
    }

    #[test]
    fn db_load_vecs_zero_copy_parity() {
        let mut pool = DbPool::new();
        let v1 = Tensor::from_vec(vec![4], vec![0.5, -1.25, 2.5, 4.0]).unwrap();
        let v2 = Tensor::from_vec(vec![4], vec![1.5, 0.25, -0.5, 8.0]).unwrap();
        pool.put_vec(":memory:", "vecs", "a", &v1).unwrap();
        pool.put_vec(":memory:", "vecs", "b", &v2).unwrap();

        let all = pool.load_vecs(":memory:", "vecs").unwrap();
        assert_eq!(all.shape, vec![2, 4]);
        assert_eq!(all.data, vec![0.5, -1.25, 2.5, 4.0, 1.5, 0.25, -0.5, 8.0]);

        let sub = pool
            .load_vecs_by_keys(":memory:", "vecs", &["b".to_string(), "a".to_string()])
            .unwrap();
        assert_eq!(sub.shape, vec![2, 4]);
        assert_eq!(sub.data, vec![1.5, 0.25, -0.5, 8.0, 0.5, -1.25, 2.5, 4.0]);

        let v_bad = Tensor::from_vec(vec![3], vec![1.0, 2.0, 3.0]).unwrap();
        pool.put_vec(":memory:", "vecs", "c", &v_bad).unwrap();
        assert!(pool.load_vecs(":memory:", "vecs").is_err());
        assert!(pool
            .load_vecs_by_keys(":memory:", "vecs", &["a".to_string(), "c".to_string()])
            .is_err());
    }
}

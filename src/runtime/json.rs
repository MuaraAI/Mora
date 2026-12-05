// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 MuaraAI

use std::collections::{BTreeMap, HashMap};
use std::rc::Rc;

use serde_json::{json, Map, Value as JsonValue};

use crate::checker::SchemaDef;
use crate::diagnostic::RuntimeError;
use crate::tensor::Tensor;
use crate::types::{Dim, Type};
use crate::value::{MapKey, Value};

pub fn strip_json_code_fence(raw: &str) -> &str {
    let trimmed = raw.trim();
    let Some(after_open) = trimmed.strip_prefix("```") else {
        return trimmed;
    };
    let Some(inner) = after_open.strip_suffix("```") else {
        return trimmed;
    };
    if let Some((first_line, rest)) = inner.split_once('\n') {
        let tag = first_line.trim();
        if tag.is_empty() || (!tag.starts_with('{') && !tag.starts_with('[')) {
            return rest.trim();
        }
    } else if let Some(rest) = inner.strip_prefix("json") {
        return rest.trim();
    }
    inner.trim()
}

pub(super) fn extract_chat_content(resp_json: &JsonValue) -> Result<String, RuntimeError> {
    let content = resp_json
        .get("choices")
        .and_then(|c| c.as_array())
        .and_then(|arr| arr.first())
        .and_then(|first| first.get("message"))
        .and_then(|msg| msg.get("content"))
        .and_then(|c| c.as_str())
        .ok_or_else(|| {
            RuntimeError::new(
                "llm",
                "response chat completion tidak memiliki 'choices[0].message.content'",
            )
        })?;
    Ok(content.to_string())
}

pub fn schema_to_json_schema(
    schema_name: &str,
    schemas: &HashMap<String, SchemaDef>,
) -> Result<JsonValue, RuntimeError> {
    let def = schemas.get(schema_name).ok_or_else(|| {
        RuntimeError::new("json", format!("schema '{}' tidak ditemukan", schema_name))
    })?;
    let mut properties = Map::new();
    let mut required = Vec::with_capacity(def.fields.len());
    for (fname, fty) in &def.fields {
        properties.insert(fname.clone(), type_to_json_schema(fty, schemas)?);
        if !matches!(fty, Type::Option(_)) {
            required.push(JsonValue::String(fname.clone()));
        }
    }
    Ok(json!({
        "type": "object",
        "properties": properties,
        "required": required,
        "additionalProperties": false
    }))
}

fn type_to_json_schema(
    ty: &Type,
    schemas: &HashMap<String, SchemaDef>,
) -> Result<JsonValue, RuntimeError> {
    match ty {
        Type::I64 => Ok(json!({ "type": "integer" })),
        Type::F32 => Ok(json!({ "type": "number" })),
        Type::Bool => Ok(json!({ "type": "boolean" })),
        Type::Str => Ok(json!({ "type": "string" })),
        Type::List(inner) => Ok(json!({
            "type": "array",
            "items": type_to_json_schema(inner, schemas)?
        })),
        Type::Map(k, v) if matches!(**k, Type::Str) => Ok(json!({
            "type": "object",
            "additionalProperties": type_to_json_schema(v, schemas)?
        })),
        Type::Option(inner) => type_to_json_schema(inner, schemas),
        Type::Schema(name) => schema_to_json_schema(name, schemas),
        Type::Tensor(dims) => {
            let mut item_schema = json!({ "type": "number" });
            for _ in dims {
                item_schema = json!({ "type": "array", "items": item_schema });
            }
            Ok(item_schema)
        }
        other => Err(RuntimeError::new(
            "json",
            format!("tipe '{}' tidak didukung di JSON schema", other),
        )),
    }
}

pub fn json_value_to_mora_value(
    val: &JsonValue,
    expected: &Type,
    schemas: &HashMap<String, SchemaDef>,
    runtime_dims: &mut HashMap<String, usize>,
    sig_dims: &HashMap<String, usize>,
) -> Result<Value, RuntimeError> {
    match expected {
        Type::I64 => {
            let n = val.as_i64().ok_or_else(|| {
                RuntimeError::new("json", format!("mengharapkan integer i64, ditemukan {}", val))
            })?;
            Ok(Value::Int(n))
        }
        Type::F32 => {
            let f = val.as_f64().ok_or_else(|| {
                RuntimeError::new("json", format!("mengharapkan angka f32, ditemukan {}", val))
            })?;
            if !f.is_finite() {
                return Err(RuntimeError::new("json", "angka f32 tidak finite"));
            }
            Ok(Value::Float(f as f32, None))
        }
        Type::Bool => {
            let b = val.as_bool().ok_or_else(|| {
                RuntimeError::new("json", format!("mengharapkan boolean, ditemukan {}", val))
            })?;
            Ok(Value::Bool(b))
        }
        Type::Str => {
            let s = val.as_str().ok_or_else(|| {
                RuntimeError::new("json", format!("mengharapkan string, ditemukan {}", val))
            })?;
            Ok(Value::Str(Rc::new(s.to_string())))
        }
        Type::List(inner) => {
            let arr = val.as_array().ok_or_else(|| {
                RuntimeError::new("json", format!("mengharapkan array JSON, ditemukan {}", val))
            })?;
            let mut items = Vec::with_capacity(arr.len());
            for item in arr {
                items.push(json_value_to_mora_value(
                    item,
                    inner,
                    schemas,
                    runtime_dims,
                    sig_dims,
                )?);
            }
            Ok(Value::List(Rc::new(items)))
        }
        Type::Map(k, v) => {
            if !matches!(**k, Type::Str) {
                return Err(RuntimeError::new(
                    "json",
                    format!("JSON hanya mendukung map[str, V], bukan {}", expected),
                ));
            }
            let obj = val.as_object().ok_or_else(|| {
                RuntimeError::new("json", format!("mengharapkan JSON object, ditemukan {}", val))
            })?;
            let mut map = BTreeMap::new();
            for (raw_k, raw_v) in obj {
                let parsed_v = json_value_to_mora_value(
                    raw_v,
                    v,
                    schemas,
                    runtime_dims,
                    sig_dims,
                )?;
                map.insert(MapKey::Str(raw_k.clone()), parsed_v);
            }
            Ok(Value::Map(Rc::new(map)))
        }
        Type::Option(inner) => {
            if val.is_null() {
                Ok(Value::Option(None))
            } else {
                let parsed =
                    json_value_to_mora_value(val, inner, schemas, runtime_dims, sig_dims)?;
                Ok(Value::Option(Some(Box::new(parsed))))
            }
        }
        Type::Schema(name) => {
            let def = schemas.get(name).ok_or_else(|| {
                RuntimeError::new("json", format!("schema '{}' tidak ditemukan", name))
            })?;
            let obj = val.as_object().ok_or_else(|| {
                RuntimeError::new(
                    "json",
                    format!("mengharapkan JSON object untuk schema '{}', ditemukan {}", name, val),
                )
            })?;
            let mut fields = BTreeMap::new();
            for (fname, fty) in &def.fields {
                let Some(raw_field) = obj.get(fname) else {
                    if matches!(fty, Type::Option(_)) {
                        fields.insert(fname.clone(), Value::Option(None));
                        continue;
                    }
                    return Err(RuntimeError::new(
                        "json",
                        format!("field wajib '{}.{}' tidak ditemukan di JSON", name, fname),
                    ));
                };
                let parsed_field = json_value_to_mora_value(
                    raw_field,
                    fty,
                    schemas,
                    runtime_dims,
                    sig_dims,
                )
                .map_err(|e| {
                    RuntimeError::new(
                        e.kind,
                        format!("pada field '{}.{}': {}", name, fname, e.message),
                    )
                })?;
                fields.insert(fname.clone(), parsed_field);
            }
            Ok(Value::Schema {
                name: name.clone(),
                fields: Rc::new(fields),
            })
        }
        Type::Tensor(dims) => {
            let mut actual_shape = vec![None; dims.len()];
            let mut flat = Vec::new();
            parse_json_tensor_rec(val, dims.len(), 0, &mut actual_shape, &mut flat)?;
            let resolved_shape: Vec<usize> = actual_shape
                .into_iter()
                .map(|opt| opt.unwrap_or(0))
                .collect();
            let tensor = Tensor::from_vec(resolved_shape, flat)?;
            enforce_tensor_dims(&tensor, dims, runtime_dims, sig_dims)?;
            Ok(Value::Tensor(Rc::new(tensor)))
        }
        other => Err(RuntimeError::new(
            "json",
            format!("tidak dapat decode JSON ke tipe '{}'", other),
        )),
    }
}

fn parse_json_tensor_rec(
    val: &JsonValue,
    rank: usize,
    axis: usize,
    shape: &mut [Option<usize>],
    out: &mut Vec<f32>,
) -> Result<(), RuntimeError> {
    if axis == rank {
        let f = val.as_f64().ok_or_else(|| {
            RuntimeError::new("json", format!("elemen tensor harus angka, ditemukan {}", val))
        })?;
        if !f.is_finite() {
            return Err(RuntimeError::new("json", "elemen tensor tidak finite"));
        }
        out.push(f as f32);
        return Ok(());
    }
    let arr = val.as_array().ok_or_else(|| {
        RuntimeError::new(
            "json",
            format!("mengharapkan array JSON pada axis tensor ke-{}", axis),
        )
    })?;
    match shape[axis] {
        Some(prev) if prev != arr.len() => {
            return Err(RuntimeError::new(
                "shape",
                format!(
                    "panjang array tensor tidak seragam pada axis {}: sebelumnya {}, sekarang {}",
                    axis,
                    prev,
                    arr.len()
                ),
            ));
        }
        None => shape[axis] = Some(arr.len()),
        _ => {}
    }
    for item in arr {
        parse_json_tensor_rec(item, rank, axis + 1, shape, out)?;
    }
    Ok(())
}

pub fn parse_json_tensor_literal(raw: &str, rank: usize) -> Result<Tensor, RuntimeError> {
    let val: JsonValue = serde_json::from_str(raw)
        .map_err(|e| RuntimeError::new("json", format!("gagal parse JSON: {}", e)))?;
    let mut actual_shape = vec![None; rank];
    let mut flat = Vec::new();
    parse_json_tensor_rec(&val, rank, 0, &mut actual_shape, &mut flat)?;
    let resolved_shape: Vec<usize> = actual_shape
        .into_iter()
        .map(|opt| opt.unwrap_or(0))
        .collect();
    Tensor::from_vec(resolved_shape, flat)
}

pub fn enforce_tensor_dims(
    tensor: &Tensor,
    expected_dims: &[Dim],
    runtime_dims: &mut HashMap<String, usize>,
    sig_dims: &HashMap<String, usize>,
) -> Result<(), RuntimeError> {
    if tensor.shape.len() != expected_dims.len() {
        return Err(RuntimeError::new(
            "shape",
            format!(
                "rank tensor tidak cocok saat runtime: mengharapkan {}, ditemukan {} ({:?})",
                expected_dims.len(),
                tensor.shape.len(),
                tensor.shape
            ),
        ));
    }
    for (axis, (dim_spec, &actual)) in expected_dims.iter().zip(tensor.shape.iter()).enumerate() {
        match dim_spec {
            Dim::Lit(expected) => {
                if actual != *expected {
                    return Err(RuntimeError::new(
                        "shape",
                        format!(
                            "assertion shape runtime gagal pada axis {}: mengharapkan {}, ditemukan {}",
                            axis, expected, actual
                        ),
                    ));
                }
            }
            Dim::Runtime(sym) => {
                if let Some(&bound) = runtime_dims.get(sym) {
                    if actual != bound {
                        return Err(RuntimeError::new(
                            "shape",
                            format!(
                                "dimensi runtime '?{}' tidak cocok pada axis {}: sebelumnya {}, sekarang {}",
                                sym, axis, bound, actual
                            ),
                        ));
                    }
                } else {
                    runtime_dims.insert(sym.clone(), actual);
                }
            }
            Dim::Sym(sym) => {
                if let Some(&bound) = sig_dims.get(sym) {
                    if actual != bound {
                        return Err(RuntimeError::new(
                            "shape",
                            format!(
                                "dimensi simbolik '{}' tidak cocok pada axis {}: mengharapkan {}, ditemukan {}",
                                sym, axis, bound, actual
                            ),
                        ));
                    }
                }
            }
            Dim::BinOp { .. } => {
                let expected = dim_spec
                    .eval(sig_dims, runtime_dims)
                    .map_err(|msg| RuntimeError::new("shape", msg))?;
                if let Some(exp) = expected {
                    if actual != exp {
                        return Err(RuntimeError::new(
                            "shape",
                            format!(
                                "ekspresi dimensi '{}' tidak cocok pada axis {}: mengharapkan {}, ditemukan {}",
                                dim_spec, axis, exp, actual
                            ),
                        ));
                    }
                }
            }
        }
    }
    Ok(())
}

pub fn mora_value_to_json_value(val: &Value) -> Result<JsonValue, RuntimeError> {
    match val {
        Value::Int(n) => Ok(json!(n)),
        Value::Float(f, _) => serde_json::Number::from_f64(*f as f64)
            .map(JsonValue::Number)
            .ok_or_else(|| RuntimeError::new("json", "angka float tidak valid untuk JSON")),
        Value::Bool(b) => Ok(json!(b)),
        Value::Str(s) => Ok(JsonValue::String(s.as_str().to_string())),
        Value::List(xs) => {
            let mut arr = Vec::with_capacity(xs.len());
            for item in xs.iter() {
                arr.push(mora_value_to_json_value(item)?);
            }
            Ok(JsonValue::Array(arr))
        }
        Value::Map(m) => {
            let mut obj = Map::new();
            for (k, v) in m.iter() {
                obj.insert(k.to_string(), mora_value_to_json_value(v)?);
            }
            Ok(JsonValue::Object(obj))
        }
        Value::Schema { fields, .. } => {
            let mut obj = Map::new();
            for (k, v) in fields.iter() {
                obj.insert(k.clone(), mora_value_to_json_value(v)?);
            }
            Ok(JsonValue::Object(obj))
        }
        Value::Option(opt) => match opt {
            Some(inner) => mora_value_to_json_value(inner),
            None => Ok(JsonValue::Null),
        },
        Value::Result(res) => {
            let mut obj = Map::new();
            match res {
                Ok(v) => {
                    obj.insert("ok".to_string(), mora_value_to_json_value(v)?);
                }
                Err(e) => {
                    obj.insert("err".to_string(), mora_value_to_json_value(e)?);
                }
            }
            Ok(JsonValue::Object(obj))
        }
        Value::Enum {
            enum_name,
            variant,
            fields,
        } => {
            let mut obj = Map::new();
            obj.insert("enum".to_string(), JsonValue::String(enum_name.clone()));
            obj.insert("variant".to_string(), JsonValue::String(variant.clone()));
            let mut arr = Vec::with_capacity(fields.len());
            for item in fields.iter() {
                arr.push(mora_value_to_json_value(item)?);
            }
            obj.insert("fields".to_string(), JsonValue::Array(arr));
            Ok(JsonValue::Object(obj))
        }
        Value::Tensor(t) => tensor_to_json_rec(&t.data, &t.shape, 0),
        other => Err(RuntimeError::new(
            "json",
            format!("nilai '{}' tidak dapat diserialisasi ke JSON", other),
        )),
    }
}

fn tensor_to_json_rec(data: &[f32], shape: &[usize], axis: usize) -> Result<JsonValue, RuntimeError> {
    if shape.is_empty() {
        return Ok(json!([]));
    }
    if axis == shape.len() - 1 {
        let mut arr = Vec::with_capacity(data.len());
        for &v in data {
            let num = serde_json::Number::from_f64(v as f64)
                .ok_or_else(|| RuntimeError::new("json", "elemen tensor tidak finite"))?;
            arr.push(JsonValue::Number(num));
        }
        return Ok(JsonValue::Array(arr));
    }
    let count = shape[axis];
    let stride = data.len().checked_div(count).unwrap_or(0);
    let mut out = Vec::with_capacity(count);
    for i in 0..count {
        let slice = &data[i * stride..(i + 1) * stride];
        out.push(tensor_to_json_rec(slice, shape, axis + 1)?);
    }
    Ok(JsonValue::Array(out))
}

//! Room variables: a named value kept as a durable room record, so sessions and agents read the same material
//! once instead of loading it again, and a short Rhai script computes over them and returns only the result.
//! The script and its result are kept as a room record too, so the work stays in the library's memory.
use crate::records;
use rhai::{Dynamic, Engine, Map, Scope};
use serde_json::{Value, json};
use std::io::Read;

pub fn run(args: &[String]) -> Result<(), String> {
    let (action, rest) = args.split_first().ok_or("expected var put, get, list or eval")?;
    let mut args = rest.to_vec();
    let library = crate::option(&mut args, "--library")?.unwrap_or_else(records::default_library);
    let room = crate::option(&mut args, "--room")?.unwrap_or_else(|| "meeting".into());
    let result = match (action.as_str(), args.as_slice()) {
        ("put", [name]) if is_name(name) => {
            let mut value = String::new();
            std::io::stdin().read_to_string(&mut value).map_err(|e| e.to_string())?;
            records::store(&library, &room, name, &query(&room), &value, "")?
        }
        ("get", [name]) => latest(&library, &room)?.into_iter().find(|(n, _)| n == name).map_or(Value::Null, |(_, v)| v),
        ("list", []) => json!({"vars": latest(&library, &room)?.into_iter().map(|(n, _)| n).collect::<Vec<_>>()}),
        ("eval", [code]) => {
            let vars = latest(&library, &room)?;
            let result = eval(&vars, code)?;
            let kept = records::store(&library, &room, code, &format!("{}/eval", query(&room)), &result.to_string(), "")?;
            json!({"result": result, "record": kept["id"]})
        }
        _ => return Err("use var put NAME (value on standard input), var get NAME, var list or var eval CODE, each with optional --room ROOM and --library KEY; NAME is letters, digits and _".into()),
    };
    println!("{result}");
    Ok(())
}

fn query(room: &str) -> String {
    format!("var/{room}")
}

/// A variable name a script can use as it is.
fn is_name(name: &str) -> bool {
    name.chars().next().is_some_and(|c| c.is_ascii_alphabetic() || c == '_') && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// The latest value of each variable in the room, oldest name first. A value that is JSON is read as JSON, any other as text.
// SIMPLIFY: reads every put of the room and keeps the last per name — a room with very many puts should keep one row per name.
fn latest(library: &str, room: &str) -> Result<Vec<(String, Value)>, String> {
    let rows = records::recall(library, "query", &query(room))?;
    let mut vars: Vec<(String, Value)> = Vec::new();
    for row in rows["records"].as_array().ok_or("invalid room records")? {
        let (Some(name), Some(text)) = (row["question"].as_str(), row["answer"].as_str()) else { continue };
        if row["room"] != room || !is_name(name) {
            continue;
        }
        let value = serde_json::from_str(text).unwrap_or_else(|_| Value::String(text.to_string()));
        vars.retain(|(n, _)| n != name);
        vars.push((name.to_string(), value));
    }
    Ok(vars)
}

/// Runs a script over the room variables with limits, and returns its value as JSON.
fn eval(vars: &[(String, Value)], code: &str) -> Result<Value, String> {
    let mut engine = Engine::new();
    // 근거: 옛 파이썬 방 실행 30초 기본 상한 안에 드는 연산 수(Rhai 한 연산 수십 ns, 백만 번 ≈ 1초 미만) — 끝없는 고리를 끊는다
    engine.set_max_operations(1_000_000);
    // 근거: CVE-2024-36760(깊은 재귀로 스택 넘침) 막기 — Rhai 문서 권장 범위 안
    engine.set_max_call_levels(32);
    engine.set_max_expr_depths(64, 32);
    // 근거: 결과는 실 기록 답 칸 하나에 남는다 — 기록 답 상한 20000자의 수십 배까지만 계산 중 허용
    engine.set_max_string_size(1 << 20);
    engine.set_max_array_size(1 << 20);
    engine.set_max_map_size(1 << 20);
    let mut scope = Scope::new();
    for (name, value) in vars {
        scope.push_constant(name.as_str(), to_dynamic(value));
    }
    let out = engine.eval_with_scope::<Dynamic>(&mut scope, code).map_err(|e| e.to_string())?;
    Ok(to_json(&out))
}

fn to_dynamic(value: &Value) -> Dynamic {
    match value {
        Value::Null => Dynamic::UNIT,
        Value::Bool(b) => (*b).into(),
        Value::Number(n) => n.as_i64().map(Dynamic::from).unwrap_or_else(|| Dynamic::from(n.as_f64().unwrap_or(0.0))),
        Value::String(s) => s.clone().into(),
        Value::Array(items) => Dynamic::from_array(items.iter().map(to_dynamic).collect()),
        Value::Object(map) => Dynamic::from_map(map.iter().map(|(k, v)| (k.as_str().into(), to_dynamic(v))).collect::<Map>()),
    }
}

fn to_json(value: &Dynamic) -> Value {
    if value.is_unit() {
        Value::Null
    } else if let Ok(b) = value.as_bool() {
        json!(b)
    } else if let Ok(i) = value.as_int() {
        json!(i)
    } else if let Ok(f) = value.as_float() {
        json!(f)
    } else if value.is_string() {
        Value::String(value.clone().into_string().unwrap_or_default())
    } else if value.is_array() {
        Value::Array(value.clone().into_array().unwrap_or_default().iter().map(to_json).collect())
    } else if value.is_map() {
        Value::Object(value.clone().cast::<Map>().iter().map(|(k, v)| (k.to_string(), to_json(v))).collect())
    } else {
        Value::String(value.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn vars() -> Vec<(String, Value)> {
        vec![("rows".into(), json!([{"name": "a", "n": 3}, {"name": "b", "n": 5}])), ("note".into(), json!("hello"))]
    }

    #[test]
    fn a_script_computes_over_room_variables_and_returns_json() {
        let sum = eval(&vars(), "let t = 0; for r in rows { t += r.n } t").unwrap();
        assert_eq!(sum, json!(8));
        let picked = eval(&vars(), "rows.filter(|r| r.n > 4).map(|r| r.name)").unwrap();
        assert_eq!(picked, json!(["b"]));
        assert_eq!(eval(&vars(), "note.len()").unwrap(), json!(5));
    }

    #[test]
    fn endless_loops_deep_recursion_and_missing_names_fail_instead_of_hanging() {
        assert!(eval(&[], "loop {}").is_err());
        assert!(eval(&[], "fn f(x) { f(x + 1) } f(0)").is_err());
        assert!(eval(&[], "no_such_var + 1").is_err());
    }

    #[test]
    fn names_are_script_identifiers() {
        assert!(is_name("rows") && is_name("_x1"));
        assert!(!is_name("1x") && !is_name("a-b") && !is_name(""));
    }
}

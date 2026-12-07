//! MCP server over stdio (`--mcp`): lets Claude query FM27 through this tool.
//! Each tool runs this same executable with the matching CLI options and returns its text output,
//! so the MCP side stays a thin adapter over the CLI.

use serde_json::{Value, json};
use std::io::{BufRead, Write};

/// (tool name, description, input schema properties, required).
fn tools() -> Value {
    let filters = json!({
        "max_age": {"type": "integer", "description": "maximum age"},
        "min_ca": {"type": "integer", "description": "minimum current ability"},
        "min_pa": {"type": "integer", "description": "minimum potential ability"},
        "max_value": {"type": "integer", "description": "maximum market value in euros (FM's estimate; asking prices are often 1.3-2x)"},
        "min_pos": {"type": "integer", "description": "minimum familiarity 1-20 with the slot position (default 15)"},
        "club": {"type": "string", "description": "only clubs whose name contains this"},
        "exclude": {"type": "string", "description": "leave out clubs whose name contains this (e.g. the user's club)"},
        "nation": {"type": "string", "description": "only players whose nationality or continent contains this (FM's Portuguese names, e.g. europa, brasil)"},
        "women": {"type": "boolean", "description": "women's football"},
        "future": {"type": "boolean", "description": "rank by projected role score at PCA (for youngsters)"},
        "meta": {"type": "boolean", "description": "FM27 engine meta: Acceleration, Pace and Strength weighted as key attributes in every outfield slot"},
        "top": {"type": "integer", "description": "players per slot (default 5)"},
        "shortlist": {"type": "string", "description": "also export the listed players as an FM27 shortlist with this name"}
    });
    json!([
        {
            "name": "list_tactics",
            "description": "List the FM27 tactic files (.fmf) the user has saved.",
            "inputSchema": {"type": "object", "properties": {}}
        },
        {
            "name": "rank_players",
            "description": "For every slot of an FM27 tactic, rank the players of the save loaded in FM27 (CA/PA, PCA = projected CA in ~4 years, role score now and at PCA, value, hidden Professionalism/Ambition). Reads live game memory.",
            "inputSchema": {"type": "object", "properties": merge(json!({"tactic": {"type": "string", "description": "tactic file name from list_tactics"}}), &filters), "required": ["tactic"]}
        },
        {
            "name": "player",
            "description": "Full profile of players matching a name: attributes, positions, hidden personality, PCA and fit for each slot of the tactic.",
            "inputSchema": {"type": "object", "properties": {"tactic": {"type": "string"}, "name": {"type": "string"}, "meta": {"type": "boolean", "description": "FM27 engine meta weighting (Acceleration, Pace, Strength)"}}, "required": ["tactic", "name"]}
        },
        {
            "name": "rank_staff",
            "description": "Rank FM27 staff for a job (only people FM rates 15+ for it), with preferred formations and optional scouting knowledge of a nation.",
            "inputSchema": {"type": "object", "properties": {
                "job": {"type": "string", "enum": ["td", "loans", "assistant", "attacking", "defending", "possession", "tactical", "technical", "fitness", "goalkeeping", "setpieces", "youth", "scout", "physio", "sportsscience", "analyst", "dof", "manager", "all"]},
                "nation": {"type": "string", "description": "only staff who know this nation (FM's Portuguese name, e.g. brasil)"},
                "max_age": {"type": "integer"},
                "club": {"type": "string"},
                "exclude": {"type": "string"},
                "top": {"type": "integer"},
                "shortlist": {"type": "string", "description": "also export the listed staff as an FM27 staff shortlist"}
            }, "required": ["job"]}
        },
        {
            "name": "staff",
            "description": "Full profile of staff matching a name: attributes with FM labels, licence, formations, job ratings, nation knowledge.",
            "inputSchema": {"type": "object", "properties": {"name": {"type": "string"}}, "required": ["name"]}
        }
    ])
}

fn merge(mut a: Value, b: &Value) -> Value {
    if let (Some(a), Some(b)) = (a.as_object_mut(), b.as_object()) {
        a.extend(b.clone());
    }
    a
}

/// CLI arguments for a tool call.
fn cli_args(name: &str, a: &Value) -> Result<Vec<String>, String> {
    let s = |k: &str| a.get(k).and_then(Value::as_str).map(str::to_string);
    let tactic = || -> Result<String, String> {
        let t = s("tactic").ok_or("tactic is required")?;
        let local = crate::gui::tactics_dir().join(&t);
        Ok(if local.is_file() { local.display().to_string() } else { t })
    };
    let mut out = Vec::new();
    let mut opts = |keys: &[&str]| {
        for &k in keys {
            match a.get(k) {
                Some(Value::Bool(true)) => out.push(format!("--{}", k.replace('_', "-"))),
                Some(Value::Number(n)) => out.extend([format!("--{}", k.replace('_', "-")), n.to_string()]),
                Some(Value::String(v)) => out.extend([format!("--{}", k.replace('_', "-")), v.clone()]),
                _ => {}
            }
        }
    };
    match name {
        "rank_players" => {
            opts(&["max_age", "min_ca", "min_pa", "max_value", "min_pos", "club", "exclude", "nation", "women", "future", "meta", "top", "shortlist"]);
            out.insert(0, tactic()?);
        }
        "player" => {
            opts(&["meta"]);
            out.splice(0..0, [tactic()?, "--player".into(), s("name").ok_or("name is required")?]);
        }
        "rank_staff" => {
            opts(&["nation", "max_age", "club", "exclude", "top", "shortlist"]);
            out.splice(0..0, ["--staff".to_string(), s("job").ok_or("job is required")?]);
        }
        "staff" => out = vec!["--staff-name".into(), s("name").ok_or("name is required")?],
        _ => return Err(format!("unknown tool {name}")),
    }
    Ok(out)
}

fn call(name: &str, args: &Value) -> (String, bool) {
    if name == "list_tactics" {
        let files: Vec<String> = std::fs::read_dir(crate::gui::tactics_dir())
            .into_iter()
            .flatten()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .filter(|n| n.to_lowercase().ends_with(".fmf"))
            .collect();
        return (files.join("\n"), false);
    }
    let run = cli_args(name, args).and_then(|a| {
        let exe = std::env::current_exe().map_err(|e| e.to_string())?;
        std::process::Command::new(exe).args(a).output().map_err(|e| e.to_string())
    });
    match run {
        Ok(o) if o.status.success() => (String::from_utf8_lossy(&o.stdout).into_owned(), false),
        Ok(o) => (format!("{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr)), true),
        Err(e) => (e, true),
    }
}

fn reply(msg: &Value) -> Option<Value> {
    let id = msg.get("id")?.clone(); // notifications get no reply
    let params = msg.get("params").cloned().unwrap_or(Value::Null);
    let result = match msg.get("method").and_then(Value::as_str).unwrap_or("") {
        "initialize" => json!({
            "protocolVersion": params.get("protocolVersion").cloned().unwrap_or(json!("2025-06-18")),
            "capabilities": {"tools": {}},
            "serverInfo": {"name": "fm-tactic-scout", "version": env!("CARGO_PKG_VERSION")}
        }),
        "ping" => json!({}),
        "tools/list" => json!({"tools": tools()}),
        "tools/call" => {
            let name = params.get("name").and_then(Value::as_str).unwrap_or("");
            let (text, is_error) = call(name, params.get("arguments").unwrap_or(&json!({})));
            json!({"content": [{"type": "text", "text": text}], "isError": is_error})
        }
        m => return Some(json!({"jsonrpc": "2.0", "id": id, "error": {"code": -32601, "message": format!("method not found: {m}")}})),
    };
    Some(json!({"jsonrpc": "2.0", "id": id, "result": result}))
}

pub fn serve() -> Result<(), String> {
    let stdout = std::io::stdout();
    for line in std::io::stdin().lock().lines() {
        let line = line.map_err(|e| e.to_string())?;
        if line.trim().is_empty() {
            continue;
        }
        let answer = match serde_json::from_str::<Value>(&line) {
            Ok(msg) => reply(&msg),
            Err(e) => Some(json!({"jsonrpc": "2.0", "id": null, "error": {"code": -32700, "message": e.to_string()}})),
        };
        if let Some(a) = answer {
            let mut out = stdout.lock();
            writeln!(out, "{a}").and_then(|_| out.flush()).map_err(|e| e.to_string())?;
        }
    }
    Ok(())
}

#[cfg(test)]
#[test]
fn maps_tool_calls_to_cli() {
    let a = cli_args("rank_staff", &json!({"job": "scout", "nation": "brasil", "top": 5})).unwrap();
    assert_eq!(a, ["--staff", "scout", "--nation", "brasil", "--top", "5"]);
    let a = cli_args("rank_players", &json!({"tactic": "x.fmf", "max_age": 19, "future": true})).unwrap();
    assert_eq!(a, ["x.fmf", "--max-age", "19", "--future"]);
    assert!(reply(&json!({"jsonrpc": "2.0", "method": "notifications/initialized"})).is_none());
    let list = reply(&json!({"jsonrpc": "2.0", "id": 1, "method": "tools/list"})).unwrap();
    assert_eq!(list["result"]["tools"].as_array().unwrap().len(), 5);
}

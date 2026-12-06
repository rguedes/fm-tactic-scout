//! Browser UI: a tiny std-only HTTP server on 127.0.0.1 serving one page plus a JSON API.

use crate::{Filters, date_text, fm, fold, rank, read_fm, roles, tactic};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;

const PAGE: &str = include_str!("ui.html");
const MAX_TACTIC_BYTES: u64 = 1 << 20;
const MAX_BODY_BYTES: usize = 256 * 1024;

struct State {
    players: Vec<fm::Player>,
    date: Option<fm::GameDate>,
    club: Option<String>,
    catalog: roles::Catalog,
    dir: PathBuf,
}

pub fn serve(port: u16, open_browser: bool) -> Result<(), String> {
    let listener = TcpListener::bind(("127.0.0.1", port)).map_err(|e| format!("port {port}: {e}"))?;
    let url = format!("http://127.0.0.1:{port}/");
    println!("FM Tactic Scout UI: {url}  (Ctrl+C to stop)");
    if open_browser {
        let _ = std::process::Command::new("cmd").args(["/C", "start", "", &url]).spawn();
    }
    let mut state = State { players: Vec::new(), date: None, club: None, catalog: roles::Catalog::load(), dir: tactics_dir() };
    // ponytail: one request at a time; fine for a single local user.
    for stream in listener.incoming().flatten() {
        if let Err(e) = handle(stream, &mut state) {
            eprintln!("request failed: {e}");
        }
    }
    Ok(())
}

fn fm_dir(sub: &str) -> PathBuf {
    PathBuf::from(std::env::var("USERPROFILE").unwrap_or_default())
        .join("Documents/Sports Interactive/Football Manager 27")
        .join(sub)
}

pub(crate) fn tactics_dir() -> PathBuf {
    fm_dir("tactics")
}

/// `<name>.fmf` in FM27's shortlists folder (a full path is used as is).
pub(crate) fn shortlist_path(name: &str) -> PathBuf {
    let p = PathBuf::from(name);
    if p.is_absolute() { p } else { fm_dir("shortlists").join(format!("{name}.fmf")) }
}

/// Writes `<name>.fmf` into FM27's shortlists folder; never overwrites an existing file.
fn save_shortlist(params: &[(String, String)]) -> Result<String, String> {
    let name = param(params, "name").trim();
    let ids: Vec<u32> = param(params, "ids")
        .split(',')
        .filter(|s| !s.trim().is_empty())
        .map(|s| s.trim().parse::<u32>().map_err(|_| format!("invalid player id: {s}")))
        .collect::<Result<_, _>>()?;
    export_shortlist(name, &ids, false)
}

/// Writes `<name>.fmf` with these person IDs into FM27's shortlists folder; never overwrites.
pub fn export_shortlist(name: &str, ids: &[u32], staff: bool) -> Result<String, String> {
    let dir = fm_dir("shortlists");
    // Reuse the format version of a shortlist the installed game wrote.
    let version = std::fs::read_dir(&dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.path().extension().is_some_and(|x| x.eq_ignore_ascii_case("fmf")))
        .filter(|e| e.metadata().is_ok_and(|m| m.len() <= MAX_TACTIC_BYTES))
        .find_map(|e| std::fs::read(e.path()).ok().and_then(|b| crate::shortlist::read(&b).ok()))
        .map_or(crate::shortlist::FALLBACK_VERSION, |(_, v, _)| v);
    let bytes = crate::shortlist::write(name, ids, version, staff)?;
    let safe: String = name
        .chars()
        .map(|c| if c.is_control() || r#"<>:"/\|?*"#.contains(c) { '_' } else { c })
        .take(100)
        .collect();
    let safe = safe.trim_matches(|c: char| c == '.' || c.is_whitespace());
    if safe.is_empty() {
        return Err("invalid shortlist name".into());
    }
    std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    for n in 1..100 {
        let file = if n == 1 { format!("{safe}.fmf") } else { format!("{safe} ({n}).fmf") };
        match std::fs::OpenOptions::new().write(true).create_new(true).open(dir.join(&file)) {
            Ok(mut f) => {
                f.write_all(&bytes).map_err(|e| format!("{file}: {e}"))?;
                return Ok(format!("{{\"file\":{},\"players\":{}}}", js(&file), ids.len()));
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(format!("{file}: {e}")),
        }
    }
    Err("too many shortlists with this name".into())
}

fn handle(stream: TcpStream, st: &mut State) -> std::io::Result<()> {
    let mut reader = BufReader::new(stream.try_clone()?);
    let mut request = String::new();
    (&mut reader).take(8192).read_line(&mut request)?;
    let mut content_length = 0usize;
    for _ in 0..100 {
        let mut header = String::new();
        if (&mut reader).take(8192).read_line(&mut header)? <= 2 {
            break;
        }
        if let Some((k, v)) = header.split_once(':') {
            if k.trim().eq_ignore_ascii_case("content-length") {
                content_length = v.trim().parse().unwrap_or(0);
            }
        }
    }
    let mut parts = request.split_whitespace();
    let method = parts.next().unwrap_or("GET");
    let target = parts.next().unwrap_or("/");
    let (path, query) = target.split_once('?').unwrap_or((target, ""));
    let mut params = parse_query(query);
    if method == "POST" {
        if content_length > MAX_BODY_BYTES {
            return respond(stream, "413 Payload Too Large", "text/plain", "body too large");
        }
        let mut body = vec![0u8; content_length];
        reader.read_exact(&mut body)?;
        params.extend(parse_query(&String::from_utf8_lossy(&body)));
    }

    let result = match path {
        "/" => return respond(stream, "200 OK", "text/html; charset=utf-8", PAGE),
        "/api/tactics" => tactics(st),
        "/api/load" => load(st),
        "/api/status" if !st.players.is_empty() => Ok(status_json(st)),
        "/api/status" => load(st),
        "/api/rank" => rank_all(st, &params),
        "/api/shortlist" if method == "POST" => save_shortlist(&params),
        _ => return respond(stream, "404 Not Found", "text/plain", "not found"),
    };
    match result {
        Ok(json) => respond(stream, "200 OK", "application/json", &json),
        Err(e) => respond(stream, "400 Bad Request", "application/json", &format!("{{\"error\":{}}}", js(&e))),
    }
}

fn respond(mut s: TcpStream, status: &str, kind: &str, body: &str) -> std::io::Result<()> {
    write!(
        s,
        "HTTP/1.1 {status}\r\nContent-Type: {kind}\r\nContent-Length: {}\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n{body}",
        body.len()
    )
}

fn tactics(st: &State) -> Result<String, String> {
    let entries = std::fs::read_dir(&st.dir).map_err(|e| format!("{}: {e}", st.dir.display()))?;
    let mut items: Vec<(String, String)> = entries
        .flatten()
        .filter_map(|e| e.file_name().into_string().ok())
        .filter(|n| n.to_lowercase().ends_with(".fmf"))
        .map(|file| {
            let name = read_tactic(st, &file).map(|t| t.name).unwrap_or_else(|_| file.clone());
            (file, name)
        })
        .collect();
    items.sort();
    let list: Vec<String> = items.iter().map(|(f, n)| format!("{{\"file\":{},\"name\":{}}}", js(f), js(n))).collect();
    Ok(format!("[{}]", list.join(",")))
}

fn load(st: &mut State) -> Result<String, String> {
    let (players, save) = read_fm()?;
    st.players = players;
    st.date = save.date;
    st.club = save.club;
    Ok(status_json(st))
}

fn status_json(st: &State) -> String {
    let date = st.date.map_or(String::new(), |(y, d)| date_text(y, d));
    format!(
        "{{\"count\":{},\"date\":{},\"club\":{}}}",
        st.players.len(),
        js(&date),
        js(st.club.as_deref().unwrap_or(""))
    )
}

/// Only plain file names inside the FM27 tactics folder are accepted (no paths).
fn read_tactic(st: &State, file: &str) -> Result<tactic::Tactic, String> {
    if file.is_empty() || file.contains(['/', '\\', ':']) || file.contains("..") || !file.to_lowercase().ends_with(".fmf") {
        return Err("invalid tactic file".into());
    }
    let path = st.dir.join(file);
    let size = std::fs::metadata(&path).map_err(|e| format!("{file}: {e}"))?.len();
    if size > MAX_TACTIC_BYTES {
        return Err(format!("{file}: file too large for a tactic"));
    }
    tactic::parse_fmf(&std::fs::read(&path).map_err(|e| format!("{file}: {e}"))?)
}

fn param<'a>(params: &'a [(String, String)], key: &str) -> &'a str {
    params.iter().find(|(k, _)| k == key).map_or("", |(_, v)| v.as_str())
}

fn rank_all(st: &mut State, params: &[(String, String)]) -> Result<String, String> {
    let get = |k: &str| param(params, k);
    let tactic = read_tactic(st, get("file"))?;
    if st.players.is_empty() {
        load(st)?;
    }
    let num = |k: &str| get(k).trim().parse::<u32>().ok();
    let club = fold(get("club").trim());
    let exclude = fold(get("exclude").trim());
    let f = Filters {
        top: num("top").unwrap_or(30).min(200) as usize,
        min_pos: num("min_pos").unwrap_or(15).min(20) as u8,
        max_age: num("max_age").map(|v| v as u16),
        min_ca: num("min_ca").unwrap_or(0).min(200) as i16,
        min_pa: num("min_pa").unwrap_or(0).min(200) as i16,
        max_value: num("max_value"),
        club: (!club.is_empty()).then_some(club),
        exclude: (!exclude.is_empty()).then_some(exclude),
        women: get("women") == "1",
        future: get("future") == "1",
        nation: None,
    };
    let slots: Vec<String> = tactic
        .slots
        .iter()
        .map(|(ip, oop)| {
            let weights = st.catalog.slot(ip, oop);
            let mut key: Vec<usize> = weights.iter().filter(|(_, w)| **w == 2).map(|(a, _)| *a).collect();
            key.sort_by_key(|a| fm::ATTRIBUTES[*a]);
            let ranked = rank(&st.players, &weights, roles::position_index(&ip.position), &f);
            let players: Vec<String> = ranked
                .iter()
                .take(f.top)
                .map(|(score, rating, p)| {
                    let attrs: Vec<String> = key.iter().map(|a| p.attributes[*a].to_string()).collect();
                    format!(
                        "{{\"uid\":{},\"name\":{},\"age\":{},\"club\":{},\"ca\":{},\"pa\":{},\"pca\":{},\"pos\":{},\"score\":{:.1},\"fut\":{},\"value\":{},\"attrs\":[{}]}}",
                        p.uid,
                        js(&p.name),
                        p.age.map_or("null".into(), |a| a.to_string()),
                        js(&p.club),
                        p.ca,
                        p.pa,
                        crate::pca(p),
                        rating,
                        score,
                        crate::future_score(p, &weights).map_or("null".into(), |s| format!("{s:.1}")),
                        p.value,
                        attrs.join(",")
                    )
                })
                .collect();
            let key_names: Vec<String> = key.iter().map(|a| js(fm::ATTRIBUTES[*a])).collect();
            format!(
                "{{\"position\":{},\"ip\":{},\"oop\":{},\"key\":[{}],\"total\":{},\"players\":[{}]}}",
                js(&ip.position),
                role_json(ip),
                role_json(oop),
                key_names.join(","),
                ranked.len(),
                players.join(",")
            )
        })
        .collect();
    Ok(format!(
        "{{\"tactic\":{{\"name\":{},\"mentality\":{}}},\"status\":{},\"slots\":[{}]}}",
        js(&tactic.name),
        js(&tactic.mentality),
        status_json(st),
        slots.join(",")
    ))
}

fn role_json(r: &tactic::Role) -> String {
    format!("{{\"position\":{},\"role\":{},\"duty\":{}}}", js(&r.position), js(&r.role), js(&r.duty))
}

fn js(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

fn parse_query(q: &str) -> Vec<(String, String)> {
    q.split('&')
        .filter_map(|kv| kv.split_once('='))
        .map(|(k, v)| (decode(k), decode(v)))
        .collect()
}

fn decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'+' => out.push(b' '),
            b'%' if i + 2 < b.len() => {
                match u8::from_str_radix(std::str::from_utf8(&b[i + 1..i + 3]).unwrap_or(""), 16) {
                    Ok(v) => {
                        out.push(v);
                        i += 2;
                    }
                    Err(_) => out.push(b'%'),
                }
            }
            c => out.push(c),
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

#[cfg(test)]
mod tests {
    #[test]
    fn decodes_and_escapes() {
        assert_eq!(super::decode("bayern+m%C3%BCnchen"), "bayern münchen");
        assert_eq!(super::decode("100%"), "100%");
        assert_eq!(super::js("a\"b\\c\n"), "\"a\\\"b\\\\c\\u000a\"");
    }
}

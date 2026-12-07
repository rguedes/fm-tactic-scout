mod fm;
mod gui;
mod history;
mod mcp;
mod mem;
mod roles;
mod shortlist;
mod staff;
mod tactic;

use std::process::ExitCode;

const USAGE: &str = "\
fm-tactic-scout <tactic.fmf> [options]
fm-tactic-scout --gui [--port N]   (browser UI on 127.0.0.1)

Reads the FM27 save loaded in RAM and ranks the best players for each tactic slot
by the key attributes of its in/out-of-possession roles.

Options:
  --top N          players per slot (default 5)
  --min-pos N      minimum position rating 1-20 for the slot (default 15)
  --max-age N      maximum age
  --min-ca N       minimum current ability
  --min-pa N       minimum potential ability
  --max-value N    maximum asking value
  --club TEXT      only clubs whose name contains TEXT (e.g. your own club)
  --women          rank women's football players instead of men's
  --future         rank by the projected role score at PCA (Fut column; needs a --compare first)
  --meta           FM27 engine meta: Acceleration, Pace and Strength count as key attributes in every outfield slot
  --player NAME    show attributes, positions and per-slot fit of players matching NAME
  --tactic-only    just print the tactic slots, without reading FM
  --snapshot FILE  save every player of the loaded save to FILE (TSV), no tactic needed
  --compare FILE   compare an old snapshot with the loaded save: how youngsters reached their PA
                   (uses --max-age, default 19, --min-pa, --min-ca, --women, --top)
  --staff JOB      rank staff for a job, no tactic needed (uses --club, --exclude, --max-age, --top)
                   JOB: assistant, attacking, defending, possession, tactical, technical, fitness,
                   goalkeeping, setpieces, youth, scout, physio, sportsscience, analyst, dof, manager, all
  --nation TEXT    players: nationality or continent contains TEXT (e.g. europa, brasil);
                   with --staff: only staff who know that nation (as FM names it)
  --mcp            run as an MCP server over stdio (for Claude)
  --shortlist NAME export the listed players (top N per slot), or staff with --staff, as an FM27 shortlist
  --read-shortlist NAME  list the player ids in a shortlist file (FM27 shortlists folder or full path)
  --uids 1,2,3     with --shortlist: export exactly these player ids (uid shown by --player), no tactic needed
  --staff-name NAME  a staff member's attributes (with FM's labels), formations, licence and job ratings
  --exclude TEXT   leave out clubs whose name contains TEXT (e.g. your own club)";

pub(crate) struct Filters {
    pub(crate) top: usize,
    pub(crate) min_pos: u8,
    pub(crate) max_age: Option<u16>,
    pub(crate) min_ca: i16,
    pub(crate) min_pa: i16,
    pub(crate) max_value: Option<u32>,
    pub(crate) club: Option<String>,
    /// Leave out players of this club (folded), e.g. your own when searching the market.
    pub(crate) exclude: Option<String>,
    pub(crate) women: bool,
    /// Rank by the projected role score at PCA instead of today's.
    pub(crate) future: bool,
    /// Only players whose nationality or its continent contains this (folded), e.g. "europa", "brasil".
    pub(crate) nation: Option<String>,
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("error: {e}");
            ExitCode::FAILURE
        }
    }
}

fn run() -> Result<(), String> {
    let mut args = std::env::args().skip(1);
    let mut path = None;
    let mut tactic_only = false;
    let mut meta = false;
    let mut player_query: Option<String> = None;
    let mut gui_port: Option<u16> = None;
    let mut no_browser = false;
    let mut snapshot: Option<String> = None;
    let mut compare: Option<String> = None;
    let mut staff_job: Option<String> = None;
    let mut staff_name: Option<String> = None;
    let mut nation: Option<String> = None;
    let mut shortlist: Option<String> = None;
    let mut uids: Option<Vec<u32>> = None;
    let mut f =Filters { top: 5, min_pos: 15, max_age: None, min_ca: 0, min_pa: 0, max_value: None, club: None, exclude: None, women: false, future: false, nation: None };
    while let Some(a) = args.next() {
        let mut num = |name: &str| -> Result<u32, String> {
            args.next().and_then(|v| v.parse().ok()).ok_or(format!("{name} needs a number"))
        };
        match a.as_str() {
            "--top" => f.top = num("--top")? as usize,
            "--min-pos" => f.min_pos = num("--min-pos")?.min(20) as u8,
            "--max-age" => f.max_age = Some(num("--max-age")? as u16),
            "--min-ca" => f.min_ca = num("--min-ca")? as i16,
            "--min-pa" => f.min_pa = num("--min-pa")? as i16,
            "--max-value" => f.max_value = Some(num("--max-value")?),
            "--club" => f.club = Some(fold(&args.next().ok_or("--club needs a value")?)),
            "--shortlist" => shortlist = Some(args.next().ok_or("--shortlist needs a name")?),
            "--read-shortlist" => {
                let name = args.next().ok_or("--read-shortlist needs a name")?;
                let file = gui::shortlist_path(&name);
                let bytes = std::fs::read(&file).map_err(|e| format!("{}: {e}", file.display()))?;
                let (title, _, ids) = shortlist::read(&bytes)?;
                println!("{title}: {} players\nuids: {}", ids.len(), ids.iter().map(u32::to_string).collect::<Vec<_>>().join(","));
                return Ok(());
            }
            "--uids" => {
                let ids = args.next().ok_or("--uids needs a list")?;
                uids = Some(ids.split(',').map(|s| s.trim().parse().map_err(|_| format!("bad uid {s}"))).collect::<Result<_, _>>()?);
            }
            "--exclude" => f.exclude = Some(fold(&args.next().ok_or("--exclude needs a value")?)),
            "--staff" => staff_job = Some(args.next().ok_or("--staff needs a job")?.to_lowercase()),
            "--nation" => {
                nation = Some(fold(&args.next().ok_or("--nation needs a value")?));
                f.nation = nation.clone();
            }
            "--staff-name" => staff_name = Some(fold(&args.next().ok_or("--staff-name needs a name")?)),
            "--mcp" => return mcp::serve(),
            "--gui" => gui_port = Some(gui_port.unwrap_or(8765)),
            "--port" => gui_port = Some(num("--port")? as u16),
            "--no-browser" => no_browser = true,
            "--tactic-only" => tactic_only = true,
            "--snapshot" => snapshot = Some(args.next().ok_or("--snapshot needs a file")?),
            "--compare" => compare = Some(args.next().ok_or("--compare needs a file")?),
            "--women" => f.women = true,
            "--future" => f.future = true,
            "--meta" => meta = true,
            "--player" => player_query = Some(fold(&args.next().ok_or("--player needs a name")?)),
            "-h" | "--help" => {
                println!("{USAGE}");
                return Ok(());
            }
            _ if a.starts_with("--") => return Err(format!("unknown option {a}\n\n{USAGE}")),
            _ => path = Some(a),
        }
    }
    if let Some(port) = gui_port {
        return gui::serve(port, !no_browser);
    }
    if let Some(ids) = &uids {
        let name = shortlist.as_deref().ok_or("--uids needs --shortlist NAME")?;
        println!("shortlist: {}", gui::export_shortlist(name, ids, false)?);
        return Ok(());
    }
    if staff_job.is_some() || staff_name.is_some() {
        if let Some(job) = staff_job.as_deref().filter(|j| !staff::is_job(j)) {
            return Err(format!("unknown staff job {job}; use one of: {}", staff::job_keys()));
        }
        let pid = mem::find_pid("fm.exe").ok_or("fm.exe is not running: start FM27 and load your save")?;
        let base = mem::module_base(pid, "game_plugin.dll").ok_or("game_plugin.dll not loaded in fm.exe")?;
        let process = mem::Process::open(pid)?;
        let save = fm::read_save(&process, base)?;
        let people = fm::staff(&process, &save.people, save.date);
        println!("Read {} staff (game date {})", people.len(), save.date.map_or("?".into(), |(y, d)| date_text(y, d)));
        if let Some(job) = &staff_job {
            let ids = staff::rank(&people, job, &f, nation.as_deref());
            if let Some(name) = &shortlist {
                println!("shortlist: {}", gui::export_shortlist(name, &ids, true)?);
            }
        }
        if let Some(name) = &staff_name {
            staff::show(&people, name)?;
        }
        return Ok(());
    }
    if snapshot.is_some() || compare.is_some() {
        let (players, save) = read_fm()?;
        if let Some(file) = &snapshot {
            history::snapshot(&players, save.date, file)?;
        }
        if let Some(file) = &compare {
            history::compare(file, &players, save.date, &f)?;
        }
        return Ok(());
    }
    let path = path.ok_or(USAGE)?;

    // ponytail: 1 MB cap is far above any real .fmf; raise if FM starts embedding more.
    let bytes = std::fs::read(&path).map_err(|e| format!("{path}: {e}"))?;
    if bytes.len() > 1 << 20 {
        return Err(format!("{path}: file too large for a tactic"));
    }
    let tactic = tactic::parse_fmf(&bytes)?;
    println!("Tactic: {} ({})", tactic.name, tactic.mentality);
    for (i, (ip, oop)) in tactic.slots.iter().enumerate() {
        println!("  {:>2}. {}", i + 1, slot_label(ip, oop));
    }
    if tactic_only {
        return Ok(());
    }

    let started = std::time::Instant::now();
    let (players, save) = read_fm()?;
    println!(
        "
Read {} players in {:.1}s{}{}",
        players.len(),
        started.elapsed().as_secs_f32(),
        save.date.map_or(String::new(), |(y, d)| format!(" (game date {})", date_text(y, d))),
        save.club.as_ref().map_or(String::new(), |c| format!(", managing {c}"))
    );

    let mut catalog = roles::Catalog::load();
    catalog.meta = meta;
    if let Some(query) = &player_query {
        return show_players(&players, query, &tactic, &catalog);
    }
    let mut listed: Vec<u32> = Vec::new();
    for (i, (ip, oop)) in tactic.slots.iter().enumerate() {
        let weights = catalog.slot(ip, oop);
        let ranked = rank(&players, &weights, roles::position_index(&ip.position), &f);
        listed.extend(ranked.iter().take(f.top).map(|(_, _, p)| p.uid));

        println!("\n{:>2}. {}", i + 1, slot_label(ip, oop));
        let mut key: Vec<_> = weights.iter().filter(|(_, w)| **w == 2).map(|(a, _)| fm::ATTRIBUTES[*a]).collect();
        key.sort();
        println!("    key: {}", key.join(", "));
        println!("    {:<3} {:<26} {:>3} {:<24} {:>7} {:>3} {:>3} {:>5} {:>5} {:>7} {:>7} {:>5}", "#", "Name", "Age", "Club", "CA/PA", "PCA", "Pos", "Score", "Fut", "Value", "Pro/Amb", "Ends");
        for (n, (score, rating, p)) in ranked.iter().take(f.top).enumerate() {
            println!(
                "    {:<3} {:<26} {:>3} {:<24} {:>7} {:>3} {:>3} {:>5.1} {:>5} {:>7} {:>7} {:>5}",
                n + 1,
                cut(&p.name, 26),
                p.age.map_or("-".into(), |a| a.to_string()),
                cut(&p.club, 24),
                format!("{}/{}", p.ca, p.pa),
                pca(p),
                rating,
                score,
                future_score(p, &weights).map_or("-".into(), |s| format!("{s:.1}")),
                money(p.value),
                format!("{}/{}", p.personality[4], p.personality[1]),
                p.contract_end.map_or("-".into(), |(y, _)| y.to_string())
            );
        }
        if ranked.is_empty() {
            println!("    (no players match the filters)");
        }
    }
    if let Some(name) = &shortlist {
        listed.sort_unstable();
        listed.dedup();
        println!("
shortlist: {}", gui::export_shortlist(name, &listed, false)?);
    }
    Ok(())
}

/// Reads every player of the save loaded in fm.exe.
pub(crate) fn read_fm() -> Result<(Vec<fm::Player>, fm::Save), String> {
    let pid = mem::find_pid("fm.exe").ok_or("fm.exe is not running: start FM27 and load your save")?;
    let base = mem::module_base(pid, "game_plugin.dll").ok_or("game_plugin.dll not loaded in fm.exe")?;
    let process = mem::Process::open(pid)?;
    let save = fm::read_save(&process, base)?;
    Ok((fm::players(&process, &save.people, save.date), save))
}

/// Players passing the filters, best role score first: (score, position rating, player).
pub(crate) fn rank<'a>(
    players: &'a [fm::Player],
    weights: &roles::Weights,
    pos: Option<usize>,
    f: &Filters,
) -> Vec<(f32, u8, &'a fm::Player)> {
    let mut ranked: Vec<_> = players
        .iter()
        .filter(|p| keep(p, f))
        .map(|p| (roles::score(&p.attributes, weights), pos.map_or(20, |i| p.positions[i]), p))
        .filter(|&(_, rating, _)| rating >= f.min_pos)
        .collect();
    if f.future {
        ranked.sort_by_cached_key(|&(score, _, p)| std::cmp::Reverse((future_score(p, weights).unwrap_or(score) * 100.0) as i32));
    } else {
        ranked.sort_by(|a, b| b.0.total_cmp(&a.0).then(b.2.ca.cmp(&a.2.ca)));
    }
    ranked
}

/// Role score with the attributes the player should have at his PCA (None until `--compare` saved a growth table).
pub(crate) fn future_score(p: &fm::Player, weights: &roles::Weights) -> Option<f32> {
    history::growth().map(|g| roles::score(&history::project(p, pca(p), g), weights))
}

/// PCA (projected current ability): expected CA about 4 years from now.
/// Share of the PA-CA gap a player closes, fitted on this career's 2032/2035/2038 snapshots
/// (PA 140+, age <= 21; hidden Professionalism and Ambition read in 2038; R² ~0.2, mean error ~8 CA:
/// a ranking aid, not a promise) and interpolated to 4 years.
// ponytail: hardcoded fit for one career; refit from new snapshots if the save or FM version changes.
pub(crate) fn pca(p: &fm::Player) -> i16 {
    let gap = (p.pa - p.ca) as f32;
    let Some(age) = p.age.filter(|a| *a <= 21) else { return p.ca };
    if gap <= 0.0 {
        return p.ca;
    }
    let det = p.attributes[fm::ATTRIBUTES.iter().position(|a| *a == "Determination").unwrap()] as f32;
    let (ambition, professionalism) = (p.personality[1] as f32, p.personality[4] as f32);
    let closed = 1.1066 - 0.0017 * gap - 0.0684 * age as f32 + 0.0086 * det + 0.0019 * p.ca as f32
        + 0.0185 * professionalism
        + 0.0095 * ambition;
    p.ca + (closed.clamp(0.0, 1.0) * gap).round() as i16
}

fn keep(p: &fm::Player, f: &Filters) -> bool {
    p.female == f.women
        && p.ca >= f.min_ca
        && p.pa >= f.min_pa
        && f.max_age.is_none_or(|m| p.age.is_some_and(|a| a <= m))
        && f.max_value.is_none_or(|m| p.value <= m)
        && f.club.as_ref().is_none_or(|c| fold(&p.club).contains(c.as_str()))
        && f.exclude.as_ref().is_none_or(|c| !fold(&p.club).contains(c.as_str()))
        && f.nation.as_ref().is_none_or(|n| fold(&p.nation).contains(n.as_str()) || fold(&p.continent).contains(n.as_str()))
}

fn slot_label(ip: &tactic::Role, oop: &tactic::Role) -> String {
    let role = |r: &tactic::Role| {
        if r.duty.is_empty() { r.role.clone() } else { format!("{} ({})", r.role, r.duty) }
    };
    format!("{:<4} {} / {}", ip.position, role(ip), role(oop))
}

pub(crate) fn cut(s: &str, n: usize) -> String {
    if s.chars().count() <= n { s.to_string() } else { s.chars().take(n - 1).collect::<String>() + "~" }
}

pub(crate) fn money(v: u32) -> String {
    match v {
        0 => "-".into(),
        v if v >= 1_000_000 => format!("{:.1}M", v as f32 / 1e6),
        v if v >= 1000 => format!("{}K", v / 1000),
        v => v.to_string(),
    }
}

pub(crate) fn date_text(year: u16, day: u16) -> String {
    let leap = year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
    let months = [31, if leap { 29 } else { 28 }, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31];
    let mut d = day;
    for (m, len) in months.iter().enumerate() {
        if d <= *len {
            return format!("{year}-{:02}-{d:02}", m + 1);
        }
        d -= len;
    }
    format!("{year} day {day}")
}

/// Detail view: attributes, position ratings and fit for every tactic slot.
fn show_players(players: &[fm::Player], query: &str, tactic: &tactic::Tactic, catalog: &roles::Catalog) -> Result<(), String> {
    let found: Vec<_> = players.iter().filter(|p| fold(&p.name).contains(query)).collect();
    if found.is_empty() {
        return Err(format!("no player matches \"{query}\""));
    }
    for p in found.iter().take(5) {
        println!(
            "\n{} | {} | {} | age {} | CA {} / PA {} | PCA {} | value {} | wage {}/week | contract until {} | uid {}",
            p.name,
            if p.nation.is_empty() { "-" } else { &p.nation },
            if p.club.is_empty() { "free agent" } else { &p.club },
            p.age.map_or("-".into(), |a| a.to_string()),
            p.ca,
            p.pa,
            pca(p),
            money(p.value),
            money(p.wage),
            p.contract_end.map_or("-".into(), |(y, d)| date_text(y, d)),
            p.uid
        );
        let positions: Vec<_> = fm::POSITIONS
            .iter()
            .zip(p.positions)
            .filter(|(_, r)| *r >= 10)
            .map(|((_, n), r)| format!("{n} {r}"))
            .collect();
        println!("  positions: {}", positions.join(", "));
        let hidden: Vec<_> = fm::PERSONALITY.iter().zip(p.personality).map(|(n, v)| format!("{n} {v}")).collect();
        println!("  personality: {}", hidden.join(", "));
        for row in fm::ATTRIBUTES.iter().zip(p.attributes).collect::<Vec<_>>().chunks(6) {
            let cells: Vec<_> = row.iter().map(|(n, v)| format!("{n:<16}{v:>2}")).collect();
            println!("  {}", cells.join("  "));
        }
        println!("  tactic fit:");
        for (i, (ip, oop)) in tactic.slots.iter().enumerate() {
            let w = catalog.slot(ip, oop);
            let rating = roles::position_index(&ip.position).map_or(20, |i| p.positions[i]);
            println!("    {:>2}. {:<60} pos {:>2}  score {:>4.1}", i + 1, slot_label(ip, oop), rating, roles::score(&p.attributes, &w));
        }
    }
    if found.len() > 5 {
        println!("\n{} more matches (refine the name to see details):", found.len() - 5);
        for p in &found[5..] {
            let age = p.age.map_or("-".into(), |a| a.to_string());
            println!("  {} | {} | age {age} | CA {} / PA {}", p.name, p.club, p.ca, p.pa);
        }
    }
    Ok(())
}

/// Lowercase without diacritics, so "gundogan" finds "Gündoğan".
// ponytail: covers Latin-1/Latin Extended-A letters; add a unicode-normalization crate if other scripts matter.
pub(crate) fn fold(s: &str) -> String {
    s.to_lowercase()
        .chars()
        .map(|c| match c {
            'à' | 'á' | 'â' | 'ã' | 'ä' | 'å' | 'ā' | 'ă' | 'ą' => 'a',
            'ç' | 'ć' | 'č' | 'ĉ' | 'ċ' => 'c',
            'ď' | 'đ' => 'd',
            'è' | 'é' | 'ê' | 'ë' | 'ē' | 'ė' | 'ę' | 'ě' => 'e',
            'ğ' | 'ģ' | 'ĝ' => 'g',
            'ì' | 'í' | 'î' | 'ï' | 'ī' | 'į' | 'ı' => 'i',
            'ķ' => 'k',
            'ĺ' | 'ļ' | 'ľ' | 'ł' => 'l',
            'ñ' | 'ń' | 'ņ' | 'ň' => 'n',
            'ò' | 'ó' | 'ô' | 'õ' | 'ö' | 'ø' | 'ō' | 'ő' => 'o',
            'ŕ' | 'ř' => 'r',
            'ś' | 'ş' | 'š' | 'ș' => 's',
            'ţ' | 'ť' | 'ț' => 't',
            'ù' | 'ú' | 'û' | 'ü' | 'ū' | 'ů' | 'ű' | 'ų' => 'u',
            'ý' | 'ÿ' => 'y',
            'ź' | 'ż' | 'ž' => 'z',
            other => other,
        })
        .collect()
}

#[cfg(test)]
#[test]
fn pca_projects_between_ca_and_pa() {
    let mut p = fm::Player { uid: 1, name: String::new(), club: String::new(), age: Some(18), ca: 120, pa: 186, value: 0, female: false, positions: [0; 14], attributes: [10; 54], personality: [10; 8], wage: 0, contract_end: None, nation: String::new(), continent: String::new() };
    let young = pca(&p);
    assert!(young > 120 && young < 186, "{young}");
    p.age = Some(30);
    assert_eq!(pca(&p), 120);
    p.age = Some(17);
    p.ca = 190;
    assert_eq!(pca(&p), 190); // CA above PA: no growth
    p.ca = 120;
    let average = pca(&p);
    p.personality[4] = 18; // Professionalism
    assert!(pca(&p) > average);
}

#[cfg(test)]
#[test]
fn fold_strips_accents() {
    assert_eq!(fold("Lukas Gründemann"), "lukas grundemann");
    assert_eq!(fold("Đuričić Ümit Türk"), "duricic umit turk");
}

//! Career history: snapshot every player of a save to TSV, then compare an old snapshot with the
//! save loaded now to learn what made high-potential youngsters reach (or miss) their PA.

use crate::{Filters, date_text, fm, money};
use std::collections::HashMap;
use std::fmt::Write as _;

const FIXED: [&str; 8] = ["uid", "name", "club", "age", "ca", "pa", "value", "female"];

/// One player row of a snapshot file.
struct Row {
    name: String,
    club: String,
    age: u16,
    ca: i16,
    pa: i16,
    value: u32,
    female: bool,
    attributes: [u8; 54],
}

pub fn snapshot(players: &[fm::Player], date: Option<fm::GameDate>, path: &str) -> Result<(), String> {
    let clean = |s: &str| s.replace(['\t', '\n', '\r'], " ");
    let mut out = format!("# {}\n", date.map_or("unknown".into(), |(y, d)| date_text(y, d)));
    out += &FIXED.iter().chain(fm::ATTRIBUTES.iter()).chain(fm::PERSONALITY.iter()).copied().collect::<Vec<_>>().join("\t");
    out.push('\n');
    for p in players {
        let _ = write!(
            out,
            "{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}",
            p.uid,
            clean(&p.name),
            clean(&p.club),
            p.age.unwrap_or(0),
            p.ca,
            p.pa,
            p.value,
            p.female as u8
        );
        for a in p.attributes.iter().chain(&p.personality) {
            let _ = write!(out, "\t{a}");
        }
        out.push('\n');
    }
    std::fs::write(path, out).map_err(|e| format!("{path}: {e}"))?;
    println!("Saved {} players to {path}", players.len());
    Ok(())
}

fn load(path: &str) -> Result<(String, HashMap<u32, Row>), String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("{path}: {e}"))?;
    let mut lines = text.lines();
    let date = lines.next().and_then(|l| l.strip_prefix("# ")).ok_or(format!("{path}: not a snapshot file"))?;
    lines.next(); // header
    let mut rows = HashMap::new();
    for (n, line) in lines.enumerate() {
        let c: Vec<&str> = line.split('\t').collect();
        let bad = || format!("{path}: bad row {}", n + 3);
        // Snapshots taken since personality was read carry 8 more columns; they're ignored here.
        if c.len() != FIXED.len() + 54 && c.len() != FIXED.len() + 62 {
            return Err(bad());
        }
        let num = |i: usize| c[i].parse::<i64>().map_err(|_| bad());
        let mut attributes = [0u8; 54];
        for (i, a) in attributes.iter_mut().enumerate() {
            *a = num(FIXED.len() + i)? as u8;
        }
        let row = Row {
            name: c[1].into(),
            club: c[2].into(),
            age: num(3)? as u16,
            ca: num(4)? as i16,
            pa: num(5)? as i16,
            value: num(6)? as u32,
            female: c[7] == "1",
            attributes,
        };
        rows.insert(num(0)? as u32, row);
    }
    Ok((date.to_string(), rows))
}

fn pearson(xs: &[f64], ys: &[f64]) -> f64 {
    let n = xs.len() as f64;
    let (mx, my) = (xs.iter().sum::<f64>() / n, ys.iter().sum::<f64>() / n);
    let (mut sxy, mut sxx, mut syy) = (0.0, 0.0, 0.0);
    for (x, y) in xs.iter().zip(ys) {
        sxy += (x - mx) * (y - my);
        sxx += (x - mx).powi(2);
        syy += (y - my).powi(2);
    }
    if sxx == 0.0 || syy == 0.0 { 0.0 } else { sxy / (sxx * syy).sqrt() }
}

/// A cohort player: snapshot row then, the same player now.
struct Pair<'a> {
    then: &'a Row,
    now: &'a fm::Player,
}

impl Pair<'_> {
    /// Share of the PA seen back then that the player has reached now.
    fn reach(&self) -> f64 {
        self.now.ca as f64 / self.then.pa as f64
    }
    /// Share of the CA->PA gap back then that the player has closed since (growth, not head start).
    fn closed(&self) -> f64 {
        (self.now.ca - self.then.ca) as f64 / (self.then.pa - self.then.ca).max(1) as f64
    }
}

pub fn compare(path: &str, players: &[fm::Player], date: Option<fm::GameDate>, f: &Filters) -> Result<(), String> {
    let (then_date, rows) = load(path)?;
    let max_age = f.max_age.unwrap_or(19);
    let min_pa = f.min_pa.max(1);
    let now: HashMap<u32, &fm::Player> = players.iter().map(|p| (p.uid, p)).collect();
    let cohort: Vec<_> = rows
        .iter()
        .filter(|(_, r)| r.female == f.women && r.age > 0 && r.age <= max_age && r.pa >= min_pa && r.ca >= f.min_ca)
        .collect();
    let mut pairs: Vec<Pair> = cohort.iter().filter_map(|(uid, then)| now.get(uid).map(|&now| Pair { then, now })).collect();
    if pairs.is_empty() {
        return Err(format!("no player of {path} with age <= {max_age} and PA >= {min_pa} is in the current save"));
    }
    pairs.sort_by(|a, b| b.closed().total_cmp(&a.closed()));

    println!(
        "\nCohort: {} players aged <= {max_age} with PA >= {min_pa} on {then_date}; {} still in the save on {} ({} retired/gone).",
        cohort.len(),
        pairs.len(),
        date.map_or("?".into(), |(y, d)| date_text(y, d)),
        cohort.len() - pairs.len()
    );
    println!("reach  = CA now / PA then (1.00 = reached the potential).");
    println!("closed = share of the PA-CA gap closed since (growth regardless of head start).");

    let summary = |label: &str, group: &[&Pair]| {
        if group.is_empty() {
            return;
        }
        let n = group.len() as f64;
        let avg = |g: fn(&Pair) -> f64| group.iter().map(|p| g(p)).sum::<f64>() / n;
        let hit = group.iter().filter(|p| p.reach() >= 0.95).count() as f64 / n * 100.0;
        let flop = group.iter().filter(|p| p.reach() < 0.80).count() as f64 / n * 100.0;
        println!(
            "  {label:<14} {:>5}  CA {:>5.1} -> {:>5.1}  PA {:>5.1}  reach {:.2}  closed {:.2}  >=95%: {hit:>4.0}%  <80%: {flop:>4.0}%",
            group.len(),
            avg(|p| p.then.ca as f64),
            avg(|p| p.now.ca as f64),
            avg(|p| p.then.pa as f64),
            avg(|p| p.reach()),
            avg(|p| p.closed())
        );
    };
    println!("\nBy PA then:          n  CA then -> now   PA     reach");
    for lo in (min_pa / 10 * 10..200).step_by(10) {
        let g: Vec<_> = pairs.iter().filter(|p| p.then.pa >= lo.max(min_pa) && p.then.pa < lo + 10).collect();
        summary(&format!("PA {}-{}", lo.max(min_pa), lo + 9), &g);
    }
    println!("\nBy age then:");
    for age in 14..=max_age {
        let g: Vec<_> = pairs.iter().filter(|p| p.then.age == age).collect();
        summary(&format!("age {age}"), &g);
    }
    println!("\nBy CA/PA gap then (how far from the potential):");
    for (lo, hi) in [(0, 20), (20, 40), (40, 60), (60, 80), (80, 200)] {
        let g: Vec<_> = pairs.iter().filter(|p| (lo..hi).contains(&(p.then.pa - p.then.ca))).collect();
        summary(&format!("gap {lo}-{}", hi - 1), &g);
    }
    let moved: Vec<_> = pairs.iter().filter(|p| p.now.club != p.then.club).collect();
    let stayed: Vec<_> = pairs.iter().filter(|p| p.now.club == p.then.club).collect();
    println!("\nClub:");
    summary("moved", &moved);
    summary("same club", &stayed);

    // Which attributes back then go with growth (closing the gap), so a head start in CA doesn't dominate.
    let reach: Vec<f64> = pairs.iter().map(Pair::closed).collect();
    let mut corr: Vec<(f64, &str)> = (0..54)
        .map(|i| (pearson(&pairs.iter().map(|p| p.then.attributes[i] as f64).collect::<Vec<_>>(), &reach), fm::ATTRIBUTES[i]))
        .collect();
    let col = |g: fn(&Pair) -> f64| pairs.iter().map(g).collect::<Vec<_>>();
    corr.push((pearson(&col(|p| p.then.ca as f64), &reach), "[CA then]"));
    corr.push((pearson(&col(|p| p.then.pa as f64), &reach), "[PA then]"));
    corr.push((pearson(&col(|p| p.then.age as f64), &reach), "[age then]"));
    corr.push((pearson(&col(|p| (p.then.pa - p.then.ca) as f64), &reach), "[PA-CA gap]"));
    corr.sort_by(|a, b| b.0.total_cmp(&a.0));
    let show = |items: &[(f64, &str)]| items.iter().map(|(r, n)| format!("{n} {r:+.2}")).collect::<Vec<_>>().join(", ");
    println!("\nCorrelation with closed (attribute values back then, -1..+1):");
    println!("  helps:  {}", show(&corr[..12]));
    println!("  hurts:  {}", show(&corr[corr.len() - 8..]));

    let line = |p: &Pair| {
        println!(
            "  {:<26} {:>2}->{:<2} {:<20} {:>3}/{:<3} -> CA {:>3}  reach {:.2}  closed {:>5.2}  det {:>2}  {:>7} -> {:>7}",
            crate::cut(&p.then.name, 26),
            p.then.age,
            p.now.age.unwrap_or(0),
            crate::cut(&p.now.club, 20),
            p.then.ca,
            p.then.pa,
            p.now.ca,
            p.reach(),
            p.closed(),
            p.then.attributes[fm::ATTRIBUTES.iter().position(|a| *a == "Determination").unwrap()],
            money(p.then.value),
            money(p.now.value)
        );
    };
    println!("\nGrew the most:");
    pairs.iter().take(f.top.max(10)).for_each(line);
    println!("\nBiggest flops:");
    pairs.iter().rev().take(f.top.max(10)).for_each(line);

    growth_report(&rows, &now, max_age, f.women)
}

/// Position groups whose attributes grow alike; a player belongs to the group of his best position.
pub const GROUPS: [&str; 8] = ["GK", "DC", "FB", "DM", "MC", "W", "AMC", "ST"];
pub const GROWTH_FILE: &str = "snapshots/growth.tsv";

pub fn group(positions: &[u8; 14]) -> usize {
    let best = (0..14).max_by_key(|&i| positions[i]).unwrap_or(13);
    match fm::POSITIONS[best].1 {
        "GK" => 0,
        "DC" => 1,
        "DL" | "DR" | "WBL" | "WBR" => 2,
        "DM" => 3,
        "MC" => 4,
        "ML" | "MR" | "AML" | "AMR" => 5,
        "AMC" => 6,
        _ => 7,
    }
}

/// Per position group and attribute: attribute points gained per CA point gained.
pub type Growth = [[f32; 54]; 8];

/// Measures how each attribute grew per CA point, by position group, for players young back then;
/// prints the biggest movers and saves the table to GROWTH_FILE for the projected role score.
fn growth_report(rows: &HashMap<u32, Row>, now: &HashMap<u32, &fm::Player>, max_age: u16, women: bool) -> Result<(), String> {
    let mut sum = [[0f64; 54]; 8];
    let mut ca_sum = [0f64; 8];
    let mut count = [0usize; 8];
    for (uid, then) in rows.iter().filter(|(_, r)| r.female == women && r.age > 0 && r.age <= max_age) {
        let Some(p) = now.get(uid) else { continue };
        let grown = (p.ca - then.ca) as f64;
        if grown < 5.0 {
            continue;
        }
        let g = group(&p.positions);
        ca_sum[g] += grown;
        count[g] += 1;
        for i in 0..54 {
            sum[g][i] += p.attributes[i] as f64 - then.attributes[i] as f64;
        }
    }
    let mut growth: Growth = [[0.0; 54]; 8];
    let mut out = format!("group\tplayers\t{}\n", fm::ATTRIBUTES.join("\t"));
    println!("\nAttribute growth by position (points per +10 CA, players aged <= {max_age} back then who grew):");
    for g in 0..8 {
        if ca_sum[g] > 0.0 {
            for i in 0..54 {
                growth[g][i] = (sum[g][i] / ca_sum[g]) as f32;
            }
        }
        let _ = writeln!(out, "{}\t{}\t{}", GROUPS[g], count[g], growth[g].iter().map(|v| format!("{v:.4}")).collect::<Vec<_>>().join("\t"));
        let mut order: Vec<usize> = (0..54).collect();
        order.sort_by(|&a, &b| growth[g][b].total_cmp(&growth[g][a]));
        let fmt = |i: &usize| format!("{} {:+.1}", fm::ATTRIBUTES[*i], growth[g][*i] * 10.0);
        println!("  {:<4} n={:<5} most: {}", GROUPS[g], count[g], order[..8].iter().map(fmt).collect::<Vec<_>>().join(", "));
        println!("             least: {}", order[46..].iter().rev().take(5).map(fmt).collect::<Vec<_>>().join(", "));
    }
    std::fs::write(GROWTH_FILE, out).map_err(|e| format!("{GROWTH_FILE}: {e}"))?;
    println!("Saved growth table to {GROWTH_FILE} (used for the projected role score).");
    Ok(())
}

/// Reads GROWTH_FILE once; None when no `--compare` has produced it yet.
// ponytail: path is relative to the working dir; make it configurable if the tool runs from elsewhere.
pub fn growth() -> Option<&'static Growth> {
    static G: std::sync::OnceLock<Option<Growth>> = std::sync::OnceLock::new();
    G.get_or_init(|| {
        let text = std::fs::read_to_string(GROWTH_FILE).ok()?;
        let mut growth: Growth = [[0.0; 54]; 8];
        for line in text.lines().skip(1) {
            let c: Vec<&str> = line.split('\t').collect();
            let g = GROUPS.iter().position(|n| *n == c[0])?;
            for i in 0..54 {
                growth[g][i] = c.get(i + 2)?.parse().ok()?;
            }
        }
        Some(growth)
    })
    .as_ref()
}

/// Attributes the player is expected to have once his CA reaches `pca`, growing like his position group did.
pub fn project(p: &fm::Player, pca: i16, growth: &Growth) -> [u8; 54] {
    let gained = (pca - p.ca).max(0) as f32;
    let g = &growth[group(&p.positions)];
    let mut out = p.attributes;
    for (i, a) in out.iter_mut().enumerate() {
        *a = (*a as f32 + g[i] * gained).round().clamp(1.0, 20.0) as u8;
    }
    out
}

#[cfg(test)]
#[test]
fn project_grows_and_caps() {
    let mut growth: Growth = [[0.0; 54]; 8];
    growth[7][2] = 0.1; // ST finishing: +1 per 10 CA
    let p = fm::Player { uid: 1, name: String::new(), club: String::new(), age: Some(18), ca: 120, pa: 180, value: 0, female: false, positions: { let mut x = [1; 14]; x[13] = 20; x }, attributes: [15; 54], personality: [10; 8], wage: 0, contract_end: None, nation: String::new(), continent: String::new() };
    let a = project(&p, 150, &growth);
    assert_eq!(a[2], 18);
    assert_eq!(a[3], 15);
    assert_eq!(project(&p, 200, &growth)[2], 20); // capped at 20
}

#[cfg(test)]
#[test]
fn pearson_signs() {
    assert!((pearson(&[1.0, 2.0, 3.0], &[2.0, 4.0, 6.0]) - 1.0).abs() < 1e-9);
    assert!((pearson(&[1.0, 2.0, 3.0], &[3.0, 2.0, 1.0]) + 1.0).abs() < 1e-9);
    assert_eq!(pearson(&[1.0, 1.0], &[1.0, 2.0]), 0.0);
}

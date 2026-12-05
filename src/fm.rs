//! FM27 people table and player record decoding.
//! Offsets ported from fm-ai-assistent (FmOffsets, NativeModuleProfile, PlayerRecordLayout,
//! AttributeDefinitions, PersonMemoryClassifier, FmMemoryStrings).

use crate::mem::{MAX_USER_ADDRESS, Process};
use rayon::prelude::*;
use std::collections::HashMap;

/// Registry slots inside the database offset table.
const SLOTS: [(&str, u64); 11] = [
    ("City", 0x0F0),
    ("Club", 0x0F8),
    ("Competition", 0x100),
    ("Continent", 0x108),
    ("Nation", 0x110),
    ("Currency", 0x118),
    ("People", 0x150),
    ("Region", 0x160),
    ("Stadium", 0x168),
    ("Team", 0x180),
    ("Agreement", 0x1A0),
];
const MAX_PEOPLE: u64 = 2_000_000;
const MIN_TABLE_SCORE: u32 = 35;

/// (offset-table, current-date, current-human-manager) RVAs for every verified game_plugin.dll image.
/// Each candidate is validated by `table_score`, so a wrong image is simply skipped.
const ROOTS: [(u64, u64, u64); 6] = [
    (0x57035E8, 0x56AD378, 0x56F32C8), // 27.0.0
    (0x57055E8, 0x56AF378, 0x56F52C8), // 27.0.0 updated
    (0x5820628, 0x57CA3B8, 0x5810308), // 27.0.1 / Steam 26577676
    (0x587B6D0, 0x58268E0, 0x586CDF8), // Steam 26620374 (also matches the 24 Nov 2026 Steam update)
    (0x5683BD8, 0x56257C8, 0x5672618), // Game Pass
    (0x53FACA0, 0x539DD10, 0x53EB138), // Game Pass 27.1.0
];
// ponytail: fixed root list; port FmOffsets.scanOffsetTableBase when a new FM patch moves them.

// PERSON subtype "this" offsets from RTTI.
const PLAYER: i32 = 0x288;
const PLAYER_STAFF: i32 = 0x380;

// Player record offsets (relative to the PERSON record).
const CA_REL: i64 = -0x24;
const PA_REL: i64 = -0x22;
const SOURCE_REL: i64 = -0x13A;
const SOURCE_BASE: usize = 0x28;
const SOURCE_LEN: usize = 0x6E - SOURCE_BASE + 1;
const DOB_REL: i64 = 0x88;
const VALUE_REL: i64 = -0x54;
const GENDER_REL: u64 = 0x19;

pub const POSITIONS: [(usize, &str); 14] = [
    (0x2A, "GK"),
    (0x2C, "DL"),
    (0x2D, "DC"),
    (0x2E, "DR"),
    (0x37, "WBL"),
    (0x2F, "DM"),
    (0x38, "WBR"),
    (0x30, "ML"),
    (0x31, "MC"),
    (0x32, "MR"),
    (0x33, "AML"),
    (0x34, "AMC"),
    (0x35, "AMR"),
    (0x36, "ST"),
];

/// Visible attributes are stored contiguously from 0x39 to 0x6E, in this order.
pub const ATTRIBUTES: [&str; 54] = [
    "Crossing", "Dribbling", "Finishing", "Heading", "LongShots", "Marking", "OffTheBall",
    "Passing", "Penalties", "Tackling", "Vision", "Handling", "AerialAbility", "CommandOfArea",
    "Communication", "Kicking", "Throwing", "Anticipation", "Decisions", "OneOnOnes",
    "Positioning", "Reflexes", "FirstTouch", "Technique", "LeftFoot", "RightFoot", "Flair",
    "Corners", "Teamwork", "WorkRate", "LongThrows", "Eccentricity", "RushingOut",
    "TendencyToPunch", "Acceleration", "FreeKicks", "Strength", "Stamina", "Pace",
    "JumpingReach", "Leadership", "Dirtiness", "Balance", "Bravery", "Consistency",
    "Aggression", "Agility", "ImportantMatches", "InjuryProneness", "Versatility",
    "NaturalFitness", "Determination", "Composure", "Concentration",
];
const ATTR_START: usize = 0x39;

pub struct Player {
    /// FM unique ID (what shortlists store).
    pub uid: u32,
    pub name: String,
    pub club: String,
    pub age: Option<u16>,
    pub ca: i16,
    pub pa: i16,
    pub value: u32,
    pub female: bool,
    pub positions: [u8; 14],
    pub attributes: [u8; 54],
    /// Hidden personality, 1-20, in `PERSONALITY` order.
    pub personality: [u8; 8],
    /// Weekly wage (contract +0x20) and contract end (contract +0x48), when under contract.
    pub wage: u32,
    pub contract_end: Option<GameDate>,
    /// Nationality and its continent as FM names them ("Portugal", "Europa"); empty if unknown.
    pub nation: String,
    pub continent: String,
}

/// Hidden personality block at person +0x70 (players and staff; fm-editor / Jackhamerp24 offsets).
pub const PERSONALITY: [&str; 8] =
    ["Adaptability", "Ambition", "Loyalty", "Pressure", "Professionalism", "Sportsmanship", "Temperament", "Controversy"];

fn personality(p: &Process, person: u64) -> [u8; 8] {
    let mut out = [0u8; 8];
    if let Some(b) = p.bytes(person + 0x70, 8) {
        for (o, v) in out.iter_mut().zip(b) {
            *o = v.clamp(1, 20);
        }
    }
    out
}

/// Game date as (year, day of year).
pub type GameDate = (u16, u16);

fn slot_count(p: &Process, table: u64, slot: u64) -> Option<(u64, u64)> {
    let descriptor = p.u64(table + slot)?;
    let header = p.u64(descriptor + 0x80)?;
    let start = p.u64(header)?;
    let end = p.u64(header + 8)?;
    (end >= start && (end - start) % 8 == 0).then_some((start, end))
}

fn table_score(p: &Process, table: u64) -> u32 {
    let mut score = 0;
    for (name, slot) in SLOTS {
        let Some((start, end)) = slot_count(p, table, slot) else { return 0 };
        let n = (end - start) / 8;
        if n > if name == "People" { MAX_PEOPLE } else { 500_000 } {
            return 0;
        }
        let range = |lo: u64, hi: u64, pts: u32| if (lo..=hi).contains(&n) { pts } else { 0 };
        score += match name {
            "Continent" => range(7, 7, 10),
            "Region" => range(28, 28, 10),
            "People" => range(30_000, MAX_PEOPLE, 5),
            "Team" => range(30_000, 200_000, 4),
            "Club" => range(10_000, 100_000, 4),
            "Competition" => range(1_000, 50_000, 3),
            "Nation" => range(150, 400, 3),
            "Currency" => range(50, 300, 2),
            "City" => range(30_000, 300_000, 3),
            "Stadium" => range(5_000, 150_000, 2),
            _ => range(0, 1_000, 1),
        };
    }
    score
}

pub struct Save {
    pub people: Vec<u64>,
    pub date: Option<GameDate>,
    /// Club managed by the human player (None when unemployed or unreadable).
    pub club: Option<String>,
}

/// Reads the people pointer table, the current game date and the managed club.
pub fn read_save(p: &Process, plugin_base: u64) -> Result<Save, String> {
    let (table, date_rva, manager_rva) = ROOTS
        .iter()
        .map(|&(t, d, m)| (plugin_base + t, d, m))
        .find(|&(t, _, _)| table_score(p, t) >= MIN_TABLE_SCORE)
        .ok_or("FM27 database table not found (unsupported game version, or no save loaded)")?;
    let (start, end) = slot_count(p, table, 0x150).ok_or("people table unreadable")?;
    let bytes = p
        .bytes(start, (end - start) as usize)
        .ok_or("people table unreadable")?;
    let pointers = bytes
        .chunks_exact(8)
        .map(|c| u64::from_le_bytes(c.try_into().unwrap()))
        .collect();
    let date_addr = plugin_base + date_rva;
    let date = (|| {
        let day = p.u16(date_addr)? & 0x1FF;
        let year = p.u16(date_addr + 2)?;
        (year >= 2024 && year <= 2100 && (1..=366).contains(&day)).then_some((year, day))
    })();
    // Human manager -> employment -> team -> club (ManagedClubMemoryReader); national jobs are not handled.
    // The manager root drifts between builds (+0x20 in the 24 Nov 2026 Steam update), so probe nearby
    // slots, nearest first, and accept only a slot whose whole chain ends in a club name.
    // ponytail: +-0x100 window; widen it or add a root when a patch moves it further.
    let club_of = |root: u64| {
        p.ptr(root)
            .and_then(|m| p.ptr(m + 0xA8))
            .and_then(|e| p.ptr(e + 0x10))
            .and_then(|t| p.ptr(t + 0x30))
            .and_then(|c| p.string_at(c, 0xC8).or_else(|| p.string_at(c, 0xC0)))
    };
    let club = (0..=0x20u64)
        .flat_map(|i| [i * 8, (i * 8).wrapping_neg()])
        .find_map(|off| club_of((plugin_base + manager_rva).wrapping_add(off)));
    Ok(Save { people: pointers, date, club })
}

/// Decodes every player in the table in parallel; unreadable records are skipped.
pub fn players(p: &Process, pointers: &[u64], date: Option<GameDate>) -> Vec<Player> {
    pointers
        .par_iter()
        .map_init(HashMap::new, |cache, &person| decode(p, person, date, cache))
        .flatten()
        .collect()
}

fn norm20(raw: u8) -> u8 {
    if raw == 0 { 1 } else { ((raw as u32 * 20 + 50) / 100).clamp(1, 20) as u8 }
}

fn at(base: u64, rel: i64) -> u64 {
    base.wrapping_add_signed(rel)
}

fn decode(p: &Process, person: u64, date: Option<GameDate>, cache: &mut HashMap<u64, i32>) -> Option<Player> {
    if person == 0 || person > MAX_USER_ADDRESS {
        return None;
    }
    let vtable = p.u64(person)?;
    let dynamic = match cache.get(&vtable) {
        Some(&d) => d,
        None => {
            let d = p.i32(p.u64(vtable.checked_sub(8)?)? + 4)?;
            cache.insert(vtable, d);
            d
        }
    };
    let shift: i64 = match dynamic {
        PLAYER => 0,
        PLAYER_STAFF => -((PLAYER_STAFF - PLAYER) as i64),
        _ => return None,
    };
    let ca = p.i16(at(person, CA_REL + shift))?;
    let pa = p.i16(at(person, PA_REL + shift))?;
    if !(1..=200).contains(&ca) || !(1..=200).contains(&pa) {
        return None;
    }
    let data = p.bytes(at(person, SOURCE_REL + shift), SOURCE_LEN)?;
    let mut positions = [0u8; 14];
    for (i, (off, _)) in POSITIONS.iter().enumerate() {
        positions[i] = data[off - SOURCE_BASE];
    }
    let raw_attrs = &data[ATTR_START - SOURCE_BASE..];
    // Plausibility anchor (same as PlayerExporter.plausiblePlayerBlock).
    if positions.iter().filter(|&&v| v <= 20).count() < 12
        || !positions.iter().any(|&v| (1..=20).contains(&v))
        || raw_attrs.iter().filter(|&&v| (1..=100).contains(&v)).count() < 25
    {
        return None;
    }
    let mut attributes = [0u8; 54];
    for (i, &raw) in raw_attrs.iter().enumerate() {
        attributes[i] = norm20(raw);
    }
    for v in &mut positions {
        *v = (*v).clamp(1, 20);
    }

    let name = person_name(p, person)?;
    let playing = p.ptr(at(person, -0x158)).and_then(|team| p.ptr(team + 0x30));
    let club = contract(p, person)
        .and_then(|c| p.ptr(c + 0x10))
        .and_then(|team| p.ptr(team + 0x30))
        .and_then(|c| club_name(p, c))
        .or_else(|| playing.and_then(|c| club_name(p, c)))
        .unwrap_or_default();
    // u32::MAX marks a player FM hasn't valued yet (e.g. a fresh youth intake): treat as unknown.
    let value = if club.is_empty() { 0 } else { p.u32(at(person, VALUE_REL)).filter(|&v| v != u32::MAX).map_or(0, |v| (v as f64 * EUR_PER_GBP) as u32) };
    let age = person_age(p, person, date);
    let female = p.u8(person + GENDER_REL).is_some_and(|g| g & 0x10 != 0);
    let uid = p.u32(person + 0x0C).filter(|&u| u != 0)?;
    let personality = personality(p, person);
    let deal = contract(p, person).filter(|_| !club.is_empty());
    let wage = deal.and_then(|c| p.i32(c + 0x20)).filter(|w| *w > 0).map_or(0, |w| (w as f64 * EUR_PER_GBP) as u32);
    let contract_end = deal.and_then(|c| packed_date(p, c + 0x48));
    // Nationality: person +0x68 -> nation (name +0x18), nation +0xF0 -> continent (name +0x18).
    // Witnessed: Iago Brasil/América do Sul, Coimbra Portugal/Europa, Türk Turquia/Europa.
    let nation_obj = p.ptr(person + 0x68);
    let nation = nation_obj.and_then(|n| p.string_at(n, 0x18)).unwrap_or_default();
    let continent = nation_obj.and_then(|n| p.ptr(n + 0xF0)).and_then(|c| p.string_at(c, 0x18)).unwrap_or_default();
    Some(Player { uid, name, club, age, ca, pa, value, female, positions, attributes, personality, wage, contract_end, nation, continent })
}

// Person-block fields shared by players and staff (the PERSON pointer of either).

fn person_name(p: &Process, person: u64) -> Option<String> {
    p.string_at(person, 0x40).or_else(|| {
        let first = p.string_at(person, 0x50).unwrap_or_default();
        let last = p.string_at(person, 0x58).unwrap_or_default();
        let joined = format!("{first} {last}").trim().to_string();
        (!joined.is_empty()).then_some(joined)
    })
}

fn club_name(p: &Process, club: u64) -> Option<String> {
    p.string_at(club, 0xC8).or_else(|| p.string_at(club, 0xC0))
}

/// The person's current contract (its +0x10 is the employing team, +0x26 the job code).
fn contract(p: &Process, person: u64) -> Option<u64> {
    p.ptr(person + 0xA8)
}

/// FM stores money (wages, values) in pounds and shows it in the user's currency (euros here):
/// Wattiau wage 320K stored / 375K € in game; value 206.2M stored / 240-262M € in game.
// ponytail: fixed rate from one witness; read FM's currency setting if another currency is needed.
const EUR_PER_GBP: f64 = 1.172;

/// FM packed date: u16 day of year (low 9 bits) then u16 year.
fn packed_date(p: &Process, at: u64) -> Option<GameDate> {
    let day = p.u16(at)? & 0x1FF;
    let year = p.u16(at + 2)?;
    (1901..=2200).contains(&year).then_some((year, day))
}

fn person_age(p: &Process, person: u64, date: Option<GameDate>) -> Option<u16> {
    let (gy, gd) = date?;
    let bd = p.u16(person + DOB_REL as u64)? & 0x1FF;
    let by = p.u16(person + DOB_REL as u64 + 2)?;
    if !(1901..=gy).contains(&by) {
        return None;
    }
    // ponytail: day-of-year comparison, can be one day off around leap years.
    Some(gy - by - u16::from(gd < bd))
}

// ---- Staff ----
// Offsets from the staff object base (PERSON pointer - 0x100), per barak14/fm-editor's FM27 memory layout
// and Jackhamerp24's FM27 editor offsets; the attribute order was checked against two in-game profiles.

/// PERSON "this" offset of ordinary (AI) staff. Player-coaches (0x380) and the human manager are left out.
const STAFF: i32 = 0x100;

/// Staff attributes as FM27 shows them: (name, offset from staff base, stored x5).
pub const STAFF_ATTRIBUTES: [(&str, usize, bool); 24] = [
    ("Fitness", 0x34, true),
    ("SetPieces", 0x43, true),
    ("Defending", 0x33, true),
    ("Goalkeeping", 0x2B, true),
    ("Attacking", 0x32, true),
    ("Possession", 0x35, true),
    ("Tactical", 0x37, true),
    ("Technical", 0x36, true),
    ("Youngsters", 0x1C, false),
    ("Adaptability", 0x170, false), // personality block; 0x3B (Versatility) is not shown in FM
    ("Authority", 0x14, false),
    ("Determination", 0x1D, true),
    ("ManManagement", 0x2E, true),
    ("Motivating", 0x2F, true),
    ("JudgingStaff", 0x42, true),
    ("JudgingAbility", 0x2C, true),
    ("JudgingPotential", 0x2D, true),
    ("Negotiating", 0x41, true),
    ("TacticalKnowledge", 0x31, true),
    ("Physiotherapy", 0x30, true),
    ("SportsScience", 0x3F, true),
    ("PresentingData", 0x3E, true),
    ("JudgingPlayerData", 0x3C, true),
    ("JudgingTeamData", 0x3D, true),
];

/// Role ratings (1-20) behind the pointer at staff +0x1D0, in this order.
pub const STAFF_ROLES: [&str; 15] = [
    "Manager", "AssistantManager", "Coach", "Physio", "Scout", "GKCoach", "FitnessCoach", "SetPieceCoach",
    "Chairperson", "DirectorOfFootball", "HeadOfYouth", "LoanManager", "DataAnalyst", "SportsScientist", "TechnicalDirector",
];

pub struct Staff {
    /// Person unique ID (the one FM shortlists store).
    pub uid: u32,
    pub name: String,
    /// Employing team ("FC Bayern München U19" for youth staff), empty when out of work.
    pub club: String,
    pub age: Option<u16>,
    pub ca: u16,
    pub pa: u16,
    /// FM job code of the current contract (16 Manager, 2 Coach, 14 Scout...), 0 without one.
    pub job: u8,
    /// Same order as STAFF_ATTRIBUTES, 1-20.
    pub attributes: [u8; 24],
    /// Same order as STAFF_ROLES, 1-20 (all 0 when FM keeps none).
    pub roles: [u8; 15],
    /// Preferred formation IDs, in and out of possession (see `formation_name`).
    pub formations: [u8; 2],
    /// Coaching licence code (see `licence_name`).
    pub licence: u8,
    /// Scouting knowledge per nation: (nation name, 0-100). Witnessed (Tobias Willers):
    /// see `knowledge_label`.
    pub knowledge: Vec<(String, u8)>,
}

/// Nation knowledge: staff +0xB0 → holder whose first (begin, end) vector lists entry pointers;
/// entry +0x00 → knowledge object (its +0x170 is the nation, name at +0x18), entry +0x24 the value.
fn staff_knowledge(p: &Process, base: u64) -> Vec<(String, u8)> {
    let Some(holder) = p.ptr(base + 0xB0) else { return Vec::new() };
    let (Some(begin), Some(end)) = (p.ptr(holder), p.ptr(holder + 8)) else { return Vec::new() };
    if end < begin || (end - begin) / 8 > 300 {
        return Vec::new();
    }
    (0..(end - begin) / 8)
        .filter_map(|i| {
            let entry = p.ptr(begin + i * 8)?;
            let nation = p.ptr(entry).and_then(|k| p.ptr(k + 0x170))?;
            let value = p.u32(entry + 0x24).filter(|v| *v <= 100)? as u8;
            Some((p.string_at(nation, 0x18)?, value))
        })
        .collect()
}

pub fn staff(p: &Process, pointers: &[u64], date: Option<GameDate>) -> Vec<Staff> {
    pointers
        .par_iter()
        .map_init(HashMap::new, |cache, &person| decode_staff(p, person, date, cache))
        .flatten()
        .collect()
}

fn decode_staff(p: &Process, person: u64, date: Option<GameDate>, cache: &mut HashMap<u64, i32>) -> Option<Staff> {
    if person == 0 || person > MAX_USER_ADDRESS {
        return None;
    }
    let vtable = p.u64(person)?;
    let dynamic = match cache.get(&vtable) {
        Some(&d) => d,
        None => {
            let d = p.i32(p.u64(vtable.checked_sub(8)?)? + 4)?;
            cache.insert(vtable, d);
            d
        }
    };
    if dynamic != STAFF {
        return None;
    }
    let base = person - STAFF as u64;
    let b = p.bytes(base, 0x240)?;
    let u16_at = |o: usize| u16::from_le_bytes([b[o], b[o + 1]]);
    let (ca, pa) = (u16_at(0xDA), u16_at(0xDC));
    if !(1..=200).contains(&ca) || !(1..=200).contains(&pa) {
        return None;
    }
    let mut attributes = [0u8; 24];
    for (a, &(_, off, scaled)) in attributes.iter_mut().zip(STAFF_ATTRIBUTES.iter()) {
        *a = if scaled { norm20(b[off]) } else { b[off].clamp(1, 20) };
    }
    let mut roles = [0u8; 15];
    if let Some(r) = p.ptr(base + 0x1D0).and_then(|r| p.bytes(r, 15)).filter(|r| r.iter().all(|v| (1..=20).contains(v))) {
        roles.copy_from_slice(&r);
    }
    let contract = contract(p, person);
    // Youth/reserve teams of the club carry their own name at team +0x18 ("FC Bayern München U19"); the first team has none.
    let team = contract.and_then(|c| p.ptr(c + 0x10));
    let club = team
        .and_then(|t| p.string_at(t, 0x18))
        .or_else(|| team.and_then(|t| p.ptr(t + 0x30)).and_then(|c| club_name(p, c)))
        .unwrap_or_default();
    Some(Staff {
        uid: p.u32(person + 0x0C)?,
        name: person_name(p, person)?,
        club,
        age: person_age(p, person, date),
        ca,
        pa,
        job: contract.and_then(|c| p.u8(c + 0x26)).unwrap_or(0),
        attributes,
        roles,
        formations: [b[0xDF], b[0xE3]],
        licence: b[0x23C],
        knowledge: staff_knowledge(p, base),
    })
}

/// FM27's word for a 1-20 staff attribute (the Portuguese interface's labels).
pub fn staff_label(v: u8) -> &'static str {
    match v {
        0..=3 => "Inadequado",
        4..=6 => "Razoável",
        7..=9 => "Competente",
        10..=11 => "Mediano",
        12..=14 => "Bom",
        15..=17 => "Muito bom",
        18..=19 => "Excepcional",
        _ => "Elite",
    }
}

/// Formation IDs witnessed in fm-editor's FM27 notes; others show as "#N".
pub fn formation_name(id: u8) -> String {
    match id {
        3 => "4-4-2",
        4 => "4-3-3 DM Wide",
        7 => "4-4-2 Diamond",
        22 => "4-4-2 2DM",
        27 => "4-3-2-1 DM AM",
        28 => "4-2-4 DM Wide",
        29 => "4-2-3-1 DM AM Wide",
        30 => "5-3-2 DM WB",
        32 => "4-1-4-1 DM",
        33 => "4-4-1-1 2DM",
        35 => "5-2-3 DM Wide",
        62 => "4-2-2-2 DM AM",
        63 => "5-2-2-1 DM AM",
        64 => "5-2-1-2 DM AM",
        0 => "-",
        n => return format!("#{n}"),
    }
    .into()
}

/// FM27 contract job codes (fm-editor's census); others show as "#N".
pub fn job_name(code: u8) -> String {
    match code {
        0 => "-",
        2 => "Coach",
        4 => "Chairperson",
        10 => "Director of Football",
        12 => "Physio",
        14 => "Scout",
        16 => "Manager",
        20 => "Assistant Manager",
        22 => "Set Piece Coach",
        26 => "Fitness Coach",
        34 => "GK Coach",
        40 | 48 => "Sports Scientist",
        44 => "Chief Scout",
        58 | 60 | 62 => "Data Analyst",
        64 => "Head of Youth Development",
        86 => "Loan Manager",
        88 => "Technical Director",
        n => return format!("#{n}"),
    }
    .into()
}

/// FM27's word for scouting knowledge of a nation (0-100). Only the values in the comments were
/// seen in game (Tobias Willers, Lucho González, Rui Zilhão, Luca Beckenbauer, Walter Gfrerer, Nils Schmadtke); the bands between them are a guess.
// ponytail: provisional bands; tighten them as more in-game witnesses come in.
pub fn knowledge_label(v: u8) -> &'static str {
    match v {
        100 => "Completo",         // 100
        80..=99 => "Extraordinário", // 80, 89
        60..=79 => "Excepcional",  // 60
        50..=59 => "Abrangente",   // 50
        30..=49 => "Muito Bom",    // 30
        10..=29 => "Mediano",      // 10, 11, 20
        1..=9 => "Básico",         // 6, 9 (Nils Schmadtke)
        _ => "?",
    }
}

pub fn licence_name(code: u8) -> &'static str {
    match code {
        1 => "Continental Pro",
        2 => "Continental A",
        3 => "Continental B",
        4 => "Continental C",
        5 => "National A",
        6 => "National B",
        7 => "National C",
        _ => "-",
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn norm20_matches_java_rounding() {
        assert_eq!(super::norm20(0), 1);
        assert_eq!(super::norm20(5), 1);
        assert_eq!(super::norm20(52), 10);
        assert_eq!(super::norm20(53), 11);
        assert_eq!(super::norm20(100), 20);
        assert_eq!(super::norm20(255), 20);
    }

    #[test]
    fn staff_labels_match_fm27_bands() {
        // Witnessed: Heiko Westermann Motivating 14 "Bom", Fraser Stewart 20 "Elite", Tactical knowledge 11 "Mediano" / 9 "Competente".
        assert_eq!(super::staff_label(14), "Bom");
        assert_eq!(super::staff_label(20), "Elite");
        assert_eq!(super::staff_label(19), "Excepcional"); // Lucho González Authority
        // Knowledge witnesses: Willers, Lucho González, Rui Zilhão, Luca Beckenbauer, Walter Gfrerer.
        for (v, label) in [(100, "Completo"), (89, "Extraordinário"), (80, "Extraordinário"), (60, "Excepcional"), (50, "Abrangente"), (30, "Muito Bom"), (20, "Mediano"), (11, "Mediano"), (10, "Mediano"), (9, "Básico")] {
            assert_eq!(super::knowledge_label(v), label, "{v}");
        }
        assert_eq!(super::staff_label(11), "Mediano");
        assert_eq!(super::staff_label(9), "Competente");
        assert_eq!(super::staff_label(5), "Razoável");
        assert_eq!(super::staff_label(1), "Inadequado");
    }
}




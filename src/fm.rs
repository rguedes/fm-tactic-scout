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

    let name = p.string_at(person, 0x40).or_else(|| {
        let first = p.string_at(person, 0x50).unwrap_or_default();
        let last = p.string_at(person, 0x58).unwrap_or_default();
        let joined = format!("{first} {last}").trim().to_string();
        (!joined.is_empty()).then_some(joined)
    })?;
    let club_name = |club: u64| p.string_at(club, 0xC8).or_else(|| p.string_at(club, 0xC0));
    let playing = p.ptr(at(person, -0x158)).and_then(|team| p.ptr(team + 0x30));
    let contracted = p
        .ptr(person + 0xA8)
        .and_then(|r| p.ptr(r + 0x10))
        .and_then(|b| p.ptr(b + 0x30));
    let club = contracted
        .and_then(club_name)
        .or_else(|| playing.and_then(club_name))
        .unwrap_or_default();
    // u32::MAX marks a player FM hasn't valued yet (e.g. a fresh youth intake): treat as unknown.
    let value = if club.is_empty() { 0 } else { p.u32(at(person, VALUE_REL)).filter(|&v| v != u32::MAX).unwrap_or(0) };
    let age = (|| {
        let (gy, gd) = date?;
        let bd = p.u16(person + DOB_REL as u64)? & 0x1FF;
        let by = p.u16(person + DOB_REL as u64 + 2)?;
        if !(1901..=gy).contains(&by) {
            return None;
        }
        // ponytail: day-of-year comparison, can be one day off around leap years.
        Some(gy - by - u16::from(gd < bd))
    })();
    let female = p.u8(person + GENDER_REL).is_some_and(|g| g & 0x10 != 0);
    let uid = p.u32(person + 0x0C).filter(|&u| u != 0)?;
    Some(Player { uid, name, club, age, ca, pa, value, female, positions, attributes })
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
}



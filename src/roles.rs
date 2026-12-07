//! FM27 role -> key attributes (primary weight 2, secondary weight 1), from the
//! fm-ai-assistent catalogue `fm27_positional_roles_attributes_flat.csv`.

use crate::fm::{ATTRIBUTES, POSITIONS};
use crate::tactic::Role;
use std::collections::HashMap;

const CSV: &str = include_str!("../data/roles.csv");

pub type Weights = HashMap<usize, u32>;

fn key(s: &str) -> String {
    s.chars().filter(|c| c.is_ascii_alphanumeric()).collect::<String>().to_ascii_lowercase()
}

fn attribute_index(name: &str) -> Option<usize> {
    let k = match key(name).as_str() {
        "jumping" => "jumpingreach".to_string(),
        "aerialreach" => "aerialability".to_string(),
        other => other.to_string(),
    };
    ATTRIBUTES.iter().position(|a| key(a) == k)
}

/// Decoder role names (some legacy) mapped to the catalogue's FM27 names.
fn canonical(role: &str) -> &str {
    match role {
        "Central Defender" => "Centre-Back",
        "Libero" => "Advanced Centre-Back",
        "Inverted Wing-Back" => "Inside Wing-Back",
        "Inverted Full-Back" => "Inside Full-Back",
        "No-Nonsense Full-Back" => "Full-Back",
        "Defensive Winger" => "Wide Midfielder",
        "Inverted Winger" => "Inside Winger",
        "Wide Playmaker" => "Playmaking Winger",
        "Shadow Striker" => "Second Striker",
        "Trequartista" | "Enganche" => "Free Role",
        "Complete Forward" => "Centre Forward",
        "Wide Target Forward" => "Target Forward",
        "Anchor" => "Defensive Midfielder",
        "Regista" => "Deep-Lying Playmaker",
        "Segundo Volante" | "Mezzala" | "Ball-Winning Midfielder" => "Box-to-Box Midfielder",
        "Line Keeper" => "Line-Holding Keeper",
        "Wide-Cover Defensive Midfielder" => "Wide Covering Defensive Midfielder",
        "Wide-Cover Central Midfielder" => "Wide Covering Central Midfielder",
        "Central Outlet Midfielder" => "Central Outlet Attacking Midfielder",
        "Splitting Attacking Midfielder" => "Splitting Outlet Attacking Midfielder",
        "Wide Outlet Midfielder" => "Wide Outlet Wide Midfielder",
        "Inverting Outlet Winger" => "Inside Outlet Winger",
        other => other,
    }
}

pub struct Catalog {
    /// (phase key, role key) -> weights
    roles: HashMap<(String, String), Weights>,
    /// FM27 engine meta: Acceleration, Pace and Strength count as primary for every outfield slot.
    pub meta: bool,
}

impl Catalog {
    pub fn load() -> Self {
        let mut roles: HashMap<(String, String), Weights> = HashMap::new();
        for line in CSV.lines().skip(1) {
            let c: Vec<&str> = line.split(',').collect();
            if c.len() < 7 {
                continue;
            }
            let Some(attr) = attribute_index(c[5]) else { continue };
            let weight = if c[4] == "primary" { 2 } else { 1 };
            let w = roles.entry((key(c[3]), key(c[2]))).or_default().entry(attr).or_insert(0);
            *w = (*w).max(weight);
        }
        Self { roles, meta: false }
    }

    /// Weights for one phase role; falls back to the same role name in the other phase.
    fn role(&self, role: &str, in_possession: bool) -> Option<&Weights> {
        let r = key(canonical(role));
        let (mine, other) = if in_possession {
            ("inpossession", "outofpossession")
        } else {
            ("outofpossession", "inpossession")
        };
        self.roles.get(&(mine.into(), r.clone())).or_else(|| self.roles.get(&(other.into(), r)))
    }

    /// Combined weights for a tactic slot (both phases), or a generic profile for the position.
    pub fn slot(&self, ip: &Role, oop: &Role) -> Weights {
        let mut out = Weights::new();
        for (role, phase) in [(ip, true), (oop, false)] {
            if let Some(w) = self.role(&role.role, phase) {
                for (&a, &v) in w {
                    let e = out.entry(a).or_insert(0);
                    *e = (*e).max(v);
                }
            }
        }
        if out.is_empty() {
            for a in position_profile(position_index(&ip.position).unwrap_or(13)) {
                out.insert(attribute_index(a).unwrap(), 1);
            }
        }
        if self.meta && ip.position != "GK" {
            for a in ["Acceleration", "Pace", "Strength"] {
                out.insert(attribute_index(a).unwrap(), 2);
            }
        }
        out
    }
}

/// Index into `fm::POSITIONS` for a tactic position such as "DCL" or "STR".
pub fn position_index(position: &str) -> Option<usize> {
    let p = match position {
        "SW" | "DCL" | "DCR" => "DC",
        "DML" | "DMR" => "DM",
        "MCL" | "MCR" => "MC",
        "AMCL" | "AMCR" => "AMC",
        "STL" | "STR" => "ST",
        other => other,
    };
    POSITIONS.iter().position(|(_, n)| *n == p)
}

fn position_profile(index: usize) -> &'static [&'static str] {
    match POSITIONS[index].1 {
        "GK" => &["Handling", "AerialAbility", "CommandOfArea", "Communication", "OneOnOnes", "Positioning", "Reflexes", "Kicking", "Throwing", "Decisions"],
        "DC" => &["Marking", "Tackling", "Heading", "Positioning", "Anticipation", "Concentration", "Decisions", "Strength", "JumpingReach", "Pace"],
        "DL" | "DR" | "WBL" | "WBR" => &["Marking", "Tackling", "Positioning", "Crossing", "Passing", "WorkRate", "Stamina", "Acceleration", "Pace", "Decisions"],
        "DM" | "MC" => &["Passing", "FirstTouch", "Technique", "Vision", "Decisions", "Positioning", "Tackling", "Teamwork", "WorkRate", "Stamina"],
        "AMC" => &["Passing", "Vision", "FirstTouch", "Technique", "Dribbling", "OffTheBall", "Decisions", "Anticipation", "Agility", "Composure"],
        "ST" => &["Finishing", "OffTheBall", "Anticipation", "Composure", "FirstTouch", "Technique", "Acceleration", "Pace", "Strength", "Heading"],
        _ => &["Dribbling", "Crossing", "FirstTouch", "Technique", "OffTheBall", "Acceleration", "Pace", "Agility", "WorkRate", "Stamina"],
    }
}

/// Weighted average of the player's attributes (1..20).
pub fn score(attributes: &[u8; 54], weights: &Weights) -> f32 {
    let total: u32 = weights.values().sum();
    let sum: u32 = weights.iter().map(|(&a, &w)| attributes[a] as u32 * w).sum();
    if total == 0 { 0.0 } else { sum as f32 / total as f32 }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_csv_attribute_maps() {
        for line in CSV.lines().skip(1) {
            let name = line.split(',').nth(5).unwrap();
            assert!(attribute_index(name).is_some(), "unmapped attribute {name}");
        }
    }

    #[test]
    fn decoder_roles_resolve() {
        let cat = Catalog::load();
        let role = |r: &str| Role { position: "DC".into(), role: r.into(), duty: String::new() };
        assert!(cat.role("Central Defender", true).is_some());
        assert!(cat.role("Line Keeper", false).is_some());
        assert!(cat.role("Centre-Back", false).is_some()); // OOP falls back to IP entry
        assert!(!cat.slot(&role("No Role"), &role("No Role")).is_empty()); // position fallback
    }

    #[test]
    fn meta_adds_physicals_to_outfield_only() {
        let mut cat = Catalog::load();
        cat.meta = true;
        let at = |p: &str, r: &str| Role { position: p.into(), role: r.into(), duty: String::new() };
        let pace = attribute_index("Pace").unwrap();
        assert_eq!(cat.slot(&at("ST", "Poacher"), &at("ST", "Poacher")).get(&pace), Some(&2));
        assert_eq!(cat.slot(&at("GK", "Goalkeeper"), &at("GK", "Goalkeeper")).get(&pace), None);
    }
}

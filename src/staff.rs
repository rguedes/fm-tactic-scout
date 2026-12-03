//! Staff search: rank FM27 staff for a job by the attributes that job uses, or show one person in full.

use crate::{Filters, cut, fm, fold};

/// Job -> FM job rating it needs (index into fm::STAFF_ROLES), label, weighted staff attributes. Coaching areas add Determination, Authority and Motivating,
/// which FM also counts towards a coach's rating in that area.
// ponytail: hand-picked weights, not FM's exact star formula; tune if they disagree with the game's stars.
const JOBS: [(&str, Option<usize>, &str, &[(&str, u32)]); 19] = [
    ("assistant", Some(1), "Treinador adjunto", &[("TacticalKnowledge", 3), ("JudgingAbility", 2), ("JudgingPotential", 2), ("ManManagement", 2), ("Motivating", 1), ("Tactical", 1)]),
    ("attacking", Some(2), "Treinador: Ofensivo", &[("Attacking", 3), ("Determination", 1), ("Authority", 1), ("Motivating", 1)]),
    ("defending", Some(2), "Treinador: Defensivo", &[("Defending", 3), ("Determination", 1), ("Authority", 1), ("Motivating", 1)]),
    ("possession", Some(2), "Treinador: Posse", &[("Possession", 3), ("Determination", 1), ("Authority", 1), ("Motivating", 1)]),
    ("tactical", Some(2), "Treinador: Táctico", &[("Tactical", 3), ("Determination", 1), ("Authority", 1), ("Motivating", 1)]),
    ("technical", Some(2), "Treinador: Técnica", &[("Technical", 3), ("Determination", 1), ("Authority", 1), ("Motivating", 1)]),
    ("fitness", Some(6), "Treinador: Aptidão Física", &[("Fitness", 3), ("SportsScience", 1), ("Determination", 1), ("Motivating", 1)]),
    ("goalkeeping", Some(5), "Treinador de guarda-redes", &[("Goalkeeping", 3), ("Determination", 1), ("Authority", 1), ("Motivating", 1)]),
    ("setpieces", Some(7), "Treinador de bolas paradas", &[("SetPieces", 3), ("Determination", 1), ("Authority", 1), ("Motivating", 1)]),
    ("youth", Some(10), "Responsável pela formação", &[("Youngsters", 3), ("JudgingPotential", 2), ("JudgingAbility", 1), ("Motivating", 1)]),
    ("scout", Some(4), "Olheiro", &[("JudgingAbility", 3), ("JudgingPotential", 3), ("Adaptability", 1)]),
    ("physio", Some(3), "Fisioterapeuta", &[("Physiotherapy", 3), ("SportsScience", 1)]),
    ("sportsscience", Some(13), "Cientista desportivo", &[("SportsScience", 3), ("Physiotherapy", 1)]),
    ("analyst", Some(12), "Analista de dados", &[("JudgingPlayerData", 2), ("JudgingTeamData", 2), ("PresentingData", 2)]),
    ("dof", Some(9), "Director desportivo", &[("JudgingAbility", 2), ("JudgingPotential", 2), ("Negotiating", 2), ("JudgingStaff", 1)]),
    ("td", Some(14), "Director técnico", &[("JudgingStaff", 2), ("JudgingAbility", 2), ("JudgingPotential", 2), ("Negotiating", 1), ("ManManagement", 1), ("Youngsters", 1)]),
    ("loans", Some(11), "Responsável de empréstimos", &[("JudgingAbility", 2), ("JudgingPotential", 2), ("ManManagement", 1), ("Negotiating", 1)]),
    ("manager", Some(0), "Treinador principal", &[("TacticalKnowledge", 2), ("ManManagement", 2), ("Motivating", 2), ("Authority", 1), ("Tactical", 1), ("Determination", 1)]),
    ("all", None, "Todos (média dos atributos de treino)", &[("Attacking", 1), ("Defending", 1), ("Possession", 1), ("Tactical", 1), ("Technical", 1), ("Fitness", 1)]),
];

/// FM's job rating (1-20) a person needs to be listed for that job.
// ponytail: FM's "Preferred Jobs" list isn't in memory (fm-editor notes); the job rating is the closest proxy.
const MIN_JOB_RATING: u8 = 15;

pub fn is_job(key: &str) -> bool {
    JOBS.iter().any(|(k, _, _, _)| *k == key)
}

pub fn job_keys() -> String {
    JOBS.iter().map(|(k, _, _, _)| *k).collect::<Vec<_>>().join(", ")
}

fn index(name: &str) -> usize {
    fm::STAFF_ATTRIBUTES.iter().position(|(n, _, _)| *n == name).unwrap_or_else(|| panic!("unknown staff attribute {name}"))
}

fn score(s: &fm::Staff, weights: &[(&str, u32)]) -> f32 {
    let total: u32 = weights.iter().map(|(_, w)| w).sum();
    weights.iter().map(|&(a, w)| s.attributes[index(a)] as u32 * w).sum::<u32>() as f32 / total as f32
}

fn keep(s: &fm::Staff, f: &Filters) -> bool {
    // Chairpersons carry placeholder attributes (often all 20) and are rated 20 as Chairperson.
    s.roles[8] < 20
        && f.max_age.is_none_or(|m| s.age.is_some_and(|a| a <= m))
        && f.club.as_ref().is_none_or(|c| fold(&s.club).contains(c.as_str()))
        && f.exclude.as_ref().is_none_or(|c| !fold(&s.club).contains(c.as_str()))
}

/// Knowledge (0-100) the person has of the first nation whose name contains `nation` (folded).
fn knows(s: &fm::Staff, nation: &str) -> u8 {
    s.knowledge.iter().filter(|(n, _)| fold(n).contains(nation)).map(|(_, v)| *v).max().unwrap_or(0)
}

/// Knowledge a scout needs of `--nation` to be listed ("Muito Bom" witnessed at 30).
const MIN_KNOWLEDGE: u8 = 30;

/// Prints the ranking and returns the IDs of the people listed (for a shortlist).
pub fn rank(staff: &[fm::Staff], key: &str, f: &Filters, nation: Option<&str>) -> Vec<u32> {
    let (_, role, label, weights) = JOBS.iter().find(|(k, _, _, _)| *k == key).expect("checked by is_job");
    // Only people FM rates for the job: real scouts, coaches... are rated 18-20 for their own job.
    let fits = |s: &fm::Staff| role.is_none_or(|r| s.roles[r] >= MIN_JOB_RATING);
    let known = |s: &fm::Staff| nation.is_none_or(|n| knows(s, n) >= MIN_KNOWLEDGE);
    let mut ranked: Vec<_> = staff.iter().filter(|s| keep(s, f) && fits(s) && known(s)).map(|s| (score(s, weights), s)).collect();
    ranked.sort_by(|a, b| b.0.total_cmp(&a.0).then(b.1.ca.cmp(&a.1.ca)));
    let names: Vec<&str> = weights.iter().map(|(a, _)| *a).collect();
    println!("\n{label} — atributos: {}", names.join(", "));
    if let Some(r) = role {
        println!("(só quem tem nota {MIN_JOB_RATING}+ como {} no jogo; coluna Fun)", fm::STAFF_ROLES[*r]);
    }
    if let Some(n) = nation {
        println!("(só quem conhece \"{n}\" a {MIN_KNOWLEDGE}+ de 100; coluna Con: 100 Completo, 80 Extraordinário, 60 Excepcional, 50 Abrangente, 30 Muito Bom, 10 Mediano, 1 Básico)");
    }
    println!("{:<3} {:<28} {:>3} {:<22} {:>7} {:>3} {:>3} {:>5}  {:<36} {:<20} {}", "#", "Nome", "Ida", "Clube", "CA/PA", "Fun", "Con", "Nota", "Atributos", "Formação preferida", "Cargo atual");
    for (n, (sc, s)) in ranked.iter().take(f.top).enumerate() {
        let attrs: Vec<String> = names.iter().map(|a| s.attributes[index(a)].to_string()).collect();
        println!(
            "{:<3} {:<28} {:>3} {:<22} {:>7} {:>3} {:>3} {:>5.1}  {:<36} {:<20} {}",
            n + 1,
            cut(&s.name, 28),
            s.age.map_or("-".into(), |a| a.to_string()),
            cut(if s.club.is_empty() { "(sem clube)" } else { &s.club }, 22),
            format!("{}/{}", s.ca, s.pa),
            role.map_or("-".into(), |r| s.roles[r].to_string()),
            nation.map_or("-".into(), |n| knows(s, n).to_string()),
            sc,
            attrs.join(" "),
            fm::formation_name(s.formations[0]),
            fm::job_name(s.job)
        );
    }
    if ranked.is_empty() {
        println!("(ninguém passa os filtros)");
    }
    ranked.iter().take(f.top).map(|(_, s)| s.uid).collect()
}

pub fn show(staff: &[fm::Staff], query: &str) -> Result<(), String> {
    let found: Vec<_> = staff.iter().filter(|s| fold(&s.name).contains(query)).collect();
    if found.is_empty() {
        return Err(format!("nenhum membro do staff corresponde a \"{query}\""));
    }
    for s in found.iter().take(5) {
        println!(
            "\n{} (id {}) | {} ({}) | idade {} | CA {} / PA {} | licença {} | formações {} / {}",
            s.name,
            s.uid,
            if s.club.is_empty() { "sem clube" } else { &s.club },
            fm::job_name(s.job),
            s.age.map_or("-".into(), |a| a.to_string()),
            s.ca,
            s.pa,
            fm::licence_name(s.licence),
            fm::formation_name(s.formations[0]),
            fm::formation_name(s.formations[1])
        );
        for row in fm::STAFF_ATTRIBUTES.iter().zip(s.attributes).collect::<Vec<_>>().chunks(4) {
            let cells: Vec<_> = row.iter().map(|((n, _, _), v)| format!("{n:<18}{v:>2} {:<10}", fm::staff_label(*v))).collect();
            println!("  {}", cells.join("  "));
        }
        let roles: Vec<_> = fm::STAFF_ROLES.iter().zip(s.roles).filter(|(_, r)| *r >= 10).map(|(n, r)| format!("{n} {r}")).collect();
        let mut known = s.knowledge.clone();
        known.sort_by(|a, b| b.1.cmp(&a.1));
        let known: Vec<_> = known.iter().take(15).map(|(n, v)| format!("{n} {v} {}", fm::knowledge_label(*v))).collect();
        println!("  conhecimento (0-100): {}", if known.is_empty() { "-".into() } else { known.join(", ") });
        println!("  funções (10+): {}", if roles.is_empty() { "-".into() } else { roles.join(", ") });
        let mut best: Vec<_> = JOBS
            .iter()
            .filter(|(k, r, _, _)| *k != "all" && r.is_some_and(|r| s.roles[r] >= MIN_JOB_RATING))
            .map(|(_, _, l, w)| (score(s, w), *l))
            .collect();
        best.sort_by(|a, b| b.0.total_cmp(&a.0));
        let top: Vec<_> = best.iter().take(3).map(|(sc, l)| format!("{l} {sc:.1}")).collect();
        println!("  melhores funções pela nota: {}", top.join(" · "));
    }
    if found.len() > 5 {
        println!("\nmais {} resultados (refina o nome)", found.len() - 5);
    }
    Ok(())
}

#[cfg(test)]
#[test]
fn every_job_uses_known_attributes() {
    for (_, _, _, weights) in JOBS {
        for (a, _) in weights {
            index(a);
        }
    }
}

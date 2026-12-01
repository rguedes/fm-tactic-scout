//! FM27 `.fmf` tactic reader (port of FmfTacticParser + FmTacticDecoder, roles only).

use aes::cipher::{KeyIvInit, StreamCipher};
use std::io::Read;

const AFE_MAGIC: &[u8] = &[2, 1, b'a', b'f', b'e', b'.'];
const FMF_MAGIC: &[u8] = &[2, 1, b'f', b'm', b'f', b'.'];
const ZSTD_MAGIC: &[u8] = &[0x28, 0xb5, 0x2f, 0xfd];
const CATALOG_MAGIC: &[u8] = &[2, 1, b'f', b'm', b'f', b'.', 8, 0, 0];
const TACTIC_MAGIC: &[u8] = &[3, 1, b'c', b'a', b't', b'.'];
const ROLE_MARKER: &[u8] = &[b'D', 0, 2];
const LEGACY_ROLE_MARKER: &[u8] = &[b'B', 0, 2];
const DATA_OFFSET: usize = 26;
const MAX_RESOURCE: u64 = 32 * 1024 * 1024;

#[derive(Debug, Clone)]
pub struct Role {
    pub position: String,
    pub role: String,
    pub duty: String,
}

#[derive(Debug)]
pub struct Tactic {
    pub name: String,
    pub mentality: String,
    /// One entry per slot: (in possession, out of possession).
    pub slots: Vec<(Role, Role)>,
}

type R<T> = Result<T, String>;

pub(crate) fn le32(b: &[u8], o: usize) -> R<u32> {
    b.get(o..o + 4).map(|s| u32::from_le_bytes(s.try_into().unwrap())).ok_or("truncated".into())
}
fn le64(b: &[u8], o: usize) -> R<u64> {
    b.get(o..o + 8).map(|s| u64::from_le_bytes(s.try_into().unwrap())).ok_or("truncated".into())
}

fn unzstd(data: &[u8]) -> R<Vec<u8>> {
    let decoder = ruzstd::decoding::StreamingDecoder::new(data).map_err(|e| format!("zstd: {e}"))?;
    let mut out = Vec::new();
    decoder.take(MAX_RESOURCE + 1).read_to_end(&mut out).map_err(|e| format!("zstd: {e}"))?;
    if out.len() as u64 > MAX_RESOURCE {
        return Err("resource too large".into());
    }
    Ok(out)
}

struct Cursor<'a> {
    b: &'a [u8],
    o: usize,
}

impl Cursor<'_> {
    fn int(&mut self) -> R<u32> {
        let v = le32(self.b, self.o)?;
        self.o += 4;
        Ok(v)
    }
    fn long(&mut self) -> R<u64> {
        let v = le64(self.b, self.o)?;
        self.o += 8;
        Ok(v)
    }
    fn string(&mut self) -> R<String> {
        let n = self.int()? as usize;
        let s = self.b.get(self.o..self.o + n).ok_or("bad catalog string")?;
        self.o += n;
        Ok(String::from_utf8_lossy(s).into_owned())
    }
    fn count(&mut self) -> R<u32> {
        let n = self.int()?;
        if n > 10_000 { Err("bad catalog count".into()) } else { Ok(n) }
    }
    /// Returns (offset, stored length, raw length) of the first resource with extension `ext`.
    fn find(&mut self, ext: &str) -> R<Option<(u64, u64, u64)>> {
        let mut found = None;
        for _ in 0..self.count()? {
            let _base = self.string()?;
            let e = self.string()?;
            let (off, stored, raw) = (self.long()?, self.long()?, self.long()?);
            self.o += 16; // timestamps
            if found.is_none() && e.eq_ignore_ascii_case(ext) {
                found = Some((off, stored, raw));
            }
        }
        for _ in 0..self.count()? {
            self.string()?;
            let child = self.find(ext)?;
            found = found.or(child);
        }
        Ok(found)
    }
}

pub fn parse_fmf(archive: &[u8]) -> R<Tactic> {
    decode(&extract(archive, ".tac")?)
}

/// Decrypted, decompressed bytes of the first resource with extension `ext` (".tac", ".slf", ...).
pub fn extract(archive: &[u8], ext: &str) -> R<Vec<u8>> {
    if archive.len() < DATA_OFFSET || !(archive.starts_with(AFE_MAGIC) || archive.starts_with(FMF_MAGIC)) {
        return Err("not an FM .fmf archive".into());
    }
    let catalog_at = 9usize
        .checked_add(le64(archive, 9)? as usize)
        .filter(|&o| archive.get(o..).is_some_and(|s| s.starts_with(CATALOG_MAGIC)))
        .ok_or("FMF index not found")?;
    let catalog = unzstd(&archive[catalog_at + CATALOG_MAGIC.len()..])?;
    let mut cursor = Cursor { b: &catalog, o: 0 };
    cursor.string()?; // root name
    let (off, stored, raw) = cursor.find(ext)?.ok_or(format!("FMF contains no {ext} resource"))?;
    if raw > MAX_RESOURCE {
        return Err("resource too large".into());
    }
    let start = DATA_OFFSET + off as usize;
    let res = archive.get(start..start + stored as usize).ok_or("resource out of bounds")?;
    // Plain "fmf." archives store resources as bare zstd frames; "afe." ones encrypt them.
    if res.starts_with(ZSTD_MAGIC) {
        return unzstd(res);
    }
    let (key_len, iv_len) = (le32(res, 0)? as usize, le32(res, 4)? as usize);
    if key_len != 16 || iv_len != 16 || res.len() <= 40 {
        return Err("unsupported resource encryption header".into());
    }
    let mut data = res[40..].to_vec();
    ctr::Ctr128BE::<aes::Aes128>::new(res[8..24].into(), res[24..40].into()).apply_keystream(&mut data);
    unzstd(&data)
}

fn decode(b: &[u8]) -> R<Tactic> {
    if !b.starts_with(TACTIC_MAGIC) || b.len() < 64 {
        return Err("not an FM27 tactic".into());
    }
    let name_len = le32(b, 16)? as usize;
    let name = b.get(20..20 + name_len).ok_or("bad tactic name")?;
    let name = String::from_utf8_lossy(name).into_owned();
    let settings = 20 + name_len + 12;
    let mentality = match b.get(settings + 2) {
        Some(1) => "Very Defensive",
        Some(2) => "Defensive",
        Some(3) => "Cautious",
        Some(4) => "Balanced",
        Some(5) => "Positive",
        Some(6) => "Attacking",
        Some(7) => "Very Attacking",
        _ => "Unknown",
    }
    .to_string();

    // FM27 exports use marker 44 00 02 with a 14-byte header; older (FM26) ones 42 00 02 with 15.
    // Whichever marker appears first after the settings decides the layout.
    let find = |m: &[u8]| b.get(settings..).and_then(|s| s.windows(3).position(|w| w == m)).map(|p| p + settings);
    let (mut o, marker, header) = match (find(ROLE_MARKER), find(LEGACY_ROLE_MARKER)) {
        (Some(d), Some(l)) if l < d => (l, LEGACY_ROLE_MARKER, 15),
        (Some(d), _) => (d, ROLE_MARKER, 14),
        (None, Some(l)) => (l, LEGACY_ROLE_MARKER, 15),
        (None, None) => return Err("tactic contains no roles".into()),
    };
    let mut records = Vec::new();
    while b.get(o..).is_some_and(|s| s.starts_with(marker)) {
        let mask = le32(b, o + 3)?;
        let options = le32(b, o + header - 4)? as usize;
        if options > 128 {
            return Err("invalid role option count".into());
        }
        let selected = o + header + 24 * options;
        records.push((mask, le64(b, selected + 4)?));
        o = selected + 12;
        if !b.get(o..).is_some_and(|s| s.starts_with(marker))
            && b.get(o + 1..).is_some_and(|s| s.starts_with(marker))
        {
            o += 1;
        }
    }
    if records.len() < 2 || records.len() % 2 != 0 {
        return Err("tactic role data incomplete".into());
    }
    let role = |(mask, sel): (u32, u64), in_possession: bool| Role {
        position: position(mask),
        role: role_name(sel & !DUTY_MASK, in_possession),
        duty: DUTIES.iter().find(|(bit, _)| sel & bit != 0).map_or("", |(_, d)| d).to_string(),
    };
    let slots = records.chunks(2).map(|c| (role(c[0], true), role(c[1], false))).collect();
    Ok(Tactic { name, mentality, slots })
}

const DUTIES: [(u64, &str); 6] = [
    (0x200000, "Defend"),
    (0x400000, "Support"),
    (0x800000, "Attack"),
    (0x2000000, "Stopper"),
    (0x4000000, "Cover"),
    (0x400000000, "Float"),
];
const DUTY_MASK: u64 = 0x200000 | 0x400000 | 0x800000 | 0x2000000 | 0x4000000 | 0x400000000;

fn position(mask: u32) -> String {
    let side = if mask & 0x100000 != 0 { "L" } else if mask & 0x200000 != 0 { "R" } else { "" };
    let p = match mask & 0x1ffff {
        0x1 => "GK", 0x2 => "SW", 0x4 => "DR", 0x8 => "DL", 0x10 => return format!("DC{side}"),
        0x20 => "WBR", 0x40 => "WBL", 0x80 => return format!("DM{side}"), 0x100 => "MR",
        0x200 => "ML", 0x400 => return format!("MC{side}"), 0x800 => "AMR", 0x1000 => "AML",
        0x2000 => return format!("AMC{side}"), 0x4000 => return format!("ST{side}"),
        0x8000 => "STR", 0x10000 => "STL",
        _ => return format!("?{mask:x}"),
    };
    p.to_string()
}

fn role_name(bits: u64, in_possession: bool) -> String {
    let table: &[(u64, &str)] = if in_possession { IP_ROLES } else { OOP_ROLES };
    table
        .iter()
        .find(|(b, _)| *b == bits)
        .map_or_else(|| format!("Unknown role (0x{bits:x})"), |(_, n)| n.to_string())
}

const IP_ROLES: &[(u64, &str)] = &[
    (0, "No Role"), (1, "Goalkeeper"), (4096, "Ball-Playing Goalkeeper"),
    (9007199254740992, "No-Nonsense Goalkeeper"), (4, "Full-Back"), (8, "Wing-Back"),
    (68719476736, "No-Nonsense Full-Back"), (274877906944, "Advanced Wing-Back"),
    (17592186044416, "Inverted Wing-Back"), (4503599627370496, "Inverted Full-Back"),
    (36028797018963968, "Playmaking Wing-Back"), (2, "Central Defender"), (16384, "Libero"),
    (16777216, "Ball-Playing Centre-Back"), (536870912, "No-Nonsense Centre-Back"),
    (2251799813685248, "Wide Centre-Back"), (18014398509481984, "Overlapping Centre-Back"),
    (144115188075855872, "Midfield Playmaker"), (16, "Defensive Midfielder"),
    (32, "Central Midfielder"), (32768, "Deep-Lying Playmaker"), (65536, "Box-to-Box Midfielder"),
    (268435456, "Ball-Winning Midfielder"), (8589934592, "Anchor"), (34359738368, "Half-Back"),
    (137438953472, "Enganche"), (549755813888, "Regista"), (70368744177664, "Box-to-Box Playmaker"),
    (140737488355328, "Mezzala"), (1125899906842624, "Segundo Volante"), (64, "Wide Midfielder"),
    (128, "Winger"), (512, "Attacking Midfielder"), (72057594037927936, "Channel Midfielder"),
    (131072, "Advanced Playmaker"), (134217728, "Inside Forward"),
    (562949953421312, "Inverted Winger"), (1073741824, "Defensive Winger"),
    (4294967296, "Trequartista"), (4398046511104, "Wide Target Forward"),
    (8796093022208, "Wide Playmaker"), (35184372088832, "Wide Forward"),
    (281474976710656, "Wide Central Midfielder"), (1024, "Deep-Lying Forward"),
    (2048, "Centre Forward"), (262144, "Target Forward"), (524288, "Poacher"),
    (1048576, "Complete Forward"), (2147483648, "Channel Forward"), (1099511627776, "False Nine"),
    (2199023255552, "Shadow Striker"),
];

const OOP_ROLES: &[(u64, &str)] = &[
    (0, "No Role"), (1, "Goalkeeper"), (2, "Sweeper Keeper"), (4, "Line Keeper"),
    (8, "Centre-Back"), (16, "Stopping Centre-Back"), (32, "Covering Centre-Back"),
    (64, "Wide Centre-Back"), (128, "Stopping Wide Centre-Back"), (256, "Covering Wide Centre-Back"),
    (512, "Full-Back"), (1024, "Pressing Full-Back"), (2048, "Holding Full-Back"), (4096, "Wing-Back"),
    (8192, "Pressing Wing-Back"), (16384, "Holding Wing-Back"), (32768, "Defensive Midfielder"),
    (65536, "Dropping Defensive Midfielder"), (131072, "Pressing Defensive Midfielder"),
    (262144, "Screening Defensive Midfielder"), (524288, "Wide-Cover Defensive Midfielder"),
    (1048576, "Central Midfielder"), (134217728, "Pressing Central Midfielder"),
    (268435456, "Screening Central Midfielder"), (536870912, "Wide-Cover Central Midfielder"),
    (1073741824, "Attacking Midfielder"), (2147483648, "Tracking Attacking Midfielder"),
    (4294967296, "Central Outlet Midfielder"), (8589934592, "Splitting Attacking Midfielder"),
    (34359738368, "Wide Midfielder"), (68719476736, "Tracking Wide Midfielder"),
    (137438953472, "Wide Outlet Midfielder"), (274877906944, "Winger"),
    (549755813888, "Tracking Winger"), (1099511627776, "Inverting Outlet Winger"),
    (2199023255552, "Wide Outlet Winger"), (4398046511104, "Centre Forward"),
    (8796093022208, "Tracking Centre Forward"), (17592186044416, "Central Outlet Centre Forward"),
    (35184372088832, "Splitting Outlet Centre Forward"),
];

#[cfg(test)]
mod tests {
    #[test]
    fn decodes_sample_tactic() {
        let bytes = std::fs::read("fixtures/4-2-4-sam-twm-press.fmf").unwrap();
        let t = super::parse_fmf(&bytes).unwrap();
        assert_eq!(t.slots.len(), 11);
        assert_eq!(t.slots[0].0.position, "GK");
        assert!(t.slots.iter().all(|(ip, oop)| !ip.role.starts_with("Unknown") && !oop.role.starts_with("Unknown")));
    }
}

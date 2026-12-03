//! FM27 player shortlist `.fmf` writer/reader (port of fm-ai-assistent FmfShortlistFile).

use crate::tactic::{extract, le32};
use aes::cipher::{KeyIvInit, StreamCipher};
use std::hash::{BuildHasher, Hasher};

const AFE_MAGIC: &[u8] = &[2, 1, b'a', b'f', b'e', b'.', 8, 0, 0];
const CATALOG_MAGIC: &[u8] = &[2, 1, b'f', b'm', b'f', b'.', 8, 0, 0];
const SHORTLIST_MAGIC: &[u8] = &[3, 1, b'f', b'l', b's', b'.'];
/// Staff shortlists (FM27 export "staff.fmf"): same payload, "fss." magic, ".ssf" resource, no image.
const STAFF_MAGIC: &[u8] = &[3, 1, b'f', b's', b's', b'.'];
const DETAILS_MAGIC: &[u8] = &[3, 1, b'm', b'o', b'a', b'.', 4, 0];
const IMAGE: &[u8] = &[1, 0, 0, 0, 0, 0, 0, 0, 0, 0];
const DETAILS_SUFFIX: &[u8] = &[
    2, 0, 1, 0, 2, 0xcd, 0xc7, 0xd3, 0x11, 1, 0, 0x10, 1, 0x0b, 0x6d, 7, 0x2e, 1, 0xb6, 0x64, 0x0b, 0x5e,
];
const DATA_OFFSET: usize = 26;
const ARCHIVE_FORMAT: u8 = 3;
const EMPTY_TIMESTAMP: i64 = -62_135_596_800;
/// .slf bytes 9..12 of a fresh FM27 export (fm-ai-assistent). Installs differ (0x000b_e02a seen),
/// so callers pass the version of a shortlist the installed game wrote, when one exists.
pub const FALLBACK_VERSION: u32 = 0x007b_4924;
pub const MAX_PLAYERS: usize = 10_000;

fn int(out: &mut Vec<u8>, v: u32) {
    out.extend_from_slice(&v.to_le_bytes());
}
fn long(out: &mut Vec<u8>, v: i64) {
    out.extend_from_slice(&v.to_le_bytes());
}
fn string(out: &mut Vec<u8>, s: &str) {
    int(out, s.len() as u32);
    out.extend_from_slice(s.as_bytes());
}

/// 16 non-repeating bytes. The AES key and IV are stored in the file next to the data, so this
/// only has to differ per resource, not be secret.
fn noise() -> [u8; 16] {
    let mut out = [0u8; 16];
    for half in out.chunks_mut(8) {
        let mut h = std::collections::hash_map::RandomState::new().build_hasher();
        h.write_u128(std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos()));
        half.copy_from_slice(&h.finish().to_le_bytes());
    }
    out
}

struct Resource {
    base: String,
    ext: &'static str,
    raw_len: u64,
    stored: Vec<u8>,
}

fn resource(base: &str, ext: &'static str, raw: &[u8]) -> Resource {
    let (key, iv) = (noise(), noise());
    let mut data = ruzstd::encoding::compress_to_vec(raw, ruzstd::encoding::CompressionLevel::Fastest);
    ctr::Ctr128BE::<aes::Aes128>::new(&key.into(), &iv.into()).apply_keystream(&mut data);
    let mut stored = Vec::with_capacity(40 + data.len());
    int(&mut stored, 16);
    int(&mut stored, 16);
    stored.extend_from_slice(&key);
    stored.extend_from_slice(&iv);
    stored.extend_from_slice(&data);
    Resource { base: base.to_string(), ext, raw_len: raw.len() as u64, stored }
}

fn catalog_file(out: &mut Vec<u8>, r: &Resource, offset: u64) {
    string(out, &r.base);
    string(out, r.ext);
    long(out, offset as i64);
    long(out, r.stored.len() as i64);
    long(out, r.raw_len as i64);
    long(out, EMPTY_TIMESTAMP);
    long(out, EMPTY_TIMESTAMP);
}

/// Builds a shortlist archive FM27 can import. `ids` are person unique IDs: players, or staff when `staff`.
pub fn write(name: &str, ids: &[u32], version: u32, staff: bool) -> Result<Vec<u8>, String> {
    let name = name.trim();
    if name.is_empty() || name.len() > 200 {
        return Err("shortlist name must have 1-200 bytes".into());
    }
    let mut unique: Vec<u32> = Vec::with_capacity(ids.len());
    for &id in ids {
        if id == 0 {
            return Err("player unique IDs must be positive".into());
        }
        if !unique.contains(&id) {
            unique.push(id);
        }
    }
    if unique.is_empty() || unique.len() > MAX_PLAYERS {
        return Err(format!("a shortlist needs 1-{MAX_PLAYERS} players"));
    }

    let mut details = DETAILS_MAGIC.to_vec();
    string(&mut details, "PLAYER_SHORTLIST_TYPE_HANDLER");
    string(&mut details, name);
    details.extend_from_slice(&[0; 10]);
    details.extend_from_slice(&[0xff; 16]);
    string(&mut details, "FM Tactic Scout");
    details.extend_from_slice(DETAILS_SUFFIX);

    let mut slf = if staff { STAFF_MAGIC } else { SHORTLIST_MAGIC }.to_vec();
    slf.extend_from_slice(&[2, 0, 1]);
    int(&mut slf, version);
    string(&mut slf, name);
    int(&mut slf, unique.len() as u32);
    for id in &unique {
        int(&mut slf, *id);
    }
    slf.push(0);

    // Stored order: details (in _data/), image, shortlist; offsets follow this order.
    let mut res = vec![resource("details", ".aom", &details)];
    if !staff {
        res.push(resource("image", ".img", IMAGE));
    }
    res.push(resource(name, if staff { ".ssf" } else { ".slf" }, &slf));
    let mut offsets = vec![0u64; res.len()];
    let mut offset = 0u64;
    for (i, r) in res.iter().enumerate() {
        offsets[i] = offset;
        offset += r.stored.len() as u64;
    }

    // Catalog: root name, files [image,] shortlist, one directory "_data" with [details].
    let mut catalog = Vec::new();
    string(&mut catalog, name);
    int(&mut catalog, res.len() as u32 - 1);
    for i in 1..res.len() {
        catalog_file(&mut catalog, &res[i], offsets[i]);
    }
    int(&mut catalog, 1);
    string(&mut catalog, "_data");
    int(&mut catalog, 1);
    catalog_file(&mut catalog, &res[0], offsets[0]);
    int(&mut catalog, 0);
    let catalog = ruzstd::encoding::compress_to_vec(&catalog[..], ruzstd::encoding::CompressionLevel::Fastest);

    let mut header = [0u8; DATA_OFFSET];
    header[..AFE_MAGIC.len()].copy_from_slice(AFE_MAGIC);
    header[9..17].copy_from_slice(&((DATA_OFFSET as u64 + offset) - 9).to_le_bytes());
    header[17] = 0x11;
    header[25] = ARCHIVE_FORMAT;

    let mut out = header.to_vec();
    for r in &res {
        out.extend_from_slice(&r.stored);
    }
    out.extend_from_slice(CATALOG_MAGIC);
    out.extend_from_slice(&catalog);
    Ok(out)
}

/// Reads (name, database version, person unique IDs) from a player or staff shortlist archive.
pub fn read(archive: &[u8]) -> Result<(String, u32, Vec<u32>), String> {
    let b = extract(archive, ".slf").or_else(|_| extract(archive, ".ssf"))?;
    if !(b.starts_with(SHORTLIST_MAGIC) || b.starts_with(STAFF_MAGIC)) || b.len() < 18 {
        return Err("not an FM27 player shortlist".into());
    }
    let version = le32(&b, 9)?;
    let name_len = le32(&b, 13)? as usize;
    let name = b.get(17..17 + name_len).ok_or("damaged shortlist")?;
    let mut o = 17 + name_len;
    let count = le32(&b, o)? as usize;
    if count > MAX_PLAYERS {
        return Err("damaged shortlist".into());
    }
    o += 4;
    let ids = (0..count).map(|i| le32(&b, o + i * 4)).collect::<Result<Vec<_>, _>>()?;
    Ok((String::from_utf8_lossy(name).into_owned(), version, ids))
}

#[cfg(test)]
mod tests {
    #[test]
    fn round_trips() {
        for staff in [false, true] {
            let bytes = super::write("Jovens 2037", &[123, 456, 123, 789], 0xbe02a, staff).unwrap();
            let (name, version, ids) = super::read(&bytes).unwrap();
            assert_eq!(name, "Jovens 2037");
            assert_eq!(version, 0xbe02a);
            assert_eq!(ids, vec![123, 456, 789]);
        }
        assert!(super::write("x", &[], 1, false).is_err());
        assert!(super::write(" ", &[1], 1, false).is_err());
    }

    /// Checks the format version against a shortlist exported by the installed FM27.
    #[test]
    #[ignore]
    fn reads_installed_fm27_shortlist() {
        let dir = std::path::PathBuf::from(std::env::var("USERPROFILE").unwrap())
            .join("Documents/Sports Interactive/Football Manager 27/shortlists");
        for e in std::fs::read_dir(dir).unwrap().flatten() {
            if e.path().extension().is_some_and(|x| x == "fmf") {
                let (name, version, ids) = super::read(&std::fs::read(e.path()).unwrap()).unwrap();
                println!("{:?}: name={name:?} version={version:#x} players={}", e.file_name(), ids.len());
            }
        }
    }
}
#[cfg(test)]
#[test]
#[ignore]
fn installed_ids_match_memory() {
    let p = std::path::PathBuf::from(std::env::var("USERPROFILE").unwrap())
        .join("Documents/Sports Interactive/Football Manager 27/shortlists/(Predefinida).fmf");
    let (_, _, ids) = read(&std::fs::read(p).unwrap()).unwrap();
    let (players, _) = crate::read_fm().unwrap();
    for id in ids {
        let hit = players.iter().find(|p| p.uid == id);
        println!("{id:#x} -> {:?}", hit.map(|p| (&p.name, &p.club)));
    }
}

//! `appcache/appinfo.vdf` : cache binaire du client Steam (formats v28 et v29).
//! On n'en garde que la section `common` (nom, type, éditeur, tags…) des jeux demandés.

use std::collections::{HashMap, HashSet};
use std::path::Path;

#[derive(Debug, Clone)]
pub enum Kv {
    Str(String),
    Int(i64),
    Obj(Vec<(String, Kv)>),
}

impl Kv {
    pub fn get(&self, keys: &[&str]) -> Option<&Kv> {
        keys.iter().try_fold(self, |cur, k| match cur {
            Kv::Obj(items) => items
                .iter()
                .find(|(n, _)| n.eq_ignore_ascii_case(k))
                .map(|(_, v)| v),
            _ => None,
        })
    }
    pub fn str(&self, keys: &[&str]) -> Option<String> {
        match self.get(keys)? {
            Kv::Str(s) => Some(s.clone()),
            Kv::Int(n) => Some(n.to_string()),
            Kv::Obj(_) => None,
        }
    }
    pub fn num(&self, keys: &[&str]) -> i64 {
        match self.get(keys) {
            Some(Kv::Int(n)) => *n,
            Some(Kv::Str(s)) => s.trim().parse().unwrap_or(0),
            _ => 0,
        }
    }
    pub fn entries(&self) -> &[(String, Kv)] {
        match self {
            Kv::Obj(items) => items,
            _ => &[],
        }
    }
}

const MAGIC_V28: u32 = 0x0756_4428;
const MAGIC_V29: u32 = 0x0756_4429;
/// Entête de chaque entrée après (appid, taille) : infos de version, jeton, hachages.
const ENTRY_HEADER: usize = 60;

struct Reader<'a> {
    buf: &'a [u8],
    strings: Option<Vec<String>>,
}

impl Reader<'_> {
    fn u32_at(&self, p: usize) -> Option<u32> {
        self.buf
            .get(p..p + 4)
            .map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }
    fn cstr(&self, p: usize) -> Option<(String, usize)> {
        let end = p + self.buf.get(p..)?.iter().position(|&b| b == 0)?;
        Some((
            String::from_utf8_lossy(&self.buf[p..end]).into_owned(),
            end + 1,
        ))
    }
    fn key(&self, p: usize) -> Option<(String, usize)> {
        match &self.strings {
            Some(table) => Some((table.get(self.u32_at(p)? as usize)?.clone(), p + 4)),
            None => self.cstr(p),
        }
    }
    /// Lit un objet KeyValues binaire jusqu'au marqueur de fin (0x08).
    fn object(&self, mut p: usize, end: usize, depth: u8) -> Option<(Kv, usize)> {
        if depth > 32 {
            return None;
        }
        let mut items = Vec::new();
        while p < end {
            let kind = *self.buf.get(p)?;
            p += 1;
            if kind == 0x08 {
                break;
            }
            let (key, next) = self.key(p)?;
            p = next;
            let value = match kind {
                0x00 => {
                    let (obj, next) = self.object(p, end, depth + 1)?;
                    p = next;
                    obj
                }
                0x01 => {
                    let (s, next) = self.cstr(p)?;
                    p = next;
                    Kv::Str(s)
                }
                0x02 | 0x04 | 0x06 => {
                    let n = self.u32_at(p)? as i32;
                    p += 4;
                    Kv::Int(n as i64)
                }
                0x03 => {
                    let f = f32::from_bits(self.u32_at(p)?);
                    p += 4;
                    Kv::Str(f.to_string())
                }
                0x07 | 0x0a => {
                    let b = self.buf.get(p..p + 8)?;
                    p += 8;
                    Kv::Str(u64::from_le_bytes(b.try_into().ok()?).to_string())
                }
                _ => break, // type inconnu (UTF-16 : jamais utilisé dans « common ») : on s'arrête là
            };
            items.push((key, value));
        }
        Some((Kv::Obj(items), p))
    }
}

/// Section `common` de chaque jeu de `wanted`. Un fichier abîmé renvoie ce qui a pu être lu.
pub fn read_common(path: &Path, wanted: &HashSet<u32>) -> HashMap<u32, Kv> {
    let Ok(buf) = std::fs::read(path) else {
        return HashMap::new();
    };
    parse_common(&buf, wanted)
}

fn parse_common(buf: &[u8], wanted: &HashSet<u32>) -> HashMap<u32, Kv> {
    let mut out = HashMap::new();
    let mut r = Reader { buf, strings: None };
    let Some(magic) = r.u32_at(0) else { return out };
    if magic != MAGIC_V28 && magic != MAGIC_V29 {
        eprintln!("appinfo.vdf : format inconnu ({magic:#x})");
        return out;
    }
    let mut off = 8;
    if magic == MAGIC_V29 {
        let Some(table_off) = buf
            .get(8..16)
            .and_then(|b| b.try_into().ok())
            .map(u64::from_le_bytes)
        else {
            return out;
        };
        r.strings = read_string_table(buf, table_off as usize);
        if r.strings.is_none() {
            return out;
        }
        off = 16;
    }
    while off + 8 <= buf.len() {
        let (Some(appid), Some(size)) = (r.u32_at(off), r.u32_at(off + 4)) else {
            break;
        };
        if appid == 0 {
            break;
        }
        let start = off + 8;
        let end = start + size as usize;
        if end > buf.len() {
            break; // fichier tronqué pendant que Steam le réécrit
        }
        if wanted.contains(&appid) {
            if let Some((kv, _)) = r.object(start + ENTRY_HEADER, end, 0) {
                if let Some(common) = kv.get(&["appinfo", "common"]) {
                    out.insert(appid, common.clone());
                }
            }
        }
        off = end;
    }
    out
}

fn read_string_table(buf: &[u8], table_off: usize) -> Option<Vec<String>> {
    let count = u32::from_le_bytes(buf.get(table_off..table_off + 4)?.try_into().ok()?) as usize;
    let mut strings = Vec::with_capacity(count.min(1 << 20));
    let mut p = table_off + 4;
    for _ in 0..count {
        let end = p + buf.get(p..)?.iter().position(|&b| b == 0)?;
        strings.push(String::from_utf8_lossy(&buf[p..end]).into_owned());
        p = end + 1;
    }
    Some(strings)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lit_une_entree_v28() {
        // appinfo { common { name "Jeu" type "Game" } }
        let mut kv = vec![0x00];
        kv.extend(b"appinfo\0");
        kv.push(0x00);
        kv.extend(b"common\0");
        kv.push(0x01);
        kv.extend(b"name\0Jeu\0");
        kv.push(0x02);
        kv.extend(b"review_percentage\0");
        kv.extend(&87u32.to_le_bytes());
        kv.extend([0x08, 0x08, 0x08]);
        let mut entry = vec![0u8; ENTRY_HEADER];
        entry.extend(&kv);
        let mut buf = Vec::new();
        buf.extend(MAGIC_V28.to_le_bytes());
        buf.extend(1u32.to_le_bytes());
        buf.extend(440u32.to_le_bytes());
        buf.extend((entry.len() as u32).to_le_bytes());
        buf.extend(&entry);
        buf.extend(0u32.to_le_bytes());

        let got = parse_common(&buf, &HashSet::from([440]));
        let c = got.get(&440).expect("entrée lue");
        assert_eq!(c.str(&["name"]).as_deref(), Some("Jeu"));
        assert_eq!(c.num(&["review_percentage"]), 87);
    }
}

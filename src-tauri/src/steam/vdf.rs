//! Format KeyValues de Steam, en texte (`*.vdf`, `*.acf`).
//! Les clés gardent leur ordre ; la recherche ignore la casse (Steam mélange « apps » et « Apps »).

use std::path::Path;

#[derive(Debug, Clone)]
pub enum Vdf {
    Str(String),
    Obj(Vec<(String, Vdf)>),
}

impl Vdf {
    /// Valeur sous `keys` (insensible à la casse), en descendant dans les objets.
    pub fn get(&self, keys: &[&str]) -> Option<&Vdf> {
        keys.iter().try_fold(self, |cur, k| match cur {
            Vdf::Obj(items) => items
                .iter()
                .find(|(name, _)| name.eq_ignore_ascii_case(k))
                .map(|(_, v)| v),
            Vdf::Str(_) => None,
        })
    }

    pub fn str(&self, keys: &[&str]) -> Option<&str> {
        match self.get(keys)? {
            Vdf::Str(s) => Some(s.as_str()),
            Vdf::Obj(_) => None,
        }
    }

    pub fn num(&self, keys: &[&str]) -> i64 {
        self.str(keys)
            .and_then(|s| s.trim().parse().ok())
            .unwrap_or(0)
    }

    pub fn entries(&self) -> &[(String, Vdf)] {
        match self {
            Vdf::Obj(items) => items,
            Vdf::Str(_) => &[],
        }
    }
}

pub fn read(path: &Path) -> Option<Vdf> {
    let bytes = std::fs::read(path).ok()?;
    Some(parse(&String::from_utf8_lossy(&bytes)))
}

pub fn parse(text: &str) -> Vdf {
    let chars: Vec<char> = text.chars().collect();
    let mut stack: Vec<(Option<String>, Vec<(String, Vdf)>)> = vec![(None, Vec::new())];
    let mut pending: Option<String> = None;
    let mut i = 0;
    while i < chars.len() {
        match chars[i] {
            '"' => {
                let (s, next) = read_quoted(&chars, i + 1);
                i = next;
                match pending.take() {
                    None => pending = Some(s),
                    Some(key) => top(&mut stack).push((key, Vdf::Str(s))),
                }
            }
            '{' => {
                stack.push((pending.take(), Vec::new()));
                i += 1;
            }
            '}' => {
                if stack.len() > 1 {
                    let (key, items) = stack.pop().unwrap_or_default();
                    if let Some(key) = key {
                        top(&mut stack).push((key, Vdf::Obj(items)));
                    }
                }
                i += 1;
            }
            '/' if chars.get(i + 1) == Some(&'/') => {
                while i < chars.len() && chars[i] != '\n' {
                    i += 1;
                }
            }
            _ => i += 1,
        }
    }
    // Fichier tronqué : on referme ce qui reste ouvert au lieu de tout perdre
    while stack.len() > 1 {
        let (key, items) = stack.pop().unwrap_or_default();
        if let Some(key) = key {
            top(&mut stack).push((key, Vdf::Obj(items)));
        }
    }
    Vdf::Obj(stack.pop().map(|(_, items)| items).unwrap_or_default())
}

fn top(stack: &mut [(Option<String>, Vec<(String, Vdf)>)]) -> &mut Vec<(String, Vdf)> {
    &mut stack
        .last_mut()
        .expect("la racine reste toujours sur la pile")
        .1
}

fn read_quoted(chars: &[char], mut i: usize) -> (String, usize) {
    let mut s = String::new();
    while i < chars.len() && chars[i] != '"' {
        if chars[i] == '\\' && i + 1 < chars.len() {
            s.push(match chars[i + 1] {
                'n' => '\n',
                't' => '\t',
                c => c,
            });
            i += 2;
            continue;
        }
        s.push(chars[i]);
        i += 1;
    }
    (s, i + 1)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lit_objets_imbriques_et_ignore_la_casse() {
        let v = parse("\"AppState\"\n{\n\t\"appid\"\t\"570\"\n\t\"Name\" \"Dota 2\" // commentaire\n\t\"sub\" { \"k\" \"v\\\"q\" }\n}");
        assert_eq!(v.num(&["appstate", "APPID"]), 570);
        assert_eq!(v.str(&["AppState", "name"]), Some("Dota 2"));
        assert_eq!(v.str(&["AppState", "sub", "k"]), Some("v\"q"));
    }

    #[test]
    fn supporte_un_fichier_tronque() {
        let v = parse("\"a\" { \"b\" { \"c\" \"1\"");
        assert_eq!(v.num(&["a", "b", "c"]), 1);
    }
}

//! Nettoyage des textes venus de Steam (BBCode des actualités, HTML des fiches magasin).

/// Retire chaque bloc qui commence par `open` et finit par `close` (inclus), sans tenir compte
/// de la casse. Un bloc ouvert jamais fermé est retiré jusqu'à la fin.
fn remove_blocks(s: &str, open: &str, close: &str) -> String {
    let lower = s.to_lowercase();
    // to_lowercase peut changer la longueur de quelques caractères rares : on travaille alors sans
    if lower.len() != s.len() {
        return s.to_string();
    }
    let mut out = String::with_capacity(s.len());
    let mut i = 0;
    while let Some(start) = lower[i..].find(open).map(|p| p + i) {
        out.push_str(&s[i..start]);
        i = lower[start + open.len()..]
            .find(close)
            .map_or(s.len(), |p| start + open.len() + p + close.len());
    }
    out.push_str(&s[i..]);
    out
}

/// Remplace par une espace tout ce qui est entre `open` et `close` (balises).
fn strip_tags(s: &str, open: char, close: char) -> String {
    let mut out = String::with_capacity(s.len());
    let mut inside = false;
    for c in s.chars() {
        match c {
            c if c == open => inside = true,
            c if c == close && inside => {
                inside = false;
                out.push(' ');
            }
            c if !inside => out.push(c),
            _ => {}
        }
    }
    out
}

pub fn decode_entities(s: &str) -> String {
    s.replace("&nbsp;", " ")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&amp;", "&")
}

fn collapse(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Actualité Steam → texte simple : sans images, balises, liens ni espaces en trop.
pub fn clean_news(s: &str) -> String {
    let s = remove_blocks(s, "[img]", "[/img]");
    let s = strip_tags(&strip_tags(&s, '[', ']'), '<', '>');
    let words = decode_entities(&s);
    let kept: Vec<&str> = words
        .split_whitespace()
        .filter(|w| {
            !w.starts_with("http://")
                && !w.starts_with("https://")
                && !w.starts_with("{STEAM_CLAN_IMAGE}")
        })
        .collect();
    kept.join(" ")
}

/// HTML d'une fiche magasin → paragraphes séparés par des retours à la ligne.
pub fn html_text(html: &str) -> String {
    let mut s = html.to_string();
    for tag in [
        "<br>", "<br/>", "<br />", "</p>", "</li>", "</h1>", "</h2>", "</h3>", "</h4>", "</h5>",
        "</h6>",
    ] {
        s = replace_ci(&s, tag, "\n");
    }
    let s = decode_entities(&strip_tags(&s, '<', '>'));
    s.lines()
        .map(collapse)
        .filter(|l| !l.is_empty())
        .collect::<Vec<_>>()
        .join("\n")
}

fn replace_ci(s: &str, from: &str, to: &str) -> String {
    let lower = s.to_lowercase();
    if lower.len() != s.len() {
        return s.replace(from, to);
    }
    let mut out = String::with_capacity(s.len());
    let mut i = 0;
    while let Some(p) = lower[i..].find(from).map(|p| p + i) {
        out.push_str(&s[i..p]);
        out.push_str(to);
        i = p + from.len();
    }
    out.push_str(&s[i..]);
    out
}

/// Écritures que l'interface n'affiche pas bien (cyrillique, japonais, chinois, coréen).
pub fn is_foreign(s: &str) -> bool {
    s.chars().any(|c| matches!(c as u32, 0x0400..=0x04FF | 0x3040..=0x30FF | 0x4E00..=0x9FFF | 0xAC00..=0xD7AF))
}

/// « <li><strong>Processeur :</strong> Intel Core i3</li> » → [(Processeur, Intel Core i3)].
pub fn requirements(html: &str) -> Vec<(String, String)> {
    let lower = html.to_lowercase();
    if lower.len() != html.len() {
        return Vec::new();
    }
    let mut rows = Vec::new();
    let starts: Vec<usize> = lower.match_indices("<li>").map(|(i, _)| i + 4).collect();
    for (n, &start) in starts.iter().enumerate() {
        let end = starts.get(n + 1).map_or(html.len(), |&s| s - 4);
        let li = &html[start..end];
        let li_lower = &lower[start..end];
        let parsed = li_lower
            .find("<strong>")
            .zip(li_lower.find("</strong>"))
            .filter(|(a, b)| a < b)
            .map(|(a, b)| {
                let label = decode_entities(&li[a + 8..b])
                    .trim()
                    .trim_end_matches([':', '*', ' ', '\u{a0}'])
                    .trim()
                    .to_string();
                (label, html_text(&li[b + 9..]).replace('\n', " "))
            });
        match parsed {
            Some(row) => rows.push(row),
            None => {
                let t = html_text(li).replace('\n', " ");
                if !t.is_empty() {
                    rows.push((String::new(), t));
                }
            }
        }
    }
    rows
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nettoie_une_actualite() {
        let s = "[img]{STEAM_CLAN_IMAGE}/a.png[/img][b]Patch 1.2[/b] est là &amp; corrige https://x.y/z <i>tout</i>";
        assert_eq!(clean_news(s), "Patch 1.2 est là & corrige tout");
    }

    #[test]
    fn lit_la_configuration_requise() {
        let html = "<ul><li><strong>Processeur :</strong> Intel Core i5<br></li><li><strong>Mémoire vive :</strong> 8 GB de mémoire</li><li>Nécessite DirectX</li></ul>";
        let r = requirements(html);
        assert_eq!(r[0], ("Processeur".into(), "Intel Core i5".into()));
        assert_eq!(r[1].1, "8 GB de mémoire");
        assert_eq!(r[2], (String::new(), "Nécessite DirectX".into()));
    }

    #[test]
    fn reconnait_les_ecritures_etrangeres() {
        assert!(is_foreign("Обновление"));
        assert!(!is_foreign("Mise à jour"));
    }
}

//! Modèle commun d'un jeu, toutes plateformes confondues. Sérialisé tel que l'interface l'attend
//! (mêmes noms de champs que la version Electron) ; les champs propres à une plateforme sont omis
//! quand ils sont vides.

use serde::Serialize;
use std::path::PathBuf;

#[derive(Debug, Clone, Default, Serialize)]
pub struct Art {
    pub cover: String,
    pub hero: String,
    pub logo: String,
    pub header: String,
}

impl Art {
    /// Complète les visuels vides avec ceux de `other` (les visuels déjà présents restent).
    pub fn fill_from(&mut self, other: &Art) {
        for (mine, theirs) in [
            (&mut self.cover, &other.cover),
            (&mut self.hero, &other.hero),
            (&mut self.logo, &other.logo),
            (&mut self.header, &other.header),
        ] {
            if mine.is_empty() && !theirs.is_empty() {
                theirs.clone_into(mine);
            }
        }
    }
}

fn is_false(b: &bool) -> bool {
    !b
}

#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Game {
    pub key: String,
    pub store: &'static str,
    pub name: String,
    pub installed: bool,
    pub needs_update: bool,
    pub playtime: i64,
    pub playtime2wks: i64,
    pub last_played: i64,
    pub size_on_disk: i64,
    pub install_dir: Option<PathBuf>,
    pub library: Option<PathBuf>,
    pub developer: String,
    pub publisher: String,
    pub release_date: i64,
    pub review_pct: i64,
    pub controller: String,
    pub moods: Vec<&'static str>,
    pub tags: Vec<i64>,
    pub is_demo: bool,
    pub favorite: bool,
    pub hidden: bool,
    pub art: Art,
    /// Succès Steam débloqués / total (lus en local)
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ach: Option<crate::steam::stats::Summary>,

    // ---------- Propre à une plateforme ----------
    #[serde(skip_serializing_if = "Option::is_none")]
    pub appid: Option<u32>,
    /// Identifiant du jeu chez sa plateforme (GOG, Ubisoft, EA, Xbox…)
    #[serde(skip_serializing_if = "Option::is_none")]
    pub platform_id: Option<String>,
    /// Exécutables du jeu, en minuscules : sert à savoir s'il tourne
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub process_names: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub exe: Option<PathBuf>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub args: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub working_dir: Option<PathBuf>,
    /// Lancé et installé par le client de la plateforme (EA : emplacement inconnu)
    #[serde(skip_serializing_if = "is_false")]
    pub managed: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub app_name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub namespace: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub catalog_item_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub aumid: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub store_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bnet_code: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bnet_exe: Option<PathBuf>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub riot_client: Option<PathBuf>,
    /// Fiche Steam du même jeu (visuels, succès, actualités)
    #[serde(skip_serializing_if = "Option::is_none")]
    pub steam_app_id: Option<u32>,
    /// Plateformes où le même jeu est aussi enregistré (doublons masqués)
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub also_on: Vec<&'static str>,
    #[serde(skip_serializing_if = "is_false")]
    pub cover_custom: bool,
    /// Jeu Epic installé par le launcher (Legendary) : lancé et désinstallé sans le Epic Games Launcher
    #[serde(skip_serializing_if = "is_false")]
    pub via_legendary: bool,
    /// Jeu Epic publié par Ubisoft ou EA : il s'installe par leur launcher
    #[serde(skip_serializing_if = "is_false")]
    pub third_party: bool,
    /// Jaquette fournie par la plateforme ou l'utilisateur, prioritaire sur le cache
    #[serde(skip)]
    pub custom_cover: Option<String>,
}

impl Game {
    /// Jeu d'une autre plateforme que Steam : clé « <plateforme>:<id> ».
    pub fn new(store: &'static str, id: impl Into<String>, name: impl Into<String>) -> Self {
        let id = id.into();
        Self {
            key: format!("{store}:{id}"),
            store,
            platform_id: Some(id),
            name: name.into(),
            ..Self::default()
        }
    }

    pub fn with_dir(mut self, dir: Option<PathBuf>) -> Self {
        self.installed = dir.as_ref().is_some_and(|d| d.exists());
        self.library = dir.as_ref().and_then(|d| d.parent()).map(PathBuf::from);
        self.install_dir = dir;
        self
    }

    pub fn with_exe(mut self, exe: PathBuf) -> Self {
        if let Some(name) = exe.file_name().and_then(|n| n.to_str()) {
            self.process_names = vec![name.to_lowercase()];
        }
        self.exe = Some(exe);
        self
    }
}

/// Nom simplifié pour comparer deux titres (« Assassin's Creed® » = « assassinscreed »).
pub fn norm_name(name: &str) -> String {
    name.chars()
        .filter_map(|c| {
            let base = match c {
                'à' | 'â' | 'ä' | 'á' | 'À' | 'Â' | 'Ä' => 'a',
                'é' | 'è' | 'ê' | 'ë' | 'É' | 'È' | 'Ê' => 'e',
                'î' | 'ï' | 'í' | 'Î' | 'Ï' => 'i',
                'ô' | 'ö' | 'ó' | 'Ô' | 'Ö' => 'o',
                'ù' | 'û' | 'ü' | 'ú' | 'Ù' | 'Û' | 'Ü' => 'u',
                'ç' | 'Ç' => 'c',
                c => c,
            };
            base.is_ascii_alphanumeric()
                .then(|| base.to_ascii_lowercase())
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn simplifie_les_noms() {
        assert_eq!(
            norm_name("Assassin's Creed® Valhalla"),
            "assassinscreedvalhalla"
        );
        assert_eq!(norm_name("Édition Déluxe"), "editiondeluxe");
    }

    #[test]
    fn complete_les_visuels_vides() {
        let mut a = Art {
            cover: "a".into(),
            ..Art::default()
        };
        a.fill_from(&Art {
            cover: "b".into(),
            hero: "h".into(),
            ..Art::default()
        });
        assert_eq!((a.cover.as_str(), a.hero.as_str()), ("a", "h"));
    }
}

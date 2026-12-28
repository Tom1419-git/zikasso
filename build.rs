//! Recopie l'interface en remplaçant `@@NOM@@`, `@@SLUG@@` et `@@FOND@@` etc. par les valeurs de `marque/marque.json`.
use std::{env, fs, path::Path};

fn main() {
    println!("cargo:rerun-if-changed=marque");
    println!("cargo:rerun-if-changed=static");
    println!("cargo:rerun-if-changed=langues");
    let marque: serde_json::Value = serde_json::from_str(&fs::read_to_string("marque/marque.json").unwrap()).expect("marque.json");
    let text = |k: &str| {
        let v = marque[k].as_str().unwrap_or_else(|| panic!("marque.json : {k} manque"));
        assert!(!v.is_empty() && !v.contains(['<', '>', '"', '\'', '\\', '\n', '`', '&', '$']), "marque.json : caractère interdit dans {k}");
        v.to_string()
    };
    let (nom, slug) = (text("nom"), text("slug"));
    assert!(slug.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-'), "slug : minuscules, chiffres et tirets");
    println!("cargo:rustc-env=APP_NAME={nom}");
    println!("cargo:rustc-env=APP_SLUG={slug}");
    let mut subst = vec![("@@NOM@@".to_string(), nom), ("@@SLUG@@".to_string(), slug)];
    for (k, v) in marque["couleurs"].as_object().expect("couleurs") {
        let v = v.as_str().unwrap();
        assert!(v.len() == 7 && v.starts_with('#') && v[1..].bytes().all(|b| b.is_ascii_hexdigit()), "couleur {k} : attendu #rrggbb");
        subst.push((format!("@@{}@@", k.to_uppercase()), v.to_string()));
    }
    let out = env::var("OUT_DIR").unwrap();
    fs::create_dir_all(Path::new(&out).join("en")).unwrap();
    let mut english = Dictionary::open("langues/en.json");
    for f in fs::read_dir("static").unwrap() {
        let f = f.unwrap();
        if !f.path().is_file() { continue; }
        let source = fs::read_to_string(f.path()).expect("texte UTF-8");
        let css = f.path().extension().is_some_and(|e| e == "css");
        for (folder, mut s) in [("", source.clone()), ("en", if css { source.clone() } else { english.page(&source) })] {
            for (k, v) in &subst { s = s.replace(k, v); }
            assert!(!s.contains("@@"), "{} : repère @@ inconnu", f.path().display());
            fs::write(Path::new(&out).join(folder).join(f.file_name()), s).unwrap();
        }
    }
    english.check();
}

/// Traduction de l'interface à la fabrication : `code` remplace un extrait exact du source,
/// `textes` remplace un texte affiché entier, jamais un morceau de mot ou de nom.
struct Dictionary { code: Vec<(String, String, bool)>, texts: Vec<(Vec<char>, String, bool)> }
impl Dictionary {
    fn open(path: &str) -> Self {
        let v: serde_json::Value = serde_json::from_str(&fs::read_to_string(path).unwrap()).unwrap_or_else(|e| panic!("{path} : {e}"));
        let list = |k: &str| v[k].as_object().unwrap_or_else(|| panic!("{path} : {k} manque")).iter().map(|(a, b)| (a.clone(), b.as_str().unwrap().to_string())).collect::<Vec<_>>();
        for (k, t) in list("textes") { assert!(!t.contains(['\'', '"', '<', '>', '`', '\\', '$']), "{path} : apostrophe ’ et guillemets “ ” seulement, dans la traduction de « {k} »"); }
        // Les textes longs passent avant ceux qu'ils contiennent.
        let mut texts: Vec<_> = list("textes").into_iter().map(|(a, b)| (a.chars().collect::<Vec<_>>(), b, false)).collect();
        texts.sort_by_key(|t| std::cmp::Reverse(t.0.len()));
        let mut code: Vec<_> = list("code").into_iter().map(|(a, b)| (a, b, false)).collect();
        code.sort_by_key(|c| std::cmp::Reverse(c.0.len()));
        Self { code, texts }
    }
    fn page(&mut self, source: &str) -> String {
        let mut s = source.to_string();
        for (from, to, used) in &mut self.code { if s.contains(from.as_str()) { *used = true; s = s.replace(from.as_str(), to); } }
        // Les styles gardent leurs noms de polices.
        let mut out = String::new();
        let mut rest = s.as_str();
        while let Some(a) = rest.find("<style>") {
            let b = a + rest[a..].find("</style>").expect("style fermé");
            out += &self.texts(&rest[..a]);
            out += &rest[a..b];
            rest = &rest[b..];
        }
        out += &self.texts(rest);
        for (a, b) in [("«\u{a0}", "“"), ("\u{a0}»", "”"), ("«\\u00a0", "“"), ("\\u00a0»", "”"), ("« ", "“"), (" »", "”")] { out = out.replace(a, b); }
        out
    }
    fn texts(&mut self, source: &str) -> String {
        let s: Vec<char> = source.chars().collect();
        let (mut out, mut i) = (String::with_capacity(source.len()), 0);
        'next: while i < s.len() {
            let before = i.checked_sub(1).map(|j| s[j]);
            for (from, to, used) in &mut self.texts {
                if s[i] != from[0] && !(from[0] == '\'' && s[i] == '\\') { continue; }
                if from[0].is_alphanumeric() && before.is_some_and(|c| c.is_alphanumeric() || "_-./#:$&".contains(c)) { continue; }
                let mut j = i;
                // « l\'album » dans une chaîne JavaScript vaut « l'album ».
                let same = from.iter().all(|c| { if *c == '\'' && s.get(j) == Some(&'\\') { j += 1; } let ok = s.get(j) == Some(c); j += 1; ok });
                if !same || (from[from.len() - 1].is_alphanumeric() && s.get(j).is_some_and(|c| c.is_alphanumeric() || "_-(=".contains(*c))) { continue; }
                *used = true;
                out += to;
                i = j;
                continue 'next;
            }
            out.push(s[i]);
            i += 1;
        }
        out
    }
    fn check(&self) {
        let unused: Vec<String> = self.code.iter().filter(|c| !c.2).map(|c| c.0.clone()).chain(self.texts.iter().filter(|t| !t.2).map(|t| t.0.iter().collect())).collect();
        assert!(unused.is_empty(), "langues/en.json : textes absents de l'interface : {unused:#?}");
    }
}

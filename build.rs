//! Recopie l'interface en remplaçant `@@NOM@@`, `@@SLUG@@` et `@@FOND@@` etc. par les valeurs de `marque/marque.json`.
use std::{env, fs, path::Path};

fn main() {
    println!("cargo:rerun-if-changed=marque");
    println!("cargo:rerun-if-changed=static");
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
    for f in fs::read_dir("static").unwrap() {
        let f = f.unwrap();
        if !f.path().is_file() { continue; }
        let mut s = fs::read_to_string(f.path()).expect("texte UTF-8");
        for (k, v) in &subst { s = s.replace(k, v); }
        assert!(!s.contains("@@"), "{} : repère @@ inconnu", f.path().display());
        fs::write(Path::new(&env::var("OUT_DIR").unwrap()).join(f.file_name()), s).unwrap();
    }
}

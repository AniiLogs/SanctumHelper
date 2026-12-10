//! Builds every catalogue file under `lang/<language>/<area>.json` into the crate, so the app, the meter and Sanctum
//! Helper carry the same text and nothing has to be installed beside them.

use std::fmt::Write as _;
use std::path::Path;

fn main() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("lang");
    println!("cargo:rerun-if-changed={}", root.display());
    let mut files = Vec::new();
    let mut langs: Vec<_> = std::fs::read_dir(&root).expect("lang folder").filter_map(Result::ok).filter(|e| e.path().is_dir()).collect();
    langs.sort_by_key(|e| e.file_name());
    for lang in langs {
        println!("cargo:rerun-if-changed={}", lang.path().display());
        let mut areas: Vec<_> = std::fs::read_dir(lang.path()).expect("language folder").filter_map(Result::ok)
            .filter(|e| e.path().extension().is_some_and(|x| x == "json")).collect();
        areas.sort_by_key(|e| e.file_name());
        for area in areas {
            println!("cargo:rerun-if-changed={}", area.path().display());
            let name = area.path().file_stem().unwrap().to_string_lossy().into_owned();
            files.push((lang.file_name().to_string_lossy().into_owned(), name, area.path()));
        }
    }
    let mut out = String::from("/// (language, area, the file's JSON), every catalogue file under lang/.\npub static FILES: &[(&str, &str, &str)] = &[\n");
    for (lang, area, path) in files {
        writeln!(out, "    ({lang:?}, {area:?}, include_str!({:?})),", path.display().to_string()).unwrap();
    }
    out.push_str("];\n");
    std::fs::write(Path::new(&std::env::var("OUT_DIR").unwrap()).join("catalogues.rs"), out).unwrap();
}

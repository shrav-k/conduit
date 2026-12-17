//! The indexes supply test names. The inventory test independently walks the tree.
use std::{collections::BTreeMap, fs, path::Path};

fn indexes(dir: &Path, tests: &mut BTreeMap<String, (String, String)>) {
    for entry in fs::read_dir(dir).expect("read conformance tree") {
        let entry = entry.unwrap();
        let path = entry.path();
        if entry.file_type().unwrap().is_dir() {
            indexes(&path, tests);
        } else if entry.file_name() == "index.yaml" {
            let index: serde_json::Value = serde_json::from_slice(&fs::read(&path).unwrap())
                .unwrap_or_else(|_| panic!("{}: restore a JSON index", path.display()));
            for row in index["cases"].as_array().expect("index needs a cases list") {
                let id = row["id"].as_str().expect("index entry needs an id");
                assert!(
                    id.split('-').all(|part| !part.is_empty()
                        && part
                            .bytes()
                            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())),
                    "{}: invalid case ID, use lowercase words joined by hyphens",
                    path.display()
                );
                let name = format!("case_{}", id.replace('-', "_"));
                let file = row["case"].as_str().expect("index entry needs a case path");
                assert!(
                    tests.insert(name, (id.into(), file.into())).is_none(),
                    "{}: duplicate test for {id}, keep one index entry",
                    path.display()
                );
            }
        }
    }
}

fn main() {
    println!("cargo:rerun-if-changed=../../../conformance");
    let mut tests = BTreeMap::new();
    indexes(Path::new("../../../conformance"), &mut tests);
    let mut out = String::from("const GENERATED: &[(&str,&str)] = &[\n");
    for entry in tests.values() {
        out.push_str(&format!("{entry:?},\n"));
    }
    out.push_str("];\n");
    for (name, (id, _)) in tests {
        out.push_str(&format!("#[test] fn {name}() {{ run({id:?}); }}\n"));
    }
    let dir = std::env::var_os("OUT_DIR").unwrap();
    fs::write(Path::new(&dir).join("cases.rs"), out).expect("write generated tests");
}

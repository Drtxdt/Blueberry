//! Index source rows by byte offset. No network or code execution in the build.
use std::{env, fs, path::PathBuf};
fn main() {
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    let mut roots = String::from("&[\n");
    for file in ["commands.tsv", "options.jsonl"] {
        let path = PathBuf::from("../../specs/fig").join(file);
        println!("cargo:rerun-if-changed={}", path.display());
        let mut rows = fs::read_to_string(path).unwrap().replace("\r\n", "\n");
        if !rows.ends_with('\n') {
            rows.push('\n');
        }
        let mut offsets = Vec::<u8>::new();
        let mut pos = 0usize;
        let mut last = "";
        for row in rows.split_inclusive('\n') {
            if file == "commands.tsv" {
                let (key, metadata) = row.split_once('\t').expect("missing Fig context");
                assert!(last < key, "out of order {key}");
                last = key;
                if !key.contains(' ') {
                    let obj: serde_json::Value = serde_json::from_str(metadata).unwrap();
                    let desc = obj["desc"].as_str().unwrap_or_default();
                    roots.push_str(&format!("({key:?},{desc:?}),\n"));
                }
            }
            offsets.extend(u32::try_from(pos).unwrap().to_le_bytes());
            pos += row.len();
        }
        offsets.extend(u32::try_from(pos).unwrap().to_le_bytes());
        fs::write(out.join(format!("{file}.idx")), offsets).unwrap();
        fs::write(out.join(file), rows).unwrap();
    }
    roots.push_str("]\n");
    fs::write(out.join("roots.rs"), roots).unwrap();
}

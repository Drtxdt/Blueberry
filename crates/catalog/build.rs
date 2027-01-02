//! Keep sorted command names searchable without decoding the offline catalog.
//! Each payload page is independent, including the final short page.
#[path = "src/format.rs"]
mod format;
use format::{MAX_PAGE_BYTES, ROWS_PER_PAGE};
use std::{env, fs, path::Path};

#[derive(Default)]
struct Table {
    offsets: Vec<u8>,
    data: Vec<u8>,
}
impl Table {
    fn mark(&mut self) {
        let offset = u32::try_from(self.data.len()).expect("catalog larger than 4 GiB");
        self.offsets.extend(offset.to_le_bytes());
    }
    fn append(&mut self, bytes: &[u8]) {
        self.mark();
        self.data.extend_from_slice(bytes);
    }
    fn write(mut self, out: &Path, name: &str) {
        self.mark();
        fs::write(out.join(format!("{name}.idx")), self.offsets).unwrap();
        fs::write(out.join(name), self.data).unwrap();
    }
}

fn main() {
    let out = env::var_os("OUT_DIR").unwrap();
    let out = Path::new(&out);
    let mut roots = String::from("&[\n");
    let mut keys = Table::default();
    for file in ["commands.tsv", "options.jsonl"] {
        let path = Path::new("../../specs/fig").join(file);
        println!("cargo:rerun-if-changed={}", path.display());
        let rows = fs::read_to_string(path).unwrap();
        let mut last = "";
        let mut pages = Table::default();
        let mut page = Vec::new();
        for (index, row) in rows.lines().enumerate() {
            if index.is_multiple_of(ROWS_PER_PAGE) && !page.is_empty() {
                compress(&mut pages, &page);
                page.clear();
            }
            let payload = if file == "commands.tsv" {
                let (key, metadata) = row.split_once('\t').expect("missing Fig context");
                assert!(last < key, "out of order {key}");
                last = key;
                if !key.contains(' ') {
                    let obj: serde_json::Value = serde_json::from_str(metadata).unwrap();
                    let desc = obj["desc"].as_str().unwrap_or_default();
                    roots.push_str(&format!("({key:?},{desc:?}),\n"));
                }
                keys.append(key.as_bytes());
                metadata
            } else {
                row
            };
            assert!(!payload.is_empty(), "empty catalog row");
            page.extend_from_slice(payload.as_bytes());
            page.push(b'\n');
        }
        if !page.is_empty() {
            compress(&mut pages, &page);
        }
        pages.write(out, file);
    }
    keys.write(out, "keys");
    roots.push_str("]\n");
    fs::write(out.join("roots.rs"), roots).unwrap();
}
fn compress(pages: &mut Table, page: &[u8]) {
    assert!(page.len() <= MAX_PAGE_BYTES, "oversized catalog page");
    pages.append(&miniz_oxide::deflate::compress_to_vec(page, 3));
}

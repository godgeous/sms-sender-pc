use std::fmt::Write;

/// Builds the flag table from assets/flags and embeds the icon and manifest.
fn main() {
    println!("cargo:rerun-if-changed=assets");
    let dir = std::path::Path::new(&std::env::var("CARGO_MANIFEST_DIR").unwrap()).join("assets/flags");
    let mut codes: Vec<String> = std::fs::read_dir(&dir)
        .unwrap()
        .filter_map(|e| e.unwrap().file_name().to_str()?.strip_suffix(".png").map(String::from))
        .collect();
    codes.sort();
    let mut table = String::from("pub static FLAGS: &[(&str, &[u8])] = &[\n");
    for code in codes {
        let path = dir.join(format!("{code}.png"));
        writeln!(table, "    (\"{}\", include_bytes!(r\"{}\")),", code.to_uppercase(), path.display()).unwrap();
    }
    table.push_str("];\n");
    let out = std::path::Path::new(&std::env::var("OUT_DIR").unwrap()).join("flags.rs");
    std::fs::write(out, table).unwrap();

    embed_resource::compile("assets/app.rc", embed_resource::NONE).manifest_required().unwrap();
}

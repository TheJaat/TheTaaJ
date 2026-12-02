//! Links every program with user.ld (an absolute path, as the linker
//! does not run from this directory), and builds the service files into
//! init (K143): `services.rs` in OUT_DIR holds SERVICE_FILES - each
//! `services/NAME.service`, its name and its text - and INIT_CONF.

use std::fmt::Write;

fn main() {
    let dir = std::env::var("CARGO_MANIFEST_DIR").expect("cargo sets CARGO_MANIFEST_DIR");
    println!("cargo:rustc-link-arg-bins=-T{dir}/user.ld");
    println!("cargo:rerun-if-changed=user.ld");

    let services = format!("{dir}/services");
    println!("cargo:rerun-if-changed={services}");
    let mut files: Vec<String> = std::fs::read_dir(&services)
        .expect("user/services")
        .map(|entry| entry.expect("a file in user/services").file_name().into_string().expect("a UTF-8 name"))
        .filter(|name| name.ends_with(".service"))
        .collect();
    files.sort();
    let mut out = String::from("/// The service files (K143): each one's name and text.\nconst SERVICE_FILES: &[(&str, &str)] = &[\n");
    for file in &files {
        println!("cargo:rerun-if-changed={services}/{file}");
        let name = file.trim_end_matches(".service");
        writeln!(out, "    ({name:?}, include_str!({:?})),", format!("{services}/{file}")).unwrap();
    }
    out.push_str("];\n");
    println!("cargo:rerun-if-changed={services}/init.conf");
    writeln!(out, "/// The order they start in, and init's own names.\nconst INIT_CONF: &str = include_str!({:?});", format!("{services}/init.conf")).unwrap();
    let path = format!("{}/services.rs", std::env::var("OUT_DIR").expect("cargo sets OUT_DIR"));
    std::fs::write(path, out).expect("writing services.rs");
}

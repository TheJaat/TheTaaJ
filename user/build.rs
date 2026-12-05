//! Links every program with user.ld (an absolute path, as the linker
//! does not run from this directory), and builds the service files into
//! init (K143): `services.rs` in OUT_DIR holds SERVICE_FILES - each
//! `services/NAME.service`, its name and its text - and INIT_CONF; and
//! the programs' manifests into the shell (K105): `manifests.rs`.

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
        // Read here as init will: a file it would refuse stops the build,
        // not the boot.
        let text = std::fs::read_to_string(format!("{services}/{file}")).expect("a service file");
        if let Err(error) = servicefile::service(name, &text) {
            panic!("user/services/{file}, line {}: {}", error.line, error.what);
        }
        writeln!(out, "    ({name:?}, include_str!({:?})),", format!("{services}/{file}")).unwrap();
    }
    out.push_str("];\n");
    println!("cargo:rerun-if-changed={services}/init.conf");
    writeln!(out, "/// The order they start in, and init's own names.\nconst INIT_CONF: &str = include_str!({:?});", format!("{services}/init.conf")).unwrap();
    let path = format!("{}/services.rs", std::env::var("OUT_DIR").expect("cargo sets OUT_DIR"));
    std::fs::write(path, out).expect("writing services.rs");

    // And the programs' manifests (K105), for the shell: MANIFESTS, each
    // `manifests/NAME.manifest`, its program's name and its text.
    let manifests = format!("{dir}/manifests");
    println!("cargo:rerun-if-changed={manifests}");
    let mut files: Vec<String> = std::fs::read_dir(&manifests)
        .expect("user/manifests")
        .map(|entry| entry.expect("a file in user/manifests").file_name().into_string().expect("a UTF-8 name"))
        .filter(|name| name.ends_with(".manifest"))
        .collect();
    files.sort();
    let mut out = String::from("/// The programs' manifests (K105): each program's name and its text.\nconst MANIFESTS: &[(&str, &str)] = &[\n");
    for file in &files {
        println!("cargo:rerun-if-changed={manifests}/{file}");
        let name = file.trim_end_matches(".manifest");
        // Read here as the shell will. A manifest it cannot read gives
        // its program nothing, silently: keycheck's first, with two names
        // on one `uses` line (K182). So it stops the build instead.
        let text = std::fs::read_to_string(format!("{manifests}/{file}")).expect("a manifest");
        if let Err(error) = servicefile::manifest(&text) {
            panic!("user/manifests/{file}, line {}: {}", error.line, error.what);
        }
        writeln!(out, "    ({name:?}, include_str!({:?})),", format!("{manifests}/{file}")).unwrap();
    }
    out.push_str("];\n");
    let path = format!("{}/manifests.rs", std::env::var("OUT_DIR").expect("cargo sets OUT_DIR"));
    std::fs::write(path, out).expect("writing manifests.rs");
}

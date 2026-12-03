//! idl - TheTaaJ's protocols, written out (K151, K153, K154, K155).
//!
//!   idl generate ROOT     every idl/NAME.idl written out: protocols/src/NAME.rs,
//!                         protocols/include/taaj/NAME.h, docs/protocols/NAME.md;
//!                         idl/abi.lock gains the layouts of each new version
//!   idl check ROOT        exit 1 if what is written out is not what the files
//!                         say, or a released layout changed with its version
//!                         the same (`make idl-check`, before merging)

use std::fs;
use std::path::Path;
use std::process::ExitCode;

fn outputs(root: &Path, protocol: &idl::Protocol) -> [(std::path::PathBuf, String); 3] {
    let name = &protocol.name;
    [
        (root.join(format!("protocols/src/{name}.rs")), idl::rust(protocol)),
        (root.join(format!("protocols/include/taaj/{name}.h")), idl::c(protocol)),
        (root.join(format!("docs/protocols/{name}.md")), idl::page(protocol)),
    ]
}

fn protocols(root: &Path) -> Result<Vec<idl::Protocol>, String> {
    let mut files: Vec<_> = fs::read_dir(root.join("idl")).map_err(|e| format!("idl/: {e}"))?.filter_map(Result::ok).map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == "idl")).collect();
    files.sort();
    files
        .iter()
        .map(|path| {
            let text = fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
            idl::parse(&text).map_err(|e| format!("{}, line {}: {}", path.display(), e.line, e.what))
        })
        .collect()
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().collect();
    let (Some(mode), Some(root)) = (args.get(1), args.get(2)) else {
        eprintln!("usage: idl generate|check ROOT");
        return ExitCode::from(2);
    };
    let root = Path::new(root);
    let protocols = match protocols(root) {
        Ok(protocols) => protocols,
        Err(why) => {
            eprintln!("idl: {why}");
            return ExitCode::from(1);
        }
    };
    let lock_path = root.join("idl/abi.lock");
    let lock = fs::read_to_string(&lock_path).unwrap_or_default();
    let mut failed = false;
    let mut new_lock = lock.clone();
    let mut modules = String::new();
    for protocol in &protocols {
        for broken in idl::breaks(protocol, &lock) {
            eprintln!("idl: {broken}: a new version is needed (K154)");
            failed = true;
        }
        for line in idl::signatures(protocol) {
            if !lock.lines().any(|l| l == line) {
                if mode == "check" && lock.lines().any(|l| l.starts_with(&format!("{} {} ", protocol.name, protocol.version))) {
                    // Changed under the same version: said above.
                } else if mode == "check" {
                    eprintln!("idl: {} {} is not in idl/abi.lock: run make idl", protocol.name, protocol.version);
                    failed = true;
                    break;
                }
                new_lock.push_str(&line);
                new_lock.push('\n');
            }
        }
        modules.push_str(&format!("pub mod {};\n", protocol.name));
        for (path, text) in outputs(root, protocol) {
            match mode.as_str() {
                "generate" => {
                    if let Some(dir) = path.parent() {
                        let _ = fs::create_dir_all(dir);
                    }
                    if let Err(e) = fs::write(&path, text) {
                        eprintln!("idl: {}: {e}", path.display());
                        return ExitCode::from(1);
                    }
                }
                _ => {
                    if fs::read_to_string(&path).ok().as_deref() != Some(text.as_str()) {
                        eprintln!("idl: {} is not what idl/{}.idl says: run make idl", path.display(), protocol.name);
                        failed = true;
                    }
                }
            }
        }
    }
    let list = root.join("protocols/src/generated.rs");
    let list_text = format!("// Written by tools/idl: every protocol in idl/.\n{modules}");
    if mode == "generate" {
        let _ = fs::write(&list, list_text);
        if !failed {
            let _ = fs::write(&lock_path, new_lock);
        }
    } else if fs::read_to_string(&list).ok().as_deref() != Some(list_text.as_str()) {
        eprintln!("idl: protocols/src/generated.rs is not idl/'s list: run make idl");
        failed = true;
    }
    if failed {
        ExitCode::from(1)
    } else {
        ExitCode::SUCCESS
    }
}

//! devsign: signs the programs a user built (K106's rest,
//! docs/design/developer-programs.md) - the list `~/bin/signed`, which
//! the shell checks before it gives one of them the names it asks for.
//!
//!   devsign [--user NAME] [--key NAME]   make ~/bin/signed
//!   devsign --check [--user NAME]        say, for each program in ~/bin,
//!                                        what the shell's check says
//!
//! **Which programs:** each file in `~/bin` with a manifest beside it,
//! `~/bin/NAME.manifest`, in the form of the system's (`uses NAME`,
//! `uses NAME from OTHER`). A program without one is not listed, and says
//! so. A manifest asking a name a user's program may not have
//! (`pkg::developer::GRANTABLE`: no `mnt`, disks, `packages`,
//! `keyring.admin` ...) is refused, and nothing is written. A name it may
//! have but its user's set does not - `ALLOWED`, or the set an
//! administrator wrote in `/packages/developers/USER.names` - is signed
//! and said: the shell will not give it until the set has it.
//!
//! **The key:** a signing key kept in the session's own key ring,
//! `developer` unless `--key` names another (`keyring make sign-hybrid
//! developer`). It never leaves keyd: devsign sends the list's SHA-256
//! and gets the signature block back (SignBlock). An administrator
//! trusts it for this user alone by putting its public key (`keyring
//! public developer raw > FILE`) in `/packages/developers/USER.pub`.
//!
//! **Whose:** `--user`, or else the one home this session sees - a
//! user's session sees no other (users.md); the shell asks the same
//! (`taaj::signed::session_user`).
//!
//! The list is written as `signed.new`, then renamed over `signed`: the
//! old list stays whole until the new one is.

#![no_std]
#![no_main]

extern crate alloc;

use alloc::string::String;
use alloc::vec::Vec;

use crypto::Chosen;
use fileserver::protocol::Kind;
use pkg::developer::{self, UserProgram, UserPrograms};
use pkg::programs::{self, Program};
use pkg::signature::{Policy, PublicKey};
use taaj::files::Files;
use taaj::keyring::Keyring;
use taaj::signed::Developer;
use taaj::{eprintln, println};

taaj::program!(main);

const USAGE: &str = "usage: devsign [--user NAME] [--key NAME] | devsign --check [--user NAME]";

struct Asked {
    user: Option<String>,
    key: String,
    check: bool,
}

fn parse(arguments: &[String]) -> Result<Asked, &'static str> {
    let mut asked = Asked { user: None, key: String::from("developer"), check: false };
    let mut words = arguments.iter();
    while let Some(word) = words.next() {
        match word.as_str() {
            "--check" => asked.check = true,
            "--user" => asked.user = Some(words.next().ok_or(USAGE)?.clone()),
            "--key" => asked.key = words.next().ok_or(USAGE)?.clone(),
            _ => return Err(USAGE),
        }
    }
    Ok(asked)
}

/// Whose programs: the one asked, or the one home there is.
fn user(files: &Files, asked: Option<String>) -> Result<String, String> {
    if let Some(user) = asked {
        return if developer::valid_user(&user) { Ok(user) } else { Err(alloc::format!("{user} is not a user's name")) };
    }
    // As the shell finds it: the one home this session's view lists.
    taaj::signed::session_user(files).ok_or_else(|| String::from("not one home here (a user's session has its own alone): --user NAME"))
}

/// The programs in `bin`, sorted, with whether each has a manifest.
fn programs_in(files: &Files, bin: &str) -> Result<Vec<String>, String> {
    let mut names = Vec::new();
    files
        .list(bin, |name, kind, _| {
            if kind == Kind::File && name != "signed" && name != "signed.new" && !name.ends_with(".manifest") {
                names.push(String::from(name));
            }
        })
        .map_err(|error| alloc::format!("/{bin}: {}", error.describe()))?;
    names.sort();
    Ok(names)
}

/// `path`'s size and SHA-256, read as it went by.
fn hash(files: &Files, path: &str) -> Result<(u64, [u8; 32]), String> {
    let mut sha = crypto::sha2::Sha256::new();
    let size = files.read(path, |piece| sha.update(piece)).map_err(|error| alloc::format!("/{path}: {}", error.describe()))?;
    Ok((size, sha.finish()))
}

fn sign(files: &Files, user: &str, key: &str) -> Result<usize, String> {
    let bin = alloc::format!("home/{user}/bin");
    let set = taaj::signed::developer_names(files, "", user);
    let mut listed = Vec::new();
    for name in programs_in(files, &bin)? {
        let path = alloc::format!("{bin}/{name}");
        let mut text = Vec::new();
        if files.read(&alloc::format!("{path}.manifest"), |piece| text.extend_from_slice(piece)).is_err() {
            println!("devsign: {name}: no {name}.manifest beside it - not listed (it runs with no names)");
            continue;
        }
        if !programs::valid_name(&name) {
            return Err(alloc::format!("{name}: not a name a program in a list may have"));
        }
        let text = core::str::from_utf8(&text).map_err(|_| alloc::format!("{name}.manifest: not text"))?;
        let names = servicefile::manifest(text).map_err(|error| alloc::format!("{name}.manifest, line {}: {}", error.line, error.what))?;
        let uses = developer::uses(&names).map_err(|refused| {
            alloc::format!("{name}.manifest asks for {refused}: not a name a user's program may have, or one asked twice (may: {})", developer::GRANTABLE.join(", "))
        })?;
        // Per-developer name sets: what the shell will cut, said now.
        match &set {
            Ok(set) => {
                let (_, dropped) = developer::cut(&uses, set);
                if !dropped.is_empty() {
                    println!("devsign: {name}: asks for {}, not in the names {user}'s programs may have (/packages/developers/{user}.names): not given until it is", dropped.join(", "));
                }
            }
            Err(why) => println!("devsign: {name}: {why}: given no names until it is put right"),
        }
        let (size, sha256) = hash(files, &path)?;
        listed.push(UserProgram { program: Program { name, size, sha256 }, uses });
    }
    let count = listed.len();
    let list = UserPrograms::new(user, listed).ok_or_else(|| String::from("more programs than a list may name"))?;
    let ring = Keyring::new().ok_or_else(|| String::from("started without a session's key ring"))?;
    let signer = ring.open(key).map_err(|error| alloc::format!("the key {key}: {}", error.describe()))?;
    let block = signer.sign_block(developer::CONTEXT, &developer::digest::<Chosen>(&list)).map_err(|error| alloc::format!("signing with {key}: {}", error.describe()))?;
    let mut bytes = list.text().into_bytes();
    bytes.extend_from_slice(&block);
    // Checked here before it is written: the block is the key's, over
    // this list - so a key ring that answered something else is caught
    // now, not at the next start.
    let public = signer.public_key().ok().and_then(|bytes| PublicKey::from_bytes(&bytes)).ok_or_else(|| alloc::format!("the key {key} has no public key"))?;
    developer::open::<Chosen>(&bytes, user, &public, Policy::AcceptClassic).map_err(|why| alloc::format!("the list made does not check: {why}"))?;
    let new = alloc::format!("{bin}/signed.new");
    files.write(&new, &bytes).map_err(|error| alloc::format!("/{new}: {}", error.describe()))?;
    files.rename(&new, &alloc::format!("{bin}/{}", "signed")).map_err(|error| alloc::format!("/{bin}/signed: {}", error.describe()))?;
    Ok(count)
}

/// What the shell's check says of each program, run in this user's session.
fn check(files: &Files, user: &str) -> Result<bool, String> {
    let bin = alloc::format!("home/{user}/bin");
    let mut all = true;
    for name in programs_in(files, &bin)? {
        let path = alloc::format!("{bin}/{name}");
        let size = files.size(&path).map_err(|error| alloc::format!("/{path}: {}", error.describe()))?;
        let image = taaj::memory_create(size.max(1)).map_err(|_| String::from("no memory for a program's image"))?;
        let answer = match files.read_into(&path, image) {
            Ok(got) if got == size => taaj::signed::developer(files, "", &path, image, size, Some(user)),
            _ => Developer::Unsigned(String::from("could not be read whole")),
        };
        let _ = taaj::close(image);
        match answer {
            Developer::Signed(uses) => {
                let words: Vec<String> = uses.iter().map(|&(given, from)| if given == from { String::from(given) } else { alloc::format!("{given} from {from}") }).collect();
                println!("devsign: {name}: signed - given {}", if words.is_empty() { String::from("no names") } else { words.join(", ") });
            }
            Developer::Unsigned(why) => {
                all = false;
                println!("devsign: {name}: not signed ({why})");
            }
            Developer::NotHome => return Err(String::from("not a home's bin")),
        }
    }
    Ok(all)
}

fn main() -> i64 {
    let asked = match parse(&taaj::arguments()) {
        Ok(asked) => asked,
        Err(usage) => {
            eprintln!("{usage}");
            return 2;
        }
    };
    let Some(files) = taaj::file_service() else {
        eprintln!("devsign: started without the file service");
        return 1;
    };
    // Every name here is from the root: a program is started in its
    // shell's directory, and "home" from /home/bob is /home/bob/home.
    let files = files.moved_to("/");
    let user = match user(&files, asked.user) {
        Ok(user) => user,
        Err(why) => {
            eprintln!("devsign: {why}");
            return 1;
        }
    };
    if asked.check {
        return match check(&files, &user) {
            Ok(true) => 0,
            Ok(false) => 1,
            Err(why) => {
                eprintln!("devsign: {why}");
                1
            }
        };
    }
    match sign(&files, &user, &asked.key) {
        Ok(count) => {
            println!("devsign: /home/{user}/bin/signed: {count} program(s) signed with {}", asked.key);
            0
        }
        Err(why) => {
            eprintln!("devsign: {why} - /home/{user}/bin/signed not changed");
            1
        }
    }
}

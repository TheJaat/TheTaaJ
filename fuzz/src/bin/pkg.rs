//! Packages (pkg/, J98): a package and the index of a repository come
//! from a network mirror or a USB stick - anyone's bytes, until their
//! signature checks. The signature is checked first, so a fuzzer could
//! never get past it with bytes of its own: here the input is signed
//! with a key the reader trusts, and then read, as a mirror holding the
//! repository's key could make it. The first byte picks what the rest is:
//!
//!   0  a package (magic, header, manifest, table, files), signed: read
//!      whole (`open`), checked as it streams in pieces (`stream`), its
//!      header peeked at unsigned
//!   1  a repository's index, signed: read, its text written again and
//!      read back the same, each package looked up, checked for
//!      freshness, a download of it checked
//!   2  a list of signed programs, and a user's list, signed
//!   3  a signature block as it comes, nothing signed here: its form,
//!      under either policy, by keys whose ids a fuzzer can learn
//!   4  a hybrid block whose Ed25519 half is good and whose ML-DSA-65
//!      signature is the input's: ML-DSA's reading of a signature
//!   5  the text files and lines the installer reads: a header, a
//!      version, what was seen, what is in use, the update's record, an
//!      HTTP head, a repository's source
#![no_main]
use crypto::{mldsa, Ours, Suite};
use pkg::signature::{self, HybridPublic, Policy, PublicKey, Signer, BLOCK};

/// The key that signs packages, indexes and lists here: Ed25519.
const SEED: [u8; 32] = [3; 32];
/// Keys a fuzzer can name by id (their bytes are fixed, so their ids are
/// too) but has not the private halves of.
const FIXED_ED25519: [u8; 32] = [4; 32];

thread_local! {
    /// A hybrid key, made once: ML-DSA-65's keys take a while.
    static HYBRID: Signer = Signer::from_seed::<Ours>(&[5; 64]).expect("a hybrid key");
}

fn signed(context: &str, data: &[u8]) -> Vec<u8> {
    let key = Signer::from_seed::<Ours>(&SEED).expect("an Ed25519 key");
    let mut bytes = data.to_vec();
    bytes.extend_from_slice(&signature::sign::<Ours>(context, data, &key, &[0; 32]));
    bytes
}

fn trusted() -> Vec<PublicKey> {
    vec![Signer::from_seed::<Ours>(&SEED).expect("an Ed25519 key").public::<Ours>()]
}

fn package(data: &[u8]) {
    let bytes = signed(pkg::CONTEXT, data);
    let trusted = trusted();
    if let Ok(package) = pkg::open::<Ours>(&bytes, &trusted, Policy::AcceptClassic) {
        let _ = package.header.text();
        assert!(pkg::Header::parse(&package.header.text()).as_ref() == Ok(&package.header), "a header read is written back the same");
    }
    let _ = pkg::stream::index::<Ours>(&bytes, &trusted, Policy::AcceptClassic);
    // In pieces, as packagefs reads one.
    if let Ok(mut check) = pkg::stream::Check::new(bytes.len() as u64, &bytes[bytes.len() - BLOCK..]) {
        let signed = check.signed() as usize;
        for piece in bytes[..signed].chunks(509) {
            check.update(piece);
        }
        let _ = check.finish::<Ours>(&bytes[signed..], &trusted, Policy::AcceptClassic);
    }
    let _ = pkg::stream::Check::new(data.len() as u64, &data[data.len().saturating_sub(BLOCK)..]);
    let _ = pkg::peek_header(data);
}

fn index(data: &[u8]) {
    let bytes = signed(pkg::repo::CONTEXT, data);
    let Ok(index) = pkg::repo::open::<Ours>(&bytes, &trusted(), Policy::AcceptClassic) else { return };
    let text = index.text();
    assert!(pkg::repo::Index::parse(&text).as_ref() == Ok(&index), "an index read is written back the same");
    let digest = Ours::sha256(&bytes);
    let seen = pkg::repo::Seen { sequence: index.sequence, digest };
    let _ = pkg::repo::Seen::parse(&seen.text());
    for now in [0, 1, u64::MAX] {
        let _ = index.fresh(None, &digest, now);
        let _ = index.fresh(Some(seen), &[1; 32], now);
    }
    for listed in index.packages.iter().take(8) {
        let _ = index.find(&listed.name);
        let _ = listed.file();
        let mut download = pkg::fetch::Download::new(listed);
        if download.update(data).is_ok() {
            let _ = download.finish();
        }
        if let Ok(header) = pkg::Header::parse(&format!("package {}\nversion {}\n", listed.name, listed.version)) {
            let _ = listed.matches(&header);
        }
    }
}

fn programs(data: &[u8]) {
    let bytes = signed(pkg::programs::CONTEXT, data);
    if let Ok(list) = pkg::programs::open::<Ours>(&bytes, &trusted(), Policy::AcceptClassic) {
        let _ = pkg::programs::Programs::parse(&list.text());
        for program in list.programs.iter().take(4) {
            let _ = list.size_ok(&program.name, program.size);
            let _ = list.check(&program.name, program.size, &program.sha256);
        }
    }
    let bytes = signed(pkg::developer::CONTEXT, data);
    let key = trusted().remove(0);
    if let Ok(list) = pkg::developer::open::<Ours>(&bytes, "taaj", &key, Policy::AcceptClassic) {
        let _ = pkg::developer::UserPrograms::parse(&list.text());
        for program in list.programs.iter().take(4) {
            let _ = list.size_ok(&program.program.name, program.program.size);
            let _ = list.check(&program.program.name, program.program.size, &program.program.sha256);
        }
    }
}

fn envelope(data: &[u8]) {
    let fixed_hybrid = PublicKey::Hybrid(Box::new(HybridPublic { ed25519: [6; 32], mldsa: [7; mldsa::PK] }));
    let real_hybrid = HYBRID.with(|key| key.public::<Ours>());
    let trusted = [PublicKey::Ed25519(FIXED_ED25519), fixed_hybrid, real_hybrid, trusted().remove(0)];
    for policy in [Policy::AcceptClassic, Policy::RequireHybrid] {
        let _ = signature::verify::<Ours>(pkg::CONTEXT, data, &trusted, policy);
        let _ = signature::check_block::<Ours>(pkg::repo::CONTEXT, &[0; 32], data, &trusted, policy);
    }
    let _ = signature::block_length(data);
    let _ = signature::signed_length(data.len() as u64, &data[data.len().saturating_sub(BLOCK)..]);
    let _ = PublicKey::from_bytes(data);
}

/// A version 2 block for `content`, its ML-DSA-65 signature `mldsa` and
/// its Ed25519 half made good: what the reader then checks is ML-DSA's.
fn hybrid(data: &[u8]) {
    let (mldsa_part, content) = data.split_at(data.len().min(mldsa::SIG));
    let mut block = mldsa_part.to_vec();
    block.resize(mldsa::SIG, 0);
    let (seed, public) = HYBRID.with(|key| match key {
        Signer::Hybrid { seed, .. } => (*seed, key.public::<Ours>()),
        Signer::Ed25519 { .. } => unreachable!("the key made here is hybrid"),
    });
    let mut tail = [0u8; BLOCK];
    tail[..4].copy_from_slice(&signature::MAGIC);
    tail[4] = signature::VERSION_HYBRID;
    tail[5] = signature::ED25519_MLDSA65;
    tail[6..38].copy_from_slice(&public.id::<Ours>());
    let mut message = pkg::CONTEXT.as_bytes().to_vec();
    message.push(0);
    message.extend_from_slice(&Ours::sha256(content));
    message.extend_from_slice(&tail[..38]);
    let ed25519 = Ours::ed25519_sign(&seed, &message);
    tail[38..].copy_from_slice(&ed25519);
    block.extend_from_slice(&tail);
    let mut bytes = content.to_vec();
    bytes.extend_from_slice(&block);
    let _ = signature::verify::<Ours>(pkg::CONTEXT, &bytes, &[public], Policy::RequireHybrid);
}

fn texts(data: &[u8]) {
    let _ = pkg::fetch::head(data);
    let _ = pkg::active::policy(Some(data));
    let _ = pkg::valid_link_target(data);
    let Ok(text) = core::str::from_utf8(data) else { return };
    if let Ok(header) = pkg::Header::parse(text) {
        assert!(pkg::Header::parse(&header.text()).as_ref() == Ok(&header), "a header read is written back the same");
    }
    let _ = pkg::Version::parse(text);
    let _ = pkg::valid_name(text);
    let _ = pkg::valid_path(text);
    let _ = pkg::programs::valid_name(text);
    let _ = pkg::developer::valid_user(text);
    let _ = pkg::developer::allowed(text);
    let _ = pkg::repo::Seen::parse(text);
    let _ = pkg::repo::Index::parse(text);
    let _ = pkg::programs::Programs::parse(text);
    let _ = pkg::developer::UserPrograms::parse(text);
    if let Ok(active) = pkg::active::Active::parse(text) {
        let _ = pkg::active::Active::parse(&active.text());
    }
    if let Some(record) = pkg::record::Record::parse(text) {
        let _ = record.writable();
        let _ = pkg::record::shown(&record);
    }
    if let Ok(source) = pkg::fetch::Source::parse(text) {
        let _ = source.locate("index");
        let _ = source.locate("a-1.0.0.pkg");
    }
}

fuzz::fuzz_target!(|data: &[u8]| {
    let Some((&chooser, data)) = data.split_first() else { return 0 };
    match chooser % 6 {
        0 => package(data),
        1 => index(data),
        2 => programs(data),
        3 => envelope(data),
        4 => hybrid(data),
        _ => texts(data),
    }
});

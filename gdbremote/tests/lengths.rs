//! The x86-64 length decoder against GNU objdump: every instruction of
//! tests/x86-lengths.txt (tools/lengths.py: a sample of the host's libc,
//! bash and libstdc++ - SSE, AVX, AVX-512 and the everyday), each decoded
//! to exactly its length, and each cut short refused.

#[test]
fn every_length_as_objdump_has_it() {
    let mut wrong = Vec::new();
    let mut count = 0;
    for line in include_str!("x86-lengths.txt").lines() {
        let bytes: Vec<u8> = (0..line.len()).step_by(2).map(|i| u8::from_str_radix(&line[i..i + 2], 16).unwrap()).collect();
        count += 1;
        // With more bytes after it, as in code.
        let mut code = bytes.clone();
        code.extend_from_slice(&[0x90; 15]);
        match gdbremote::x86::decode(&code) {
            Some(instruction) if instruction.length == bytes.len() => {}
            other => wrong.push(format!("{line}: {:?}", other.map(|i| i.length))),
        }
        // Cut short by a byte: not an instruction.
        if gdbremote::x86::decode(&bytes[..bytes.len() - 1]).is_some_and(|i| i.length == bytes.len()) {
            wrong.push(format!("{line}: decoded past its end"));
        }
    }
    assert!(count > 10_000);
    assert!(wrong.is_empty(), "{} of {count} wrong, the first: {:#?}", wrong.len(), &wrong[..wrong.len().min(20)]);
}

use super::*;

const A: &str = "1111111111111111111111111111111111111111";
const B: &str = "2222222222222222222222222222222222222222";
const Z: &str = "0000000000000000000000000000000000000000";

fn lines(parts: &[&str]) -> Vec<u8> {
    let mut out = Vec::new();
    for part in parts {
        match *part {
            "FLUSH" => out.extend_from_slice(b"0000"),
            "DELIM" => out.extend_from_slice(b"0001"),
            line => out.extend(pkt(line.as_bytes())),
        }
    }
    out
}

#[test]
fn pkt_lines_are_read_and_written() {
    assert_eq!(pkt(b"version 2\n"), b"000eversion 2\n");
    assert_eq!(next(b"000eversion 2\nrest").unwrap(), Some((Pkt::Data(b"version 2\n"), 14)));
    assert_eq!(next(b"0000").unwrap(), Some((Pkt::Flush, 4)));
    assert_eq!(next(b"0001").unwrap(), Some((Pkt::Delim, 4)));
    assert_eq!(next(b"0002").unwrap(), Some((Pkt::End, 4)));
    assert_eq!(next(b"000Eversion").unwrap(), None, "upper case hex is read; the line has not all come");
    assert_eq!(next(b"00").unwrap(), None);
    assert_eq!(next(b"0003"), Err(Error::Length));
    assert_eq!(next(b"00g0"), Err(Error::Length));
    assert_eq!(next(b"fff1"), Err(Error::Length), "longer than 65520");
    assert!(matches!(next(b"fff0"), Ok(None)));
}

#[test]
fn the_service_line_is_taken_off_an_advertisement() {
    let v0 = lines(&["# service=git-receive-pack\n", "FLUSH", &format!("{A} refs/heads/main\0report-status\n"), "FLUSH"]);
    let rest = advertisement(&v0, "git-receive-pack").unwrap();
    assert_eq!(rest, &lines(&[&format!("{A} refs/heads/main\0report-status\n"), "FLUSH"])[..]);
    assert!(!is_v2(rest));
    assert_eq!(advertisement(&v0, "git-upload-pack"), Err(Error::NotSmart), "another service's");

    let v2 = lines(&["# service=git-upload-pack\n", "FLUSH", "version 2\n", "ls-refs\n", "fetch=shallow\n", "FLUSH"]);
    let rest = advertisement(&v2, "git-upload-pack").unwrap();
    assert!(is_v2(rest));
    // Without the line: a v2 list as it is.
    let bare = lines(&["version 2\n", "ls-refs\n", "FLUSH"]);
    assert_eq!(advertisement(&bare, "git-upload-pack").unwrap(), &bare[..]);
    // A dumb server's info/refs is text, not pkt-lines.
    assert!(advertisement(format!("{A}\trefs/heads/main\n").as_bytes(), "git-upload-pack").is_err());
    assert_eq!(advertisement(b"", "git-upload-pack"), Err(Error::NotSmart));
    // The line without its flush-pkt.
    let cut = lines(&["# service=git-upload-pack\n", "version 2\n"]);
    assert_eq!(advertisement(&cut, "git-upload-pack"), Err(Error::NotSmart));
}

#[test]
fn a_v2_request_ends_at_its_flush_not_at_its_delimiter() {
    let request = lines(&["command=ls-refs\n", "agent=git/2.56.1\n", "DELIM", "peel\n", "ref-prefix HEAD\n", "FLUSH"]);
    let mut more = request.clone();
    more.extend(lines(&["command=fetch\n"]));
    assert_eq!(v2_request_end(&more).unwrap(), Some(request.len()));
    for cut in 0..request.len() {
        assert_eq!(v2_request_end(&request[..cut]).unwrap(), None, "cut at {cut}");
    }
    assert_eq!(v2_request_end(b"0000").unwrap(), Some(4), "git's goodbye: a flush alone");
    assert_eq!(v2_request_end(b"zzzz"), Err(Error::Length));
}

#[test]
fn a_push_that_updates_a_ref_has_a_pack_after_its_commands() {
    let commands = lines(&[&format!("{A} {B} refs/heads/main\0report-status side-band-64k agent=git/2.56.1"), "FLUSH"]);
    let mut request = commands.clone();
    request.extend_from_slice(b"PACK\0\0\0\x02...");
    assert_eq!(push_request(&request).unwrap(), Some(Push::PackFollows(commands.len())));
    for cut in 0..commands.len() {
        assert_eq!(push_request(&commands[..cut]).unwrap(), None, "cut at {cut}");
    }
    // A new branch: OLD is zero, NEW is not.
    let create = lines(&[&format!("{Z} {B} refs/heads/new\0report-status"), "FLUSH"]);
    assert_eq!(push_request(&create).unwrap(), Some(Push::PackFollows(create.len())));
}

#[test]
fn a_push_that_only_deletes_or_does_nothing_is_whole_at_its_flush() {
    let delete = lines(&[&format!("{A} {Z} refs/heads/old\0report-status delete-refs"), &format!("{B} {Z} refs/tags/v0"), "FLUSH"]);
    assert_eq!(push_request(&delete).unwrap(), Some(Push::Whole(delete.len())));
    assert_eq!(push_request(b"0000").unwrap(), Some(Push::Whole(4)), "nothing to push");
}

#[test]
fn push_options_are_a_second_section_only_when_asked_for() {
    let commands = lines(&[&format!("{A} {B} refs/heads/main\0report-status push-options"), "FLUSH"]);
    let mut request = commands.clone();
    let options = lines(&["ci.skip\n", "FLUSH"]);
    request.extend_from_slice(&options);
    assert_eq!(push_request(&commands).unwrap(), None, "the options have not come");
    assert_eq!(push_request(&request).unwrap(), Some(Push::PackFollows(commands.len() + options.len())));
    // Without the capability, what follows the flush is the pack.
    let plain = lines(&[&format!("{A} {B} refs/heads/main\0report-status"), "FLUSH"]);
    let mut with_pack = plain.clone();
    with_pack.extend(lines(&["looks like a line"]));
    assert_eq!(push_request(&with_pack).unwrap(), Some(Push::PackFollows(plain.len())));
}

#[test]
fn shallow_lines_and_a_signed_push_are_read_through() {
    let request = lines(&[&format!("shallow {A}"), &format!("{A} {B} refs/heads/main\0report-status"), "FLUSH"]);
    assert_eq!(push_request(&request).unwrap(), Some(Push::PackFollows(request.len())));
    let signed = lines(&[
        "push-cert\0report-status push-cert=1-2\n",
        "certificate version 0.1\n",
        "pusher TheTaaJ Test <test@thetaaj.invalid> 1700000000 +0000\n",
        "\n",
        &format!("{A} {Z} refs/heads/gone\n"),
        "-----BEGIN PGP SIGNATURE-----\n",
        "-----END PGP SIGNATURE-----\n",
        "push-cert-end\n",
        "FLUSH",
    ]);
    assert_eq!(push_request(&signed).unwrap(), Some(Push::Whole(signed.len())), "a signed delete has no pack");
}

#[test]
fn malformed_commands_are_refused() {
    for bad in [
        format!("{A} {B}"),
        format!("{A} {} refs/heads/main", &B[..39]),
        format!("{A} {}{} refs/heads/x", B, "2".repeat(24)),
        String::from("hello"),
    ] {
        assert_eq!(push_request(&lines(&[&bad, "FLUSH"])), Err(Error::Command), "{bad}");
    }
    assert_eq!(push_request(&lines(&[&format!("{A} {B} refs/heads/main"), "DELIM"])), Err(Error::Command));
    // SHA-256 names are taken.
    let long = lines(&[&format!("{} {} refs/heads/main", "a".repeat(64), "b".repeat(64)), "FLUSH"]);
    assert!(matches!(push_request(&long), Ok(Some(Push::PackFollows(_)))));
}

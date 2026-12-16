//! SMTP (RFC 5321), the client's side, for submission (RFC 6409) over
//! implicit TLS (RFC 8314): EHLO, AUTH PLAIN (RFC 4954), MAIL, RCPT,
//! DATA, QUIT.

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

use crate::{base64, breaks_lines, valid_address, Error, Reader, Transport};

/// A reply: its code and its lines' text.
#[derive(Debug, PartialEq, Eq)]
pub struct Reply {
    pub code: u16,
    pub lines: Vec<String>,
}

impl Reply {
    fn text(&self) -> String {
        format!("{} {}", self.code, self.lines.join(" / "))
    }
}

/// The most lines one reply may have.
const REPLY_LINES_MAX: usize = 100;

/// One reply (RFC 5321 4.2): "ddd-text" lines, then "ddd text"; the
/// same code on each.
pub fn reply(r: &mut Reader) -> Result<Reply, Error> {
    let mut lines = Vec::new();
    let mut code = None;
    loop {
        let line = r.line()?;
        let line = String::from_utf8_lossy(&line).into_owned();
        let bytes = line.as_bytes();
        if bytes.len() < 3 || !bytes[..3].iter().all(u8::is_ascii_digit) || !matches!(bytes.get(3), None | Some(b' ') | Some(b'-')) {
            return Err(Error::Protocol(format!("not a reply line: {line:?}")));
        }
        let this: u16 = line[..3].parse().map_err(|_| Error::Protocol(String::from("a reply code")))?;
        if code.is_some_and(|c| c != this) {
            return Err(Error::Protocol(format!("a reply's code changed from {} to {this}", code.unwrap_or(0))));
        }
        code = Some(this);
        lines.push(String::from(line.get(4..).unwrap_or("")));
        if bytes.get(3) != Some(&b'-') {
            return Ok(Reply { code: this, lines });
        }
        if lines.len() >= REPLY_LINES_MAX {
            return Err(Error::Protocol(String::from("a reply of too many lines")));
        }
    }
}

fn expect(r: &mut Reader, wanted: &[u16]) -> Result<Reply, Error> {
    let got = reply(r)?;
    if wanted.contains(&got.code) {
        Ok(got)
    } else {
        Err(Error::Refused(got.text()))
    }
}

fn command(r: &mut Reader, line: &str, wanted: &[u16]) -> Result<Reply, Error> {
    r.send(line.as_bytes())?;
    r.send(b"\r\n")?;
    expect(r, wanted)
}

/// What a message is sent as.
pub struct Envelope<'a> {
    /// The name this machine says in EHLO.
    pub hello: &'a str,
    /// The user and password for AUTH PLAIN, if the server wants them.
    pub login: Option<(&'a str, &'a str)>,
    pub from: &'a str,
    pub to: &'a [String],
}

/// Sends `message` (as `message::compose` makes it: CRLF line ends,
/// 7-bit) to its recipients through the server at the other end of
/// `transport`. `wait`: how long the server may take for each reply.
pub fn send(transport: &mut dyn Transport, wait: u64, now: &dyn Fn() -> u64, envelope: &Envelope, message: &[u8]) -> Result<(), Error> {
    for address in core::iter::once(envelope.from).chain(envelope.to.iter().map(String::as_str)) {
        if !valid_address(address) {
            return Err(Error::Argument(format!("{address:?} is not an address")));
        }
    }
    if envelope.to.is_empty() {
        return Err(Error::Argument(String::from("no one to send it to")));
    }
    if breaks_lines(envelope.hello) || envelope.hello.contains(' ') || envelope.hello.is_empty() {
        return Err(Error::Argument(String::from("the EHLO name")));
    }
    if message.iter().any(|&b| b >= 0x80 || b == 0) {
        return Err(Error::Argument(String::from("the message must be 7-bit (as message::compose writes it)")));
    }
    let mut r = Reader::new(transport, wait, now);
    expect(&mut r, &[220])?;
    let hello = command(&mut r, &format!("EHLO {}", envelope.hello), &[250])?;
    // The extensions: one a line after the first ("AUTH PLAIN LOGIN",
    // "SIZE 35882577").
    let extensions: Vec<Vec<String>> = hello.lines.iter().skip(1).map(|l| l.split_whitespace().map(|w| w.to_ascii_uppercase()).collect()).collect();
    let find = |name: &str| extensions.iter().find(|words| words.first().map(String::as_str) == Some(name));
    if let Some(size) = find("SIZE").and_then(|words| words.get(1)).and_then(|n| n.parse::<usize>().ok()) {
        if size > 0 && message.len() > size {
            let _ = command(&mut r, "QUIT", &[221]);
            return Err(Error::Refused(format!("the message is {} bytes; the server takes at most {size}", message.len())));
        }
    }
    if let Some((user, password)) = envelope.login {
        if !find("AUTH").is_some_and(|words| words.iter().any(|w| w == "PLAIN")) {
            let _ = command(&mut r, "QUIT", &[221]);
            return Err(Error::Refused(String::from("the server offers no AUTH PLAIN")));
        }
        if user.contains('\0') || password.contains('\0') {
            return Err(Error::Argument(String::from("a user or password with a NUL")));
        }
        let mut plain = Vec::new();
        plain.push(0);
        plain.extend_from_slice(user.as_bytes());
        plain.push(0);
        plain.extend_from_slice(password.as_bytes());
        command(&mut r, &format!("AUTH PLAIN {}", base64::encode(&plain)), &[235])?;
    }
    command(&mut r, &format!("MAIL FROM:<{}>", envelope.from), &[250])?;
    for to in envelope.to {
        command(&mut r, &format!("RCPT TO:<{to}>"), &[250, 251])?;
    }
    command(&mut r, "DATA", &[354])?;
    r.send(&stuffed(message))?;
    expect(&mut r, &[250])?;
    // The message is the server's now: a QUIT not answered changes nothing.
    let _ = command(&mut r, "QUIT", &[221]);
    Ok(())
}

/// The message as DATA sends it (RFC 5321 4.5.2): every line end CRLF,
/// a line beginning with '.' given another, then ".".
pub fn stuffed(message: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(message.len() + 64);
    let text = message.strip_suffix(b"\r\n").unwrap_or(message);
    if !text.is_empty() || !message.is_empty() {
        for line in text.split(|&b| b == b'\n') {
            let line = line.strip_suffix(b"\r").unwrap_or(line);
            if line.first() == Some(&b'.') {
                out.push(b'.');
            }
            out.extend_from_slice(line);
            out.extend_from_slice(b"\r\n");
        }
    }
    out.extend_from_slice(b".\r\n");
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::script::{now, Script};
    use alloc::vec;

    const GOOD: &str = "220 mail.example.org ESMTP\r\n250-mail.example.org\r\n250-SIZE 1000\r\n250-8BITMIME\r\n250 AUTH LOGIN PLAIN\r\n235 2.7.0 ok\r\n250 ok\r\n250 ok\r\n251 forwarded\r\n354 go on\r\n250 queued\r\n221 bye\r\n";

    fn envelope<'a>(to: &'a [String]) -> Envelope<'a> {
        Envelope { hello: "taaj.local", login: Some(("eve", "secret")), from: "eve@example.org", to }
    }

    #[test]
    fn a_message_is_sent() {
        let to = vec![String::from("bob@example.org"), String::from("zed@example.net")];
        let mut s = Script::new(GOOD);
        send(&mut s, 10, &now, &envelope(&to), b"Subject: x\r\n\r\nline\r\n.dot\r\n").unwrap();
        assert_eq!(
            s.sent(),
            "EHLO taaj.local\r\nAUTH PLAIN AGV2ZQBzZWNyZXQ=\r\nMAIL FROM:<eve@example.org>\r\nRCPT TO:<bob@example.org>\r\nRCPT TO:<zed@example.net>\r\nDATA\r\nSubject: x\r\n\r\nline\r\n..dot\r\n.\r\nQUIT\r\n"
        );
    }

    #[test]
    fn a_refusal_is_said() {
        let to = vec![String::from("bob@example.org")];
        let refused = GOOD.replace("235 2.7.0 ok", "535 5.7.8 bad credentials");
        let mut s = Script::new(&refused);
        assert_eq!(send(&mut s, 10, &now, &envelope(&to), b"x\r\n"), Err(Error::Refused(String::from("535 5.7.8 bad credentials"))));
        assert!(!s.sent().contains("MAIL FROM"));
        // No AUTH PLAIN offered: the password is not sent.
        let mut s = Script::new(&GOOD.replace("250 AUTH LOGIN PLAIN", "250 AUTH LOGIN"));
        assert!(matches!(send(&mut s, 10, &now, &envelope(&to), b"x\r\n"), Err(Error::Refused(_))));
        assert!(!s.sent().contains("AUTH"));
        // Too big for SIZE.
        let mut s = Script::new(GOOD);
        assert!(matches!(send(&mut s, 10, &now, &envelope(&to), &[b'x'; 2000]), Err(Error::Refused(_))));
        assert!(!s.sent().contains("DATA"));
    }

    #[test]
    fn wrong_replies_are_protocol_errors() {
        let to = vec![String::from("bob@example.org")];
        for bad in ["22 short\r\n", "220-a\r\n221 b\r\n", "hello\r\n", "220x\r\n"] {
            let mut s = Script::new(bad);
            assert!(matches!(send(&mut s, 10, &now, &envelope(&to), b"x\r\n"), Err(Error::Protocol(_))), "{bad:?}");
        }
        let mut s = Script::new("220 hi\r\n");
        assert_eq!(send(&mut s, 10, &now, &envelope(&to), b"x\r\n"), Err(Error::TimedOut));
        let lines = "250-x\r\n".repeat(200);
        let mut s = Script::new(&format!("220 hi\r\n{lines}"));
        assert!(matches!(send(&mut s, 10, &now, &envelope(&to), b"x\r\n"), Err(Error::Protocol(_))));
    }

    #[test]
    fn what_cannot_be_sent_is_not() {
        let to = vec![String::from("bob@example.org>\r\nRCPT TO:<x@y")];
        let mut s = Script::new(GOOD);
        assert!(matches!(send(&mut s, 10, &now, &envelope(&to), b"x\r\n"), Err(Error::Argument(_))));
        assert!(s.sent.is_empty());
        let to = vec![String::from("bob@example.org")];
        assert!(matches!(send(&mut Script::new(GOOD), 10, &now, &envelope(&to), "é".as_bytes()), Err(Error::Argument(_))));
        assert!(matches!(send(&mut Script::new(GOOD), 10, &now, &Envelope { hello: "a b", ..envelope(&to) }, b"x"), Err(Error::Argument(_))));
    }

    #[test]
    fn data_is_stuffed() {
        assert_eq!(stuffed(b"a\r\n.b\r\n..c\r\n"), b"a\r\n..b\r\n...c\r\n.\r\n");
        assert_eq!(stuffed(b"a\nb"), b"a\r\nb\r\n.\r\n");
        assert_eq!(stuffed(b"."), b"..\r\n.\r\n");
        assert_eq!(stuffed(b""), b".\r\n");
    }
}

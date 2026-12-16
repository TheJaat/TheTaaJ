//! The client against a server in memory: each step of a script is the
//! server's answer to the next request, given 5 bytes at a time.

use super::*;
use std::cell::RefCell;
use std::collections::VecDeque;
use std::rc::Rc;

const NOW: i64 = 1_700_000_000;

enum Step {
    /// These bytes, then the connection kept (or closed if `close`).
    Answer { bytes: Vec<u8>, close: bool },
    /// A kept connection the server had already closed: the request is
    /// never seen.
    Gone,
}

#[derive(Default)]
struct World {
    steps: VecDeque<Step>,
    /// Each request the server saw: on which connection, and its bytes.
    seen: Vec<(usize, String)>,
    connections: usize,
    lost: usize,
}

struct Fake(Rc<RefCell<World>>);

struct Conn {
    world: Rc<RefCell<World>>,
    id: usize,
    inbox: VecDeque<u8>,
    closing: bool,
}

impl Connector for Fake {
    type Conn = Conn;
    fn connect(&mut self, _to: &Address, _deadline: u64) -> Result<Conn, String> {
        let mut world = self.0.borrow_mut();
        world.connections += 1;
        Ok(Conn { world: self.0.clone(), id: world.connections, inbox: VecDeque::new(), closing: false })
    }
}

impl Connection for Conn {
    fn send(&mut self, bytes: &[u8]) -> Result<(), String> {
        if self.closing && self.inbox.is_empty() {
            return Err(String::from("the connection is closed"));
        }
        let mut world = self.world.borrow_mut();
        match world.steps.pop_front().expect("a step for each request") {
            Step::Answer { bytes: answer, close } => {
                world.seen.push((self.id, String::from_utf8(bytes.to_vec()).unwrap()));
                self.inbox.extend(answer);
                self.closing = close;
            }
            Step::Gone => {
                world.lost += 1;
                self.closing = true;
            }
        }
        Ok(())
    }

    fn receive(&mut self, buffer: &mut [u8], _deadline: u64) -> Result<Option<usize>, String> {
        if self.inbox.is_empty() {
            return Ok(if self.closing { Some(0) } else { None });
        }
        let n = buffer.len().min(5).min(self.inbox.len());
        for slot in buffer.iter_mut().take(n) {
            *slot = self.inbox.pop_front().unwrap();
        }
        Ok(Some(n))
    }
}

fn answer(head: &str, body: &str) -> Step {
    Step::Answer { bytes: format!("HTTP/1.1 {head}\r\nContent-Length: {}\r\n\r\n{body}", body.len()).into_bytes(), close: false }
}

fn ok(body: &str) -> Step {
    answer("200 OK", body)
}

fn client(steps: Vec<Step>) -> (Client<Fake>, Rc<RefCell<World>>) {
    let world = Rc::new(RefCell::new(World { steps: steps.into(), ..World::default() }));
    (Client::new(Fake(world.clone())), world)
}

fn at(url: &str) -> Address {
    let (secure, rest) = match url.strip_prefix("https://") {
        Some(rest) => (true, rest),
        None => (false, url.strip_prefix("http://").unwrap()),
    };
    let (authority, target) = rest.find('/').map_or((rest, "/"), |at| (&rest[..at], &rest[at..]));
    let (host, port) = match authority.split_once(':') {
        Some((host, port)) => (host, port.parse().unwrap()),
        None => (authority, if secure { 443 } else { 80 }),
    };
    Address { secure, host: String::from(host), port, target: String::from(target) }
}

fn join(base: &Address, location: &str) -> Option<Address> {
    if location.starts_with("http://") || location.starts_with("https://") {
        Some(at(location))
    } else if location.starts_with('/') {
        Some(Address { target: String::from(location), ..base.clone() })
    } else {
        None
    }
}

fn send(c: &mut Client<Fake>, url: &str, request: Request) -> Result<(Address, Response), Error> {
    c.fetch(at(url), request, 1 << 20, Context::SameSite, 0, NOW, &join, &mut |_| {})
}

fn get(c: &mut Client<Fake>, url: &str) -> Response {
    send(c, url, Request::get(at(url).target.as_str())).unwrap().1
}

#[test]
fn requests_to_one_server_share_a_kept_connection() {
    let (mut c, world) = client(vec![ok("one"), ok("two"), ok("three")]);
    assert_eq!(get(&mut c, "http://h.org/a").body, b"one");
    assert_eq!(get(&mut c, "http://h.org/b?x=1").body, b"two");
    assert_eq!(get(&mut c, "http://H.ORG/c").body, b"three", "a host's case");
    let world = world.borrow();
    assert_eq!(world.connections, 1);
    assert_eq!((c.opened, c.reused), (1, 2));
    assert!(world.seen.iter().all(|(id, text)| *id == 1 && text.contains("\r\nConnection: keep-alive\r\n")));
    assert!(world.seen[1].1.starts_with("GET /b?x=1 HTTP/1.1\r\nHost: h.org\r\n"));
}

#[test]
fn each_scheme_host_and_port_has_its_own_connection() {
    let (mut c, world) = client(vec![ok("1"), ok("2"), ok("3"), ok("4"), ok("5")]);
    for url in ["http://h.org/", "https://h.org/", "http://h.org:8080/", "http://g.org/", "http://h.org/again"] {
        get(&mut c, url);
    }
    assert_eq!(world.borrow().connections, 4);
    assert_eq!(c.kept(), 4);
    assert!(world.borrow().seen[2].1.contains("\r\nHost: h.org:8080\r\n"));
}

#[test]
fn a_connection_the_answer_closes_or_cannot_frame_is_not_kept() {
    let close = Step::Answer { bytes: b"HTTP/1.1 200 OK\r\nConnection: close\r\nContent-Length: 1\r\n\r\na".to_vec(), close: true };
    let until_closed = Step::Answer { bytes: b"HTTP/1.1 200 OK\r\n\r\nall of it".to_vec(), close: true };
    let old = Step::Answer { bytes: b"HTTP/1.0 200 OK\r\nContent-Length: 1\r\n\r\nb".to_vec(), close: false };
    let too_long = Step::Answer { bytes: b"HTTP/1.1 200 OK\r\nContent-Length: 1\r\n\r\ncEXTRA".to_vec(), close: false };
    let (mut c, world) = client(vec![close, until_closed, old, too_long, ok("fresh")]);
    assert_eq!(get(&mut c, "http://h.org/1").body, b"a");
    assert_eq!(get(&mut c, "http://h.org/2").body, b"all of it");
    assert_eq!(get(&mut c, "http://h.org/3").body, b"b");
    assert_eq!(get(&mut c, "http://h.org/4").body, b"c");
    assert_eq!(get(&mut c, "http://h.org/5").body, b"fresh");
    assert_eq!(world.borrow().connections, 5, "none of the four was kept");
}

#[test]
fn a_kept_connection_the_server_closed_is_tried_again_new_for_a_get_only() {
    let (mut c, world) = client(vec![ok("first"), Step::Gone, ok("second")]);
    get(&mut c, "http://h.org/a");
    assert_eq!(get(&mut c, "http://h.org/b").body, b"second");
    let world = world.borrow();
    assert_eq!((world.connections, world.lost), (2, 1));
    assert_eq!(world.seen.iter().map(|(id, _)| *id).collect::<Vec<_>>(), [1, 2]);
}

#[test]
fn a_post_goes_on_a_new_connection_so_it_is_never_sent_twice() {
    let (mut c, world) = client(vec![ok("page"), ok("posted"), ok("after")]);
    get(&mut c, "http://h.org/form");
    let post = Request::post("/send", crate::form::URLENCODED, crate::form::urlencoded(&[("a", "1 2")]).into_bytes());
    assert_eq!(send(&mut c, "http://h.org/send", post).unwrap().1.body, b"posted");
    get(&mut c, "http://h.org/next");
    let world = world.borrow();
    assert_eq!(world.connections, 2);
    assert_eq!(world.seen.iter().map(|(id, _)| *id).collect::<Vec<_>>(), [1, 2, 2], "the GET after it may use the POST's");
    assert!(world.seen[1].1.ends_with("\r\nContent-Length: 5\r\nConnection: keep-alive\r\n\r\na=1+2"), "{}", world.seen[1].1);
}

#[test]
fn a_head_s_answer_has_no_body_whatever_its_length_says() {
    let head = Step::Answer { bytes: b"HTTP/1.1 200 OK\r\nContent-Length: 1000\r\n\r\n".to_vec(), close: false };
    let (mut c, world) = client(vec![head, ok("then")]);
    let (_, answer) = send(&mut c, "http://h.org/", Request::head("/")).unwrap();
    assert_eq!((answer.status, answer.body.len()), (200, 0));
    assert_eq!(get(&mut c, "http://h.org/").body, b"then");
    assert_eq!(world.borrow().connections, 1, "kept after the HEAD");
}

#[test]
fn cookies_set_by_an_answer_go_with_the_next_request() {
    let set = Step::Answer {
        bytes: b"HTTP/1.1 200 OK\r\nSet-Cookie: id=7; Path=/\r\nSet-Cookie: theme=dark; Expires=Wed, 09 Jun 2021 10:18:14 GMT\r\nSet-Cookie: s=1; Secure\r\nContent-Length: 0\r\n\r\n".to_vec(),
        close: false,
    };
    let (mut c, world) = client(vec![set, ok(""), ok(""), ok("")]);
    get(&mut c, "http://h.org/login");
    get(&mut c, "http://h.org/home");
    get(&mut c, "http://other.org/");
    get(&mut c, "http://www.h.org/");
    let world = world.borrow();
    assert!(world.seen[1].1.contains("\r\nCookie: id=7\r\n"), "an ended one and a Secure one from plain HTTP are not kept: {}", world.seen[1].1);
    assert!(!world.seen[2].1.contains("Cookie:"), "another host");
    assert!(!world.seen[3].1.contains("Cookie:"), "a subdomain: the cookie is h.org's alone");
}

#[test]
fn a_post_redirected_by_303_becomes_a_get_and_its_redirect_s_cookie_goes_with_it() {
    let see_other = Step::Answer {
        bytes: b"HTTP/1.1 303 See Other\r\nLocation: /done\r\nSet-Cookie: session=abc\r\nContent-Length: 0\r\n\r\n".to_vec(),
        close: false,
    };
    let (mut c, world) = client(vec![see_other, ok("thanks")]);
    let post = Request::post("/login", crate::form::URLENCODED, b"user=me".to_vec());
    let mut told = Vec::new();
    let (end, answer) = c.fetch(at("http://h.org/login"), post, 1 << 20, Context::SameSite, 0, NOW, &join, &mut |line| told.push(String::from(line))).unwrap();
    assert_eq!((end.to_string().as_str(), answer.body.as_slice()), ("http://h.org/done", &b"thanks"[..]));
    assert_eq!(told, ["http://h.org/login redirects (303) to http://h.org/done"]);
    let world = world.borrow();
    let second = &world.seen[1].1;
    assert!(second.starts_with("GET /done HTTP/1.1\r\n") && second.contains("\r\nCookie: session=abc\r\n"), "{second}");
    assert!(!second.contains("Content-Type") && !second.contains("Content-Length") && !second.contains("user=me"), "{second}");
}

#[test]
fn a_307_sends_the_same_post_again_where_it_points() {
    let again = answer("307 Temporary Redirect\r\nLocation: https://secure.h.org/login", "");
    let (mut c, world) = client(vec![again, ok("in")]);
    let post = Request::post("/login", "text/plain", b"body".to_vec());
    let (end, _) = send(&mut c, "http://h.org/login", post).unwrap();
    assert_eq!(end, at("https://secure.h.org/login"));
    let world = world.borrow();
    assert!(world.seen[1].1.starts_with("POST /login HTTP/1.1\r\nHost: secure.h.org\r\n"));
    assert!(world.seen[1].1.ends_with("\r\n\r\nbody"));
}

#[test]
fn a_login_goes_with_a_redirect_only_within_its_origin() {
    let login = |c: &mut Client<Fake>, url: &str| {
        let request = Request::get("/repo").with("Authorization", "Basic bWU6c2VjcmV0");
        c.fetch(at(url), request, 1 << 20, Context::SameSite, 0, NOW, &join, &mut |_| {}).unwrap();
    };
    // The same origin: kept.
    let (mut c, world) = client(vec![answer("301 Moved\r\nLocation: /repo/", ""), ok("")]);
    login(&mut c, "https://h.org/repo");
    assert!(world.borrow().seen[1].1.contains("\r\nAuthorization: Basic bWU6c2VjcmV0\r\n"), "{}", world.borrow().seen[1].1);
    // Another host, another port, or down to plain HTTP: left out.
    for location in ["https://other.org/repo", "https://h.org:8443/repo", "http://h.org/repo"] {
        let (mut c, world) = client(vec![answer(&format!("302 Found\r\nLocation: {location}"), ""), ok("")]);
        login(&mut c, "https://h.org/repo");
        let world = world.borrow();
        assert!(world.seen[0].1.contains("Authorization:"), "the first request has it");
        assert!(!world.seen[1].1.contains("Authorization"), "{location}: {}", world.seen[1].1);
    }
}

#[test]
fn too_many_redirects_and_a_place_it_cannot_join_are_errors() {
    let loops: Vec<Step> = (0..=REDIRECTS_MAX).map(|_| answer("302 Found\r\nLocation: /again", "")).collect();
    let (mut c, _) = client(loops);
    assert_eq!(send(&mut c, "http://h.org/", Request::get("/")).unwrap_err(), Error::Redirects);
    let (mut c, _) = client(vec![answer("301 Moved\r\nLocation: ftp://h.org/x", "")]);
    assert_eq!(send(&mut c, "http://h.org/", Request::get("/")).unwrap_err(), Error::Location(String::from("ftp://h.org/x")));
}

#[test]
fn a_redirect_to_another_host_sends_only_the_cookies_another_site_may_have() {
    let to_other = answer("302 Found\r\nLocation: http://b.org/landing", "");
    let (mut c, world) = client(vec![to_other, ok("")]);
    let b = Site { host: "b.org", path: "/", secure: false };
    c.jar.store(&b, Context::SameSite, "strict=1; SameSite=Strict", NOW).unwrap();
    c.jar.store(&b, Context::SameSite, "lax=1", NOW).unwrap();
    get(&mut c, "http://a.org/");
    assert!(world.borrow().seen[1].1.contains("\r\nCookie: lax=1\r\n"), "{}", world.borrow().seen[1].1);
}

#[test]
fn an_answer_cut_short_and_a_silent_server_are_errors() {
    let cut = Step::Answer { bytes: b"HTTP/1.1 200 OK\r\nContent-Length: 10\r\n\r\nabc".to_vec(), close: true };
    let (mut c, _) = client(vec![cut]);
    assert_eq!(send(&mut c, "http://h.org/", Request::get("/")).unwrap_err(), Error::Answer(response::Error::Cut));
    let silent = Step::Answer { bytes: Vec::new(), close: false };
    let (mut c, _) = client(vec![silent]);
    assert_eq!(send(&mut c, "http://h.org/", Request::get("/")).unwrap_err(), Error::Timeout);
    assert_eq!(c.kept(), 0);
    let (mut c, _) = client(vec![ok("big")]);
    let too_big = c.fetch(at("http://h.org/"), Request::get("/"), 2, Context::SameSite, 0, NOW, &join, &mut |_| {});
    assert_eq!(too_big.unwrap_err(), Error::Answer(response::Error::TooBig));
}

#[test]
fn no_more_connections_are_kept_than_allowed() {
    let (mut c, _) = client((0..6).map(|_| ok("")).collect());
    c.idle_max = 2;
    for host in ["a.org", "b.org", "c.org"] {
        get(&mut c, &format!("http://{host}/"));
    }
    assert_eq!(c.kept(), 2);
    get(&mut c, "http://a.org/");
    assert_eq!(c.opened, 4, "a's was the oldest: closed to make room");
    get(&mut c, "http://c.org/");
    assert_eq!((c.opened, c.reused), (4, 1));
}

fn streamed(client: &mut Client<Fake>, url: &str) -> (Result<Response, Error>, Vec<(u16, Vec<u8>)>) {
    let mut pieces = Vec::new();
    let renewed = std::cell::Cell::new(0u64);
    let result = {
        let mut sink = |status: u16, piece: &[u8]| {
            pieces.push((status, piece.to_vec()));
            Ok(())
        };
        let renew = || {
            renewed.set(renewed.get() + 1);
            renewed.get()
        };
        let mut stream = Stream { sink: &mut sink, renew: &renew };
        client.exchange_streaming(&at(url), &Request::get(at(url).path()), Context::SameSite, 0, NOW, &mut stream)
    };
    assert!(pieces.is_empty() || renewed.get() > 0, "the deadline is renewed as pieces come");
    (result, pieces)
}

#[test]
fn a_streamed_body_comes_in_pieces_and_its_connection_is_still_kept() {
    let body = "x".repeat(100);
    let (mut client, world) = client(vec![ok(&body), ok("again")]);
    let (answer, pieces) = streamed(&mut client, "http://a.test/pack");
    let answer = answer.unwrap();
    assert_eq!((answer.status, answer.body.len()), (200, 0), "the body went to the sink, not the answer");
    assert!(pieces.len() > 1, "handed on as it came, not at the end");
    assert_eq!(pieces.iter().flat_map(|(_, p)| p.clone()).collect::<Vec<u8>>(), body.as_bytes());
    assert!(pieces.iter().all(|(status, _)| *status == 200));
    // Its length counted though taken: the connection is reusable.
    let (again, _) = streamed(&mut client, "http://a.test/next");
    again.unwrap();
    assert_eq!(world.borrow().connections, 1);
}

#[test]
fn a_streamed_chunked_body_and_one_that_ends_with_the_connection() {
    let chunked = Step::Answer { bytes: b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n4\r\nabcd\r\n3\r\nefg\r\n0\r\n\r\n".to_vec(), close: false };
    let until_closed = Step::Answer { bytes: b"HTTP/1.0 200 OK\r\n\r\nto the end".to_vec(), close: true };
    let (mut client, _) = client(vec![chunked, until_closed]);
    let (answer, pieces) = streamed(&mut client, "http://a.test/c");
    answer.unwrap();
    assert_eq!(pieces.iter().flat_map(|(_, p)| p.clone()).collect::<Vec<u8>>(), b"abcdefg");
    let (answer, pieces) = streamed(&mut client, "http://a.test/u");
    answer.unwrap();
    assert_eq!(pieces.iter().flat_map(|(_, p)| p.clone()).collect::<Vec<u8>>(), b"to the end");
}

#[test]
fn a_sink_that_refuses_ends_the_exchange_and_the_connection_is_not_kept() {
    let (mut client, world) = client(vec![ok(&"y".repeat(50)), ok("next")]);
    let mut sink = |_: u16, _: &[u8]| Err(String::from("the disk is full"));
    let renew = || 0;
    let mut stream = Stream { sink: &mut sink, renew: &renew };
    let refused = client.exchange_streaming(&at("http://a.test/p"), &Request::get("/p"), Context::SameSite, 0, NOW, &mut stream);
    assert_eq!(refused.unwrap_err(), Error::Stopped(String::from("the disk is full")));
    assert_eq!(client.kept(), 0);
    client.exchange(&at("http://a.test/n"), &Request::get("/n"), 100, Context::SameSite, 0, NOW).unwrap();
    assert_eq!(world.borrow().connections, 2);
}

//! The reader on samples: the site's own pages (user/www, what httpd
//! serves and `browse` shows in the boot test) and the cases the HTML
//! standard's tree builder is known by.

use html::dom::collapse;
use html::layout::{line_height, Ink, BODY, MARGIN};
use html::token::{tokenize, Token};
use html::{layout, resolve, Document, Item};

/// The bitmap font's cells: 6 pixels a character at scale 1.
fn measure(text: &str, scale: u32) -> u32 {
    text.chars().count() as u32 * 6 * scale
}

fn site(page: &str) -> String {
    std::fs::read_to_string(format!("{}/../user/www/{page}", env!("CARGO_MANIFEST_DIR"))).unwrap()
}

fn texts(layout: &html::Layout) -> Vec<(i32, i32, &str)> {
    layout.items.iter().filter_map(|item| if let Item::Text { x, y, text, .. } = item { Some((*x, *y, text.as_str())) } else { None }).collect()
}

#[test]
fn tags_attributes_and_references() {
    let tokens = tokenize(r#"<!doctype html><P Class=x id="a b" data-x='1&amp;2' hidden>Tom &amp; Jerry &lt;3 &#x4F60;&#22909; &bogus; a<b></b></p><br/><!-- note -->"#);
    assert_eq!(tokens[0], Token::Doctype);
    assert_eq!(
        tokens[1],
        Token::Start { name: "p".into(), attributes: vec![("class".into(), "x".into()), ("id".into(), "a b".into()), ("data-x".into(), "1&2".into()), ("hidden".into(), "".into())], closed: false }
    );
    assert_eq!(tokens[2], Token::Text("Tom & Jerry <3 你好 &bogus; a".into()));
    assert_eq!(tokens[3], Token::Start { name: "b".into(), attributes: vec![], closed: false });
    assert_eq!(tokens[4], Token::End("b".into()));
    assert_eq!(tokens[5], Token::End("p".into()));
    assert_eq!(tokens[6], Token::Start { name: "br".into(), attributes: vec![], closed: true });
    assert_eq!(tokens[7], Token::Comment(" note ".into()));
    // A tag's name runs to a space, '/' or '>', as the standard reads it:
    // "a<b</p>" is a start tag "b<" with an attribute "p".
    assert_eq!(tokenize("a<b</p>")[1], Token::Start { name: "b<".into(), attributes: vec![("p".into(), "".into())], closed: false });
}

#[test]
fn a_script_is_text_to_its_end_tag_whatever_is_in_it() {
    let tokens = tokenize("<script>if (a < b && c) { x = '</p>'; }</SCRIPT><title>A &amp; B</title>");
    assert_eq!(tokens[1], Token::Text("if (a < b && c) { x = '</p>'; }".into()));
    assert_eq!(tokens[2], Token::End("script".into()));
    assert_eq!(tokens[4], Token::Text("A & B".into()));
}

#[test]
fn broken_input_is_text_never_a_panic() {
    for input in ["<", "</", "<a", "<a href=", "<a href=\"x", "&#", "&#xZZ;", "&#99999999999;", "<!--", "<!", "a < b > c", "<p <p>", "</>", "<\u{4F60}>", "&#0;"] {
        let _ = Document::parse(input);
        let document = Document::parse(input);
        let _ = layout(&document, 300, &measure);
    }
    assert_eq!(tokenize("&#0;"), vec![Token::Text("\u{FFFD}".into())]);
}

#[test]
fn the_tree_has_the_end_tags_left_out() {
    let document = Document::parse("<title>T</title><p>one<p>two<ul><li>a<li>b</ul><table><tr><td>1<td>2<tr><td>3</table><div>x<br>y</div>");
    assert_eq!(
        document.outline(),
        "#document\n  html\n    head\n      title\n        \"T\"\n    body\n      p\n        \"one\"\n      p\n        \"two\"\n      ul\n        li\n          \"a\"\n        li\n          \"b\"\n      table\n        tr\n          td\n            \"1\"\n          td\n            \"2\"\n        tr\n          td\n            \"3\"\n      div\n        \"x\"\n        br\n        \"y\"\n"
    );
    assert_eq!(document.title().as_deref(), Some("T"));
}

#[test]
fn an_end_tag_closes_what_is_inside_it_and_a_stray_one_is_ignored() {
    let document = Document::parse("<div><span><b>bold</div>after</span></i>");
    assert_eq!(document.outline(), "#document\n  html\n    head\n    body\n      div\n        span\n          b\n            \"bold\"\n      \"after\"\n");
}

#[test]
fn the_sites_front_page() {
    let document = Document::parse(&site("index.html"));
    assert_eq!(document.title().as_deref(), Some("TheTaaJ"));
    let page = layout(&document, 640, &measure);
    assert_eq!(page.title.as_deref(), Some("TheTaaJ"));
    // The two links, in order.
    let hrefs: Vec<&str> = page.links.iter().map(|l| l.href.as_str()).collect();
    assert_eq!(hrefs, ["https://www.thejat.in", "/about/"]);
    assert!(page.links.iter().all(|l| !l.boxes.is_empty()), "a link with nowhere to click");
    // The heading first, big; nothing from the head (the title, the
    // style sheet's link) on the page.
    let first = page.items.iter().find_map(|i| if let Item::Text { text, scale, ink, y, .. } = i { Some((text.clone(), *scale, *ink, *y)) } else { None }).unwrap();
    // (Below the page's margin and the heading's own, as a browser's.)
    assert_eq!(first, ("TheTaaJ".into(), 4, Ink::Heading, MARGIN + line_height(BODY) as i32 * 2 / 3));
    // Every word inside the width - but pre's lines, which are never
    // wrapped (a browser lets them run past, to be scrolled).
    let words = texts(&page);
    for item in &page.items {
        if let Item::Text { x, text, scale, ink, .. } = item {
            assert!(*x >= 0, "{text} at {x}");
            if *ink != Ink::Code {
                assert!(*x + measure(text, *scale) as i32 <= 640, "{text} at {x} is outside");
            }
        }
    }
    // The list's five items, each with its bullet, indented.
    let bullets = page.items.iter().filter(|i| matches!(i, Item::Text { ink: Ink::Marker, .. })).count();
    assert_eq!(bullets, 5);
    // The pre's drawing kept line for line: its arrows on their lines.
    assert!(words.iter().any(|(_, _, t)| t.contains("httpd (HTTP) ── files.look")));
    assert!(page.words > 150, "{} words", page.words);
}

#[test]
fn narrower_is_taller_and_wraps_inside() {
    let document = Document::parse(&site("index.html"));
    let wide = layout(&document, 900, &measure);
    let narrow = layout(&document, 320, &measure);
    assert!(narrow.height > wide.height * 3 / 2, "{} against {}", narrow.height, wide.height);
    for (x, _, text) in texts(&narrow) {
        // Only a word longer than the line (or pre's lines) may pass it.
        if !text.contains(' ') && measure(text, BODY) < 320 - 2 * MARGIN as u32 {
            assert!(x + measure(text, BODY) as i32 <= 320, "{text} at {x}");
        }
    }
}

#[test]
fn the_about_page_and_its_table() {
    let document = Document::parse(&site("about/index.html"));
    assert_eq!(document.title().as_deref(), Some("About this server - TheTaaJ"));
    let page = layout(&document, 800, &measure);
    // A row's cells on one line.
    let words = texts(&page);
    let asked = words.iter().find(|(_, _, t)| *t == "Asked").unwrap();
    let answered = words.iter().find(|(_, _, t)| *t == "Answered").unwrap();
    assert_eq!(asked.1, answered.1);
    assert!(answered.0 > asked.0);
    assert_eq!(page.links[0].href, "/");
}

#[test]
fn margins_collapse_and_lines_stack() {
    let page = layout(&Document::parse("<p>one</p><p>two</p><h2>Big</h2><p>three<br>four</p>"), 400, &measure);
    let words = texts(&page);
    let y = |w: &str| words.iter().find(|(_, _, t)| *t == w).unwrap().1;
    let gap = line_height(BODY) as i32 + line_height(BODY) as i32 / 2;
    assert_eq!(y("two") - y("one"), gap, "one p margin between, not two");
    assert_eq!(y("four") - y("three"), line_height(BODY) as i32);
}

#[test]
fn links_resolve_inside_the_site() {
    assert_eq!(resolve("/www", "/www/index.html", "/about/").as_deref(), Some("/www/about/index.html"));
    assert_eq!(resolve("/www", "/www/about/index.html", "/").as_deref(), Some("/www/index.html"));
    assert_eq!(resolve("/www", "/www/about/index.html", "../index.html").as_deref(), Some("/www/index.html"));
    assert_eq!(resolve("/www", "/www/a.html", "../../../etc/x").as_deref(), Some("/www/etc/x"), "never above the root");
    assert_eq!(resolve("/www", "/www/a.html", "b.html#top").as_deref(), Some("/www/b.html"));
    assert_eq!(resolve("/www", "/www/a.html", "https://www.thejat.in"), None);
    assert_eq!(resolve("/www", "/www/a.html", "mailto:x@y"), None);
}

#[test]
fn collapsing_spaces() {
    assert_eq!(collapse("  a \n\t b  "), "a b");
}

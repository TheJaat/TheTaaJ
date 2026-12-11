//! The CSS subset (browse-2) and what it does to the layout: sample
//! pages written for each property, selector and rule of the cascade.

use html::css::{colour, length, Computed, Display, Length, Sheet};
use html::layout::{layout_with, line_height, Ink, BODY, MARGIN};
use html::{layout, Document, Item};

fn measure(text: &str, scale: u32) -> u32 {
    text.chars().count() as u32 * 6 * scale
}

fn styles(page: &str) -> (Document, Vec<Computed>) {
    let document = Document::parse(page);
    let computed = Sheet::of(&document).compute(&document);
    (document, computed)
}

/// The computed style of the first element called `name`.
fn of(page: &str, name: &str) -> Computed {
    let (document, computed) = styles(page);
    computed[document.find(name).unwrap()]
}

fn text<'a>(layout: &'a html::Layout, word: &str) -> &'a Item {
    layout.items.iter().find(|i| matches!(i, Item::Text { text, .. } if text == word)).unwrap_or_else(|| panic!("no {word}"))
}

#[test]
fn values_lengths_and_colours() {
    assert_eq!(length("12px"), Some(Length::Px(12)));
    assert_eq!(length("1.5em"), Some(Length::Em(150)));
    assert_eq!(length("50%"), Some(Length::Percent(50)));
    assert_eq!(length("0"), Some(Length::Px(0)));
    assert_eq!(length("auto"), Some(Length::Auto));
    assert_eq!(length("12"), None, "a number without a unit is not a length (but 0)");
    assert_eq!(length("1x"), None);
    assert_eq!(Length::Em(150).px(16, 0), Some(24));
    assert_eq!(Length::Percent(25).px(16, 400), Some(100));
    assert_eq!(colour("#f80"), Some(0xFF8800));
    assert_eq!(colour("#1A2b3C"), Some(0x1A2B3C));
    assert_eq!(colour("rgb(1, 2, 300)"), Some(0x0102FF));
    assert_eq!(colour("Navy"), Some(0x000080));
    assert_eq!(colour("#12345"), None);
    assert_eq!(colour("bluish"), None);
}

#[test]
fn selectors_specificity_order_and_the_style_attribute() {
    let page = r#"<style>
        /* a comment, { with braces } */
        p { color: red; font-weight: bold }
        .note { color: green }
        p.note { color: blue }
        #first { color: navy }
        div p { margin-left: 10px }
        nav a { display: none }
        @media print { p { color: black } }
        p:hover, p > b { color: yellow }
        p { color: #888; nonsense: 1; width: 12 }
    </style>
    <div><p id=first class="x note">a</p><p class=note>b</p><p style="color: white; font-weight: 400">c</p></div><p>d</p><nav><a href=x>e</a></nav>"#;
    let (document, computed) = styles(page);
    let paragraphs: Vec<usize> = (0..document.nodes.len()).filter(|&id| document.name(id) == Some("p")).collect();
    let [first, second, third, fourth] = paragraphs[..] else { panic!("{paragraphs:?}") };
    // An id beats any number of classes and types; then classes.
    assert_eq!(computed[first].color, Some(0x000080));
    assert_eq!(computed[second].color, Some(0x0000FF), "p.note (a class and a type) over .note");
    // The style attribute over every sheet; the later of two equal rules.
    assert_eq!(computed[third].color, Some(0xFFFFFF));
    assert_eq!(computed[third].bold, Some(false));
    assert_eq!(computed[fourth].color, Some(0x888888), "the later p rule; @media and unknown selectors applied nothing");
    assert_eq!(computed[fourth].bold, Some(true));
    assert_eq!(computed[fourth].width, None, "width: 12 (no unit) is read past");
    // The descendant combinator.
    assert_eq!(computed[first].margin[3], Some(Length::Px(10)));
    assert_eq!(computed[fourth].margin[3], None, "a p not inside a div");
    assert_eq!(of(page, "a").display, Some(Display::None));
}

#[test]
fn linked_sheets_come_before_the_pages_own() {
    let document = Document::parse(r#"<link rel="Stylesheet alternate" href="/a.css"><link rel=icon href=x.ico><style>p { color: red }</style><link rel=stylesheet href="b.css"><p>x</p>"#);
    assert_eq!(Sheet::linked(&document), ["/a.css", "b.css"]);
    let mut sheet = Sheet::default();
    sheet.add("p { color: blue; font-weight: bold }");
    sheet.add_styles(&document);
    let computed = sheet.compute(&document);
    let p = document.find("p").unwrap();
    assert_eq!((computed[p].color, computed[p].bold), (Some(0xFF0000), Some(true)), "the page's own later: its colour; the linked one's weight stays");
}

#[test]
fn shorthands_spread_over_their_sides() {
    let c = of("<style>p { margin: 1px 2px 3px; padding: 4px 5px } p { margin-right: 9px }</style><p>x</p>", "p");
    assert_eq!(c.margin, [Some(Length::Px(1)), Some(Length::Px(9)), Some(Length::Px(3)), Some(Length::Px(2))]);
    assert_eq!(c.padding, [Some(Length::Px(4)), Some(Length::Px(5)), Some(Length::Px(4)), Some(Length::Px(5))]);
    let c = of("<style>p { background: url(x.png) #102030 no-repeat; font-size: x-large }</style><p>x</p>", "p");
    assert_eq!((c.background, c.font_size), (Some(0x102030), Some(Length::Px(24))));
}

#[test]
fn colour_weight_size_and_display_in_the_layout() {
    let page = "<style>.warn { color: #c00; font-weight: bold } h1 { font-size: 16px } span.big { font-size: 200% } .gone { display: none } em { display: block }</style>\
                <h1>Title</h1><p>plain <span class=warn>careful</span> <span class=big>large</span> <span class=gone>hidden</span> <em>own</em> line</p>";
    let page = layout(&Document::parse(page), 600, &measure);
    // h1's 32px became 16px: the body's scale, still a heading's ink.
    assert!(matches!(text(&page, "Title"), Item::Text { scale: 2, ink: Ink::Heading, bold: true, .. }));
    assert!(matches!(text(&page, "plain"), Item::Text { color: None, bold: false, scale: 2, .. }));
    assert!(matches!(text(&page, "careful"), Item::Text { color: Some(0xCC0000), bold: true, .. }));
    assert!(matches!(text(&page, "large"), Item::Text { scale: 4, .. }), "200% of 16px is 32px: scale 4");
    assert!(!page.items.iter().any(|i| matches!(i, Item::Text { text, .. } if text == "hidden")));
    // em made a block: its own line, between "large" and "line".
    let y = |w| if let Item::Text { y, .. } = text(&page, w) { *y } else { 0 };
    assert!(y("own") > y("large") && y("line") > y("own"));
}

#[test]
fn a_box_its_padding_margin_background_and_width() {
    let page = "<style>div.box { background: #203040; padding: 10px; margin-left: 20px; width: 120px }</style>\
                <p>before</p><div class=box>one two three four five six</div><p>after</p>";
    let page = layout(&Document::parse(page), 600, &measure);
    let boxed = page.items.iter().find_map(|i| if let Item::Box { x, y, width, height, color } = i { Some((*x, *y, *width, *height, *color)) } else { None }).unwrap();
    let (x, y, width, height, color) = boxed;
    assert_eq!(color, 0x203040);
    assert_eq!(x, MARGIN + 20, "the margin outside the box");
    assert_eq!(width, 10 + 120 + 10, "the content's width and the padding on both sides");
    // The words inside: 10px in from the box, wrapped at its 120px (each
    // word 3-5 characters of 12px: two a line).
    let Item::Text { x: wx, y: wy, .. } = text(&page, "one") else { unreachable!() };
    assert_eq!((*wx, *wy), (x + 10, y + 10));
    let lines: std::collections::BTreeSet<i32> = ["one", "two", "three", "four", "five", "six"].iter().map(|w| if let Item::Text { y, .. } = text(&page, w) { *y } else { 0 }).collect();
    assert!(lines.len() >= 3, "wrapped at the box's width: {lines:?}");
    assert_eq!(height as i32, lines.len() as i32 * line_height(BODY) as i32 + 20);
    // The box is drawn first: under its words.
    let at = |want: &Item| page.items.iter().position(|i| i == want).unwrap();
    assert!(page.items.iter().position(|i| matches!(i, Item::Box { .. })).unwrap() < at(text(&page, "one")));
    let Item::Text { y: after, .. } = text(&page, "after") else { unreachable!() };
    assert!(*after >= y + height as i32);
}

#[test]
fn pictures_at_their_size_the_pages_or_scaled_to_the_line() {
    let sizes = |src: &str| match src {
        "wide.png" => Some((800, 200)),
        "small.png" => Some((40, 20)),
        _ => None,
    };
    let page = r#"<p>a <img src=small.png alt=s> b</p><p><img src=small.png width=80></p><p><img src=wide.png></p><p><a href=x.html><img src=small.png style="width: 10px"></a></p><p><img src=none.png alt=missing></p>"#;
    let document = Document::parse(page);
    let page = layout_with(&document, 400, &measure, &sizes, &Sheet::of(&document));
    let images: Vec<(u32, u32)> = page.items.iter().filter_map(|i| if let Item::Image { width, height, .. } = i { Some((*width, *height)) } else { None }).collect();
    assert_eq!(images, [(40, 20), (80, 40), (400 - 2 * MARGIN as u32, 94), (10, 5)], "its own size; the page's width with the height in proportion; the line's width; CSS's width");
    // A picture in a link is part of it.
    assert_eq!(page.links[0].boxes.len(), 1);
    assert_eq!(page.links[0].boxes[0].2, 10);
    // One with no picture: its alt text.
    assert!(page.items.iter().any(|i| matches!(i, Item::Text { text, .. } if text == "[missing]")));
    // In a line, the picture's height is the line's: "b" sits on its bottom.
    let Item::Image { y: iy, height, .. } = page.items.iter().find(|i| matches!(i, Item::Image { .. })).unwrap() else { unreachable!() };
    let Item::Text { y: by, scale, .. } = text(&page, "b") else { unreachable!() };
    assert_eq!(*by + line_height(*scale) as i32, *iy + *height as i32);
}

#[test]
fn the_sites_look_page_its_sheets_boxes_and_pictures() {
    let dir = format!("{}/../user/www/look", env!("CARGO_MANIFEST_DIR"));
    let document = Document::parse(&std::fs::read_to_string(format!("{dir}/index.html")).unwrap());
    assert_eq!(Sheet::linked(&document), ["look.css"]);
    let mut sheet = Sheet::default();
    sheet.add(&std::fs::read_to_string(format!("{dir}/look.css")).unwrap());
    sheet.add_styles(&document);
    // Each picture's size, as browse decodes them.
    let sizes = |src: &str| match src {
        "tile.png" => Some((64, 32)),
        "photo.jpg" => Some((29, 37)),
        _ => None,
    };
    let page = layout_with(&document, 640, &measure, &sizes, &sheet);
    let boxes: Vec<(u32, u32)> = page.items.iter().filter_map(|i| if let Item::Box { width, color, .. } = i { Some((*width, *color)) } else { None }).collect();
    assert_eq!(boxes, [(640 - 2 * MARGIN as u32, 0x1E5A3C), (200 + 12, 0x303848)], "the banner (the linked sheet) and the narrow box");
    assert!(matches!(text(&page, "Colours,"), Item::Text { scale: 3, color: Some(0xFFFFFF), bold: true, .. }), "24px, white from .banner");
    assert!(matches!(text(&page, "paragraph's"), Item::Text { color: Some(0x8A3B12), bold: true, .. }));
    assert!(!page.items.iter().any(|i| matches!(i, Item::Text { text, .. } if text == "not")));
    let pictures: Vec<(&str, u32, u32)> = page.items.iter().filter_map(|i| if let Item::Image { src, width, height, .. } = i { Some((src.as_str(), *width, *height)) } else { None }).collect();
    assert_eq!(pictures, [("tile.png", 64, 32), ("photo.jpg", 58, 74)]);
    assert!(matches!(text(&page, "Large"), Item::Text { scale: 4, .. }));
    assert!(matches!(text(&page, "blue"), Item::Text { color: Some(0x2060C0), .. }));
    assert!(matches!(text(&page, "Back"), Item::Text { scale: 2, ink: Ink::Link, .. }), "12px is scale 2 (rounded), a link's ink");
    assert_eq!(page.links.len(), 2);
}

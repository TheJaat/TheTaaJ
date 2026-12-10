//! Forms (browse-3): their fields laid out as boxes on the line, in
//! Tab's order with the links, each knowing its form.

use html::{layout, Document, FieldKind, Item, Target};

fn measure(text: &str, scale: u32) -> u32 {
    text.chars().count() as u32 * 6 * scale
}

#[test]
fn a_search_form() {
    let page = Document::parse(
        r#"<p><a href="/">home</a></p>
        <form action="/search" method="get">
          <input type="hidden" name="lang" value="hi">
          Find: <input name="q" size="10" value="taaj"> <input type="password" name="pin">
          <input type="submit" value="Go"> <input type="checkbox" name="all">
        </form>
        <input name="outside">
        <form action="/post" method="POST"><input type="submit"></form>"#,
    );
    let laid = layout(&page, 640, &measure);
    assert_eq!(laid.forms.len(), 2);
    assert_eq!((laid.forms[0].action.as_str(), laid.forms[0].post), ("/search", false));
    assert!(laid.forms[1].post);
    let fields: Vec<_> = laid.fields.iter().map(|f| (f.kind, f.name.as_str(), f.value.as_str(), f.form)).collect();
    assert_eq!(
        fields,
        [
            (FieldKind::Hidden, "lang", "hi", Some(0)),
            (FieldKind::Text, "q", "taaj", Some(0)),
            (FieldKind::Password, "pin", "", Some(0)),
            (FieldKind::Submit, "", "Go", Some(0)),
            (FieldKind::Text, "outside", "", None),
            (FieldKind::Submit, "", "Submit", Some(1)),
        ]
    );
    // Tab: the link, then each field shown, never the hidden one.
    assert_eq!(laid.order, [Target::Link(0), Target::Field(1), Target::Field(2), Target::Field(3), Target::Field(4), Target::Field(5)]);
    // Boxes: the text field 10 digits wide, on the "Find:" line, the
    // button after it on the same line.
    let boxes: Vec<_> = laid.items.iter().filter_map(|i| if let Item::Field { x, y, width, height, field } = i { Some((*field, *x, *y, *width, *height)) } else { None }).collect();
    assert_eq!(boxes.len(), 5);
    let q = boxes.iter().find(|b| b.0 == 1).unwrap();
    let go = boxes.iter().find(|b| b.0 == 3).unwrap();
    assert_eq!(q.3, 10 * 12 + 8);
    assert_eq!(q.2, go.2, "the field and its button on one line");
    assert!(go.1 > q.1 + q.3 as i32);
    assert_eq!(laid.fields[1].boxes, [(q.1, q.2, q.3, q.4)]);
}

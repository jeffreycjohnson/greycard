use super::*;

/// The columns kept are read by field, an unknown one passed over, at
/// most six, and none known is the first four.
#[test]
fn kept_columns_are_read_by_field() {
    let read = columns_from(&["iso".into(), "nonsense".into(), "camera".into()]);
    assert_eq!(read, [Facet::Iso, Facet::Camera]);
    assert_eq!(columns_from(&[]), FIRST);
    assert_eq!(columns_from(&["nonsense".into()]), FIRST);
    let many: Vec<String> = Facet::ALL.iter().map(|f| f.field().to_string()).collect();
    assert_eq!(columns_from(&many).len(), MOST);
}

#[test]
fn kept_filter_tabs_default_closed_and_ignore_unknown_names() {
    assert_eq!(tabs_from(&[]), (false, false, false));
    assert_eq!(tabs_from(&["nonsense".into()]), (false, false, false));
    assert_eq!(
        tabs_from(&["metadata".into(), "nonsense".into(), "text".into()]),
        (true, false, true)
    );
    assert_eq!(
        tabs_from(&["text".into(), "attribute".into(), "metadata".into()]),
        (true, true, true)
    );
}

#[test]
fn fresh_window_starts_with_all_filter_sections_closed() {
    crate::testing::backend();
    let app = crate::App::new().expect("app");
    assert!(!app.get_filter_text_open());
    assert!(!app.get_filter_attribute_open());
    assert!(!app.get_filter_metadata_open());
}

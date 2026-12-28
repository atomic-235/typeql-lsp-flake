use typeql_lsp::{
    definition_range, diagnostics, document_symbols, hover, references_ranges, completions,
};

const VALID_SCHEMA: &str = "define entity person, owns name @key; attribute name, value string;";

#[test]
fn valid_query_has_no_diagnostics() {
    assert!(diagnostics(VALID_SCHEMA).is_empty());
}

#[test]
fn invalid_query_reports_a_diagnostic() {
    let diags = diagnostics("match $p isa ;");
    assert!(!diags.is_empty());
    assert_eq!(diags[0].range.start.line, 0);
    assert_eq!(diags[0].source.as_deref(), Some("typeql"));
}

#[test]
fn completions_include_keywords_annotations_and_labels() {
    let items = completions(VALID_SCHEMA);
    let labels: Vec<&str> = items.iter().map(|i| i.label.as_str()).collect();
    for expected in ["match", "entity", "attribute", "@key", "person", "name"] {
        assert!(labels.contains(&expected), "missing {expected}");
    }
}

#[test]
fn hover_finds_definition() {
    let text = format!("{VALID_SCHEMA}\nmatch $p isa person;");
    let line = text.lines().count() as u32 - 1;
    let col = text.lines().last().unwrap().find("person").unwrap() as u32;
    let h = hover(&text, line, col).expect("hover content");
    let value = match h.contents {
        lsp_types::HoverContents::Markup(m) => m.value,
        _ => panic!("expected markup"),
    };
    assert!(value.contains("person"));
}

#[test]
fn definition_finds_the_schema_type() {
    let text = format!("{VALID_SCHEMA}\nmatch $p isa person;");
    let line = text.lines().count() as u32 - 1;
    let col = text.lines().last().unwrap().find("person").unwrap() as u32;
    let range = definition_range(&text, line, col).expect("definition");
    assert_eq!(range.start.line, 0);
}

#[test]
fn references_returns_every_occurrence() {
    let text = format!("{VALID_SCHEMA}\nmatch $p isa person;");
    let refs = references_ranges(&text, 0, VALID_SCHEMA.find("person").unwrap() as u32);
    assert_eq!(refs.len(), 2);
}

#[test]
fn document_symbols_lists_schema_labels() {
    let syms = document_symbols(VALID_SCHEMA);
    let names: Vec<&str> = syms.iter().map(|s| s.name.as_str()).collect();
    assert!(names.contains(&"person"));
    assert!(names.contains(&"name"));
}

const DOC_SCHEMA: &str = "define\n  attribute accommodationCategory @doc(\"Category of an [[Accommodation]].\"), value string;\n  entity Accommodation @doc(\"An accommodation with a \\\"quoted\\\" name.\"), sub Thing,\n    owns accommodationCategory;";

#[test]
fn hover_extracts_doc_annotation_text() {
    let h = hover(DOC_SCHEMA, 1, 15).expect("hover");
    let value = match h.contents {
        lsp_types::HoverContents::Markup(m) => m.value,
        _ => panic!("expected markup"),
    };
    assert!(value.contains("Category of an [[Accommodation]]."), "{value}");
    assert!(!value.contains("@doc(\""), "{value}");

    let h2 = hover(DOC_SCHEMA, 2, 12).expect("entity hover");
    let value2 = match h2.contents {
        lsp_types::HoverContents::Markup(m) => m.value,
        _ => panic!("expected markup"),
    };
    assert!(value2.contains("An accommodation with a \"quoted\" name."), "{value2}");
}

#[test]
fn completions_include_docs() {
    let items = completions(DOC_SCHEMA);
    let item = items.iter().find(|i| i.label == "Accommodation").expect("label completion");
    let doc = match item.documentation.as_ref().expect("documentation") {
        lsp_types::Documentation::String(s) => s.clone(),
        lsp_types::Documentation::MarkupContent(m) => m.value.clone(),
    };
    assert!(doc.contains("An accommodation with a"), "{doc}");
}

#[test]
fn comments_are_not_symbols() {
    let syms = document_symbols("# entity fake\n");
    assert!(syms.is_empty());
}

const ROLE_SCHEMA: &str = "define\n  relation employment @doc(\"An employment relation.\"),\n    relates employee @doc(\"The employee role.\"),\n    relates employer;";

#[test]
fn keywords_do_not_get_hover() {
    assert!(hover("define entity person;", 0, 2).is_none());
}

#[test]
fn roles_are_symbols_with_docs() {
    let syms = document_symbols(ROLE_SCHEMA);
    let names: Vec<&str> = syms.iter().map(|s| s.name.as_str()).collect();
    assert!(names.contains(&"employment"));
    assert!(names.contains(&"employee"));
    assert!(names.contains(&"employer"), "{names:?}");

    let h = hover(ROLE_SCHEMA, 2, 14).expect("role hover");
    let value = match h.contents {
        lsp_types::HoverContents::Markup(m) => m.value,
        _ => panic!("expected markup"),
    };
    assert!(value.contains("The employee role."), "{value}");
}

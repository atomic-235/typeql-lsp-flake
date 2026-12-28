use std::sync::OnceLock;

use lsp_types::{
    CompletionItem, CompletionItemKind, Diagnostic, DiagnosticSeverity, Documentation, DocumentSymbol,
    Hover, HoverContents, Location, MarkupContent, MarkupKind, Position, Range, SymbolKind,
};
use regex::Regex;
use typeql::common::{Span, error::TypeQLError};
use typeql::query::QueryStructure;
use typeql::schema::definable::Definable;
use typeql::schema::definable::type_::CapabilityBase;
use typeql::{Annotation, Query, TypeRef, TypeRefAny};

const KEYWORDS: &[&str] = &[
    "with", "given", "match", "fetch", "update", "define", "undefine", "redefine", "insert", "put",
    "delete", "end", "entity", "relation", "attribute", "role", "asc", "desc", "struct", "fun",
    "return", "alias", "sub", "owns", "as", "plays", "relates", "iid", "isa", "links", "has", "is",
    "or", "not", "try", "in", "true", "false", "of", "from", "first", "last",
];

const ANNOTATIONS: &[&str] = &[
    "abstract", "card", "cascade", "distinct", "doc", "independent", "key", "meta", "range", "regex",
    "subkey", "unique", "values",
];

const VALUE_TYPES: &[&str] = &[
    "boolean", "date", "datetime", "datetime-tz", "decimal", "double", "duration", "integer", "long",
    "string",
];

struct LabelDef {
    name: String,
    kind: &'static str,
    range: Range,
    snippet: String,
    doc: Option<String>,
}

impl LabelDef {
    fn symbol_kind(&self) -> SymbolKind {
        match self.kind {
            "entity" => SymbolKind::CLASS,
            "relation" => SymbolKind::STRUCT,
            "attribute" => SymbolKind::FIELD,
            "role" => SymbolKind::PROPERTY,
            "struct" => SymbolKind::OBJECT,
            "fun" => SymbolKind::FUNCTION,
            _ => SymbolKind::VARIABLE,
        }
    }
}

fn is_word_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_' || c == '-' || c == '@'
}

fn line_starts(text: &str) -> Vec<usize> {
    let mut starts = vec![0];
    for (i, b) in text.bytes().enumerate() {
        if b == b'\n' {
            starts.push(i + 1);
        }
    }
    starts
}

fn line_text<'a>(text: &'a str, line: u32) -> &'a str {
    text.split('\n').nth(line as usize).unwrap_or("")
}

fn offset_to_position(text: &str, offset: usize) -> Position {
    let starts = line_starts(text);
    let line = match starts.binary_search(&offset) {
        Ok(line) => line,
        Err(next) => next.saturating_sub(1),
    };
    let start = starts[line];
    let end = starts.get(line + 1).copied().unwrap_or(text.len());
    let byte_end = offset.min(end.max(start));
    let col = text[start..byte_end].chars().count() as u32;
    Position { line: line as u32, character: col }
}

fn position_to_offset(text: &str, pos: Position) -> usize {
    let starts = line_starts(text);
    let Some(&start) = starts.get(pos.line as usize) else {
        return text.len();
    };
    let end = starts.get(pos.line as usize + 1).copied().unwrap_or(text.len());
    let line = &text[start..end];
    let mut chars = pos.character as usize;
    for (idx, ch) in line.char_indices() {
        if chars == 0 {
            return start + idx;
        }
        if ch == '\n' {
            return start + idx;
        }
        chars -= 1;
    }
    start + line.trim_end_matches('\n').len()
}

fn range_for_offset(text: &str, start: usize, end: usize) -> Range {
    Range { start: offset_to_position(text, start), end: offset_to_position(text, end) }
}

fn decode_doc_literal(raw: &str) -> String {
    let raw = raw.trim();
    let inner = raw.strip_prefix('"').and_then(|s| s.strip_suffix('"')).unwrap_or(raw);
    let mut out = String::new();
    let mut chars = inner.chars();
    while let Some(ch) = chars.next() {
        match ch {
            '\\' => match chars.next() {
                Some('n') => out.push('\n'),
                Some('t') => out.push('\t'),
                Some('r') => out.push('\r'),
                Some('"') => out.push('"'),
                Some('\\') => out.push('\\'),
                Some(other) => {
                    out.push('\\');
                    out.push(other);
                }
                None => break,
            },
            other => out.push(other),
        }
    }
    out
}

fn doc_from_annotations(annotations: &[Annotation]) -> Option<String> {
    annotations.iter().find_map(|a| match a {
        Annotation::Doc(doc) => Some(decode_doc_literal(&doc.doc.value)),
        _ => None,
    })
}

fn span_to_range(text: &str, span: Span) -> Range {
    let start = span.begin_offset.min(text.len());
    let end = span.end_offset.min(text.len()).max(start);
    range_for_offset(text, start, end)
}

fn type_ref_any_label(reference: &TypeRefAny) -> Option<&typeql::Label> {
    let inner = match reference {
        TypeRefAny::Type(inner) => inner,
        TypeRefAny::List(list) => &list.inner,
    };
    match inner {
        TypeRef::Label(label) => Some(label),
        TypeRef::Scoped(scoped) => Some(&scoped.name),
        TypeRef::Variable(_) => None,
    }
}

fn push_label(
    text: &str,
    out: &mut Vec<LabelDef>,
    name: String,
    span: Option<Span>,
    kind: &'static str,
    doc: Option<String>,
) {
    let Some(span) = span else { return };
    let range = span_to_range(text, span);
    let snippet = line_text(text, range.start.line).trim().to_string();
    out.push(LabelDef { name, kind, range, snippet, doc });
}

fn labels_from_query(text: &str, query: &Query, out: &mut Vec<LabelDef>) {
    let QueryStructure::Schema(schema) = &query.structure else {
        return;
    };
    let definables = match schema {
        typeql::query::schema::SchemaQuery::Define(define) => &define.definables,
        typeql::query::schema::SchemaQuery::Redefine(redefine) => &redefine.definables,
        typeql::query::schema::SchemaQuery::Undefine(_) => return,
    };
    for definable in definables {
        match definable {
            Definable::TypeDeclaration(type_) => {
                let span = type_.label.span.or(type_.label.ident.span);
                let kind = type_.kind.map(|k| k.as_str()).unwrap_or("type");
                push_label(
                    text,
                    out,
                    type_.label.ident.as_str_unchecked().to_string(),
                    span,
                    kind,
                    doc_from_annotations(&type_.annotations),
                );
                for capability in &type_.capabilities {
                    if let CapabilityBase::Relates(relates) = &capability.base {
                        if let Some(label) = type_ref_any_label(&relates.related) {
                            push_label(
                                text,
                                out,
                                label.ident.as_str_unchecked().to_string(),
                                label.span.or(label.ident.span),
                                "role",
                                doc_from_annotations(&capability.annotations),
                            );
                        }
                    }
                }
            }
            Definable::Function(function) => {
                let span = function.signature.ident.span.or(function.signature.span).or(function.span);
                push_label(
                    text,
                    out,
                    function.signature.ident.as_str_unchecked().to_string(),
                    span,
                    "fun",
                    doc_from_annotations(&function.annotations),
                );
            }
            Definable::Struct(struct_) => {
                let span = struct_.ident.span.or(struct_.span);
                push_label(
                    text,
                    out,
                    struct_.ident.as_str_unchecked().to_string(),
                    span,
                    "struct",
                    doc_from_annotations(&struct_.annotations),
                );
            }
            Definable::TypeRename(rename) => {
                let span = rename.to.span.or(rename.to.ident.span).or(rename.span);
                let kind = rename.kind.map(|k| k.as_str()).unwrap_or("type");
                push_label(text, out, rename.to.ident.as_str_unchecked().to_string(), span, kind, None);
            }
            Definable::RoleTypeRename(rename) => {
                let span = rename.to.span.or(rename.to.ident.span).or(rename.span);
                push_label(text, out, rename.to.ident.as_str_unchecked().to_string(), span, "role", None);
            }
        }
    }
}

fn extract_doc_after(text: &str, start: usize) -> Option<String> {
    // Fallback for buffers that do not parse: scan to statement end, respecting strings.
    let bytes = text.as_bytes();
    let mut i = start;
    let mut quote: Option<u8> = None;
    let mut escaped = false;
    let mut end = text.len();
    while i < bytes.len() {
        let b = bytes[i];
        if let Some(q) = quote {
            if escaped {
                escaped = false;
            } else if b == b'\\' {
                escaped = true;
            } else if b == q {
                quote = None;
            }
        } else if b == b'"' || b == b'\'' {
            quote = Some(b);
        } else if b == b';' {
            end = i;
            break;
        }
        i += 1;
    }
    let segment = &text[start..end];
    let doc_pos = segment.find("@doc")?;
    let mut rest = &segment[doc_pos + 4..];
    rest = rest.trim_start().strip_prefix('(')?.trim_start().strip_prefix('"')?;
    let mut raw = String::new();
    let mut chars = rest.chars();
    while let Some(ch) = chars.next() {
        match ch {
            '"' => return Some(decode_doc_literal(&format!("\"{raw}\""))),
            '\\' => {
                raw.push('\\');
                if let Some(next) = chars.next() {
                    raw.push(next);
                }
            }
            other => raw.push(other),
        }
    }
    None
}

fn label_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"(?m)\b(entity|relation|attribute|role|struct|fun)\s+([A-Za-z_][A-Za-z0-9_-]*)")
            .expect("valid label regex")
    })
}

fn fallback_labels(text: &str) -> Vec<LabelDef> {
    let mut seen = std::collections::HashSet::new();
    let mut out = Vec::new();
    for caps in label_regex().captures_iter(text) {
        let Some(kind_m) = caps.get(1) else { continue };
        let Some(name_m) = caps.get(2) else { continue };
        let line_start = text[..kind_m.start()].rfind('\n').map(|p| p + 1).unwrap_or(0);
        if text[line_start..kind_m.start()].contains('#') {
            continue;
        }
        let name = name_m.as_str().to_string();
        if !seen.insert(name.clone()) {
            continue;
        }
        let range = range_for_offset(text, name_m.start(), name_m.end());
        let kind = match kind_m.as_str() {
            "entity" => "entity",
            "relation" => "relation",
            "attribute" => "attribute",
            "role" => "role",
            "struct" => "struct",
            "fun" => "fun",
            _ => "label",
        };
        let snippet = line_text(text, range.start.line).trim().to_string();
        let doc = extract_doc_after(text, name_m.end());
        out.push(LabelDef { name, kind, range, snippet, doc });
    }
    out
}

fn labels(text: &str) -> Vec<LabelDef> {
    let mut out = Vec::new();
    match typeql::parse_queries(text) {
        Ok(queries) => {
            for query in &queries {
                labels_from_query(text, query, &mut out);
            }
            let mut seen = std::collections::HashSet::new();
            out.retain(|l| seen.insert(l.name.clone()));
        }
        Err(_) => {
            out = fallback_labels(text);
        }
    }
    out.sort_by_key(|l| (l.range.start.line, l.range.start.character));
    out
}

fn word_at(text: &str, line: u32, character: u32) -> Option<(String, Range)> {
    let mut offset = position_to_offset(text, Position { line, character });
    if offset > text.len() {
        return None;
    }
    let at_word = text[offset..].chars().next().is_some_and(is_word_char);
    if !at_word {
        if offset > 0 {
            let prev = text[..offset].chars().next_back();
            if prev.is_some_and(is_word_char) {
                offset = text[..offset].chars().next_back().map(|c| offset - c.len_utf8())?;
            } else {
                return None;
            }
        } else {
            return None;
        }
    }
    let mut start = offset;
    while start > 0 {
        let Some(prev) = text[..start].chars().next_back() else { break };
        if is_word_char(prev) {
            start -= prev.len_utf8();
        } else {
            break;
        }
    }
    let mut end = offset;
    while end < text.len() {
        let Some(next) = text[end..].chars().next() else { break };
        if is_word_char(next) {
            end += next.len_utf8();
        } else {
            break;
        }
    }
    if start == end {
        return None;
    }
    let word = text[start..end].to_string();
    Some((word, range_for_offset(text, start, end)))
}

pub fn diagnostics(text: &str) -> Vec<Diagnostic> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return Vec::new();
    }
    match typeql::parse_queries(text) {
        Ok(_) => Vec::new(),
        Err(err) => err
            .errors()
            .iter()
            .map(|e| {
                let (line, col, message) = match e {
                    TypeQLError::SyntaxErrorDetailed {
                        error_line_nr, error_col, parser_error, ..
                    } => ((*error_line_nr).saturating_sub(1) as u32, *error_col as u32, parser_error.clone()),
                    other => (0, 0, other.message()),
                };
                let line_len = line_text(text, line).chars().count() as u32;
                let end_col = if col < line_len { col + 1 } else { col };
                Diagnostic {
                    range: Range {
                        start: Position { line, character: col },
                        end: Position { line, character: end_col },
                    },
                    severity: Some(DiagnosticSeverity::ERROR),
                    source: Some("typeql".to_string()),
                    message,
                    ..Default::default()
                }
            })
            .collect(),
    }
}

pub fn completions(text: &str) -> Vec<CompletionItem> {
    let mut items = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for l in labels(text) {
        if seen.insert(l.name.clone()) {
            items.push(CompletionItem {
                label: l.name,
                kind: Some(CompletionItemKind::CLASS),
                detail: Some(format!("{} (schema)", l.kind)),
                documentation: l.doc.map(|doc| {
                    Documentation::MarkupContent(MarkupContent { kind: MarkupKind::Markdown, value: doc })
                }),
                ..Default::default()
            });
        }
    }
    let mut push = |label: &str, kind: CompletionItemKind, detail: &str| {
        if seen.insert(label.to_string()) {
            items.push(CompletionItem {
                label: label.to_string(),
                kind: Some(kind),
                detail: Some(detail.to_string()),
                ..Default::default()
            });
        }
    };
    for kw in KEYWORDS {
        push(kw, CompletionItemKind::KEYWORD, "TypeQL keyword");
    }
    for ann in ANNOTATIONS {
        push(&format!("@{ann}"), CompletionItemKind::PROPERTY, "TypeQL annotation");
    }
    for ty in VALUE_TYPES {
        push(ty, CompletionItemKind::TYPE_PARAMETER, "TypeQL value type");
    }
    items
}

pub fn hover(text: &str, line: u32, character: u32) -> Option<Hover> {
    let (word, range) = word_at(text, line, character)?;
    let value = if let Some(def) = labels(text).into_iter().find(|l| l.name == word) {
        let mut value = format!("**{}** ({})", def.name, def.kind);
        if let Some(doc) = def.doc {
            value.push_str("\n\n");
            value.push_str(&doc);
        } else {
            value.push_str(&format!("\n\n```typeql\n{}\n```", def.snippet));
        }
        value
    } else {
        return None;
    };
    Some(Hover {
        contents: HoverContents::Markup(MarkupContent { kind: MarkupKind::Markdown, value }),
        range: Some(range),
    })
}

pub fn definition_range(text: &str, line: u32, character: u32) -> Option<Range> {
    let (word, _) = word_at(text, line, character)?;
    labels(text).into_iter().find(|l| l.name == word).map(|l| l.range).or_else(|| {
        // Also jump between local variable references? No: only schema labels for now.
        None
    })
}

pub fn definition_location(text: &str, uri: &lsp_types::Url, line: u32, character: u32) -> Option<Location> {
    definition_range(text, line, character).map(|range| Location { uri: uri.clone(), range })
}

pub fn references_ranges(text: &str, line: u32, character: u32) -> Vec<Range> {
    let Some((word, _)) = word_at(text, line, character) else {
        return Vec::new();
    };
    let re = Regex::new(&format!(r"(^|[^\w@-])({})($|[^\w@-])", regex::escape(&word)));
    let Ok(re) = re else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for caps in re.captures_iter(text) {
        let Some(m) = caps.get(2) else { continue };
        out.push(range_for_offset(text, m.start(), m.end()));
    }
    out
}

pub fn references_locations(
    text: &str,
    uri: &lsp_types::Url,
    line: u32,
    character: u32,
) -> Vec<Location> {
    references_ranges(text, line, character)
        .into_iter()
        .map(|range| Location { uri: uri.clone(), range })
        .collect()
}

#[allow(deprecated)]
pub fn document_symbols(text: &str) -> Vec<DocumentSymbol> {
    labels(text)
        .into_iter()
        .map(|l| {
            let kind = l.symbol_kind();
            DocumentSymbol {
                name: l.name,
                detail: Some(l.kind.to_string()),
                kind,
                tags: None,
                deprecated: None,
                range: l.range,
                selection_range: l.range,
                children: None,
            }
        })
        .collect()
}

//! Three-way syntax merge. Trees identify independently movable declarations.
//! Every byte in the result comes from one of the three source buffers.
use crate::{Encoding, BOM, UTF_8};
use std::{
    collections::{HashMap, HashSet},
    path::Path,
};
use tree_sitter::{Language, Node, Parser};

#[cfg(compact_grammars)]
include!(concat!(env!("OUT_DIR"), "/languages.rs"));

macro_rules! grammar {
    ($name:ident, $fallback:expr) => {{
        #[cfg(compact_grammars)]
        {
            $name()
        }
        #[cfg(not(compact_grammars))]
        {
            $fallback.into()
        }
    }};
}

fn language(path: &str) -> Option<Language> {
    let ext = Path::new(path).extension()?.to_str()?.to_ascii_lowercase();
    Some(match ext.as_str() {
        "c" | "h" => grammar!(c, tree_sitter_c::LANGUAGE),
        "cc" | "cpp" | "cxx" | "hh" | "hpp" | "hxx" => grammar!(cpp, tree_sitter_cpp::LANGUAGE),
        "java" => grammar!(java, tree_sitter_java::LANGUAGE),
        "rs" => grammar!(rust, tree_sitter_rust::LANGUAGE),
        "ts" | "cts" | "mts" => grammar!(typescript, tree_sitter_typescript::LANGUAGE_TYPESCRIPT),
        "tsx" => grammar!(tsx, tree_sitter_typescript::LANGUAGE_TSX),
        "js" | "jsx" | "mjs" | "cjs" => grammar!(javascript, tree_sitter_javascript::LANGUAGE),
        "py" => grammar!(python, tree_sitter_python::LANGUAGE),
        "json" => grammar!(json, tree_sitter_json::LANGUAGE),
        _ => return None,
    })
}

struct Source<'a> {
    raw: &'a [u8],
    text: String,
    // UTF-8 code point boundaries in the parser input to original byte offsets.
    offsets: Option<Vec<usize>>,
}

impl<'a> Source<'a> {
    fn new(raw: &'a [u8], codec: &'static Encoding) -> Option<Self> {
        if codec == UTF_8 {
            return Some(Self {
                raw,
                text: std::str::from_utf8(raw).ok()?.into(),
                offsets: None,
            });
        }
        let mut text = String::with_capacity(raw.len());
        let mut offsets = vec![0];
        let mut pos = 0;
        while pos < raw.len() {
            let (width, ch) = (1..=(raw.len() - pos).min(4)).find_map(|width| {
                codec
                    .decode_without_bom_handling_and_without_replacement(&raw[pos..pos + width])
                    .map(|s| (width, s))
            })?;
            text.push_str(&ch);
            offsets.resize(text.len(), pos);
            pos += width;
            offsets.push(pos);
        }
        Some(Self {
            raw,
            text,
            offsets: Some(offsets),
        })
    }

    fn offset(&self, byte: usize) -> usize {
        self.offsets.as_ref().map_or(byte, |offsets| offsets[byte])
    }

    fn bytes(&self, node: Node<'_>) -> &'a [u8] {
        &self.raw[self.offset(node.start_byte())..self.offset(node.end_byte())]
    }
}

fn pick<'a, T: PartialEq + ?Sized>(base: &'a T, ours: &'a T, theirs: &'a T) -> Option<&'a T> {
    if ours == theirs || theirs == base {
        Some(ours)
    } else if ours == base {
        Some(theirs)
    } else {
        None
    }
}

struct Part<'a> {
    key: Vec<u8>,
    independent: bool,
    bindings: Vec<Vec<u8>>,
    before: &'a [u8],
    bytes: &'a [u8],
    after: &'a [u8],
    members: Option<Group<'a>>,
}

struct Group<'a> {
    prefix: &'a [u8],
    parts: Vec<Part<'a>>,
    suffix: &'a [u8],
}

fn identifier(node: Node<'_>) -> Option<Node<'_>> {
    match node.kind() {
        "identifier" | "field_identifier" | "type_identifier" | "property_identifier" => Some(node),
        _ => node
            .child_by_field_name("name")
            .or_else(|| node.child_by_field_name("declarator").and_then(identifier)),
    }
}

fn import_bindings(src: &Source, node: Node, names: &mut Vec<Vec<u8>>) -> Option<()> {
    match node.kind() {
        "identifier" | "type_identifier" => names.push(src.bytes(node).to_vec()),
        "scoped_identifier" => {
            return import_bindings(src, node.child_by_field_name("name")?, names)
        }
        "import_specifier" | "use_as_clause" => {
            return import_bindings(
                src,
                node.child_by_field_name("alias")
                    .or_else(|| node.child_by_field_name("name"))?,
                names,
            )
        }
        "namespace_import" => {
            return import_bindings(
                src,
                node.named_child(node.named_child_count().checked_sub(1)? as u32)?,
                names,
            )
        }
        "scoped_use_list" => return import_bindings(src, node.child_by_field_name("list")?, names),
        "named_imports" | "import_clause" | "use_list" => {
            let mut c = node.walk();
            for child in node.named_children(&mut c) {
                import_bindings(src, child, names)?;
            }
        }
        _ => return None,
    }
    Some(())
}

fn identity(src: &Source, node: Node) -> (Vec<u8>, bool, Vec<Vec<u8>>) {
    let kind = node.kind();
    let mut key = Vec::new();
    let mut bindings = Vec::new();
    let import = matches!(
        kind,
        "preproc_include" | "import_declaration" | "import_statement" | "use_declaration"
    );
    let named_import = match kind {
        "preproc_include" => node
            .child_by_field_name("path")
            .is_some_and(|p| matches!(p.kind(), "system_lib_string" | "string_literal")),
        "import_statement" => {
            let mut cur = node.walk();
            let clause = node
                .named_children(&mut cur)
                .find(|n| n.kind() == "import_clause");
            clause.is_some_and(|n| import_bindings(src, n, &mut bindings).is_some())
                && !bindings.is_empty()
        }
        "import_declaration" => {
            let mut cur = node.walk();
            let id = node.named_children(&mut cur).next();
            node.named_child_count() == 1
                && id.is_some_and(|n| import_bindings(src, n, &mut bindings).is_some())
        }
        "use_declaration" => {
            node.child_by_field_name("argument")
                .is_some_and(|n| import_bindings(src, n, &mut bindings).is_some())
                && !bindings.is_empty()
        }
        _ => false,
    };
    let name = match kind {
        _ if named_import => Some(src.bytes(node).trim_ascii()),
        "lexical_declaration" | "variable_declaration" if node.named_child_count() == 1 => node
            .named_child(0)
            .and_then(identifier)
            .map(|n| src.bytes(n)),
        "function_definition"
        | "function_declaration"
        | "function_item"
        | "method_declaration"
        | "method_definition"
        | "constructor_declaration"
        | "class_declaration"
        | "class_definition"
        | "class_specifier"
        | "struct_specifier"
        | "struct_item"
        | "impl_item"
        | "mod_item"
        | "enum_item"
        | "interface_declaration"
        | "type_alias_declaration"
        | "field_declaration"
        | "declaration"
        | "const_item"
        | "static_item"
        | "type_item"
        | "enum_declaration"
        | "enum_specifier"
        | "record_declaration"
        | "namespace_definition"
        | "enumerator"
        | "enum_variant"
        | "enum_constant"
        | "enum_assignment" => identifier(node)
            .or_else(|| {
                node.child_by_field_name("type")
                    .filter(|_| kind == "impl_item")
            })
            .map(|n| src.bytes(n)),
        "pair" => node
            .child_by_field_name("key")
            .filter(|n| !src.bytes(*n).contains(&b'\\'))
            .map(|n| src.bytes(n)),
        "export_statement" => {
            if let Some(child) = node.child_by_field_name("declaration") {
                return identity(src, child);
            }
            None
        }
        _ => None,
    };
    key.extend_from_slice(kind.as_bytes());
    key.push(0);
    key.extend_from_slice(name.unwrap_or(src.bytes(node)));
    if !import {
        if matches!(kind, "declaration" | "field_declaration") {
            let mut cursor = node.walk();
            for declarator in node.children_by_field_name("declarator", &mut cursor) {
                if let Some(id) = identifier(declarator) {
                    bindings.push(src.bytes(id).to_vec());
                }
            }
        }
        if bindings.is_empty() {
            if let Some(n) = name {
                bindings.push(n.to_vec());
            }
        }
    }
    (key, name.is_some(), bindings)
}

fn member_body(node: Node<'_>) -> Option<Node<'_>> {
    let owner = if node.kind() == "export_statement" {
        node.child_by_field_name("declaration")?
    } else {
        node
    };
    if owner.kind() == "pair" {
        return owner
            .child_by_field_name("value")
            .filter(|n| n.kind() == "object");
    }
    if !matches!(
        owner.kind(),
        "class_declaration"
            | "class_definition"
            | "class_specifier"
            | "impl_item"
            | "mod_item"
            | "namespace_definition"
            | "interface_declaration"
            | "record_declaration"
            | "struct_specifier"
            | "struct_item"
            | "enum_item"
            | "enum_specifier"
            | "enum_declaration"
    ) {
        return None;
    }
    owner.child_by_field_name("body")
}

fn group<'a>(src: &Source<'a>, container: Node, start: usize, end: usize) -> Option<Group<'a>> {
    let comma = matches!(
        container.kind(),
        "object" | "enum_body" | "enum_variant_list" | "enumerator_list"
    ) || (container.kind() == "field_declaration_list"
        && container
            .children(&mut container.walk())
            .any(|n| n.kind() == ","));
    let mut cursor = container.walk();
    let children: Vec<_> = container.named_children(&mut cursor).collect();
    // Keep delimiters outside the movable sibling spans.
    let first = container.child(0);
    let last = container.child(container.child_count().saturating_sub(1) as u32);
    let left = first.filter(|n| n.kind() == "{").map_or_else(
        || {
            if container.kind() == "block" {
                src.offset(container.start_byte())
            } else {
                start
            }
        },
        |n| src.offset(n.end_byte()),
    );
    let right = last
        .filter(|n| n.kind() == "}")
        .map_or(end, |n| src.offset(n.start_byte()));
    let mut parts = Vec::new();
    let mut seen = HashSet::new();
    let mut begin = left;
    for (i, node) in children.iter().copied().enumerate() {
        let a = src.offset(node.start_byte());
        let b = src.offset(node.end_byte());
        let next = children
            .get(i + 1)
            .map_or(right, |n| src.offset(n.start_byte()));
        let semicolon = matches!(
            node.kind(),
            "enum_specifier" | "struct_specifier" | "class_specifier"
        ) && src.raw.get(b) == Some(&b';');
        let body_end = b + usize::from(semicolon);
        let gap = src.raw.get(body_end..next)?;
        let trivia = |s: &[u8]| {
            s.iter()
                .all(|c| c.is_ascii_whitespace() || (comma && *c == b','))
        };
        if !trivia(gap) || !trivia(src.raw.get(begin..a)?) {
            return None;
        }
        let stop = if comma {
            body_end
        } else if i + 1 == children.len() {
            right
        } else {
            body_end
                + gap
                    .iter()
                    .position(|c| *c == b'\n')
                    .map_or(0, |pos| pos + 1)
        };
        let (key, mut independent, bindings) = identity(src, node);
        // Adding/removing implicit enum ordinals can renumber the other side's members.
        if matches!(node.kind(), "enumerator" | "enum_variant" | "enum_constant")
            && node.child_by_field_name("value").is_none()
        {
            independent = false;
        }
        if !seen.insert(key.clone()) {
            return None;
        }
        let members = member_body(node).and_then(|body| group(src, body, a, b));
        parts.push(Part {
            key,
            independent,
            bindings,
            before: &src.raw[begin..a],
            bytes: &src.raw[a..b],
            after: &src.raw[b..stop],
            members,
        });
        begin = stop;
    }
    Some(Group {
        prefix: &src.raw[start..left],
        parts,
        suffix: &src.raw[begin..end],
    })
}

fn append(out: &mut Vec<u8>, part: &Part) {
    out.extend_from_slice(part.before);
    out.extend_from_slice(part.bytes);
    out.extend_from_slice(part.after);
}

fn ordered_additions<'a>(
    ours: &[&'a Part<'a>],
    theirs: &[&'a Part<'a>],
) -> Option<Vec<&'a Part<'a>>> {
    let left: HashSet<_> = ours.iter().map(|p| &p.key).collect();
    let mut merged = Vec::new();
    let mut next = 0;
    for &p in ours {
        if let Some(i) = theirs.iter().position(|t| t.key == p.key) {
            if i < next
                || theirs[i].bytes != p.bytes
                || theirs[next..i].iter().any(|t| left.contains(&t.key))
            {
                return None;
            }
            merged.extend_from_slice(&theirs[next..i]);
            next = i + 1;
        }
        merged.push(p);
    }
    merged.extend_from_slice(&theirs[next..]);
    Some(merged)
}

fn merge_group(
    b: &Group,
    o: &Group,
    t: &Group,
    out: &mut Vec<u8>,
    favor: Option<bool>,
) -> Option<()> {
    out.extend_from_slice(pick(b.prefix, o.prefix, t.prefix)?);
    let keys: HashMap<_, _> = b
        .parts
        .iter()
        .enumerate()
        .map(|(i, p)| (&p.key, i))
        .collect();
    let align = |g: &Group| -> Option<(Vec<Option<usize>>, Vec<Vec<usize>>)> {
        let mut existing = vec![None; b.parts.len()];
        let mut gaps = vec![vec![]; b.parts.len() + 1];
        let mut anchor = 0;
        for (idx, part) in g.parts.iter().enumerate() {
            if let Some(&i) = keys.get(&part.key) {
                if i < anchor {
                    return None;
                }
                existing[i] = Some(idx);
                anchor = i + 1;
            } else {
                if !part.independent {
                    return None;
                }
                gaps[anchor].push(idx);
            }
        }
        Some((existing, gaps))
    };
    let (oi, og) = align(o)?;
    let (ti, tg) = align(t)?;
    let mut added = HashSet::new();
    let mut names = HashSet::new();
    let mut accept_names = |p: &Part| p.bindings.iter().all(|n| names.insert(n.clone()));
    for i in 0..=b.parts.len() {
        let left: Vec<_> = og[i].iter().map(|&k| &o.parts[k]).collect();
        let right: Vec<_> = tg[i].iter().map(|&k| &t.parts[k]).collect();
        for p in ordered_additions(&left, &right)? {
            if !added.insert(p.key.clone()) || !accept_names(p) {
                return None;
            }
            append(out, p);
        }
        let Some(base) = b.parts.get(i) else { break };
        match (oi[i].map(|k| &o.parts[k]), ti[i].map(|k| &t.parts[k])) {
            (Some(ours), Some(theirs)) => {
                if base.bindings != ours.bindings
                    || base.bindings != theirs.bindings
                    || !accept_names(base)
                {
                    return None;
                }
                out.extend_from_slice(pick(base.before, ours.before, theirs.before)?);
                if let Some(value) = pick(base.bytes, ours.bytes, theirs.bytes) {
                    out.extend_from_slice(value);
                } else {
                    let start = out.len();
                    let nested = base
                        .members
                        .as_ref()
                        .zip(ours.members.as_ref())
                        .zip(theirs.members.as_ref())
                        .and_then(|((b, o), t)| merge_group(b, o, t, out, favor));
                    if nested.is_none() {
                        out.truncate(start);
                        out.extend_from_slice(if favor? { ours.bytes } else { theirs.bytes });
                    }
                }
                out.extend_from_slice(pick(base.after, ours.after, theirs.after)?);
            }
            (None, None) => {
                if !base.independent
                    || (og.iter().any(|v| !v.is_empty()) && tg.iter().any(|v| !v.is_empty()))
                {
                    return None;
                }
            }
            (Some(rem), None) | (None, Some(rem)) => {
                if !base.independent || rem.bytes != base.bytes {
                    return None;
                }
            }
        }
    }
    out.extend_from_slice(pick(b.suffix, o.suffix, t.suffix)?);
    Some(())
}

fn same_tokens(a: &Source, first: Node, b: &Source, second: Node) -> bool {
    let mut left = first.walk();
    let mut right = second.walk();
    loop {
        let (x, y) = (left.node(), right.node());
        if x.kind_id() != y.kind_id()
            || x.child_count() != y.child_count()
            || (x.child_count() == 0 && a.bytes(x) != b.bytes(y))
        {
            return false;
        }
        if left.goto_first_child() {
            right.goto_first_child();
            continue;
        }
        loop {
            if left.goto_next_sibling() {
                right.goto_next_sibling();
                break;
            }
            if !left.goto_parent() {
                return true;
            }
            right.goto_parent();
        }
    }
}

/// Returns a candidate only if all inputs and the synthesized result parse cleanly.
pub fn magic_wand(
    path: &str,
    base: &[u8],
    ours: &[u8],
    theirs: &[u8],
    codec: &'static Encoding,
) -> Option<Vec<u8>> {
    provisional(path, base, ours, theirs, codec, None)
}

/// For a partial preview the caller validates both alternatives and restores the original
/// marker block at every byte where they disagree. A favored alternative cannot be staged.
pub fn provisional(
    path: &str,
    base: &[u8],
    ours: &[u8],
    theirs: &[u8],
    codec: &'static Encoding,
    favor: Option<bool>,
) -> Option<Vec<u8>> {
    let mut parser = Parser::new();
    parser.set_language(&language(path)?).ok()?;
    let bom = |raw: &[u8]| raw.starts_with(BOM);
    let use_bom = *pick(&bom(base), &bom(ours), &bom(theirs))?;
    let mut sources = Vec::new();
    let mut trees = Vec::new();
    for raw in [base, ours, theirs] {
        let source = Source::new(raw.strip_prefix(BOM).unwrap_or(raw), codec)?;
        let tree = parser.parse(&source.text, None)?;
        if tree.root_node().has_error() {
            return None;
        }
        sources.push(source);
        trees.push(tree);
    }
    let mut result = Vec::new();
    if let Some(raw) = pick(sources[0].raw, sources[1].raw, sources[2].raw) {
        result.extend_from_slice(raw);
    } else {
        let roots: Vec<_> = trees.iter().map(|t| t.root_node()).collect();
        let equal_tokens =
            |a: usize, b: usize| same_tokens(&sources[a], roots[a], &sources[b], roots[b]);
        if equal_tokens(0, 1) {
            result.extend_from_slice(sources[2].raw);
        } else if equal_tokens(0, 2) || equal_tokens(1, 2) {
            result.extend_from_slice(sources[1].raw);
        } else {
            let groups: Option<Vec<_>> = sources
                .iter()
                .zip(roots)
                .map(|(s, r)| {
                    let scope = if r.kind() == "document"
                        && r.named_child_count() == 1
                        && r.named_child(0)?.kind() == "object"
                    {
                        r.named_child(0)?
                    } else {
                        r
                    };
                    group(s, scope, 0, s.raw.len())
                })
                .collect();
            let groups = groups?;
            merge_group(&groups[0], &groups[1], &groups[2], &mut result, favor)?;
        }
    }
    let source = Source::new(&result, codec)?;
    if parser.parse(&source.text, None)?.root_node().has_error() {
        return None;
    }
    if use_bom {
        result.splice(..0, BOM.iter().copied());
    }
    Some(result)
}

/// Use the same grammar selection and declarator rules as the merge engine.
pub fn declarations(path: &str, text: &str) -> Vec<(String, usize, usize)> {
    let mut result = Vec::new();
    let mut parser = Parser::new();
    let Some(grammar) = language(path) else {
        return result;
    };
    if parser.set_language(&grammar).is_err() {
        return result;
    }
    let Some(tree) = parser.parse(text, None) else {
        return result;
    };
    let mut cursor = tree.walk();
    loop {
        let node = cursor.node();
        let declaration = match node.kind() {
            "function_definition"
            | "function_declaration"
            | "method_definition"
            | "method_declaration"
            | "constructor_declaration"
            | "function_item"
            | "struct_item"
            | "struct_specifier"
            | "class_specifier"
            | "class_declaration"
            | "class_definition"
            | "generator_function_declaration" => true,
            "pair" if path.ends_with(".json") => true,
            "variable_declarator" | "pair" => node
                .child_by_field_name("value")
                .is_some_and(|v| matches!(v.kind(), "arrow_function" | "function_expression")),
            _ => false,
        };
        if declaration {
            if let Some(name) = identifier(node).or_else(|| node.child_by_field_name("key")) {
                if let Ok(label) = name.utf8_text(text.as_bytes()) {
                    result.push((
                        label.into(),
                        node.start_position().row + 1,
                        node.end_position().row + 1,
                    ));
                }
            }
        }
        if cursor.goto_first_child() {
            continue;
        }
        while !cursor.goto_next_sibling() {
            if !cursor.goto_parent() {
                return result;
            }
        }
    }
}

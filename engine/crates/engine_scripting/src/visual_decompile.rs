//! Reverse transpiler (decompiler) converting Rhai source code into a [`VisualScriptGraph`].
//!
//! Enables live bidirectional authoring in the Visual Script Editor:
//! - Accepts both compiler-emitted Rhai (preserving `// @node:<id>` annotations, `// sequence`
//!   markers, `__vscript_*` temporary bindings, `loop { if !(cond) { break; } }` loops, and
//!   `if ("k" in props) { ... } else { ... }` property reads) and idiomatic hand-written Rhai
//!   (`while`, `for`, `if`/`else if`/`else`, `props.key`, compound assignments `+=`/`-=`/`*=`/`/=`,
//!   local `let` data bindings, vector field access `.x`/`.y`/`.z`, etc.).
//! - Verifies genuine Rhai syntax using the active [`ScriptBackend`] or [`rhai::Engine`] and
//!   validates the reconstructed graph with [`validate_visual_graph`].

use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};

use engine_protocol::{
    VisualDiagnostic, VisualDiagnosticSeverity, VisualEdge, VisualLiteral, VisualNode,
    VisualNodeKind, VisualScriptGraph, VisualVarType, VisualVariable, VISUAL_SCRIPT_GRAPH_VERSION,
};
use rhai::Engine;

use crate::{
    backend::{ScriptBackend, ScriptError},
    diagnostics::parse_error_details,
    rhai_backend::RhaiBackend,
    visual_graph::{is_valid_identifier, is_valid_node_id, validate_visual_graph},
};

/// Result of parsing and decompiling Rhai source code into a [`VisualScriptGraph`].
#[derive(Debug, Clone, PartialEq)]
pub struct DecompiledVisualScript {
    /// `true` when Rhai syntax checking, decompilation, and graph validation succeeded with zero errors.
    pub ok: bool,
    /// Reconstructed visual script graph (may be empty or partial when `ok` is `false`).
    pub graph: VisualScriptGraph,
    /// Mapping from 1-based line numbers in the input Rhai source to [`VisualNode::id`].
    pub line_to_node: BTreeMap<usize, String>,
    /// Syntax, unsupported-construct, and graph validation diagnostics.
    pub diagnostics: Vec<VisualDiagnostic>,
}

/// Decompiles Rhai `source` into a [`VisualScriptGraph`] using the default sandboxed [`RhaiBackend`].
#[must_use]
pub fn decompile_rhai_to_graph(
    source: &str,
    existing_graph: Option<&VisualScriptGraph>,
) -> DecompiledVisualScript {
    let backend = RhaiBackend::default();
    decompile_rhai_to_graph_with_engine(source, existing_graph, backend.engine())
}

/// Decompiles Rhai `source` into a [`VisualScriptGraph`] and verifies syntax with `engine`.
#[must_use]
pub fn decompile_rhai_to_graph_with_engine(
    source: &str,
    existing_graph: Option<&VisualScriptGraph>,
    engine: &Engine,
) -> DecompiledVisualScript {
    decompile_rhai_to_graph_inner(source, existing_graph, |src| {
        engine.compile(src).map(|_| ()).map_err(|parse_err| {
            let (line, column, message) = parse_error_details(&parse_err);
            VisualDiagnostic {
                node_id: None,
                line,
                column,
                severity: VisualDiagnosticSeverity::Error,
                message: format!("Rhai syntax error: {message}"),
                entity_name: None,
                script_path: None,
            }
        })
    })
}

/// Decompiles Rhai `source` into a [`VisualScriptGraph`] and verifies syntax using `backend`.
#[must_use]
pub fn decompile_rhai_to_graph_with_backend(
    source: &str,
    existing_graph: Option<&VisualScriptGraph>,
    backend: &dyn ScriptBackend,
) -> DecompiledVisualScript {
    decompile_rhai_to_graph_inner(source, existing_graph, |src| {
        backend
            .check_syntax("<visual_script>", src)
            .map_err(|err| match err {
                ScriptError::Compile {
                    line,
                    column,
                    node_id,
                    message,
                    ..
                } => VisualDiagnostic {
                    node_id,
                    line,
                    column,
                    severity: VisualDiagnosticSeverity::Error,
                    message: format!("Rhai syntax error: {message}"),
                    entity_name: None,
                    script_path: None,
                },
                other => diag_error_at(None, None, None, other.to_string()),
            })
    })
}

fn decompile_rhai_to_graph_inner(
    source: &str,
    existing_graph: Option<&VisualScriptGraph>,
    check_syntax: impl FnOnce(&str) -> Result<(), VisualDiagnostic>,
) -> DecompiledVisualScript {
    if let Err(diag) = check_syntax(source) {
        return DecompiledVisualScript {
            ok: false,
            graph: VisualScriptGraph::default(),
            line_to_node: BTreeMap::new(),
            diagnostics: vec![diag],
        };
    }

    let lexed = match lex_rhai(source) {
        Ok(lexed) => lexed,
        Err(diag) => {
            return DecompiledVisualScript {
                ok: false,
                graph: VisualScriptGraph::default(),
                line_to_node: BTreeMap::new(),
                diagnostics: vec![diag],
            };
        }
    };

    let mut parser = Parser::new(lexed.tokens);
    let program = parser.parse_program();
    let mut diagnostics = parser.diagnostics;

    let mut lowerer = Lowerer::new(lexed.line_node_tags, existing_graph);
    lowerer.lower_program(&program);
    diagnostics.extend(lowerer.diagnostics);

    let mut graph = lowerer.graph;
    let line_to_node = lowerer.line_to_node;
    let tagged_node_ids = lowerer.tagged_node_ids;
    let node_owner_event = lowerer.node_owner_event;

    if !diagnostics
        .iter()
        .any(|d| d.severity == VisualDiagnosticSeverity::Error)
    {
        let validation_diags = validate_visual_graph(&graph);
        diagnostics.extend(validation_diags);
    }

    let ok = !diagnostics
        .iter()
        .any(|d| d.severity == VisualDiagnosticSeverity::Error);

    layout_visual_graph_internal(
        &mut graph,
        existing_graph,
        &tagged_node_ids,
        &node_owner_event,
    );

    DecompiledVisualScript {
        ok,
        graph,
        line_to_node,
        diagnostics,
    }
}

/// Arranges nodes in `graph` using a deterministic left-to-right swimlane layout, optionally
/// preserving positions for matching nodes in `existing_graph`.
pub fn layout_visual_graph(
    graph: &mut VisualScriptGraph,
    existing_graph: Option<&VisualScriptGraph>,
) {
    let all_ids: HashSet<String> = graph.nodes.iter().map(|n| n.id.clone()).collect();
    layout_visual_graph_internal(graph, existing_graph, &all_ids, &HashMap::new());
}

fn diag_error_at(
    node_id: Option<String>,
    line: Option<u32>,
    column: Option<u32>,
    message: impl Into<String>,
) -> VisualDiagnostic {
    VisualDiagnostic {
        node_id,
        line,
        column,
        severity: VisualDiagnosticSeverity::Error,
        message: message.into(),
        entity_name: None,
        script_path: None,
    }
}

// ---------------------------------------------------------------------------
// Lexer
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq)]
enum TokenKind {
    Ident(String),
    Int(i64),
    Float(f64),
    String(String),
    // Keywords
    Let,
    Const,
    Fn,
    If,
    Else,
    For,
    In,
    While,
    Loop,
    Break,
    Continue,
    Return,
    True,
    False,
    // Operators & punctuation
    DotDotEq,
    DotDot,
    EqEq,
    NotEq,
    Le,
    Ge,
    AndAnd,
    OrOr,
    PlusEq,
    MinusEq,
    StarEq,
    SlashEq,
    Plus,
    Minus,
    Star,
    Slash,
    Percent,
    Lt,
    Gt,
    Bang,
    Eq,
    LParen,
    RParen,
    LBrace,
    RBrace,
    LBracket,
    RBracket,
    Comma,
    Semi,
    Dot,
    Colon,
    /// Special `// sequence` comment marker emitted by the visual graph compiler.
    SequenceMarker { node_id: Option<String> },
    Eof,
}

#[derive(Debug, Clone)]
struct Token {
    kind: TokenKind,
    line: usize,
    col: usize,
}

struct LexedSource {
    tokens: Vec<Token>,
    line_node_tags: HashMap<usize, String>,
}

fn lex_rhai(source: &str) -> Result<LexedSource, VisualDiagnostic> {
    let bytes = source.as_bytes();
    let len = bytes.len();
    let mut i = 0usize;
    let mut line = 1usize;
    let mut col = 1usize;
    let mut tokens = Vec::new();
    let mut line_node_tags = HashMap::new();

    while i < len {
        let ch = bytes[i] as char;

        // Whitespace
        if ch == ' ' || ch == '\t' || ch == '\r' {
            i += 1;
            col += 1;
            continue;
        }
        if ch == '\n' {
            i += 1;
            line += 1;
            col = 1;
            continue;
        }

        // Line comment `// ...`
        if ch == '/' && i + 1 < len && bytes[i + 1] == b'/' {
            let comment_start = i;
            let start_col = col;
            while i < len && bytes[i] != b'\n' {
                i += 1;
                col += 1;
            }
            let comment = &source[comment_start..i];
            let node_tag = extract_node_tag(comment);
            if let Some(ref tag) = node_tag {
                line_node_tags.insert(line, tag.clone());
            }
            let after_slashes = comment[2..].trim_start();
            if after_slashes == "sequence" || after_slashes.starts_with("sequence ") {
                tokens.push(Token {
                    kind: TokenKind::SequenceMarker { node_id: node_tag },
                    line,
                    col: start_col,
                });
            }
            continue;
        }

        // Block comment `/* ... */`
        if ch == '/' && i + 1 < len && bytes[i + 1] == b'*' {
            let start_line = line;
            let start_col = col;
            i += 2;
            col += 2;
            let mut depth = 1usize;
            while i < len && depth > 0 {
                if bytes[i] == b'/' && i + 1 < len && bytes[i + 1] == b'*' {
                    depth += 1;
                    i += 2;
                    col += 2;
                } else if bytes[i] == b'*' && i + 1 < len && bytes[i + 1] == b'/' {
                    depth -= 1;
                    i += 2;
                    col += 2;
                } else if bytes[i] == b'\n' {
                    i += 1;
                    line += 1;
                    col = 1;
                } else {
                    let c = source[i..].chars().next().unwrap_or(' ');
                    i += c.len_utf8();
                    col += 1;
                }
            }
            if depth > 0 {
                return Err(diag_error_at(
                    None,
                    Some(start_line as u32),
                    Some(start_col as u32),
                    "unterminated block comment",
                ));
            }
            continue;
        }

        // Single-quoted char literals are distinct from strings in Rhai and unsupported in visual graphs.
        if ch == '\'' {
            return Err(diag_error_at(
                None,
                Some(line as u32),
                Some(col as u32),
                "single-quoted char literals are not supported in visual graphs; use double-quoted strings \"...\" instead",
            ));
        }

        // String literals ("..." or `...`)
        if ch == '"' || ch == '`' {
            let quote = ch;
            let start_line = line;
            let start_col = col;
            i += 1;
            col += 1;
            let mut out = String::new();
            let mut closed = false;
            while i < len {
                let c = source[i..].chars().next().unwrap_or('\0');
                i += c.len_utf8();
                if c == '\n' {
                    line += 1;
                    col = 1;
                    out.push('\n');
                    continue;
                }
                col += 1;
                if c == quote {
                    // In Rhai backtick strings, doubled backticks (``) escape a literal backtick.
                    if quote == '`' && i < len && bytes[i] == b'`' {
                        i += 1;
                        col += 1;
                        out.push('`');
                        continue;
                    }
                    closed = true;
                    break;
                }
                if quote == '`' && c == '$' && i < len && bytes[i] == b'{' {
                    return Err(diag_error_at(
                        None,
                        Some(line as u32),
                        Some(col.saturating_sub(1) as u32),
                        "string interpolation `${...}` is not supported in visual graphs; use string concatenation `+` instead",
                    ));
                }
                if c == '\\' && quote == '"' {
                    if i >= len {
                        break;
                    }
                    let esc = source[i..].chars().next().unwrap_or('\0');
                    i += esc.len_utf8();
                    col += 1;
                    match esc {
                        '\\' => out.push('\\'),
                        '"' => out.push('"'),
                        '`' => out.push('`'),
                        '$' => out.push('$'),
                        '\'' => out.push('\''),
                        'n' => out.push('\n'),
                        'r' => out.push('\r'),
                        't' => out.push('\t'),
                        '0' => out.push('\0'),
                        'x' => {
                            if i + 2 <= len
                                && let Ok(code) = u32::from_str_radix(&source[i..i + 2], 16)
                                && let Some(decoded) = char::from_u32(code)
                            {
                                out.push(decoded);
                                i += 2;
                                col += 2;
                            } else {
                                return Err(diag_error_at(
                                    None,
                                    Some(line as u32),
                                    Some(col as u32),
                                    "invalid \\x escape sequence in string literal",
                                ));
                            }
                        }
                        'u' => {
                            if i < len && bytes[i] == b'{' {
                                i += 1;
                                col += 1;
                                let hex_start = i;
                                while i < len && bytes[i] != b'}' {
                                    i += 1;
                                    col += 1;
                                }
                                let hex = &source[hex_start..i];
                                if i < len && bytes[i] == b'}' {
                                    i += 1;
                                    col += 1;
                                }
                                if let Ok(code) = u32::from_str_radix(hex, 16)
                                    && let Some(decoded) = char::from_u32(code)
                                {
                                    out.push(decoded);
                                } else {
                                    return Err(diag_error_at(
                                        None,
                                        Some(line as u32),
                                        Some(col as u32),
                                        "invalid \\u{...} unicode escape in string literal",
                                    ));
                                }
                            } else if i + 4 <= len
                                && let Ok(code) = u32::from_str_radix(&source[i..i + 4], 16)
                                && let Some(decoded) = char::from_u32(code)
                            {
                                out.push(decoded);
                                i += 4;
                                col += 4;
                            } else {
                                return Err(diag_error_at(
                                    None,
                                    Some(line as u32),
                                    Some(col as u32),
                                    "invalid \\uXXXX unicode escape in string literal",
                                ));
                            }
                        }
                        other => out.push(other),
                    }
                } else {
                    out.push(c);
                }
            }
            if !closed {
                return Err(diag_error_at(
                    None,
                    Some(start_line as u32),
                    Some(start_col as u32),
                    "unterminated string literal",
                ));
            }
            tokens.push(Token {
                kind: TokenKind::String(out),
                line: start_line,
                col: start_col,
            });
            continue;
        }

        // Numbers (int incl. 0x/0b/0o or float; avoid consuming `..` range operator as decimal point!)
        if ch.is_ascii_digit() {
            let start = i;
            let start_col = col;
            let mut is_float = false;

            if ch == '0'
                && i + 1 < len
                && matches!(bytes[i + 1], b'x' | b'X' | b'b' | b'B' | b'o' | b'O')
            {
                let radix = match bytes[i + 1] {
                    b'x' | b'X' => 16u32,
                    b'b' | b'B' => 2u32,
                    _ => 8u32,
                };
                i += 2;
                col += 2;
                let digits_start = i;
                while i < len
                    && (bytes[i] == b'_'
                        || (bytes[i] as char).is_digit(radix))
                {
                    i += 1;
                    col += 1;
                }
                let digits = source[digits_start..i].replace('_', "");
                let value = i64::from_str_radix(&digits, radix).map_err(|_| {
                    diag_error_at(
                        None,
                        Some(line as u32),
                        Some(start_col as u32),
                        format!("invalid integer literal '{}'", &source[start..i]),
                    )
                })?;
                tokens.push(Token {
                    kind: TokenKind::Int(value),
                    line,
                    col: start_col,
                });
                continue;
            }

            while i < len && (bytes[i].is_ascii_digit() || bytes[i] == b'_') {
                i += 1;
                col += 1;
            }
            if i + 1 < len && bytes[i] == b'.' && bytes[i + 1].is_ascii_digit() {
                is_float = true;
                i += 1;
                col += 1;
                while i < len && (bytes[i].is_ascii_digit() || bytes[i] == b'_') {
                    i += 1;
                    col += 1;
                }
            }
            if i < len && (bytes[i] == b'e' || bytes[i] == b'E') {
                let mut exp_i = i + 1;
                if exp_i < len && (bytes[exp_i] == b'+' || bytes[exp_i] == b'-') {
                    exp_i += 1;
                }
                if exp_i < len && bytes[exp_i].is_ascii_digit() {
                    is_float = true;
                    col += exp_i - i;
                    i = exp_i;
                    while i < len && (bytes[i].is_ascii_digit() || bytes[i] == b'_') {
                        i += 1;
                        col += 1;
                    }
                }
            }

            let raw = source[start..i].replace('_', "");
            if is_float {
                let value = raw.parse::<f64>().map_err(|_| {
                    diag_error_at(
                        None,
                        Some(line as u32),
                        Some(start_col as u32),
                        format!("invalid float literal '{raw}'"),
                    )
                })?;
                if !value.is_finite() {
                    return Err(diag_error_at(
                        None,
                        Some(line as u32),
                        Some(start_col as u32),
                        format!("non-finite float literal '{raw}'"),
                    ));
                }
                tokens.push(Token {
                    kind: TokenKind::Float(value),
                    line,
                    col: start_col,
                });
            } else {
                let value = raw.parse::<i64>().map_err(|_| {
                    diag_error_at(
                        None,
                        Some(line as u32),
                        Some(start_col as u32),
                        format!("invalid integer literal '{raw}'"),
                    )
                })?;
                tokens.push(Token {
                    kind: TokenKind::Int(value),
                    line,
                    col: start_col,
                });
            }
            continue;
        }

        // Identifiers & keywords
        if ch.is_ascii_alphabetic() || ch == '_' {
            let start = i;
            let start_col = col;
            while i < len && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
                i += 1;
                col += 1;
            }
            let word = &source[start..i];
            let kind = match word {
                "let" => TokenKind::Let,
                "const" => TokenKind::Const,
                "fn" => TokenKind::Fn,
                "if" => TokenKind::If,
                "else" => TokenKind::Else,
                "for" => TokenKind::For,
                "in" => TokenKind::In,
                "while" => TokenKind::While,
                "loop" => TokenKind::Loop,
                "break" => TokenKind::Break,
                "continue" => TokenKind::Continue,
                "return" => TokenKind::Return,
                "true" => TokenKind::True,
                "false" => TokenKind::False,
                _ => TokenKind::Ident(word.to_owned()),
            };
            tokens.push(Token {
                kind,
                line,
                col: start_col,
            });
            continue;
        }

        // Multi-character operators
        let start_col = col;
        let rest = &source[i..];
        let matched = if rest.starts_with("..=") {
            Some((TokenKind::DotDotEq, 3))
        } else if rest.starts_with("..") {
            Some((TokenKind::DotDot, 2))
        } else if rest.starts_with("==") {
            Some((TokenKind::EqEq, 2))
        } else if rest.starts_with("!=") {
            Some((TokenKind::NotEq, 2))
        } else if rest.starts_with("<=") {
            Some((TokenKind::Le, 2))
        } else if rest.starts_with(">=") {
            Some((TokenKind::Ge, 2))
        } else if rest.starts_with("&&") {
            Some((TokenKind::AndAnd, 2))
        } else if rest.starts_with("||") {
            Some((TokenKind::OrOr, 2))
        } else if rest.starts_with("+=") {
            Some((TokenKind::PlusEq, 2))
        } else if rest.starts_with("-=") {
            Some((TokenKind::MinusEq, 2))
        } else if rest.starts_with("*=") {
            Some((TokenKind::StarEq, 2))
        } else if rest.starts_with("/=") {
            Some((TokenKind::SlashEq, 2))
        } else {
            None
        };

        if let Some((kind, advance)) = matched {
            tokens.push(Token {
                kind,
                line,
                col: start_col,
            });
            i += advance;
            col += advance;
            continue;
        }

        // Single-character punctuation & operators
        let single = match ch {
            '+' => Some(TokenKind::Plus),
            '-' => Some(TokenKind::Minus),
            '*' => Some(TokenKind::Star),
            '/' => Some(TokenKind::Slash),
            '%' => Some(TokenKind::Percent),
            '<' => Some(TokenKind::Lt),
            '>' => Some(TokenKind::Gt),
            '!' => Some(TokenKind::Bang),
            '=' => Some(TokenKind::Eq),
            '(' => Some(TokenKind::LParen),
            ')' => Some(TokenKind::RParen),
            '{' => Some(TokenKind::LBrace),
            '}' => Some(TokenKind::RBrace),
            '[' => Some(TokenKind::LBracket),
            ']' => Some(TokenKind::RBracket),
            ',' => Some(TokenKind::Comma),
            ';' => Some(TokenKind::Semi),
            '.' => Some(TokenKind::Dot),
            ':' => Some(TokenKind::Colon),
            _ => None,
        };
        if let Some(kind) = single {
            tokens.push(Token {
                kind,
                line,
                col: start_col,
            });
            i += 1;
            col += 1;
            continue;
        }

        if ch == '#' && i + 1 < len && bytes[i + 1] == b'{' {
            return Err(diag_error_at(
                None,
                Some(line as u32),
                Some(start_col as u32),
                "object map literals '#{...}' are not supported in visual graphs",
            ));
        }

        let bad_char = source[i..].chars().next().unwrap_or('?');
        return Err(diag_error_at(
            None,
            Some(line as u32),
            Some(start_col as u32),
            format!("unsupported token '{bad_char}' for visual script decompilation"),
        ));
    }

    tokens.push(Token {
        kind: TokenKind::Eof,
        line,
        col,
    });

    Ok(LexedSource {
        tokens,
        line_node_tags,
    })
}

fn extract_node_tag(comment: &str) -> Option<String> {
    const MARKER: &str = "// @node:";
    let pos = comment.rfind(MARKER)?;
    let candidate = comment[pos + MARKER.len()..].trim();
    is_valid_node_id(candidate).then(|| candidate.to_owned())
}

// ---------------------------------------------------------------------------
// AST
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy)]
struct Span {
    line: usize,
    col: usize,
}

#[derive(Debug)]
struct Program {
    items: Vec<TopItem>,
}

#[derive(Debug)]
enum TopItem {
    GlobalVar {
        name: String,
        init: Expr,
        span: Span,
    },
    FnDef {
        name: String,
        params: Vec<String>,
        body: Vec<Stmt>,
        span: Span,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum AssignOp {
    Assign,
    AddAssign,
    SubAssign,
    MulAssign,
    DivAssign,
}

#[derive(Debug)]
enum Stmt {
    Let {
        name: String,
        value: Expr,
        span: Span,
    },
    Assign {
        name: String,
        op: AssignOp,
        value: Expr,
        span: Span,
    },
    PropAssign {
        object: String,
        property: String,
        op: AssignOp,
        value: Expr,
        span: Span,
    },
    If {
        condition: Expr,
        then_branch: Vec<Stmt>,
        else_branch: Option<Vec<Stmt>>,
        else_line: Option<usize>,
        span: Span,
    },
    ForRange {
        var_name: String,
        start: Expr,
        end: Expr,
        inclusive: bool,
        body: Vec<Stmt>,
        span: Span,
    },
    While {
        condition: Expr,
        body: Vec<Stmt>,
        span: Span,
    },
    Loop {
        body: Vec<Stmt>,
        span: Span,
    },
    Sequence {
        node_id: Option<String>,
        span: Span,
    },
    Break {
        span: Span,
    },
    Continue {
        span: Span,
    },
    Return {
        span: Span,
    },
    Expr {
        expr: Expr,
        span: Span,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum BinOp {
    Add,
    Sub,
    Mul,
    Div,
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
    And,
    Or,
    In,
}

impl BinOp {
    const fn visual_op(self) -> Option<&'static str> {
        match self {
            Self::Add => Some("add"),
            Self::Sub => Some("sub"),
            Self::Mul => Some("mul"),
            Self::Div => Some("div"),
            Self::Eq => Some("eq"),
            Self::Ne => Some("ne"),
            Self::Lt => Some("lt"),
            Self::Le => Some("le"),
            Self::Gt => Some("gt"),
            Self::Ge => Some("ge"),
            Self::And => Some("and"),
            Self::Or => Some("or"),
            Self::In => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum UnaryOp {
    Not,
    Neg,
    Pos,
}

#[derive(Debug, Clone)]
enum Expr {
    Unit {
        span: Span,
    },
    Bool {
        value: bool,
        span: Span,
    },
    Int {
        value: i64,
        span: Span,
    },
    Float {
        value: f64,
        span: Span,
    },
    String {
        value: String,
        span: Span,
    },
    Ident {
        name: String,
        span: Span,
    },
    Unary {
        op: UnaryOp,
        expr: Box<Expr>,
        span: Span,
    },
    Binary {
        op: BinOp,
        lhs: Box<Expr>,
        rhs: Box<Expr>,
        span: Span,
    },
    Call {
        name: String,
        args: Vec<Expr>,
        span: Span,
    },
    MethodCall {
        receiver: Box<Expr>,
        method: String,
        args: Vec<Expr>,
        span: Span,
    },
    Field {
        receiver: Box<Expr>,
        field: String,
        span: Span,
    },
    Index {
        receiver: Box<Expr>,
        index: Box<Expr>,
        span: Span,
    },
    Conditional {
        condition: Box<Expr>,
        then_expr: Box<Expr>,
        else_expr: Box<Expr>,
        span: Span,
    },
}

impl Expr {
    const fn span(&self) -> Span {
        match self {
            Self::Unit { span }
            | Self::Bool { span, .. }
            | Self::Int { span, .. }
            | Self::Float { span, .. }
            | Self::String { span, .. }
            | Self::Ident { span, .. }
            | Self::Unary { span, .. }
            | Self::Binary { span, .. }
            | Self::Call { span, .. }
            | Self::MethodCall { span, .. }
            | Self::Field { span, .. }
            | Self::Index { span, .. }
            | Self::Conditional { span, .. } => *span,
        }
    }
}

// ---------------------------------------------------------------------------
// Recursive-descent parser
// ---------------------------------------------------------------------------

struct Parser {
    tokens: Vec<Token>,
    pos: usize,
    diagnostics: Vec<VisualDiagnostic>,
}

impl Parser {
    fn new(tokens: Vec<Token>) -> Self {
        Self {
            tokens,
            pos: 0,
            diagnostics: Vec::new(),
        }
    }

    fn peek(&self) -> &Token {
        self.tokens
            .get(self.pos)
            .unwrap_or_else(|| self.tokens.last().expect("tokens ends with Eof"))
    }

    fn peek_next(&self) -> &Token {
        self.tokens
            .get(self.pos + 1)
            .unwrap_or_else(|| self.tokens.last().expect("tokens ends with Eof"))
    }

    fn peek_at(&self, offset: usize) -> &Token {
        self.tokens
            .get(self.pos + offset)
            .unwrap_or_else(|| self.tokens.last().expect("tokens ends with Eof"))
    }

    fn current_span(&self) -> Span {
        let tok = self.peek();
        Span {
            line: tok.line,
            col: tok.col,
        }
    }

    fn bump(&mut self) -> Token {
        let tok = self.peek().clone();
        if !matches!(tok.kind, TokenKind::Eof) {
            self.pos += 1;
        }
        tok
    }

    fn error(&mut self, span: Span, msg: impl Into<String>) {
        self.diagnostics.push(diag_error_at(
            None,
            Some(span.line as u32),
            Some(span.col as u32),
            msg,
        ));
    }

    fn expect(&mut self, expected: &TokenKind, label: &str) -> Result<Token, ()> {
        if &self.peek().kind == expected {
            Ok(self.bump())
        } else {
            let span = self.current_span();
            self.error(span, format!("expected {label}"));
            Err(())
        }
    }

    fn expect_ident(&mut self, label: &str) -> Result<(String, Span), ()> {
        match &self.peek().kind {
            TokenKind::Ident(_) => {
                let tok = self.bump();
                let TokenKind::Ident(name) = tok.kind else {
                    unreachable!();
                };
                Ok((
                    name,
                    Span {
                        line: tok.line,
                        col: tok.col,
                    },
                ))
            }
            _ => {
                let span = self.current_span();
                self.error(span, format!("expected {label}"));
                Err(())
            }
        }
    }

    fn skip_semicolons(&mut self) {
        while matches!(self.peek().kind, TokenKind::Semi) {
            self.bump();
        }
    }

    fn recover_top_level(&mut self) {
        while !matches!(
            self.peek().kind,
            TokenKind::Eof | TokenKind::Fn | TokenKind::Let | TokenKind::Const
        ) {
            self.bump();
        }
    }

    fn recover_stmt(&mut self) {
        while !matches!(
            self.peek().kind,
            TokenKind::Eof | TokenKind::Semi | TokenKind::RBrace
        ) {
            self.bump();
        }
        if matches!(self.peek().kind, TokenKind::Semi) {
            self.bump();
        }
    }

    fn parse_program(&mut self) -> Program {
        let mut items = Vec::new();
        while !matches!(self.peek().kind, TokenKind::Eof) {
            self.skip_semicolons();
            if matches!(self.peek().kind, TokenKind::Eof) {
                break;
            }
            match self.peek().kind {
                TokenKind::Let | TokenKind::Const => {
                    if let Ok(item) = self.parse_global_var() {
                        items.push(item);
                    } else {
                        self.recover_top_level();
                    }
                }
                TokenKind::Fn => {
                    if let Ok(item) = self.parse_fn_def() {
                        items.push(item);
                    } else {
                        self.recover_top_level();
                    }
                }
                TokenKind::SequenceMarker { .. } => {
                    let span = self.current_span();
                    self.bump();
                    self.error(
                        span,
                        "`// sequence` marker is only valid inside an event function body",
                    );
                }
                _ => {
                    let span = self.current_span();
                    self.error(
                        span,
                        "top-level visual script statements must be variable declarations (`let name = value;`) or event functions (`fn on_update(dt) { ... }`)",
                    );
                    self.bump();
                    self.recover_top_level();
                }
            }
        }
        Program { items }
    }

    fn parse_global_var(&mut self) -> Result<TopItem, ()> {
        let kw = self.bump();
        let span = Span {
            line: kw.line,
            col: kw.col,
        };
        let (name, _) = self.expect_ident("variable name")?;
        self.expect(&TokenKind::Eq, "'=' after variable name")?;
        let init = self.parse_expr()?;
        if matches!(self.peek().kind, TokenKind::Semi) {
            self.bump();
        }
        Ok(TopItem::GlobalVar { name, init, span })
    }

    fn parse_fn_def(&mut self) -> Result<TopItem, ()> {
        let kw = self.bump();
        let span = Span {
            line: kw.line,
            col: kw.col,
        };
        let (name, _) = self.expect_ident("function name")?;
        self.expect(&TokenKind::LParen, "'(' after function name")?;
        let mut params = Vec::new();
        if !matches!(self.peek().kind, TokenKind::RParen) {
            loop {
                let (param, _) = self.expect_ident("parameter name")?;
                params.push(param);
                if matches!(self.peek().kind, TokenKind::Comma) {
                    self.bump();
                    if matches!(self.peek().kind, TokenKind::RParen) {
                        break;
                    }
                } else {
                    break;
                }
            }
        }
        self.expect(&TokenKind::RParen, "')' after parameter list")?;
        let body = self.parse_block()?;
        Ok(TopItem::FnDef {
            name,
            params,
            body,
            span,
        })
    }

    fn parse_block(&mut self) -> Result<Vec<Stmt>, ()> {
        self.expect(&TokenKind::LBrace, "'{' to start block")?;
        let mut stmts = Vec::new();
        while !matches!(self.peek().kind, TokenKind::RBrace | TokenKind::Eof) {
            self.skip_semicolons();
            if matches!(self.peek().kind, TokenKind::RBrace | TokenKind::Eof) {
                break;
            }
            match self.parse_stmt() {
                Ok(stmt) => stmts.push(stmt),
                Err(()) => self.recover_stmt(),
            }
        }
        self.expect(&TokenKind::RBrace, "'}' to close block")?;
        Ok(stmts)
    }

    fn parse_stmt(&mut self) -> Result<Stmt, ()> {
        let span = self.current_span();
        match &self.peek().kind {
            TokenKind::SequenceMarker { .. } => {
                let tok = self.bump();
                let TokenKind::SequenceMarker { node_id } = tok.kind else {
                    unreachable!();
                };
                Ok(Stmt::Sequence { node_id, span })
            }
            TokenKind::Let | TokenKind::Const => {
                self.bump();
                let (name, _) = self.expect_ident("local variable name")?;
                self.expect(&TokenKind::Eq, "'=' after local variable name")?;
                let value = self.parse_expr()?;
                if matches!(self.peek().kind, TokenKind::Semi) {
                    self.bump();
                }
                Ok(Stmt::Let { name, value, span })
            }
            TokenKind::If => self.parse_if_stmt(),
            TokenKind::For => self.parse_for_stmt(),
            TokenKind::While => self.parse_while_stmt(),
            TokenKind::Loop => {
                self.bump();
                let body = self.parse_block()?;
                Ok(Stmt::Loop { body, span })
            }
            TokenKind::Break => {
                self.bump();
                if matches!(self.peek().kind, TokenKind::Semi) {
                    self.bump();
                }
                Ok(Stmt::Break { span })
            }
            TokenKind::Continue => {
                self.bump();
                if matches!(self.peek().kind, TokenKind::Semi) {
                    self.bump();
                }
                Ok(Stmt::Continue { span })
            }
            TokenKind::Return => {
                self.bump();
                if !matches!(self.peek().kind, TokenKind::Semi | TokenKind::RBrace) {
                    let _ = self.parse_expr();
                }
                if matches!(self.peek().kind, TokenKind::Semi) {
                    self.bump();
                }
                Ok(Stmt::Return { span })
            }
            TokenKind::Ident(_) => {
                // Check for assignment `ident (=|+=|-=|*=|/=) expr`
                let assign_op = match self.peek_next().kind {
                    TokenKind::Eq => Some(AssignOp::Assign),
                    TokenKind::PlusEq => Some(AssignOp::AddAssign),
                    TokenKind::MinusEq => Some(AssignOp::SubAssign),
                    TokenKind::StarEq => Some(AssignOp::MulAssign),
                    TokenKind::SlashEq => Some(AssignOp::DivAssign),
                    _ => None,
                };
                if let Some(op) = assign_op {
                    let (name, _) = self.expect_ident("variable name")?;
                    self.bump(); // consume assignment operator
                    let value = self.parse_expr()?;
                    if matches!(self.peek().kind, TokenKind::Semi) {
                        self.bump();
                    }
                    return Ok(Stmt::Assign {
                        name,
                        op,
                        value,
                        span,
                    });
                }

                // Check for property assignment `obj.prop (=|+=|-=|*=|/=) expr`
                if matches!(self.peek_at(1).kind, TokenKind::Dot)
                    && matches!(self.peek_at(2).kind, TokenKind::Ident(_))
                {
                    let prop_op = match self.peek_at(3).kind {
                        TokenKind::Eq => Some(AssignOp::Assign),
                        TokenKind::PlusEq => Some(AssignOp::AddAssign),
                        TokenKind::MinusEq => Some(AssignOp::SubAssign),
                        TokenKind::StarEq => Some(AssignOp::MulAssign),
                        TokenKind::SlashEq => Some(AssignOp::DivAssign),
                        _ => None,
                    };
                    if let Some(op) = prop_op {
                        let (object, _) = self.expect_ident("object")?;
                        self.bump(); // `.`
                        let (property, _) = self.expect_ident("property")?;
                        self.bump(); // assignment operator
                        let value = self.parse_expr()?;
                        if matches!(self.peek().kind, TokenKind::Semi) {
                            self.bump();
                        }
                        return Ok(Stmt::PropAssign {
                            object,
                            property,
                            op,
                            value,
                            span,
                        });
                    }
                }

                let expr = self.parse_expr()?;
                if matches!(self.peek().kind, TokenKind::Semi) {
                    self.bump();
                }
                Ok(Stmt::Expr { expr, span })
            }
            _ => {
                let expr = self.parse_expr()?;
                if matches!(self.peek().kind, TokenKind::Semi) {
                    self.bump();
                }
                Ok(Stmt::Expr { expr, span })
            }
        }
    }

    fn parse_if_stmt(&mut self) -> Result<Stmt, ()> {
        let kw = self.bump();
        let span = Span {
            line: kw.line,
            col: kw.col,
        };
        let condition = self.parse_expr()?;
        let then_branch = self.parse_block()?;
        let mut else_line = None;
        let else_branch = if matches!(self.peek().kind, TokenKind::Else) {
            let else_tok = self.bump();
            else_line = Some(else_tok.line);
            if matches!(self.peek().kind, TokenKind::If) {
                let nested = self.parse_if_stmt()?;
                Some(vec![nested])
            } else {
                Some(self.parse_block()?)
            }
        } else {
            None
        };
        Ok(Stmt::If {
            condition,
            then_branch,
            else_branch,
            else_line,
            span,
        })
    }

    fn parse_for_stmt(&mut self) -> Result<Stmt, ()> {
        let kw = self.bump();
        let span = Span {
            line: kw.line,
            col: kw.col,
        };
        let (var_name, _) = self.expect_ident("loop index variable")?;
        self.expect(&TokenKind::In, "'in' keyword in for loop")?;

        // Support both `for i in start..end` / `(start)..(end)` and parenthesized `for i in (start..end)`.
        let mut parsed_paren_range: Option<(Expr, bool, Expr)> = None;
        if matches!(self.peek().kind, TokenKind::LParen) {
            let saved_pos = self.pos;
            let saved_diags = self.diagnostics.len();
            self.bump(); // `(`
            if let Ok(candidate_start) = self.parse_expr()
                && matches!(self.peek().kind, TokenKind::DotDot | TokenKind::DotDotEq)
            {
                let inclusive = matches!(self.bump().kind, TokenKind::DotDotEq);
                let candidate_end = self.parse_expr()?;
                self.expect(&TokenKind::RParen, "')' after parenthesized range")?;
                parsed_paren_range = Some((candidate_start, inclusive, candidate_end));
            } else {
                self.pos = saved_pos;
                self.diagnostics.truncate(saved_diags);
            }
        }

        let (start, inclusive, end) = if let Some(triple) = parsed_paren_range {
            triple
        } else {
            let start = self.parse_expr()?;
            let inclusive = match self.peek().kind {
                TokenKind::DotDot => {
                    self.bump();
                    false
                }
                TokenKind::DotDotEq => {
                    self.bump();
                    true
                }
                _ => {
                    let err_span = self.current_span();
                    self.error(
                        err_span,
                        "visual script `for` loops require an integer range `start..end` or `start..=end`",
                    );
                    return Err(());
                }
            };
            let end = self.parse_expr()?;
            (start, inclusive, end)
        };

        let body = self.parse_block()?;
        Ok(Stmt::ForRange {
            var_name,
            start,
            end,
            inclusive,
            body,
            span,
        })
    }

    fn parse_while_stmt(&mut self) -> Result<Stmt, ()> {
        let kw = self.bump();
        let span = Span {
            line: kw.line,
            col: kw.col,
        };
        let condition = self.parse_expr()?;
        let body = self.parse_block()?;
        Ok(Stmt::While {
            condition,
            body,
            span,
        })
    }

    fn parse_expr(&mut self) -> Result<Expr, ()> {
        self.parse_or()
    }

    fn parse_or(&mut self) -> Result<Expr, ()> {
        let mut lhs = self.parse_and()?;
        while matches!(self.peek().kind, TokenKind::OrOr) {
            let tok = self.bump();
            let rhs = self.parse_and()?;
            lhs = Expr::Binary {
                op: BinOp::Or,
                lhs: Box::new(lhs),
                rhs: Box::new(rhs),
                span: Span {
                    line: tok.line,
                    col: tok.col,
                },
            };
        }
        Ok(lhs)
    }

    fn parse_and(&mut self) -> Result<Expr, ()> {
        let mut lhs = self.parse_comparison()?;
        while matches!(self.peek().kind, TokenKind::AndAnd) {
            let tok = self.bump();
            let rhs = self.parse_comparison()?;
            lhs = Expr::Binary {
                op: BinOp::And,
                lhs: Box::new(lhs),
                rhs: Box::new(rhs),
                span: Span {
                    line: tok.line,
                    col: tok.col,
                },
            };
        }
        Ok(lhs)
    }

    fn parse_comparison(&mut self) -> Result<Expr, ()> {
        let mut lhs = self.parse_additive()?;
        loop {
            let op = match self.peek().kind {
                TokenKind::EqEq => BinOp::Eq,
                TokenKind::NotEq => BinOp::Ne,
                TokenKind::Lt => BinOp::Lt,
                TokenKind::Le => BinOp::Le,
                TokenKind::Gt => BinOp::Gt,
                TokenKind::Ge => BinOp::Ge,
                TokenKind::In => BinOp::In,
                _ => break,
            };
            let tok = self.bump();
            let rhs = self.parse_additive()?;
            lhs = Expr::Binary {
                op,
                lhs: Box::new(lhs),
                rhs: Box::new(rhs),
                span: Span {
                    line: tok.line,
                    col: tok.col,
                },
            };
        }
        Ok(lhs)
    }

    fn parse_additive(&mut self) -> Result<Expr, ()> {
        let mut lhs = self.parse_multiplicative()?;
        loop {
            let op = match self.peek().kind {
                TokenKind::Plus => BinOp::Add,
                TokenKind::Minus => BinOp::Sub,
                _ => break,
            };
            let tok = self.bump();
            let rhs = self.parse_multiplicative()?;
            lhs = Expr::Binary {
                op,
                lhs: Box::new(lhs),
                rhs: Box::new(rhs),
                span: Span {
                    line: tok.line,
                    col: tok.col,
                },
            };
        }
        Ok(lhs)
    }

    fn parse_multiplicative(&mut self) -> Result<Expr, ()> {
        let mut lhs = self.parse_unary()?;
        loop {
            let op = match self.peek().kind {
                TokenKind::Star => BinOp::Mul,
                TokenKind::Slash => BinOp::Div,
                TokenKind::Percent => {
                    let span = self.current_span();
                    self.bump();
                    self.error(
                        span,
                        "modulo operator '%' is not supported by visual script BinaryOp nodes",
                    );
                    let _ = self.parse_unary()?;
                    return Err(());
                }
                _ => break,
            };
            let tok = self.bump();
            let rhs = self.parse_unary()?;
            lhs = Expr::Binary {
                op,
                lhs: Box::new(lhs),
                rhs: Box::new(rhs),
                span: Span {
                    line: tok.line,
                    col: tok.col,
                },
            };
        }
        Ok(lhs)
    }

    fn parse_unary(&mut self) -> Result<Expr, ()> {
        match self.peek().kind {
            TokenKind::Bang => {
                let tok = self.bump();
                let inner = self.parse_unary()?;
                Ok(Expr::Unary {
                    op: UnaryOp::Not,
                    expr: Box::new(inner),
                    span: Span {
                        line: tok.line,
                        col: tok.col,
                    },
                })
            }
            TokenKind::Minus => {
                let tok = self.bump();
                let inner = self.parse_unary()?;
                Ok(Expr::Unary {
                    op: UnaryOp::Neg,
                    expr: Box::new(inner),
                    span: Span {
                        line: tok.line,
                        col: tok.col,
                    },
                })
            }
            TokenKind::Plus => {
                let tok = self.bump();
                let inner = self.parse_unary()?;
                Ok(Expr::Unary {
                    op: UnaryOp::Pos,
                    expr: Box::new(inner),
                    span: Span {
                        line: tok.line,
                        col: tok.col,
                    },
                })
            }
            _ => self.parse_postfix(),
        }
    }

    fn parse_postfix(&mut self) -> Result<Expr, ()> {
        let mut expr = self.parse_primary()?;
        loop {
            match self.peek().kind {
                TokenKind::Dot => {
                    let dot = self.bump();
                    let (member, _) = self.expect_ident("field or method name after '.'")?;
                    if matches!(self.peek().kind, TokenKind::LParen) {
                        let args = self.parse_arg_list()?;
                        expr = Expr::MethodCall {
                            receiver: Box::new(expr),
                            method: member,
                            args,
                            span: Span {
                                line: dot.line,
                                col: dot.col,
                            },
                        };
                    } else {
                        expr = Expr::Field {
                            receiver: Box::new(expr),
                            field: member,
                            span: Span {
                                line: dot.line,
                                col: dot.col,
                            },
                        };
                    }
                }
                TokenKind::LBracket => {
                    let lb = self.bump();
                    let index = self.parse_expr()?;
                    self.expect(&TokenKind::RBracket, "']' after index expression")?;
                    expr = Expr::Index {
                        receiver: Box::new(expr),
                        index: Box::new(index),
                        span: Span {
                            line: lb.line,
                            col: lb.col,
                        },
                    };
                }
                _ => break,
            }
        }
        Ok(expr)
    }

    fn parse_primary(&mut self) -> Result<Expr, ()> {
        let tok = self.peek().clone();
        let span = Span {
            line: tok.line,
            col: tok.col,
        };
        match tok.kind {
            TokenKind::True => {
                self.bump();
                Ok(Expr::Bool { value: true, span })
            }
            TokenKind::False => {
                self.bump();
                Ok(Expr::Bool { value: false, span })
            }
            TokenKind::Int(value) => {
                self.bump();
                Ok(Expr::Int { value, span })
            }
            TokenKind::Float(value) => {
                self.bump();
                Ok(Expr::Float { value, span })
            }
            TokenKind::String(value) => {
                self.bump();
                Ok(Expr::String { value, span })
            }
            TokenKind::Ident(name) => {
                self.bump();
                if matches!(self.peek().kind, TokenKind::LParen) {
                    let args = self.parse_arg_list()?;
                    Ok(Expr::Call { name, args, span })
                } else {
                    Ok(Expr::Ident { name, span })
                }
            }
            TokenKind::LParen => {
                self.bump();
                if matches!(self.peek().kind, TokenKind::RParen) {
                    self.bump();
                    return Ok(Expr::Unit { span });
                }
                let inner = self.parse_expr()?;
                self.expect(&TokenKind::RParen, "')' after parenthesized expression")?;
                Ok(inner)
            }
            TokenKind::If => {
                self.bump();
                let condition = self.parse_expr()?;
                self.expect(&TokenKind::LBrace, "'{' in if-expression")?;
                let then_expr = self.parse_expr()?;
                if matches!(self.peek().kind, TokenKind::Semi) {
                    self.bump();
                }
                self.expect(&TokenKind::RBrace, "'}' in if-expression")?;
                self.expect(&TokenKind::Else, "'else' in if-expression")?;
                self.expect(&TokenKind::LBrace, "'{' in else-expression")?;
                let else_expr = self.parse_expr()?;
                if matches!(self.peek().kind, TokenKind::Semi) {
                    self.bump();
                }
                self.expect(&TokenKind::RBrace, "'}' in else-expression")?;
                Ok(Expr::Conditional {
                    condition: Box::new(condition),
                    then_expr: Box::new(then_expr),
                    else_expr: Box::new(else_expr),
                    span,
                })
            }
            TokenKind::LBracket => {
                self.error(span, "array literals '[...]' are not supported in visual graphs");
                Err(())
            }
            _ => {
                self.error(span, "unexpected token in expression");
                Err(())
            }
        }
    }

    fn parse_arg_list(&mut self) -> Result<Vec<Expr>, ()> {
        self.expect(&TokenKind::LParen, "'(' for argument list")?;
        let mut args = Vec::new();
        if !matches!(self.peek().kind, TokenKind::RParen) {
            loop {
                args.push(self.parse_expr()?);
                if matches!(self.peek().kind, TokenKind::Comma) {
                    self.bump();
                    if matches!(self.peek().kind, TokenKind::RParen) {
                        break;
                    }
                } else {
                    break;
                }
            }
        }
        self.expect(&TokenKind::RParen, "')' after argument list")?;
        Ok(args)
    }
}

// ---------------------------------------------------------------------------
// AST -> VisualScriptGraph Lowerer
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ValueHint {
    Any,
    Bool,
    Int,
    Float,
    String,
    Vec2,
    Vec3,
}

impl ValueHint {
    fn from_var_type(vt: VisualVarType) -> Self {
        match vt {
            VisualVarType::Bool => Self::Bool,
            VisualVarType::Int => Self::Int,
            VisualVarType::Float => Self::Float,
            VisualVarType::String => Self::String,
            VisualVarType::Vec2 => Self::Vec2,
            VisualVarType::Vec3 => Self::Vec3,
        }
    }

    fn default_literal(self) -> VisualLiteral {
        match self {
            Self::Bool => VisualLiteral::Bool(false),
            Self::Int => VisualLiteral::Int(0),
            Self::Float | Self::Any => VisualLiteral::Float(0.0),
            Self::String => VisualLiteral::String(String::new()),
            Self::Vec2 => VisualLiteral::Vec2([0.0, 0.0]),
            Self::Vec3 => VisualLiteral::Vec3([0.0, 0.0, 0.0]),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SpecialSource {
    None,
    InputAxis2D,
    Raycast3D,
}

const STATE_TRANSFORM: &str = "@transform";

fn is_transform_component(comp: &str) -> bool {
    comp == "Transform" || comp == "bevy_transform::components::transform::Transform"
}

fn field_state_key(comp: &str, field: &str) -> String {
    if is_transform_component(comp) {
        STATE_TRANSFORM.to_owned()
    } else {
        format!("@field:{comp}:{field}")
    }
}

#[derive(Debug, Clone)]
struct DataRef {
    node_id: String,
    pin: String,
    hint: ValueHint,
    special: SpecialSource,
    read_vars: HashSet<String>,
}

#[derive(Debug, Clone)]
struct LocalEntry {
    source: DataRef,
    captured_versions: HashMap<String, u64>,
    is_alias: bool,
    let_line: usize,
    let_tag: Option<String>,
    break_node_id: Option<String>,
}

#[derive(Debug, Clone)]
struct ExecChain {
    first: String,
    tail: Option<(String, String)>,
}

struct Lowerer<'a> {
    graph: VisualScriptGraph,
    line_to_node: BTreeMap<usize, String>,
    diagnostics: Vec<VisualDiagnostic>,
    line_node_tags: HashMap<usize, String>,
    existing_graph: Option<&'a VisualScriptGraph>,
    used_node_ids: HashSet<String>,
    tagged_node_ids: HashSet<String>,
    node_owner_event: HashMap<String, String>,
    current_event_id: Option<String>,
    next_node_counter: usize,
    next_edge_counter: usize,
    declared_vars: HashMap<String, VisualVarType>,
    seen_events: HashSet<String>,
    /// Tracks shorthand `props.key` / `props["key"]` nodes whose default literal can be refined
    /// from the consuming pin's expected type (for example `if props.enabled` -> `Bool(false)`).
    inferred_prop_nodes: HashSet<String>,
    /// Stack of lexical scopes (innermost last) mapping local identifier -> binding.
    scopes: Vec<HashMap<String, LocalEntry>>,
    /// Per-variable mutation version counter inside the active event function.
    var_versions: HashMap<String, u64>,
    /// Reuse a single `BreakVec3` node per `(src_node, src_pin)` within an event handler.
    break_cache: HashMap<(String, String), String>,
}

impl<'a> Lowerer<'a> {
    fn new(
        line_node_tags: HashMap<usize, String>,
        existing_graph: Option<&'a VisualScriptGraph>,
    ) -> Self {
        Self {
            graph: VisualScriptGraph {
                version: VISUAL_SCRIPT_GRAPH_VERSION,
                variables: Vec::new(),
                nodes: Vec::new(),
                edges: Vec::new(),
            },
            line_to_node: BTreeMap::new(),
            diagnostics: Vec::new(),
            line_node_tags,
            existing_graph,
            used_node_ids: HashSet::new(),
            tagged_node_ids: HashSet::new(),
            node_owner_event: HashMap::new(),
            current_event_id: None,
            next_node_counter: 1,
            next_edge_counter: 1,
            declared_vars: HashMap::new(),
            seen_events: HashSet::new(),
            inferred_prop_nodes: HashSet::new(),
            scopes: Vec::new(),
            var_versions: HashMap::new(),
            break_cache: HashMap::new(),
        }
    }

    fn err(&mut self, span: Span, msg: impl Into<String>) {
        self.diagnostics.push(diag_error_at(
            None,
            Some(span.line as u32),
            Some(span.col as u32),
            msg,
        ));
    }

    fn alloc_node_id(&mut self, preferred: Option<&str>, fallback_prefix: &str) -> String {
        if let Some(pref) = preferred
            && is_valid_node_id(pref)
        {
            if self.used_node_ids.insert(pref.to_owned()) {
                return pref.to_owned();
            }
            let mut suffix = 2usize;
            loop {
                let candidate = format!("{pref}_{suffix}");
                if self.used_node_ids.insert(candidate.clone()) {
                    return candidate;
                }
                suffix += 1;
            }
        }
        loop {
            let candidate = format!("{fallback_prefix}{}", self.next_node_counter);
            self.next_node_counter += 1;
            if self.used_node_ids.insert(candidate.clone()) {
                return candidate;
            }
        }
    }

    fn add_node_with_id(
        &mut self,
        id: String,
        kind: VisualNodeKind,
        line: Option<usize>,
        from_tag: bool,
    ) -> String {
        if from_tag {
            self.tagged_node_ids.insert(id.clone());
        }
        if let Some(ref ev) = self.current_event_id {
            self.node_owner_event.insert(id.clone(), ev.clone());
        }
        if let Some(ln) = line {
            self.line_to_node.insert(ln, id.clone());
        }
        self.graph.nodes.push(VisualNode {
            id: id.clone(),
            x: 0.0,
            y: 0.0,
            kind,
        });
        id
    }

    fn add_node(&mut self, kind: VisualNodeKind, line: Option<usize>, preferred: Option<&str>) -> String {
        let tag = preferred
            .map(str::to_owned)
            .or_else(|| line.and_then(|l| self.line_node_tags.get(&l).cloned()));
        let exact_tag_free = tag
            .as_deref()
            .is_some_and(|t| is_valid_node_id(t) && !self.used_node_ids.contains(t));
        let id = self.alloc_node_id(tag.as_deref(), "n");
        self.add_node_with_id(id, kind, line, exact_tag_free)
    }

    /// Creates a pure data node, deduplicating when an explicit `// @node:<id>` matches an
    /// already-created pure node with identical kind and incoming edges (preserves Emitter fan-out).
    fn add_pure_node(
        &mut self,
        kind: VisualNodeKind,
        incoming_wires: Vec<(String, String, String)>, // (from_node, from_pin, to_pin)
        line: Option<usize>,
        preferred: Option<&str>,
    ) -> String {
        let tag = preferred
            .map(str::to_owned)
            .or_else(|| line.and_then(|l| self.line_node_tags.get(&l).cloned()));

        if let Some(ref tag_id) = tag
            && let Some(existing) = self.graph.nodes.iter().find(|n| n.id == *tag_id)
            && existing.kind == kind
        {
            let mut existing_in: Vec<(&str, &str, &str)> = self
                .graph
                .edges
                .iter()
                .filter(|e| e.to_node == *tag_id)
                .map(|e| (e.from_node.as_str(), e.from_pin.as_str(), e.to_pin.as_str()))
                .collect();
            existing_in.sort_unstable();
            let mut wanted_in: Vec<(&str, &str, &str)> = incoming_wires
                .iter()
                .map(|(f, fp, tp)| (f.as_str(), fp.as_str(), tp.as_str()))
                .collect();
            wanted_in.sort_unstable();
            if existing_in == wanted_in {
                if let Some(ln) = line {
                    self.line_to_node.insert(ln, tag_id.clone());
                }
                return tag_id.clone();
            }
        }

        let node_id = self.add_node(kind, line, tag.as_deref());
        for (from_node, from_pin, to_pin) in incoming_wires {
            self.add_edge(&from_node, &from_pin, &node_id, &to_pin);
        }
        node_id
    }

    fn add_edge(&mut self, from_node: &str, from_pin: &str, to_node: &str, to_pin: &str) {
        let id = format!("e{}", self.next_edge_counter);
        self.next_edge_counter += 1;
        self.graph.edges.push(VisualEdge {
            id,
            from_node: from_node.to_owned(),
            from_pin: from_pin.to_owned(),
            to_node: to_node.to_owned(),
            to_pin: to_pin.to_owned(),
        });
    }

    fn push_scope(&mut self) {
        self.scopes.push(HashMap::new());
    }

    fn pop_scope(&mut self) {
        self.scopes.pop();
    }

    fn bind_local(&mut self, name: String, entry: LocalEntry) {
        if let Some(scope) = self.scopes.last_mut() {
            scope.insert(name, entry);
        }
    }

    fn lookup_local(&self, name: &str) -> Option<(usize, &LocalEntry)> {
        for (idx, scope) in self.scopes.iter().enumerate().rev() {
            if let Some(entry) = scope.get(name) {
                return Some((idx, entry));
            }
        }
        None
    }

    fn snapshot_var_versions(&self, vars: &HashSet<String>) -> HashMap<String, u64> {
        vars.iter()
            .map(|v| (v.clone(), *self.var_versions.get(v).unwrap_or(&0)))
            .collect()
    }

    fn bump_var_version(&mut self, name: &str) {
        *self.var_versions.entry(name.to_owned()).or_insert(0) += 1;
    }

    fn bump_vars_assigned_in(&mut self, stmts: &[Stmt]) {
        let mut assigned = HashSet::new();
        collect_assigned_vars(stmts, &mut assigned);
        for var in assigned {
            self.bump_var_version(&var);
        }
    }

    fn check_local_freshness(&mut self, name: &str, entry: &LocalEntry, span: Span) {
        for (var_name, &captured_ver) in &entry.captured_versions {
            let current_ver = *self.var_versions.get(var_name).unwrap_or(&0);
            if current_ver != captured_ver {
                let target_label = if var_name == STATE_TRANSFORM {
                    "Transform state".to_owned()
                } else if let Some(rest) = var_name.strip_prefix("@field:") {
                    format!("component field '{rest}'")
                } else {
                    format!("'{var_name}'")
                };
                self.err(
                    span,
                    format!(
                        "local variable '{name}' depends on {target_label}, which was modified before '{name}' was used; visual graph data wires evaluate lazily at their consumer node, so use a top-level variable to snapshot it"
                    ),
                );
                break;
            }
        }
    }

    fn reject_raw_raycast(&mut self, data: &DataRef, span: Span) -> bool {
        if data.special == SpecialSource::Raycast3D {
            self.err(
                span,
                "physics.raycast_3d(...) result must be checked with `ray != ()` / `ray == ()` or read via `ray.distance` in visual graphs",
            );
            return true;
        }
        false
    }

    fn lower_program(&mut self, program: &Program) {
        // Pass 1: top-level variables (must be declared before event bodies reference them).
        for item in &program.items {
            if let TopItem::GlobalVar { name, init, span } = item {
                self.lower_global_var(name, init, *span);
            }
        }

        // Pass 2: lifecycle event functions.
        for item in &program.items {
            if let TopItem::FnDef {
                name,
                params,
                body,
                span,
            } = item
            {
                self.lower_event_fn(name, params, body, *span);
            }
        }
    }

    fn lower_global_var(&mut self, name: &str, init: &Expr, span: Span) {
        if !is_valid_identifier(name) {
            self.err(
                span,
                format!("variable '{name}' is not a valid non-reserved Rhai identifier"),
            );
            return;
        }
        if self.declared_vars.contains_key(name) {
            self.err(span, format!("duplicate variable declaration '{name}'"));
            return;
        }
        let Some(lit) = eval_const_literal(init) else {
            self.err(
                init.span(),
                format!(
                    "top-level variable '{name}' must be initialized with a constant literal (bool, int, float, string, vec2, or vec3)"
                ),
            );
            return;
        };
        let var_type = lit.var_type();
        self.declared_vars.insert(name.to_owned(), var_type);
        self.graph.variables.push(VisualVariable {
            name: name.to_owned(),
            var_type,
            initial: lit,
        });
    }

    fn lower_event_fn(&mut self, name: &str, params: &[String], body: &[Stmt], span: Span) {
        let (kind, default_id, param_pin): (VisualNodeKind, &str, Option<(&str, ValueHint)>) =
            match name {
                "on_start" => (VisualNodeKind::OnStart, "ev_start", None),
                "on_update" => (
                    VisualNodeKind::OnUpdate,
                    "ev_update",
                    Some(("dt", ValueHint::Float)),
                ),
                "on_fixed_update" => (
                    VisualNodeKind::OnFixedUpdate,
                    "ev_fixed_update",
                    Some(("dt", ValueHint::Float)),
                ),
                "on_collision" => (
                    VisualNodeKind::OnCollision,
                    "ev_collision",
                    Some(("other", ValueHint::Any)),
                ),
                "on_trigger_enter" => (
                    VisualNodeKind::OnTriggerEnter,
                    "ev_trigger_enter",
                    Some(("other", ValueHint::Any)),
                ),
                "on_trigger_exit" => (
                    VisualNodeKind::OnTriggerExit,
                    "ev_trigger_exit",
                    Some(("other", ValueHint::Any)),
                ),
                "on_animation_event" => (
                    VisualNodeKind::OnAnimationEvent,
                    "ev_anim_event",
                    Some(("name", ValueHint::String)),
                ),
                _ => {
                    self.err(
                        span,
                        format!(
                            "unsupported function '{name}'; visual scripts support lifecycle hooks: on_start, on_update, on_fixed_update, on_collision, on_trigger_enter, on_trigger_exit, on_animation_event"
                        ),
                    );
                    return;
                }
            };

        if !self.seen_events.insert(name.to_owned()) {
            self.err(span, format!("duplicate event handler '{name}'"));
            return;
        }

        let max_params = usize::from(param_pin.is_some());
        if params.len() > max_params {
            self.err(
                span,
                format!(
                    "event handler '{name}' accepts at most {max_params} parameter(s), found {}",
                    params.len()
                ),
            );
            return;
        }

        let tag = self.line_node_tags.get(&span.line).cloned();
        let existing_ev_id = self.existing_graph.and_then(|eg| {
            eg.nodes
                .iter()
                .find(|n| std::mem::discriminant(&n.kind) == std::mem::discriminant(&kind))
                .map(|n| n.id.clone())
        });
        let preferred = tag
            .as_deref()
            .or(existing_ev_id.as_deref())
            .unwrap_or(default_id);
        let from_tag = tag
            .as_deref()
            .is_some_and(|t| is_valid_node_id(t) && !self.used_node_ids.contains(t));
        let ev_id = self.alloc_node_id(Some(preferred), "ev");
        self.current_event_id = Some(ev_id.clone());
        self.add_node_with_id(ev_id.clone(), kind, Some(span.line), from_tag);

        self.scopes.clear();
        self.var_versions.clear();
        self.break_cache.clear();
        self.push_scope();

        if let (Some((pin_name, hint)), Some(param_name)) = (param_pin, params.first()) {
            self.bind_local(
                param_name.clone(),
                LocalEntry {
                    source: DataRef {
                        node_id: ev_id.clone(),
                        pin: pin_name.to_owned(),
                        hint,
                        special: SpecialSource::None,
                        read_vars: HashSet::new(),
                    },
                    captured_versions: HashMap::new(),
                    is_alias: false,
                    let_line: span.line,
                    let_tag: None,
                    break_node_id: None,
                },
            );
        }

        if let Some(chain) = self.lower_stmt_list(body) {
            self.add_edge(&ev_id, "exec", &chain.first, "exec");
        }

        self.pop_scope();
        self.current_event_id = None;
    }

    fn lower_stmt_list(&mut self, stmts: &[Stmt]) -> Option<ExecChain> {
        let mut first: Option<String> = None;
        let mut tail: Option<(String, String)> = None;
        let mut ended_span: Option<Span> = None;

        let mut idx = 0usize;
        while idx < stmts.len() {
            let stmt = &stmts[idx];

            // Handle `// sequence` marker: consumes all remaining statements in this block.
            if let Stmt::Sequence { node_id, span } = stmt {
                if ended_span.is_some() {
                    self.err(
                        *span,
                        "unreachable statement after terminating node in the same block",
                    );
                    break;
                }
                let seq_id = self.add_node(
                    VisualNodeKind::Sequence,
                    Some(span.line),
                    node_id.as_deref(),
                );
                if let Some((prev_node, prev_pin)) = tail.take() {
                    self.add_edge(&prev_node, &prev_pin, &seq_id, "exec");
                } else {
                    first = Some(seq_id.clone());
                }
                self.lower_sequence_branches(&seq_id, &stmts[idx + 1..]);
                return first.map(|f| ExecChain {
                    first: f,
                    tail: None,
                });
            }

            if let Stmt::Let { name, value, span } = stmt {
                if ended_span.is_some() {
                    self.err(
                        *span,
                        "unreachable statement after terminating node in the same block",
                    );
                    idx += 1;
                    continue;
                }
                self.lower_local_let(name, value, *span);
                idx += 1;
                continue;
            }

            if ended_span.is_some() {
                self.err(
                    stmt_span(stmt),
                    "unreachable statement after terminating node (e.g. despawn_self) in the same block",
                );
                idx += 1;
                continue;
            }

            if let Some(step) = self.lower_exec_stmt(stmt) {
                if let Some((prev_node, prev_pin)) = tail.take() {
                    self.add_edge(&prev_node, &prev_pin, &step.first, "exec");
                } else {
                    first = Some(step.first);
                }
                if step.tail.is_none() {
                    ended_span = Some(stmt_span(stmt));
                }
                tail = step.tail;
            }
            idx += 1;
        }

        first.map(|f| ExecChain { first: f, tail })
    }

    fn lower_sequence_branches(&mut self, seq_id: &str, rest: &[Stmt]) {
        // Group leading `Let` statements with the exec statement that follows them.
        let mut groups: Vec<&[Stmt]> = Vec::new();
        let mut group_start = 0usize;
        for (i, stmt) in rest.iter().enumerate() {
            if !matches!(stmt, Stmt::Let { .. }) {
                groups.push(&rest[group_start..=i]);
                group_start = i + 1;
            }
        }
        if group_start < rest.len() {
            // Trailing pure `let` statements without an exec consumer.
            for stmt in &rest[group_start..] {
                if let Stmt::Let { name, value, span } = stmt {
                    self.lower_local_let(name, value, *span);
                }
            }
        }

        let pins = ["then_0", "then_1", "then_2"];
        if groups.len() <= 3 {
            for (slot, group) in groups.into_iter().enumerate() {
                if let Some(chain) = self.lower_stmt_list(group) {
                    self.add_edge(seq_id, pins[slot], &chain.first, "exec");
                }
            }
        } else {
            // Put first group on then_0, second on then_1, and chain the rest on then_2.
            if let Some(c0) = self.lower_stmt_list(groups[0]) {
                self.add_edge(seq_id, "then_0", &c0.first, "exec");
            }
            if let Some(c1) = self.lower_stmt_list(groups[1]) {
                self.add_edge(seq_id, "then_1", &c1.first, "exec");
            }
            let tail_start = groups[0].len() + groups[1].len();
            if let Some(c2) = self.lower_stmt_list(&rest[tail_start..]) {
                self.add_edge(seq_id, "then_2", &c2.first, "exec");
            }
        }
    }

    fn lower_local_let(&mut self, name: &str, value: &Expr, span: Span) {
        let let_tag = self.line_node_tags.get(&span.line).cloned();

        // Check if `let alias = other_local;` (e.g. Emitter's `BreakVec3` pattern:
        // `let __vscript_v_2 = __vscript_v_1; // @node:break_v`).
        if let Expr::Ident {
            name: rhs_name,
            span: rhs_span,
        } = value
            && let Some((_, existing)) = self.lookup_local(rhs_name)
        {
            let cloned = existing.clone();
            self.check_local_freshness(rhs_name, &cloned, *rhs_span);
            let captured = cloned.captured_versions.clone();
            self.bind_local(
                name.to_owned(),
                LocalEntry {
                    source: cloned.source,
                    captured_versions: captured,
                    is_alias: true,
                    let_line: span.line,
                    let_tag,
                    break_node_id: None,
                },
            );
            return;
        }

        let Some(data_ref) = self.lower_expr_as_node(value, Some(span.line), let_tag.as_deref())
        else {
            return;
        };
        let captured_versions = self.snapshot_var_versions(&data_ref.read_vars);
        self.bind_local(
            name.to_owned(),
            LocalEntry {
                source: data_ref,
                captured_versions,
                is_alias: false,
                let_line: span.line,
                let_tag,
                break_node_id: None,
            },
        );
    }

    fn lower_exec_stmt(&mut self, stmt: &Stmt) -> Option<ExecChain> {
        match stmt {
            Stmt::Assign {
                name,
                op,
                value,
                span,
            } => self.lower_assign(name, *op, value, *span),
            Stmt::PropAssign {
                object,
                property,
                op,
                value,
                span,
            } => self.lower_prop_assign(object, property, *op, value, *span),
            Stmt::If {
                condition,
                then_branch,
                else_branch,
                else_line,
                span,
            } => self.lower_if_stmt(
                condition,
                then_branch,
                else_branch.as_deref(),
                *else_line,
                *span,
            ),
            Stmt::ForRange {
                var_name,
                start,
                end,
                inclusive,
                body,
                span,
            } => self.lower_for_range(var_name, start, end, *inclusive, body, *span),
            Stmt::While {
                condition,
                body,
                span,
            } => self.lower_while_stmt(condition, body, *span),
            Stmt::Loop { body, span } => self.lower_loop_stmt(body, *span),
            Stmt::Expr { expr, span } => self.lower_expr_stmt(expr, *span),
            Stmt::Break { span } => {
                self.err(
                    *span,
                    "standalone `break` is not supported in visual graphs (use a `while` condition instead)",
                );
                None
            }
            Stmt::Continue { span } => {
                self.err(
                    *span,
                    "`continue` is not supported in visual graphs (use an `if` branch inside the loop body instead)",
                );
                None
            }
            Stmt::Return { span } => {
                self.err(
                    *span,
                    "`return` is not supported in visual graphs (use an `if` branch to skip remaining nodes)",
                );
                None
            }
            Stmt::Let { .. } | Stmt::Sequence { .. } => None,
        }
    }

    fn lower_assign(
        &mut self,
        name: &str,
        op: AssignOp,
        value: &Expr,
        span: Span,
    ) -> Option<ExecChain> {
        if self.lookup_local(name).is_some() {
            self.err(
                span,
                format!(
                    "cannot reassign local variable '{name}' in a visual graph; declare `let {name} = ...;` at the top level (without shadowing it locally) to mutate it"
                ),
            );
            return None;
        }
        let Some(&var_type) = self.declared_vars.get(name) else {
            self.err(
                span,
                format!(
                    "assignment to undeclared variable '{name}'; declare `let {name} = ...;` at the top level"
                ),
            );
            return None;
        };

        let hint = ValueHint::from_var_type(var_type);
        let default_lit = hint.default_literal();

        let (inline_lit, wire) = match op {
            AssignOp::Assign => {
                if let Some(lit) = eval_const_literal(value) {
                    (lit, None)
                } else {
                    let src = self.lower_expr_as_node(value, None, None)?;
                    if self.reject_raw_raycast(&src, value.span()) {
                        return None;
                    }
                    (default_lit, Some(src))
                }
            }
            AssignOp::AddAssign
            | AssignOp::SubAssign
            | AssignOp::MulAssign
            | AssignOp::DivAssign => {
                let bin_op = match op {
                    AssignOp::AddAssign => BinOp::Add,
                    AssignOp::SubAssign => BinOp::Sub,
                    AssignOp::MulAssign => BinOp::Mul,
                    AssignOp::DivAssign => BinOp::Div,
                    AssignOp::Assign => unreachable!(),
                };
                let synthetic = Expr::Binary {
                    op: bin_op,
                    lhs: Box::new(Expr::Ident {
                        name: name.to_owned(),
                        span,
                    }),
                    rhs: Box::new(value.clone()),
                    span,
                };
                let src = self.lower_expr_as_node(&synthetic, None, None)?;
                (default_lit, Some(src))
            }
        };

        let node_id = self.add_node(
            VisualNodeKind::SetVar {
                name: name.to_owned(),
                value: inline_lit,
            },
            Some(span.line),
            None,
        );
        if let Some(src) = wire {
            self.refine_shorthand_prop_type(&src.node_id, hint);
            self.add_edge(&src.node_id, &src.pin, &node_id, "value");
        }
        self.bump_var_version(name);

        Some(ExecChain {
            first: node_id.clone(),
            tail: Some((node_id, "exec".to_owned())),
        })
    }

    fn lower_prop_assign(
        &mut self,
        object: &str,
        property: &str,
        op: AssignOp,
        value: &Expr,
        span: Span,
    ) -> Option<ExecChain> {
        if op == AssignOp::Assign
            && object == "transform"
            && (property == "translation" || property == "position")
        {
            if let Some([x, y, z]) = eval_const_vec3(value) {
                let node_id = self.add_node(
                    VisualNodeKind::SetPosition { x, y, z },
                    Some(span.line),
                    None,
                );
                self.bump_var_version(STATE_TRANSFORM);
                return Some(ExecChain {
                    first: node_id.clone(),
                    tail: Some((node_id, "exec".to_owned())),
                });
            }
            let pos = self.lower_expr_as_node(value, None, None)?;
            if self.reject_raw_raycast(&pos, value.span()) {
                return None;
            }
            self.refine_shorthand_prop_type(&pos.node_id, ValueHint::Vec3);
            let node_id = self.add_node(
                VisualNodeKind::SetPosition {
                    x: 0.0,
                    y: 0.0,
                    z: 0.0,
                },
                Some(span.line),
                None,
            );
            self.add_edge(&pos.node_id, &pos.pin, &node_id, "pos");
            self.bump_var_version(STATE_TRANSFORM);
            return Some(ExecChain {
                first: node_id.clone(),
                tail: Some((node_id, "exec".to_owned())),
            });
        }
        let op_sym = match op {
            AssignOp::Assign => "=",
            AssignOp::AddAssign => "+=",
            AssignOp::SubAssign => "-=",
            AssignOp::MulAssign => "*=",
            AssignOp::DivAssign => "/=",
        };
        self.err(
            span,
            format!("unsupported property assignment '{object}.{property} {op_sym} ...' in visual graph"),
        );
        None
    }

    fn lower_if_stmt(
        &mut self,
        condition: &Expr,
        then_branch: &[Stmt],
        else_branch: Option<&[Stmt]>,
        else_line: Option<usize>,
        span: Span,
    ) -> Option<ExecChain> {
        let cond_src = self.lower_expr_as_node(condition, None, None)?;
        if self.reject_raw_raycast(&cond_src, condition.span()) {
            return None;
        }
        self.refine_shorthand_prop_type(&cond_src.node_id, ValueHint::Bool);
        let branch_id = self.add_node(VisualNodeKind::Branch, Some(span.line), None);
        if let Some(el_line) = else_line {
            self.line_to_node.insert(el_line, branch_id.clone());
        }
        self.add_edge(&cond_src.node_id, &cond_src.pin, &branch_id, "condition");

        let before_versions = self.var_versions.clone();

        self.push_scope();
        if let Some(then_chain) = self.lower_stmt_list(then_branch) {
            self.add_edge(&branch_id, "then", &then_chain.first, "exec");
        }
        self.pop_scope();
        let after_then_versions = self.var_versions.clone();

        if let Some(else_stmts) = else_branch {
            self.var_versions = before_versions;
            self.push_scope();
            if let Some(else_chain) = self.lower_stmt_list(else_stmts) {
                self.add_edge(&branch_id, "else", &else_chain.first, "exec");
            }
            self.pop_scope();
            // Merge max version for every mutated variable across both branches.
            for (k, v) in after_then_versions {
                let entry = self.var_versions.entry(k).or_insert(0);
                *entry = (*entry).max(v);
            }
        }

        Some(ExecChain {
            first: branch_id.clone(),
            tail: Some((branch_id, "next".to_owned())),
        })
    }

    fn lower_for_range(
        &mut self,
        var_name: &str,
        start: &Expr,
        end: &Expr,
        inclusive: bool,
        body: &[Stmt],
        span: Span,
    ) -> Option<ExecChain> {
        let (start_inline, start_wire) = if let Some(n) = eval_const_i64(start) {
            (n, None)
        } else {
            let src = self.lower_expr_as_node(start, None, None)?;
            if self.reject_raw_raycast(&src, start.span()) {
                return None;
            }
            self.refine_shorthand_prop_type(&src.node_id, ValueHint::Int);
            (0, Some(src))
        };

        let (end_inline, end_wire) = if let Some(n) = eval_const_i64(end) {
            let adjusted = if inclusive { n.saturating_add(1) } else { n };
            (adjusted, None)
        } else if inclusive {
            let plus_one = Expr::Binary {
                op: BinOp::Add,
                lhs: Box::new(end.clone()),
                rhs: Box::new(Expr::Int { value: 1, span }),
                span,
            };
            let src = self.lower_expr_as_node(&plus_one, None, None)?;
            (0, Some(src))
        } else {
            let src = self.lower_expr_as_node(end, None, None)?;
            if self.reject_raw_raycast(&src, end.span()) {
                return None;
            }
            self.refine_shorthand_prop_type(&src.node_id, ValueHint::Int);
            (0, Some(src))
        };

        let for_id = self.add_node(
            VisualNodeKind::ForRange {
                start: start_inline,
                end: end_inline,
            },
            Some(span.line),
            None,
        );
        if let Some(src) = start_wire {
            self.add_edge(&src.node_id, &src.pin, &for_id, "start");
        }
        if let Some(src) = end_wire {
            self.add_edge(&src.node_id, &src.pin, &for_id, "end");
        }

        self.bump_vars_assigned_in(body);
        self.push_scope();
        self.bind_local(
            var_name.to_owned(),
            LocalEntry {
                source: DataRef {
                    node_id: for_id.clone(),
                    pin: "index".to_owned(),
                    hint: ValueHint::Int,
                    special: SpecialSource::None,
                    read_vars: HashSet::new(),
                },
                captured_versions: HashMap::new(),
                is_alias: false,
                let_line: span.line,
                let_tag: None,
                break_node_id: None,
            },
        );
        if let Some(body_chain) = self.lower_stmt_list(body) {
            self.add_edge(&for_id, "body", &body_chain.first, "exec");
        }
        self.pop_scope();

        Some(ExecChain {
            first: for_id.clone(),
            tail: Some((for_id, "completed".to_owned())),
        })
    }

    fn lower_while_stmt(
        &mut self,
        condition: &Expr,
        body: &[Stmt],
        span: Span,
    ) -> Option<ExecChain> {
        self.bump_vars_assigned_in(body);
        let cond_src = self.lower_expr_as_node(condition, None, None)?;
        if self.reject_raw_raycast(&cond_src, condition.span()) {
            return None;
        }
        self.refine_shorthand_prop_type(&cond_src.node_id, ValueHint::Bool);
        let while_id = self.add_node(VisualNodeKind::While, Some(span.line), None);
        self.add_edge(&cond_src.node_id, &cond_src.pin, &while_id, "condition");

        self.push_scope();
        if let Some(body_chain) = self.lower_stmt_list(body) {
            self.add_edge(&while_id, "body", &body_chain.first, "exec");
        }
        self.pop_scope();

        Some(ExecChain {
            first: while_id.clone(),
            tail: Some((while_id, "completed".to_owned())),
        })
    }

    /// Recognizes the `loop { let ...; if !(cond) { break; } ...body... }` pattern emitted
    /// by `visual_graph::Emitter` for `VisualNodeKind::While`.
    fn lower_loop_stmt(&mut self, body: &[Stmt], span: Span) -> Option<ExecChain> {
        self.bump_vars_assigned_in(body);
        let mut idx = 0usize;
        self.push_scope();

        while idx < body.len() {
            if let Stmt::Let { name, value, span: lspan } = &body[idx] {
                self.lower_local_let(name, value, *lspan);
                idx += 1;
            } else {
                break;
            }
        }

        let guard = match body.get(idx) {
            Some(Stmt::If {
                condition,
                then_branch,
                else_branch: None,
                span: guard_span,
                ..
            }) if then_branch.len() == 1 && matches!(then_branch[0], Stmt::Break { .. }) => {
                Some((condition, guard_span.line))
            }
            _ => None,
        };

        let Some((raw_guard, guard_line)) = guard else {
            self.pop_scope();
            self.err(
                span,
                "unsupported `loop` without a leading `if !(condition) { break; }` guard; use `while condition { ... }` instead",
            );
            return None;
        };

        // If guard is `!(cond)`, the while condition is `cond`; otherwise negate it with `!guard`.
        let cond_src = match raw_guard {
            Expr::Unary {
                op: UnaryOp::Not,
                expr,
                ..
            } => self.lower_expr_as_node(expr, None, None),
            other => {
                let negated = Expr::Unary {
                    op: UnaryOp::Not,
                    expr: Box::new(other.clone()),
                    span: other.span(),
                };
                self.lower_expr_as_node(&negated, None, None)
            }
        };

        let Some(cond_src) = cond_src else {
            self.pop_scope();
            return None;
        };
        if self.reject_raw_raycast(&cond_src, raw_guard.span()) {
            self.pop_scope();
            return None;
        }
        self.refine_shorthand_prop_type(&cond_src.node_id, ValueHint::Bool);

        let while_id = self.add_node(VisualNodeKind::While, Some(span.line), None);
        self.line_to_node.insert(guard_line, while_id.clone());
        self.add_edge(&cond_src.node_id, &cond_src.pin, &while_id, "condition");

        let rest_body = &body[idx + 1..];
        if let Some(body_chain) = self.lower_stmt_list(rest_body) {
            self.add_edge(&while_id, "body", &body_chain.first, "exec");
        }
        self.pop_scope();

        Some(ExecChain {
            first: while_id.clone(),
            tail: Some((while_id, "completed".to_owned())),
        })
    }

    fn lower_expr_stmt(&mut self, expr: &Expr, span: Span) -> Option<ExecChain> {
        match expr {
            Expr::Call { name, args, .. } if name == "log" => {
                self.lower_log_call(args, span)
            }
            Expr::MethodCall {
                receiver,
                method,
                args,
                ..
            } => {
                let Expr::Ident { name: obj, .. } = receiver.as_ref() else {
                    self.err(
                        span,
                        format!("unsupported statement method call '.{method}(...)' in visual graph"),
                    );
                    return None;
                };
                self.lower_api_exec_call(obj, method, args, span)
            }
            _ => {
                self.err(
                    span,
                    "expression statement has no visual exec node; assign it to a variable (`let x = ...;`) or call a gameplay API method",
                );
                None
            }
        }
    }

    fn lower_api_exec_call(
        &mut self,
        obj: &str,
        method: &str,
        args: &[Expr],
        span: Span,
    ) -> Option<ExecChain> {
        match (obj, method) {
            ("transform", "translate") => match args.len() {
                1 => {
                    if let Some([x, y, z]) = eval_const_vec3(&args[0]) {
                        let id = self.add_node(
                            VisualNodeKind::Translate { x, y, z },
                            Some(span.line),
                            None,
                        );
                        self.bump_var_version(STATE_TRANSFORM);
                        return Some(ExecChain {
                            first: id.clone(),
                            tail: Some((id, "exec".to_owned())),
                        });
                    }
                    let delta = self.lower_expr_as_node(&args[0], None, None)?;
                    if self.reject_raw_raycast(&delta, args[0].span()) {
                        return None;
                    }
                    self.refine_shorthand_prop_type(&delta.node_id, ValueHint::Vec3);
                    let id = self.add_node(
                        VisualNodeKind::Translate {
                            x: 0.0,
                            y: 0.0,
                            z: 0.0,
                        },
                        Some(span.line),
                        None,
                    );
                    self.add_edge(&delta.node_id, &delta.pin, &id, "delta");
                    self.bump_var_version(STATE_TRANSFORM);
                    Some(ExecChain {
                        first: id.clone(),
                        tail: Some((id, "exec".to_owned())),
                    })
                }
                3 => {
                    let (x, wx) = self.lower_f32_arg(&args[0])?;
                    let (y, wy) = self.lower_f32_arg(&args[1])?;
                    let (z, wz) = self.lower_f32_arg(&args[2])?;
                    let id = self.add_node(
                        VisualNodeKind::Translate { x, y, z },
                        Some(span.line),
                        None,
                    );
                    self.wire_optional_pin(wx, &id, "x");
                    self.wire_optional_pin(wy, &id, "y");
                    self.wire_optional_pin(wz, &id, "z");
                    self.bump_var_version(STATE_TRANSFORM);
                    Some(ExecChain {
                        first: id.clone(),
                        tail: Some((id, "exec".to_owned())),
                    })
                }
                _ => {
                    self.err(
                        span,
                        "transform.translate expects 1 Vec3 argument or 3 numeric arguments (x, y, z)",
                    );
                    None
                }
            },
            ("transform", "set_translation") => match args.len() {
                1 => {
                    if let Some([x, y, z]) = eval_const_vec3(&args[0]) {
                        let id = self.add_node(
                            VisualNodeKind::SetPosition { x, y, z },
                            Some(span.line),
                            None,
                        );
                        self.bump_var_version(STATE_TRANSFORM);
                        return Some(ExecChain {
                            first: id.clone(),
                            tail: Some((id, "exec".to_owned())),
                        });
                    }
                    let pos = self.lower_expr_as_node(&args[0], None, None)?;
                    if self.reject_raw_raycast(&pos, args[0].span()) {
                        return None;
                    }
                    self.refine_shorthand_prop_type(&pos.node_id, ValueHint::Vec3);
                    let id = self.add_node(
                        VisualNodeKind::SetPosition {
                            x: 0.0,
                            y: 0.0,
                            z: 0.0,
                        },
                        Some(span.line),
                        None,
                    );
                    self.add_edge(&pos.node_id, &pos.pin, &id, "pos");
                    self.bump_var_version(STATE_TRANSFORM);
                    Some(ExecChain {
                        first: id.clone(),
                        tail: Some((id, "exec".to_owned())),
                    })
                }
                3 => {
                    let (x, wx) = self.lower_f32_arg(&args[0])?;
                    let (y, wy) = self.lower_f32_arg(&args[1])?;
                    let (z, wz) = self.lower_f32_arg(&args[2])?;
                    let id = self.add_node(
                        VisualNodeKind::SetPosition { x, y, z },
                        Some(span.line),
                        None,
                    );
                    self.wire_optional_pin(wx, &id, "x");
                    self.wire_optional_pin(wy, &id, "y");
                    self.wire_optional_pin(wz, &id, "z");
                    self.bump_var_version(STATE_TRANSFORM);
                    Some(ExecChain {
                        first: id.clone(),
                        tail: Some((id, "exec".to_owned())),
                    })
                }
                _ => {
                    self.err(
                        span,
                        "transform.set_translation expects 1 Vec3 argument or 3 numeric arguments (x, y, z)",
                    );
                    None
                }
            },
            ("transform", "rotate_y") => {
                if args.len() != 1 {
                    self.err(span, "transform.rotate_y expects 1 argument (radians)");
                    return None;
                }
                let (radians, wr) = self.lower_f32_arg(&args[0])?;
                let id = self.add_node(VisualNodeKind::RotateY { radians }, Some(span.line), None);
                self.wire_optional_pin(wr, &id, "radians");
                self.bump_var_version(STATE_TRANSFORM);
                Some(ExecChain {
                    first: id.clone(),
                    tail: Some((id, "exec".to_owned())),
                })
            }
            ("entity", "set_field" | "set_component_field") => {
                if args.len() != 3 {
                    self.err(
                        span,
                        format!("entity.{method} expects 3 arguments (component, field, value)"),
                    );
                    return None;
                }
                let Some(component) = eval_const_string(&args[0]) else {
                    self.err(
                        args[0].span(),
                        "entity.set_field component name must be a string literal",
                    );
                    return None;
                };
                let Some(field) = eval_const_string(&args[1]) else {
                    self.err(
                        args[1].span(),
                        "entity.set_field field name must be a string literal",
                    );
                    return None;
                };
                let (value, wire) = if let Some(lit) = eval_const_literal(&args[2]) {
                    (lit, None)
                } else {
                    let src = self.lower_expr_as_node(&args[2], None, None)?;
                    if self.reject_raw_raycast(&src, args[2].span()) {
                        return None;
                    }
                    (src.hint.default_literal(), Some(src))
                };
                let state_key = field_state_key(&component, &field);
                let id = self.add_node(
                    VisualNodeKind::SetField {
                        component,
                        field,
                        value,
                    },
                    Some(span.line),
                    None,
                );
                self.wire_optional_pin(wire, &id, "value");
                self.bump_var_version(&state_key);
                Some(ExecChain {
                    first: id.clone(),
                    tail: Some((id, "exec".to_owned())),
                })
            }
            ("physics", "apply_impulse_2d") => {
                if args.len() != 2 {
                    self.err(span, "physics.apply_impulse_2d expects 2 arguments (x, y)");
                    return None;
                }
                let (x, wx) = self.lower_f32_arg(&args[0])?;
                let (y, wy) = self.lower_f32_arg(&args[1])?;
                let id = self.add_node(
                    VisualNodeKind::ApplyImpulse2D { x, y },
                    Some(span.line),
                    None,
                );
                self.wire_optional_pin(wx, &id, "x");
                self.wire_optional_pin(wy, &id, "y");
                Some(ExecChain {
                    first: id.clone(),
                    tail: Some((id, "exec".to_owned())),
                })
            }
            ("physics", "apply_impulse_3d") => {
                if args.len() != 3 {
                    self.err(
                        span,
                        "physics.apply_impulse_3d expects 3 arguments (x, y, z)",
                    );
                    return None;
                }
                let (x, wx) = self.lower_f32_arg(&args[0])?;
                let (y, wy) = self.lower_f32_arg(&args[1])?;
                let (z, wz) = self.lower_f32_arg(&args[2])?;
                let id = self.add_node(
                    VisualNodeKind::ApplyImpulse3D { x, y, z },
                    Some(span.line),
                    None,
                );
                self.wire_optional_pin(wx, &id, "x");
                self.wire_optional_pin(wy, &id, "y");
                self.wire_optional_pin(wz, &id, "z");
                Some(ExecChain {
                    first: id.clone(),
                    tail: Some((id, "exec".to_owned())),
                })
            }
            ("physics", "move_character_2d") => {
                if args.len() != 2 {
                    self.err(span, "physics.move_character_2d expects 2 arguments (x, y)");
                    return None;
                }
                let (x, wx) = self.lower_f32_arg(&args[0])?;
                let (y, wy) = self.lower_f32_arg(&args[1])?;
                let id = self.add_node(
                    VisualNodeKind::MoveCharacter2D { x, y },
                    Some(span.line),
                    None,
                );
                self.wire_optional_pin(wx, &id, "x");
                self.wire_optional_pin(wy, &id, "y");
                Some(ExecChain {
                    first: id.clone(),
                    tail: Some((id, "exec".to_owned())),
                })
            }
            ("physics", "move_character_3d") => {
                if args.len() != 3 {
                    self.err(
                        span,
                        "physics.move_character_3d expects 3 arguments (x, y, z)",
                    );
                    return None;
                }
                let (x, wx) = self.lower_f32_arg(&args[0])?;
                let (y, wy) = self.lower_f32_arg(&args[1])?;
                let (z, wz) = self.lower_f32_arg(&args[2])?;
                let id = self.add_node(
                    VisualNodeKind::MoveCharacter3D { x, y, z },
                    Some(span.line),
                    None,
                );
                self.wire_optional_pin(wx, &id, "x");
                self.wire_optional_pin(wy, &id, "y");
                self.wire_optional_pin(wz, &id, "z");
                Some(ExecChain {
                    first: id.clone(),
                    tail: Some((id, "exec".to_owned())),
                })
            }
            ("audio", "play") => {
                if args.len() != 1 {
                    self.err(span, "audio.play expects 1 argument (clip)");
                    return None;
                }
                let (clip, wire) = self.lower_string_arg(&args[0])?;
                let id = self.add_node(VisualNodeKind::PlayAudio { clip }, Some(span.line), None);
                self.wire_optional_pin(wire, &id, "clip");
                Some(ExecChain {
                    first: id.clone(),
                    tail: Some((id, "exec".to_owned())),
                })
            }
            ("audio", "play_emitter") => {
                if !args.is_empty() {
                    self.err(span, "audio.play_emitter expects 0 arguments");
                    return None;
                }
                let id = self.add_node(VisualNodeKind::PlayEmitter, Some(span.line), None);
                Some(ExecChain {
                    first: id.clone(),
                    tail: Some((id, "exec".to_owned())),
                })
            }
            ("animation", "play_sprite") => {
                if args.len() != 1 {
                    self.err(span, "animation.play_sprite expects 1 argument (state)");
                    return None;
                }
                let (state, wire) = self.lower_string_arg(&args[0])?;
                let id = self.add_node(
                    VisualNodeKind::PlaySpriteAnimation { state },
                    Some(span.line),
                    None,
                );
                self.wire_optional_pin(wire, &id, "state");
                Some(ExecChain {
                    first: id.clone(),
                    tail: Some((id, "exec".to_owned())),
                })
            }
            ("animation", "play_model") => {
                if args.len() != 1 {
                    self.err(span, "animation.play_model expects 1 argument (state)");
                    return None;
                }
                let (state, wire) = self.lower_string_arg(&args[0])?;
                let id = self.add_node(
                    VisualNodeKind::PlayModelAnimation { state },
                    Some(span.line),
                    None,
                );
                self.wire_optional_pin(wire, &id, "state");
                Some(ExecChain {
                    first: id.clone(),
                    tail: Some((id, "exec".to_owned())),
                })
            }
            ("events", "emit") => {
                if args.len() != 2 {
                    self.err(span, "events.emit expects 2 arguments (name, payload)");
                    return None;
                }
                let Some(ev_name) = eval_const_string(&args[0]) else {
                    self.err(
                        args[0].span(),
                        "events.emit event name must be a string literal",
                    );
                    return None;
                };
                // Inline `payload` is always emitted as a string; wire non-string literals via Literal node
                // so integer/float/bool/vec payloads preserve exact runtime types!
                let (payload, wire) = if let Some(s) = eval_const_string(&args[1]) {
                    (s, None)
                } else {
                    let src = self.lower_expr_as_node(&args[1], None, None)?;
                    if self.reject_raw_raycast(&src, args[1].span()) {
                        return None;
                    }
                    (String::new(), Some(src))
                };
                let id = self.add_node(
                    VisualNodeKind::EmitEvent {
                        name: ev_name,
                        payload,
                    },
                    Some(span.line),
                    None,
                );
                self.wire_optional_pin(wire, &id, "payload");
                Some(ExecChain {
                    first: id.clone(),
                    tail: Some((id, "exec".to_owned())),
                })
            }
            ("world", "spawn_prefab") => {
                if args.len() != 4 {
                    self.err(
                        span,
                        "world.spawn_prefab expects 4 arguments (path, x, y, z)",
                    );
                    return None;
                }
                let Some(path) = eval_const_string(&args[0]) else {
                    self.err(
                        args[0].span(),
                        "world.spawn_prefab prefab path must be a string literal",
                    );
                    return None;
                };
                let (x, wx) = self.lower_f32_arg(&args[1])?;
                let (y, wy) = self.lower_f32_arg(&args[2])?;
                let (z, wz) = self.lower_f32_arg(&args[3])?;
                let id = self.add_node(
                    VisualNodeKind::SpawnPrefab { path, x, y, z },
                    Some(span.line),
                    None,
                );
                self.wire_optional_pin(wx, &id, "x");
                self.wire_optional_pin(wy, &id, "y");
                self.wire_optional_pin(wz, &id, "z");
                Some(ExecChain {
                    first: id.clone(),
                    tail: Some((id, "exec".to_owned())),
                })
            }
            ("world", "despawn_self") | ("entity", "despawn") => {
                if !args.is_empty() {
                    self.err(span, format!("{obj}.{method} expects 0 arguments"));
                    return None;
                }
                let id = self.add_node(VisualNodeKind::DespawnSelf, Some(span.line), None);
                Some(ExecChain {
                    first: id,
                    tail: None,
                })
            }
            ("events", "log") => self.lower_log_call(args, span),
            _ => {
                self.err(
                    span,
                    format!("unsupported API call '{obj}.{method}(...)' in visual script graph"),
                );
                None
            }
        }
    }

    fn lower_log_call(&mut self, args: &[Expr], span: Span) -> Option<ExecChain> {
        if args.len() != 1 {
            self.err(span, "events.log expects 1 argument (message)");
            return None;
        }
        let (message, wire) = if let Some(s) = eval_const_string(&args[0]) {
            (s, None)
        } else {
            let src = self.lower_expr_as_node(&args[0], None, None)?;
            if self.reject_raw_raycast(&src, args[0].span()) {
                return None;
            }
            (String::new(), Some(src))
        };
        let id = self.add_node(VisualNodeKind::Log { message }, Some(span.line), None);
        self.wire_optional_pin(wire, &id, "message");
        Some(ExecChain {
            first: id.clone(),
            tail: Some((id, "exec".to_owned())),
        })
    }

    fn lower_f32_arg(&mut self, expr: &Expr) -> Option<(f32, Option<DataRef>)> {
        if let Some(val) = eval_const_f32(expr) {
            return Some((val, None));
        }
        let src = self.lower_expr_as_node(expr, None, None)?;
        if self.reject_raw_raycast(&src, expr.span()) {
            return None;
        }
        Some((0.0, Some(src)))
    }

    fn lower_string_arg(&mut self, expr: &Expr) -> Option<(String, Option<DataRef>)> {
        if let Some(s) = eval_const_string(expr) {
            return Some((s, None));
        }
        let src = self.lower_expr_as_node(expr, None, None)?;
        if self.reject_raw_raycast(&src, expr.span()) {
            return None;
        }
        self.refine_shorthand_prop_type(&src.node_id, ValueHint::String);
        Some((String::new(), Some(src)))
    }

    fn refine_shorthand_prop_type(&mut self, node_id: &str, expected: ValueHint) {
        if expected == ValueHint::Any || !self.inferred_prop_nodes.remove(node_id) {
            return;
        }
        if let Some(node) = self.graph.nodes.iter_mut().find(|n| n.id == node_id)
            && let VisualNodeKind::GetProp { default_value, .. } = &mut node.kind
        {
            *default_value = expected.default_literal();
        }
    }

    fn wire_optional_pin(&mut self, wire: Option<DataRef>, target_node: &str, target_pin: &str) {
        if let Some(src) = wire {
            self.add_edge(&src.node_id, &src.pin, target_node, target_pin);
        }
    }

    /// Lowers any expression into a concrete `(node_id, pin)` data reference.
    fn lower_expr_as_node(
        &mut self,
        expr: &Expr,
        line_override: Option<usize>,
        preferred_id: Option<&str>,
    ) -> Option<DataRef> {
        let res = self.lower_expr_as_node_inner(expr, line_override, preferred_id)?;
        if line_override.is_none() {
            let is_pure = self
                .graph
                .nodes
                .iter()
                .find(|n| n.id == res.node_id)
                .is_some_and(|n| !is_exec_node(&n.kind));
            if is_pure {
                self.line_to_node
                    .insert(expr.span().line, res.node_id.clone());
            }
        }
        Some(res)
    }

    fn lower_expr_as_node_inner(
        &mut self,
        expr: &Expr,
        line_override: Option<usize>,
        preferred_id: Option<&str>,
    ) -> Option<DataRef> {
        match expr {
            Expr::Bool { value, .. } => {
                let id = self.add_pure_node(
                    VisualNodeKind::Literal {
                        value: VisualLiteral::Bool(*value),
                    },
                    vec![],
                    line_override,
                    preferred_id,
                );
                Some(DataRef {
                    node_id: id,
                    pin: "value".to_owned(),
                    hint: ValueHint::Bool,
                    special: SpecialSource::None,
                    read_vars: HashSet::new(),
                })
            }
            Expr::Int { value, .. } => {
                let id = self.add_pure_node(
                    VisualNodeKind::Literal {
                        value: VisualLiteral::Int(*value),
                    },
                    vec![],
                    line_override,
                    preferred_id,
                );
                Some(DataRef {
                    node_id: id,
                    pin: "value".to_owned(),
                    hint: ValueHint::Int,
                    special: SpecialSource::None,
                    read_vars: HashSet::new(),
                })
            }
            Expr::Float { value, .. } => {
                let id = self.add_pure_node(
                    VisualNodeKind::Literal {
                        value: VisualLiteral::Float(*value),
                    },
                    vec![],
                    line_override,
                    preferred_id,
                );
                Some(DataRef {
                    node_id: id,
                    pin: "value".to_owned(),
                    hint: ValueHint::Float,
                    special: SpecialSource::None,
                    read_vars: HashSet::new(),
                })
            }
            Expr::String { value, .. } => {
                let id = self.add_pure_node(
                    VisualNodeKind::Literal {
                        value: VisualLiteral::String(value.clone()),
                    },
                    vec![],
                    line_override,
                    preferred_id,
                );
                Some(DataRef {
                    node_id: id,
                    pin: "value".to_owned(),
                    hint: ValueHint::String,
                    special: SpecialSource::None,
                    read_vars: HashSet::new(),
                })
            }
            Expr::Unit { span } => {
                self.err(
                    *span,
                    "unit literal `()` can only be used in raycast hit checks (`ray != ()` / `ray == ()`)",
                );
                None
            }
            Expr::Ident { name, span } => {
                if let Some((_, entry)) = self.lookup_local(name) {
                    let cloned = entry.clone();
                    self.check_local_freshness(name, &cloned, *span);
                    return Some(cloned.source);
                }
                if let Some(&vt) = self.declared_vars.get(name) {
                    let id = self.add_pure_node(
                        VisualNodeKind::GetVar { name: name.clone() },
                        vec![],
                        line_override,
                        preferred_id,
                    );
                    let mut read_vars = HashSet::new();
                    read_vars.insert(name.clone());
                    return Some(DataRef {
                        node_id: id,
                        pin: "value".to_owned(),
                        hint: ValueHint::from_var_type(vt),
                        special: SpecialSource::None,
                        read_vars,
                    });
                }
                self.err(
                    *span,
                    format!(
                        "unknown identifier '{name}'; declare it at the top level with `let {name} = ...;` or bind it locally with `let {name} = ...;`"
                    ),
                );
                None
            }
            Expr::Unary { op, expr: inner, .. } => match op {
                UnaryOp::Pos => self.lower_expr_as_node(inner, line_override, preferred_id),
                UnaryOp::Neg => {
                    if let Some(lit) = eval_const_literal(expr) {
                        let hint = ValueHint::from_var_type(lit.var_type());
                        let id = self.add_pure_node(
                            VisualNodeKind::Literal { value: lit },
                            vec![],
                            line_override,
                            preferred_id,
                        );
                        return Some(DataRef {
                            node_id: id,
                            pin: "value".to_owned(),
                            hint,
                            special: SpecialSource::None,
                            read_vars: HashSet::new(),
                        });
                    }
                    let rhs = self.lower_expr_as_node(inner, None, None)?;
                    if self.reject_raw_raycast(&rhs, inner.span()) {
                        return None;
                    }
                    let zero = match rhs.hint {
                        ValueHint::Int => VisualLiteral::Int(0),
                        ValueHint::Vec2 => VisualLiteral::Vec2([0.0, 0.0]),
                        ValueHint::Vec3 => VisualLiteral::Vec3([0.0, 0.0, 0.0]),
                        _ => VisualLiteral::Float(0.0),
                    };
                    let id = self.add_pure_node(
                        VisualNodeKind::BinaryOp {
                            op: "sub".to_owned(),
                            a: zero.clone(),
                            b: zero,
                        },
                        vec![(rhs.node_id, rhs.pin, "b".to_owned())],
                        line_override,
                        preferred_id,
                    );
                    Some(DataRef {
                        node_id: id,
                        pin: "value".to_owned(),
                        hint: rhs.hint,
                        special: SpecialSource::None,
                        read_vars: rhs.read_vars,
                    })
                }
                UnaryOp::Not => {
                    if let Expr::Bool { value, .. } = inner.as_ref() {
                        let id = self.add_pure_node(
                            VisualNodeKind::Not { value: *value },
                            vec![],
                            line_override,
                            preferred_id,
                        );
                        return Some(DataRef {
                            node_id: id,
                            pin: "value".to_owned(),
                            hint: ValueHint::Bool,
                            special: SpecialSource::None,
                            read_vars: HashSet::new(),
                        });
                    }
                    let src = self.lower_expr_as_node(inner, None, None)?;
                    if self.reject_raw_raycast(&src, inner.span()) {
                        return None;
                    }
                    self.refine_shorthand_prop_type(&src.node_id, ValueHint::Bool);
                    let id = self.add_pure_node(
                        VisualNodeKind::Not { value: false },
                        vec![(src.node_id, src.pin, "value".to_owned())],
                        line_override,
                        preferred_id,
                    );
                    Some(DataRef {
                        node_id: id,
                        pin: "value".to_owned(),
                        hint: ValueHint::Bool,
                        special: SpecialSource::None,
                        read_vars: src.read_vars,
                    })
                }
            },
            Expr::Binary { op, lhs, rhs, span } => {
                // Special case: `ray != ()` or `() != ray` -> Raycast3D `hit` pin!
                if matches!(op, BinOp::Ne | BinOp::Eq) {
                    let ray_expr = if matches!(rhs.as_ref(), Expr::Unit { .. }) {
                        Some(lhs.as_ref())
                    } else if matches!(lhs.as_ref(), Expr::Unit { .. }) {
                        Some(rhs.as_ref())
                    } else {
                        None
                    };
                    if let Some(ray_e) = ray_expr {
                        let ray_ref = self.lower_expr_as_node(ray_e, None, None)?;
                        if ray_ref.special == SpecialSource::Raycast3D {
                            let hit_ref = DataRef {
                                node_id: ray_ref.node_id,
                                pin: "hit".to_owned(),
                                hint: ValueHint::Bool,
                                special: SpecialSource::None,
                                read_vars: ray_ref.read_vars,
                            };
                            if *op == BinOp::Ne {
                                return Some(hit_ref);
                            }
                            let not_id = self.add_pure_node(
                                VisualNodeKind::Not { value: false },
                                vec![(hit_ref.node_id, hit_ref.pin, "value".to_owned())],
                                line_override,
                                preferred_id,
                            );
                            return Some(DataRef {
                                node_id: not_id,
                                pin: "value".to_owned(),
                                hint: ValueHint::Bool,
                                special: SpecialSource::None,
                                read_vars: hit_ref.read_vars,
                            });
                        }
                        self.err(
                            *span,
                            "comparing against `()` is only supported for `physics.raycast_3d(...)` results",
                        );
                        return None;
                    }
                }

                let Some(vis_op) = op.visual_op() else {
                    self.err(
                        *span,
                        "the `in` operator is only supported inside `if (\"key\" in props) { props[\"key\"] } else { default }`",
                    );
                    return None;
                };

                let mut wires = Vec::new();
                let mut read_vars = HashSet::new();
                let mut lhs_node_id: Option<String> = None;
                let mut rhs_node_id: Option<String> = None;

                let (mut lit_a, mut hint_a) = if let Some(lit) = eval_const_literal(lhs) {
                    let h = ValueHint::from_var_type(lit.var_type());
                    (lit, h)
                } else {
                    let src = self.lower_expr_as_node(lhs, None, None)?;
                    if self.reject_raw_raycast(&src, lhs.span()) {
                        return None;
                    }
                    read_vars.extend(src.read_vars);
                    lhs_node_id = Some(src.node_id.clone());
                    wires.push((src.node_id, src.pin, "a".to_owned()));
                    (src.hint.default_literal(), src.hint)
                };

                let (mut lit_b, mut hint_b) = if let Some(lit) = eval_const_literal(rhs) {
                    let h = ValueHint::from_var_type(lit.var_type());
                    (lit, h)
                } else {
                    let src = self.lower_expr_as_node(rhs, None, None)?;
                    if self.reject_raw_raycast(&src, rhs.span()) {
                        return None;
                    }
                    read_vars.extend(src.read_vars);
                    rhs_node_id = Some(src.node_id.clone());
                    wires.push((src.node_id, src.pin, "b".to_owned()));
                    (src.hint.default_literal(), src.hint)
                };

                if matches!(op, BinOp::And | BinOp::Or) {
                    if let Some(ref nid) = lhs_node_id {
                        self.refine_shorthand_prop_type(nid, ValueHint::Bool);
                    }
                    if let Some(ref nid) = rhs_node_id {
                        self.refine_shorthand_prop_type(nid, ValueHint::Bool);
                    }
                    if hint_a == ValueHint::Any {
                        hint_a = ValueHint::Bool;
                        lit_a = ValueHint::Bool.default_literal();
                    }
                    if hint_b == ValueHint::Any {
                        hint_b = ValueHint::Bool;
                        lit_b = ValueHint::Bool.default_literal();
                    }
                } else {
                    if hint_a == ValueHint::Any
                        && hint_b != ValueHint::Any
                        && let Some(ref nid) = lhs_node_id
                    {
                        self.refine_shorthand_prop_type(nid, hint_b);
                        hint_a = hint_b;
                        lit_a = hint_b.default_literal();
                    }
                    if hint_b == ValueHint::Any
                        && hint_a != ValueHint::Any
                        && let Some(ref nid) = rhs_node_id
                    {
                        self.refine_shorthand_prop_type(nid, hint_a);
                        hint_b = hint_a;
                        lit_b = hint_a.default_literal();
                    }
                }

                let result_hint = match op {
                    BinOp::Eq
                    | BinOp::Ne
                    | BinOp::Lt
                    | BinOp::Le
                    | BinOp::Gt
                    | BinOp::Ge
                    | BinOp::And
                    | BinOp::Or => ValueHint::Bool,
                    _ => {
                        if hint_a != ValueHint::Any {
                            hint_a
                        } else {
                            hint_b
                        }
                    }
                };

                let id = self.add_pure_node(
                    VisualNodeKind::BinaryOp {
                        op: vis_op.to_owned(),
                        a: lit_a,
                        b: lit_b,
                    },
                    wires,
                    line_override,
                    preferred_id,
                );
                Some(DataRef {
                    node_id: id,
                    pin: "value".to_owned(),
                    hint: result_hint,
                    special: SpecialSource::None,
                    read_vars,
                })
            }
            Expr::Call { name, args, span } => match name.as_str() {
                "vec2" => {
                    if args.len() != 2 {
                        self.err(*span, "vec2(...) expects 2 arguments (x, y)");
                        return None;
                    }
                    let mut wires = Vec::new();
                    let mut read_vars = HashSet::new();
                    let x = if let Some(v) = eval_const_f32(&args[0]) {
                        v
                    } else {
                        let s = self.lower_expr_as_node(&args[0], None, None)?;
                        if self.reject_raw_raycast(&s, args[0].span()) {
                            return None;
                        }
                        read_vars.extend(s.read_vars);
                        wires.push((s.node_id, s.pin, "x".to_owned()));
                        0.0
                    };
                    let y = if let Some(v) = eval_const_f32(&args[1]) {
                        v
                    } else {
                        let s = self.lower_expr_as_node(&args[1], None, None)?;
                        if self.reject_raw_raycast(&s, args[1].span()) {
                            return None;
                        }
                        read_vars.extend(s.read_vars);
                        wires.push((s.node_id, s.pin, "y".to_owned()));
                        0.0
                    };
                    let id = self.add_pure_node(
                        VisualNodeKind::MakeVec2 { x, y },
                        wires,
                        line_override,
                        preferred_id,
                    );
                    Some(DataRef {
                        node_id: id,
                        pin: "value".to_owned(),
                        hint: ValueHint::Vec2,
                        special: SpecialSource::None,
                        read_vars,
                    })
                }
                "vec3" => {
                    if args.len() != 3 {
                        self.err(*span, "vec3(...) expects 3 arguments (x, y, z)");
                        return None;
                    }
                    let mut wires = Vec::new();
                    let mut read_vars = HashSet::new();
                    let x = if let Some(v) = eval_const_f32(&args[0]) {
                        v
                    } else {
                        let s = self.lower_expr_as_node(&args[0], None, None)?;
                        if self.reject_raw_raycast(&s, args[0].span()) {
                            return None;
                        }
                        read_vars.extend(s.read_vars);
                        wires.push((s.node_id, s.pin, "x".to_owned()));
                        0.0
                    };
                    let y = if let Some(v) = eval_const_f32(&args[1]) {
                        v
                    } else {
                        let s = self.lower_expr_as_node(&args[1], None, None)?;
                        if self.reject_raw_raycast(&s, args[1].span()) {
                            return None;
                        }
                        read_vars.extend(s.read_vars);
                        wires.push((s.node_id, s.pin, "y".to_owned()));
                        0.0
                    };
                    let z = if let Some(v) = eval_const_f32(&args[2]) {
                        v
                    } else {
                        let s = self.lower_expr_as_node(&args[2], None, None)?;
                        if self.reject_raw_raycast(&s, args[2].span()) {
                            return None;
                        }
                        read_vars.extend(s.read_vars);
                        wires.push((s.node_id, s.pin, "z".to_owned()));
                        0.0
                    };
                    let id = self.add_pure_node(
                        VisualNodeKind::MakeVec3 { x, y, z },
                        wires,
                        line_override,
                        preferred_id,
                    );
                    Some(DataRef {
                        node_id: id,
                        pin: "value".to_owned(),
                        hint: ValueHint::Vec3,
                        special: SpecialSource::None,
                        read_vars,
                    })
                }
                _ => {
                    self.err(
                        *span,
                        format!("unsupported function call '{name}(...)' in visual script expression"),
                    );
                    None
                }
            },
            Expr::MethodCall {
                receiver,
                method,
                args,
                span,
            } => {
                let Expr::Ident { name: obj, .. } = receiver.as_ref() else {
                    self.err(
                        *span,
                        format!("unsupported method call '.{method}(...)' in visual script expression"),
                    );
                    return None;
                };
                self.lower_api_pure_call(obj, method, args, *span, line_override, preferred_id)
            }
            Expr::Field {
                receiver,
                field,
                span,
            } => self.lower_field_access(receiver, field, *span, line_override, preferred_id),
            Expr::Index {
                receiver,
                index,
                span,
            } => {
                if let Expr::Ident { name, .. } = receiver.as_ref()
                    && name == "props"
                    && let Some(prop_name) = eval_const_string(index)
                {
                    let id = self.add_pure_node(
                        VisualNodeKind::GetProp {
                            name: prop_name,
                            default_value: VisualLiteral::Float(0.0),
                        },
                        vec![],
                        line_override,
                        preferred_id,
                    );
                    self.inferred_prop_nodes.insert(id.clone());
                    return Some(DataRef {
                        node_id: id,
                        pin: "value".to_owned(),
                        hint: ValueHint::Any,
                        special: SpecialSource::None,
                        read_vars: HashSet::new(),
                    });
                }
                self.err(
                    *span,
                    "indexing is only supported for inspector properties (`props[\"name\"]`)",
                );
                None
            }
            Expr::Conditional {
                condition,
                then_expr,
                else_expr,
                span,
            } => self.lower_if_expr(
                condition,
                then_expr,
                else_expr,
                *span,
                line_override,
                preferred_id,
            ),
        }
    }

    fn lower_api_pure_call(
        &mut self,
        obj: &str,
        method: &str,
        args: &[Expr],
        span: Span,
        line_override: Option<usize>,
        preferred_id: Option<&str>,
    ) -> Option<DataRef> {
        match (obj, method) {
            ("entity", "get_field" | "get_component_field") => {
                if args.len() != 2 {
                    self.err(
                        span,
                        format!("entity.{method} expects 2 arguments (component, field)"),
                    );
                    return None;
                }
                let Some(component) = eval_const_string(&args[0]) else {
                    self.err(
                        args[0].span(),
                        "entity.get_field component name must be a string literal",
                    );
                    return None;
                };
                let Some(field) = eval_const_string(&args[1]) else {
                    self.err(
                        args[1].span(),
                        "entity.get_field field name must be a string literal",
                    );
                    return None;
                };
                let state_key = field_state_key(&component, &field);
                let id = self.add_pure_node(
                    VisualNodeKind::GetField { component, field },
                    vec![],
                    line_override,
                    preferred_id,
                );
                let mut read_vars = HashSet::new();
                read_vars.insert(state_key);
                Some(DataRef {
                    node_id: id,
                    pin: "value".to_owned(),
                    hint: ValueHint::Any,
                    special: SpecialSource::None,
                    read_vars,
                })
            }
            ("input", "action_pressed") => {
                let action = self.expect_single_string_arg(args, "input.action_pressed", span)?;
                let id = self.add_pure_node(
                    VisualNodeKind::InputPressed { action },
                    vec![],
                    line_override,
                    preferred_id,
                );
                Some(DataRef {
                    node_id: id,
                    pin: "value".to_owned(),
                    hint: ValueHint::Bool,
                    special: SpecialSource::None,
                    read_vars: HashSet::new(),
                })
            }
            ("input", "action_just_pressed") => {
                let action =
                    self.expect_single_string_arg(args, "input.action_just_pressed", span)?;
                let id = self.add_pure_node(
                    VisualNodeKind::InputJustPressed { action },
                    vec![],
                    line_override,
                    preferred_id,
                );
                Some(DataRef {
                    node_id: id,
                    pin: "value".to_owned(),
                    hint: ValueHint::Bool,
                    special: SpecialSource::None,
                    read_vars: HashSet::new(),
                })
            }
            ("input", "axis_1d") => {
                let action = self.expect_single_string_arg(args, "input.axis_1d", span)?;
                let id = self.add_pure_node(
                    VisualNodeKind::InputAxis1D { action },
                    vec![],
                    line_override,
                    preferred_id,
                );
                Some(DataRef {
                    node_id: id,
                    pin: "value".to_owned(),
                    hint: ValueHint::Float,
                    special: SpecialSource::None,
                    read_vars: HashSet::new(),
                })
            }
            ("input", "axis_2d") => {
                let action = self.expect_single_string_arg(args, "input.axis_2d", span)?;
                let id = self.add_pure_node(
                    VisualNodeKind::InputAxis2D { action },
                    vec![],
                    line_override,
                    preferred_id,
                );
                Some(DataRef {
                    node_id: id,
                    pin: "vec".to_owned(),
                    hint: ValueHint::Vec2,
                    special: SpecialSource::InputAxis2D,
                    read_vars: HashSet::new(),
                })
            }
            ("physics", "raycast_3d") => {
                self.lower_raycast_3d(args, span, line_override, preferred_id)
            }
            ("transform", "get_translation") if args.is_empty() => {
                let id = self.add_pure_node(
                    VisualNodeKind::GetField {
                        component: "Transform".to_owned(),
                        field: "translation".to_owned(),
                    },
                    vec![],
                    line_override,
                    preferred_id,
                );
                let mut read_vars = HashSet::new();
                read_vars.insert(STATE_TRANSFORM.to_owned());
                Some(DataRef {
                    node_id: id,
                    pin: "value".to_owned(),
                    hint: ValueHint::Vec3,
                    special: SpecialSource::None,
                    read_vars,
                })
            }
            _ => {
                self.err(
                    span,
                    format!(
                        "unsupported pure API call '{obj}.{method}(...)' in visual script expression"
                    ),
                );
                None
            }
        }
    }

    fn lower_raycast_3d(
        &mut self,
        args: &[Expr],
        span: Span,
        line_override: Option<usize>,
        preferred_id: Option<&str>,
    ) -> Option<DataRef> {
        let mut wires = Vec::new();
        let mut read_vars = HashSet::new();
        let (ox, oy, oz, dx, dy, dz, max_distance) = match args.len() {
            3 => {
                let [ox, oy, oz] = if let Some(v) = eval_const_vec3(&args[0]) {
                    v
                } else {
                    let s = self.lower_expr_as_node(&args[0], None, None)?;
                    if self.reject_raw_raycast(&s, args[0].span()) {
                        return None;
                    }
                    self.refine_shorthand_prop_type(&s.node_id, ValueHint::Vec3);
                    read_vars.extend(s.read_vars);
                    wires.push((s.node_id, s.pin, "origin".to_owned()));
                    [0.0, 0.0, 0.0]
                };
                let [dx, dy, dz] = if let Some(v) = eval_const_vec3(&args[1]) {
                    v
                } else {
                    let s = self.lower_expr_as_node(&args[1], None, None)?;
                    if self.reject_raw_raycast(&s, args[1].span()) {
                        return None;
                    }
                    self.refine_shorthand_prop_type(&s.node_id, ValueHint::Vec3);
                    read_vars.extend(s.read_vars);
                    wires.push((s.node_id, s.pin, "direction".to_owned()));
                    [0.0, -1.0, 0.0]
                };
                let md = if let Some(v) = eval_const_f32(&args[2]) {
                    v
                } else {
                    let s = self.lower_expr_as_node(&args[2], None, None)?;
                    if self.reject_raw_raycast(&s, args[2].span()) {
                        return None;
                    }
                    read_vars.extend(s.read_vars);
                    wires.push((s.node_id, s.pin, "max_distance".to_owned()));
                    10.0
                };
                (ox, oy, oz, dx, dy, dz, md)
            }
            7 => {
                let c_ox = eval_const_f32(&args[0]);
                let c_oy = eval_const_f32(&args[1]);
                let c_oz = eval_const_f32(&args[2]);
                let (ox, oy, oz) = if let (Some(x), Some(y), Some(z)) = (c_ox, c_oy, c_oz) {
                    (x, y, z)
                } else {
                    let packed = Expr::Call {
                        name: "vec3".to_owned(),
                        args: vec![args[0].clone(), args[1].clone(), args[2].clone()],
                        span,
                    };
                    let s = self.lower_expr_as_node(&packed, None, None)?;
                    read_vars.extend(s.read_vars);
                    wires.push((s.node_id, s.pin, "origin".to_owned()));
                    (0.0, 0.0, 0.0)
                };

                let c_dx = eval_const_f32(&args[3]);
                let c_dy = eval_const_f32(&args[4]);
                let c_dz = eval_const_f32(&args[5]);
                let (dx, dy, dz) = if let (Some(x), Some(y), Some(z)) = (c_dx, c_dy, c_dz) {
                    (x, y, z)
                } else {
                    let packed = Expr::Call {
                        name: "vec3".to_owned(),
                        args: vec![args[3].clone(), args[4].clone(), args[5].clone()],
                        span,
                    };
                    let s = self.lower_expr_as_node(&packed, None, None)?;
                    read_vars.extend(s.read_vars);
                    wires.push((s.node_id, s.pin, "direction".to_owned()));
                    (0.0, -1.0, 0.0)
                };

                let md = if let Some(v) = eval_const_f32(&args[6]) {
                    v
                } else {
                    let s = self.lower_expr_as_node(&args[6], None, None)?;
                    if self.reject_raw_raycast(&s, args[6].span()) {
                        return None;
                    }
                    read_vars.extend(s.read_vars);
                    wires.push((s.node_id, s.pin, "max_distance".to_owned()));
                    10.0
                };
                (ox, oy, oz, dx, dy, dz, md)
            }
            _ => {
                self.err(
                    span,
                    "physics.raycast_3d expects 3 arguments (origin, direction, max_distance) or 7 numeric arguments (ox, oy, oz, dx, dy, dz, max_distance)",
                );
                return None;
            }
        };

        let id = self.add_pure_node(
            VisualNodeKind::Raycast3D {
                ox,
                oy,
                oz,
                dx,
                dy,
                dz,
                max_distance,
            },
            wires,
            line_override,
            preferred_id,
        );
        Some(DataRef {
            node_id: id,
            pin: "hit".to_owned(),
            hint: ValueHint::Bool,
            special: SpecialSource::Raycast3D,
            read_vars,
        })
    }

    fn lower_field_access(
        &mut self,
        receiver: &Expr,
        field: &str,
        span: Span,
        line_override: Option<usize>,
        preferred_id: Option<&str>,
    ) -> Option<DataRef> {
        // `props.speed` -> GetProp { name: "speed", default_value: Float(0.0) }
        if let Expr::Ident { name, .. } = receiver {
            if name == "props" {
                let id = self.add_pure_node(
                    VisualNodeKind::GetProp {
                        name: field.to_owned(),
                        default_value: VisualLiteral::Float(0.0),
                    },
                    vec![],
                    line_override,
                    preferred_id,
                );
                self.inferred_prop_nodes.insert(id.clone());
                return Some(DataRef {
                    node_id: id,
                    pin: "value".to_owned(),
                    hint: ValueHint::Any,
                    special: SpecialSource::None,
                    read_vars: HashSet::new(),
                });
            }
            if name == "transform" && (field == "translation" || field == "position") {
                let id = self.add_pure_node(
                    VisualNodeKind::GetField {
                        component: "Transform".to_owned(),
                        field: "translation".to_owned(),
                    },
                    vec![],
                    line_override,
                    preferred_id,
                );
                let mut read_vars = HashSet::new();
                read_vars.insert(STATE_TRANSFORM.to_owned());
                return Some(DataRef {
                    node_id: id,
                    pin: "value".to_owned(),
                    hint: ValueHint::Vec3,
                    special: SpecialSource::None,
                    read_vars,
                });
            }
            // Check alias local (`let __vscript_v_2 = __vscript_v_1; // @node:break_v` -> `.x/.y/.z`)
            if matches!(field, "x" | "y" | "z")
                && let Some((scope_idx, entry)) = self.lookup_local(name)
                && entry.is_alias
                && !matches!(
                    entry.source.special,
                    SpecialSource::InputAxis2D | SpecialSource::Raycast3D
                )
            {
                let cloned = entry.clone();
                self.check_local_freshness(name, &cloned, span);
                self.refine_shorthand_prop_type(&cloned.source.node_id, ValueHint::Vec3);
                let break_id = if let Some(existing_break) = cloned.break_node_id {
                    existing_break
                } else {
                    let bid = self.add_pure_node(
                        VisualNodeKind::BreakVec3,
                        vec![(
                            cloned.source.node_id.clone(),
                            cloned.source.pin.clone(),
                            "vec".to_owned(),
                        )],
                        Some(cloned.let_line),
                        cloned.let_tag.as_deref(),
                    );
                    if let Some(slot) = self.scopes[scope_idx].get_mut(name) {
                        slot.break_node_id = Some(bid.clone());
                    }
                    bid
                };
                return Some(DataRef {
                    node_id: break_id,
                    pin: field.to_owned(),
                    hint: ValueHint::Float,
                    special: SpecialSource::None,
                    read_vars: cloned.source.read_vars,
                });
            }
        }

        let base = self.lower_expr_as_node(receiver, None, None)?;
        match (base.special, field) {
            (SpecialSource::InputAxis2D, "x" | "y") => Some(DataRef {
                node_id: base.node_id,
                pin: field.to_owned(),
                hint: ValueHint::Float,
                special: SpecialSource::None,
                read_vars: base.read_vars,
            }),
            (SpecialSource::Raycast3D, "distance") => Some(DataRef {
                node_id: base.node_id,
                pin: "distance".to_owned(),
                hint: ValueHint::Float,
                special: SpecialSource::None,
                read_vars: base.read_vars,
            }),
            (SpecialSource::Raycast3D, _) => {
                self.err(
                    span,
                    format!(
                        "unsupported raycast field '.{field}'; visual Raycast3D nodes only support `.distance` and `!= ()` hit checks"
                    ),
                );
                None
            }
            (_, "x" | "y" | "z") => {
                if matches!(
                    base.hint,
                    ValueHint::Bool | ValueHint::Int | ValueHint::Float | ValueHint::String
                ) {
                    self.err(
                        span,
                        format!(
                            "unsupported field access '.{field}' on scalar value in visual script graph"
                        ),
                    );
                    return None;
                }
                self.refine_shorthand_prop_type(&base.node_id, ValueHint::Vec3);
                let cache_key = (base.node_id.clone(), base.pin.clone());
                let break_id = if let Some(existing) = self.break_cache.get(&cache_key) {
                    existing.clone()
                } else {
                    let bid = self.add_pure_node(
                        VisualNodeKind::BreakVec3,
                        vec![(base.node_id, base.pin, "vec".to_owned())],
                        line_override,
                        preferred_id,
                    );
                    self.break_cache.insert(cache_key, bid.clone());
                    bid
                };
                Some(DataRef {
                    node_id: break_id,
                    pin: field.to_owned(),
                    hint: ValueHint::Float,
                    special: SpecialSource::None,
                    read_vars: base.read_vars,
                })
            }
            _ => {
                self.err(
                    span,
                    format!("unsupported field access '.{field}' in visual script graph"),
                );
                None
            }
        }
    }

    fn lower_if_expr(
        &mut self,
        condition: &Expr,
        then_expr: &Expr,
        else_expr: &Expr,
        span: Span,
        line_override: Option<usize>,
        preferred_id: Option<&str>,
    ) -> Option<DataRef> {
        // Pattern 1: GetProp -> `if ("key" in props) { props["key"] } else { default_lit }`
        if let Expr::Binary {
            op: BinOp::In,
            lhs,
            rhs,
            ..
        } = condition
            && matches!(rhs.as_ref(), Expr::Ident { name, .. } if name == "props")
            && let Some(key) = eval_const_string(lhs)
        {
            let then_matches = match then_expr {
                Expr::Index { receiver, index, .. } => {
                    matches!(receiver.as_ref(), Expr::Ident { name, .. } if name == "props")
                        && eval_const_string(index).as_deref() == Some(key.as_str())
                }
                Expr::Field {
                    receiver, field, ..
                } => {
                    matches!(receiver.as_ref(), Expr::Ident { name, .. } if name == "props")
                        && field == &key
                }
                _ => false,
            };
            if then_matches
                && let Some(default_value) = eval_const_literal(else_expr)
            {
                let hint = ValueHint::from_var_type(default_value.var_type());
                let id = self.add_pure_node(
                    VisualNodeKind::GetProp {
                        name: key,
                        default_value,
                    },
                    vec![],
                    line_override,
                    preferred_id,
                );
                return Some(DataRef {
                    node_id: id,
                    pin: "value".to_owned(),
                    hint,
                    special: SpecialSource::None,
                    read_vars: HashSet::new(),
                });
            }
        }

        // Pattern 2: Raycast3D distance -> `if (ray != ()) { ray.distance } else { 0.0 }`
        if let Expr::Binary {
            op: BinOp::Ne,
            lhs,
            rhs,
            ..
        } = condition
        {
            let ray_ident = if matches!(rhs.as_ref(), Expr::Unit { .. }) {
                Some(lhs.as_ref())
            } else if matches!(lhs.as_ref(), Expr::Unit { .. }) {
                Some(rhs.as_ref())
            } else {
                None
            };
            if let Some(Expr::Ident { name: ray_name, .. }) = ray_ident
                && let Expr::Field {
                    receiver, field, ..
                } = then_expr
                && field == "distance"
                && matches!(receiver.as_ref(), Expr::Ident { name, .. } if name == ray_name)
                && eval_const_f32(else_expr).is_some_and(|v| v == 0.0)
            {
                let ray_ref = self.lower_expr_as_node(receiver, None, None)?;
                if ray_ref.special == SpecialSource::Raycast3D {
                    return Some(DataRef {
                        node_id: ray_ref.node_id,
                        pin: "distance".to_owned(),
                        hint: ValueHint::Float,
                        special: SpecialSource::None,
                        read_vars: ray_ref.read_vars,
                    });
                }
            }
        }

        self.err(
            span,
            "inline `if ... { ... } else { ... }` expressions are only supported for `props` fallbacks and `raycast_3d` distance checks; use an `if` statement (Branch node) instead",
        );
        None
    }

    fn expect_single_string_arg(
        &mut self,
        args: &[Expr],
        fn_label: &str,
        span: Span,
    ) -> Option<String> {
        if args.len() != 1 {
            self.err(span, format!("{fn_label} expects 1 string argument"));
            return None;
        }
        let Some(s) = eval_const_string(&args[0]) else {
            self.err(
                args[0].span(),
                format!("{fn_label} argument must be a string literal"),
            );
            return None;
        };
        Some(s)
    }
}

fn collect_assigned_vars(stmts: &[Stmt], out: &mut HashSet<String>) {
    for stmt in stmts {
        match stmt {
            Stmt::Assign { name, .. } => {
                out.insert(name.clone());
            }
            Stmt::PropAssign {
                object, property, ..
            } if object == "transform" && (property == "translation" || property == "position") => {
                out.insert(STATE_TRANSFORM.to_owned());
            }
            Stmt::Expr {
                expr:
                    Expr::MethodCall {
                        receiver,
                        method,
                        args,
                        ..
                    },
                ..
            } => {
                if let Expr::Ident { name: obj, .. } = receiver.as_ref() {
                    if obj == "transform"
                        && matches!(method.as_str(), "translate" | "set_translation" | "rotate_y")
                    {
                        out.insert(STATE_TRANSFORM.to_owned());
                    } else if obj == "entity"
                        && matches!(method.as_str(), "set_field" | "set_component_field")
                        && args.len() == 3
                        && let (Some(comp), Some(fld)) =
                            (eval_const_string(&args[0]), eval_const_string(&args[1]))
                    {
                        out.insert(field_state_key(&comp, &fld));
                    }
                }
            }
            Stmt::If {
                then_branch,
                else_branch,
                ..
            } => {
                collect_assigned_vars(then_branch, out);
                if let Some(eb) = else_branch {
                    collect_assigned_vars(eb, out);
                }
            }
            Stmt::ForRange { body, .. } | Stmt::While { body, .. } | Stmt::Loop { body, .. } => {
                collect_assigned_vars(body, out);
            }
            _ => {}
        }
    }
}

fn stmt_span(stmt: &Stmt) -> Span {
    match stmt {
        Stmt::Let { span, .. }
        | Stmt::Assign { span, .. }
        | Stmt::PropAssign { span, .. }
        | Stmt::If { span, .. }
        | Stmt::ForRange { span, .. }
        | Stmt::While { span, .. }
        | Stmt::Loop { span, .. }
        | Stmt::Sequence { span, .. }
        | Stmt::Break { span }
        | Stmt::Continue { span }
        | Stmt::Return { span }
        | Stmt::Expr { span, .. } => *span,
    }
}

fn eval_const_string(expr: &Expr) -> Option<String> {
    match expr {
        Expr::String { value, .. } => Some(value.clone()),
        _ => None,
    }
}

fn eval_const_i64(expr: &Expr) -> Option<i64> {
    match expr {
        Expr::Int { value, .. } => Some(*value),
        Expr::Unary {
            op: UnaryOp::Neg,
            expr,
            ..
        } => eval_const_i64(expr).and_then(i64::checked_neg),
        Expr::Unary {
            op: UnaryOp::Pos,
            expr,
            ..
        } => eval_const_i64(expr),
        _ => None,
    }
}

fn eval_const_f32(expr: &Expr) -> Option<f32> {
    match expr {
        Expr::Float { value, .. } if value.is_finite() => {
            let narrowed = *value as f32;
            narrowed.is_finite().then_some(narrowed)
        }
        Expr::Int { value, .. } => {
            let narrowed = *value as f32;
            narrowed.is_finite().then_some(narrowed)
        }
        Expr::Unary {
            op: UnaryOp::Neg,
            expr,
            ..
        } => eval_const_f32(expr).map(|v| -v),
        Expr::Unary {
            op: UnaryOp::Pos,
            expr,
            ..
        } => eval_const_f32(expr),
        _ => None,
    }
}

fn eval_const_vec2(expr: &Expr) -> Option<[f32; 2]> {
    match expr {
        Expr::Call { name, args, .. } if name == "vec2" && args.len() == 2 => {
            Some([eval_const_f32(&args[0])?, eval_const_f32(&args[1])?])
        }
        Expr::Unary {
            op: UnaryOp::Neg,
            expr,
            ..
        } => eval_const_vec2(expr).map(|[x, y]| [-x, -y]),
        Expr::Unary {
            op: UnaryOp::Pos,
            expr,
            ..
        } => eval_const_vec2(expr),
        _ => None,
    }
}

fn eval_const_vec3(expr: &Expr) -> Option<[f32; 3]> {
    match expr {
        Expr::Call { name, args, .. } if name == "vec3" && args.len() == 3 => Some([
            eval_const_f32(&args[0])?,
            eval_const_f32(&args[1])?,
            eval_const_f32(&args[2])?,
        ]),
        Expr::Unary {
            op: UnaryOp::Neg,
            expr,
            ..
        } => eval_const_vec3(expr).map(|[x, y, z]| [-x, -y, -z]),
        Expr::Unary {
            op: UnaryOp::Pos,
            expr,
            ..
        } => eval_const_vec3(expr),
        _ => None,
    }
}

fn eval_const_literal(expr: &Expr) -> Option<VisualLiteral> {
    match expr {
        Expr::Bool { value, .. } => Some(VisualLiteral::Bool(*value)),
        Expr::Int { value, .. } => Some(VisualLiteral::Int(*value)),
        Expr::Float { value, .. } if value.is_finite() => Some(VisualLiteral::Float(*value)),
        Expr::String { value, .. } => Some(VisualLiteral::String(value.clone())),
        Expr::Unary {
            op: UnaryOp::Neg,
            expr,
            ..
        } => match eval_const_literal(expr)? {
            VisualLiteral::Int(v) => v.checked_neg().map(VisualLiteral::Int),
            VisualLiteral::Float(v) => Some(VisualLiteral::Float(-v)),
            VisualLiteral::Vec2([x, y]) => Some(VisualLiteral::Vec2([-x, -y])),
            VisualLiteral::Vec3([x, y, z]) => Some(VisualLiteral::Vec3([-x, -y, -z])),
            _ => None,
        },
        Expr::Unary {
            op: UnaryOp::Pos,
            expr,
            ..
        } => match eval_const_literal(expr)? {
            lit @ (VisualLiteral::Int(_)
            | VisualLiteral::Float(_)
            | VisualLiteral::Vec2(_)
            | VisualLiteral::Vec3(_)) => Some(lit),
            _ => None,
        },
        Expr::Call { .. } => eval_const_vec2(expr)
            .map(VisualLiteral::Vec2)
            .or_else(|| eval_const_vec3(expr).map(VisualLiteral::Vec3)),
        _ => None,
    }
}

// ---------------------------------------------------------------------------
// Swimlane Hierarchical Auto-Layout & Position Preservation
// ---------------------------------------------------------------------------

fn event_sort_key(kind: &VisualNodeKind) -> Option<u8> {
    match kind {
        VisualNodeKind::OnStart => Some(0),
        VisualNodeKind::OnUpdate => Some(1),
        VisualNodeKind::OnFixedUpdate => Some(2),
        VisualNodeKind::OnCollision => Some(3),
        VisualNodeKind::OnTriggerEnter => Some(4),
        VisualNodeKind::OnTriggerExit => Some(5),
        VisualNodeKind::OnAnimationEvent => Some(6),
        _ => None,
    }
}

fn is_exec_node(kind: &VisualNodeKind) -> bool {
    matches!(
        kind,
        VisualNodeKind::OnStart
            | VisualNodeKind::OnUpdate
            | VisualNodeKind::OnFixedUpdate
            | VisualNodeKind::OnCollision
            | VisualNodeKind::OnTriggerEnter
            | VisualNodeKind::OnTriggerExit
            | VisualNodeKind::OnAnimationEvent
            | VisualNodeKind::Branch
            | VisualNodeKind::ForRange { .. }
            | VisualNodeKind::While
            | VisualNodeKind::Sequence
            | VisualNodeKind::SetVar { .. }
            | VisualNodeKind::Translate { .. }
            | VisualNodeKind::SetPosition { .. }
            | VisualNodeKind::RotateY { .. }
            | VisualNodeKind::SetField { .. }
            | VisualNodeKind::ApplyImpulse2D { .. }
            | VisualNodeKind::ApplyImpulse3D { .. }
            | VisualNodeKind::MoveCharacter2D { .. }
            | VisualNodeKind::MoveCharacter3D { .. }
            | VisualNodeKind::PlayAudio { .. }
            | VisualNodeKind::PlayEmitter
            | VisualNodeKind::PlaySpriteAnimation { .. }
            | VisualNodeKind::PlayModelAnimation { .. }
            | VisualNodeKind::EmitEvent { .. }
            | VisualNodeKind::SpawnPrefab { .. }
            | VisualNodeKind::DespawnSelf
            | VisualNodeKind::Log { .. }
    )
}

fn is_exec_output_pin(pin: &str) -> bool {
    matches!(
        pin,
        "exec" | "then" | "else" | "next" | "body" | "completed" | "then_0" | "then_1" | "then_2"
    )
}

fn estimate_node_height(kind: &VisualNodeKind) -> f32 {
    match kind {
        VisualNodeKind::OnStart | VisualNodeKind::PlayEmitter | VisualNodeKind::DespawnSelf => 92.0,
        VisualNodeKind::OnUpdate
        | VisualNodeKind::OnFixedUpdate
        | VisualNodeKind::OnCollision
        | VisualNodeKind::OnTriggerEnter
        | VisualNodeKind::OnTriggerExit
        | VisualNodeKind::OnAnimationEvent
        | VisualNodeKind::GetVar { .. }
        | VisualNodeKind::Literal { .. }
        | VisualNodeKind::Not { .. }
        | VisualNodeKind::InputPressed { .. }
        | VisualNodeKind::InputJustPressed { .. }
        | VisualNodeKind::InputAxis1D { .. }
        | VisualNodeKind::RotateY { .. }
        | VisualNodeKind::PlayAudio { .. }
        | VisualNodeKind::PlaySpriteAnimation { .. }
        | VisualNodeKind::PlayModelAnimation { .. }
        | VisualNodeKind::Log { .. } => 116.0,
        VisualNodeKind::Branch
        | VisualNodeKind::While
        | VisualNodeKind::Sequence
        | VisualNodeKind::SetVar { .. }
        | VisualNodeKind::GetProp { .. }
        | VisualNodeKind::GetField { .. }
        | VisualNodeKind::MakeVec2 { .. }
        | VisualNodeKind::BreakVec3
        | VisualNodeKind::InputAxis2D { .. }
        | VisualNodeKind::ApplyImpulse2D { .. }
        | VisualNodeKind::MoveCharacter2D { .. }
        | VisualNodeKind::EmitEvent { .. } => 148.0,
        VisualNodeKind::ForRange { .. }
        | VisualNodeKind::BinaryOp { .. }
        | VisualNodeKind::MakeVec3 { .. }
        | VisualNodeKind::SetField { .. }
        | VisualNodeKind::ApplyImpulse3D { .. }
        | VisualNodeKind::MoveCharacter3D { .. } => 176.0,
        VisualNodeKind::Translate { .. }
        | VisualNodeKind::SetPosition { .. }
        | VisualNodeKind::SpawnPrefab { .. } => 196.0,
        VisualNodeKind::Raycast3D { .. } => 210.0,
    }
}

fn layout_visual_graph_internal(
    graph: &mut VisualScriptGraph,
    existing_graph: Option<&VisualScriptGraph>,
    tagged_node_ids: &HashSet<String>,
    node_owner_event: &HashMap<String, String>,
) {
    if graph.nodes.is_empty() {
        return;
    }

    // Collect valid existing positions for explicitly `@node:`-tagged nodes.
    let mut preserved: HashMap<String, (f32, f32)> = HashMap::new();
    if let Some(prev) = existing_graph {
        let prev_map: HashMap<&str, &VisualNode> =
            prev.nodes.iter().map(|n| (n.id.as_str(), n)).collect();
        let has_nonzero_layout = prev
            .nodes
            .iter()
            .any(|n| n.x.abs() > 0.5 || n.y.abs() > 0.5);
        if has_nonzero_layout {
            for node in &graph.nodes {
                if tagged_node_ids.contains(&node.id)
                    && let Some(old) = prev_map.get(node.id.as_str())
                    && old.x.is_finite()
                    && old.y.is_finite()
                {
                    preserved.insert(node.id.clone(), (old.x, old.y));
                }
            }
        }
    }

    // If every node already has a preserved tagged position, keep the user's exact layout.
    if preserved.len() == graph.nodes.len() {
        for node in &mut graph.nodes {
            if let Some(&(x, y)) = preserved.get(&node.id) {
                node.x = x;
                node.y = y;
            }
        }
        return;
    }

    // Compute clean left-to-right swimlane coordinates for all nodes.
    let computed = compute_swimlane_layout(graph, node_owner_event);

    // Preserve any tagged node positions and place newly created nodes without colliding.
    let mut occupied: Vec<(f32, f32, f32)> = Vec::new();
    for node in &mut graph.nodes {
        if let Some(&(x, y)) = preserved.get(&node.id) {
            node.x = x.round();
            node.y = y.round();
            occupied.push((node.x, node.y, estimate_node_height(&node.kind)));
        }
    }

    for node in &mut graph.nodes {
        if preserved.contains_key(&node.id) {
            continue;
        }
        let (x, mut y) = computed.get(&node.id).copied().unwrap_or((60.0, 60.0));
        let h = estimate_node_height(&node.kind);
        // Jump directly past any overlapping node box so collisions are guaranteed resolved.
        for _ in 0..=occupied.len() {
            let mut next_y: Option<f32> = None;
            for &(ox, oy, oh) in &occupied {
                if (ox - x).abs() < 264.0 && y < oy + oh + 18.0 && y + h + 18.0 > oy {
                    let cleared = oy + oh + 24.0;
                    next_y = Some(next_y.map_or(cleared, |prev| prev.max(cleared)));
                }
            }
            if let Some(ny) = next_y {
                y = ny;
            } else {
                break;
            }
        }
        node.x = x.round();
        node.y = y.round();
        occupied.push((node.x, node.y, h));
    }
}

fn compute_swimlane_layout(
    graph: &VisualScriptGraph,
    node_owner_event: &HashMap<String, String>,
) -> HashMap<String, (f32, f32)> {
    let mut positions = HashMap::new();
    let node_by_id: HashMap<&str, &VisualNode> =
        graph.nodes.iter().map(|n| (n.id.as_str(), n)).collect();

    let mut exec_out: HashMap<&str, Vec<(&str, &str)>> = HashMap::new();
    let mut data_in: HashMap<&str, Vec<&str>> = HashMap::new();
    let mut all_out: HashMap<&str, Vec<&str>> = HashMap::new();

    for edge in &graph.edges {
        if !node_by_id.contains_key(edge.from_node.as_str())
            || !node_by_id.contains_key(edge.to_node.as_str())
        {
            continue;
        }
        all_out
            .entry(edge.from_node.as_str())
            .or_default()
            .push(edge.to_node.as_str());
        if is_exec_output_pin(&edge.from_pin) {
            exec_out
                .entry(edge.from_node.as_str())
                .or_default()
                .push((edge.from_pin.as_str(), edge.to_node.as_str()));
        } else {
            data_in
                .entry(edge.to_node.as_str())
                .or_default()
                .push(edge.from_node.as_str());
        }
    }

    let mut event_nodes: Vec<(u8, &str)> = graph
        .nodes
        .iter()
        .filter_map(|n| event_sort_key(&n.kind).map(|k| (k, n.id.as_str())))
        .collect();
    event_nodes.sort_by_key(|&(k, id)| (k, id));

    let mut assigned: HashSet<&str> = HashSet::new();
    let mut lanes: Vec<Vec<&str>> = Vec::new();

    for (_, ev_id) in &event_nodes {
        let mut lane_nodes: Vec<&str> = Vec::new();
        let mut lane_set: HashSet<&str> = HashSet::new();
        let mut exec_queue: VecDeque<&str> = VecDeque::new();

        lane_set.insert(ev_id);
        lane_nodes.push(ev_id);
        exec_queue.push_back(ev_id);

        // 1. Collect exec nodes reachable from this event.
        while let Some(cur) = exec_queue.pop_front() {
            if let Some(nexts) = exec_out.get(cur) {
                for &(_, dst) in nexts {
                    if !assigned.contains(dst) && lane_set.insert(dst) {
                        lane_nodes.push(dst);
                        exec_queue.push_back(dst);
                    }
                }
            }
        }

        // 2. Collect pure data nodes feeding into nodes in this lane.
        let mut data_queue: VecDeque<&str> = lane_nodes.iter().copied().collect();
        while let Some(cur) = data_queue.pop_front() {
            if let Some(srcs) = data_in.get(cur) {
                for &src in srcs {
                    if let Some(src_node) = node_by_id.get(src)
                        && event_sort_key(&src_node.kind).is_none()
                        && !assigned.contains(src)
                        && lane_set.insert(src)
                    {
                        lane_nodes.push(src);
                        data_queue.push_back(src);
                    }
                }
            }
        }

        // 3. Collect any unattached data nodes declared inside this event handler.
        for node in &graph.nodes {
            let id = node.id.as_str();
            if !assigned.contains(id)
                && !lane_set.contains(id)
                && node_owner_event.get(id).map(String::as_str) == Some(*ev_id)
            {
                lane_set.insert(id);
                lane_nodes.push(id);
            }
        }

        for &id in &lane_nodes {
            assigned.insert(id);
        }
        lanes.push(lane_nodes);
    }

    // Fallback lane for any orphan nodes.
    let orphans: Vec<&str> = graph
        .nodes
        .iter()
        .map(|n| n.id.as_str())
        .filter(|id| !assigned.contains(id))
        .collect();
    if !orphans.is_empty() {
        lanes.push(orphans);
    }

    const COL_SPACING: f32 = 300.0;
    const BASE_X: f32 = 60.0;
    const LANE_GAP: f32 = 72.0;
    const ROW_GAP: f32 = 32.0;

    let mut lane_top_y = 60.0f32;

    for lane in lanes {
        let lane_set: HashSet<&str> = lane.iter().copied().collect();

        // Longest-path topological column inside this lane, placing Branch `next` and loop
        // `completed` continuations after their `then`/`else`/`body` subtrees.
        let mut col: HashMap<&str, usize> = lane.iter().map(|&id| (id, 0usize)).collect();
        let max_iters = lane.len().max(1);
        for _ in 0..max_iters {
            let mut changed = false;
            for &u in &lane {
                let u_col = col[u];
                if let Some(outs) = all_out.get(u) {
                    for &v in outs {
                        if lane_set.contains(v) && col[v] < u_col + 1 {
                            col.insert(v, u_col + 1);
                            changed = true;
                        }
                    }
                }
            }
            // Push continuation pins (`next` / `completed`) to the right of their branch/loop body.
            for &u in &lane {
                let Some(nexts) = exec_out.get(u) else {
                    continue;
                };
                let continuation = nexts
                    .iter()
                    .find_map(|&(pin, dst)| matches!(pin, "next" | "completed").then_some(dst));
                let Some(cont) = continuation else {
                    continue;
                };
                if !lane_set.contains(cont) {
                    continue;
                }
                // Collect nodes reachable from `cont` so shared fan-in nodes don't create cycles.
                let mut cont_reach: HashSet<&str> = HashSet::new();
                let mut cq = VecDeque::new();
                cont_reach.insert(cont);
                cq.push_back(cont);
                while let Some(c) = cq.pop_front() {
                    if let Some(cn) = exec_out.get(c) {
                        for &(_, d) in cn {
                            if lane_set.contains(d) && cont_reach.insert(d) {
                                cq.push_back(d);
                            }
                        }
                    }
                }
                let mut max_body_col = col[u];
                let mut visited_body: HashSet<&str> = HashSet::new();
                let mut bq = VecDeque::new();
                for &(pin, dst) in nexts {
                    if matches!(pin, "then" | "else" | "body")
                        && lane_set.contains(dst)
                        && !cont_reach.contains(dst)
                        && visited_body.insert(dst)
                    {
                        bq.push_back(dst);
                    }
                }
                while let Some(b) = bq.pop_front() {
                    max_body_col = max_body_col.max(col[b]);
                    if let Some(bn) = exec_out.get(b) {
                        for &(_, d) in bn {
                            if lane_set.contains(d)
                                && !cont_reach.contains(d)
                                && visited_body.insert(d)
                            {
                                bq.push_back(d);
                            }
                        }
                    }
                }
                if col[cont] < max_body_col + 1 {
                    col.insert(cont, max_body_col + 1);
                    changed = true;
                }
            }
            if !changed {
                break;
            }
        }

        // Assign exec sub-rows so Branch `else`, Loop `body`, and Sequence `then_1`/`then_2`
        // stack neatly below the primary exec row.
        let mut exec_row: HashMap<&str, usize> = HashMap::new();
        if let Some(&root) = lane.first() {
            exec_row.insert(root, 0);
            let mut q = VecDeque::new();
            q.push_back(root);
            while let Some(cur) = q.pop_front() {
                let cur_row = exec_row[cur];
                if let Some(nexts) = exec_out.get(cur) {
                    for &(pin, dst) in nexts {
                        if !lane_set.contains(dst) {
                            continue;
                        }
                        let delta = match pin {
                            "else" | "body" | "then_1" => 1,
                            "then_2" => 2,
                            _ => 0,
                        };
                        let target_row = cur_row + delta;
                        if !exec_row.contains_key(dst) {
                            exec_row.insert(dst, target_row);
                            q.push_back(dst);
                        }
                    }
                }
            }
        }

        // Place exec nodes by `(exec_row, col)` first to determine where the data band starts.
        let mut exec_groups: BTreeMap<(usize, usize), Vec<&str>> = BTreeMap::new();
        let mut data_groups: BTreeMap<usize, Vec<&str>> = BTreeMap::new();

        for &id in &lane {
            let c = col[id];
            let node = node_by_id[id];
            if is_exec_node(&node.kind) {
                let r = exec_row.get(id).copied().unwrap_or(0);
                exec_groups.entry((r, c)).or_default().push(id);
            } else {
                data_groups.entry(c).or_default().push(id);
            }
        }

        // Compute Y base for each exec sub-row.
        let max_exec_row = exec_groups.keys().map(|&(r, _)| r).max().unwrap_or(0);
        let mut exec_row_y: HashMap<usize, f32> = HashMap::new();
        let mut cursor_y = lane_top_y;

        for r in 0..=max_exec_row {
            exec_row_y.insert(r, cursor_y);
            let mut max_stack_h = 0.0f32;
            for (&(gr, _), ids) in &exec_groups {
                if gr != r {
                    continue;
                }
                let stack_h: f32 = ids
                    .iter()
                    .map(|id| estimate_node_height(&node_by_id[id].kind) + ROW_GAP)
                    .sum();
                max_stack_h = max_stack_h.max(stack_h);
            }
            if max_stack_h > 0.0 {
                cursor_y += max_stack_h;
            }
        }

        let mut lane_bottom = cursor_y;
        for ((r, c), ids) in exec_groups {
            let x = BASE_X + c as f32 * COL_SPACING;
            let mut y = exec_row_y[&r];
            for id in ids {
                positions.insert(id.to_owned(), (x, y));
                let h = estimate_node_height(&node_by_id[id].kind);
                y += h + ROW_GAP;
                lane_bottom = lane_bottom.max(y);
            }
        }

        // Place pure data nodes in a clean band directly below the exec rows of this swimlane.
        let data_top_y = if lane_bottom > lane_top_y {
            lane_bottom + 8.0
        } else {
            lane_top_y
        };
        for (c, ids) in data_groups {
            let x = BASE_X + c as f32 * COL_SPACING;
            let mut y = data_top_y;
            for id in ids {
                positions.insert(id.to_owned(), (x, y));
                let h = estimate_node_height(&node_by_id[id].kind);
                y += h + ROW_GAP;
                lane_bottom = lane_bottom.max(y);
            }
        }

        lane_top_y = lane_bottom + LANE_GAP;
    }

    positions
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::visual_graph::compile_visual_graph;

    #[test]
    fn empty_and_comment_only_scripts_decompile_cleanly() {
        for src in ["", "   \n\t\n", "// hello\n/* block\ncomment */\n"] {
            let res = decompile_rhai_to_graph(src, None);
            assert!(res.ok, "unexpected diagnostics for {src:?}: {:?}", res.diagnostics);
            assert!(res.graph.variables.is_empty());
            assert!(res.graph.nodes.is_empty());
            assert!(res.graph.edges.is_empty());
        }
    }

    #[test]
    fn idiomatic_rhai_decompiles_and_recompiles_cleanly() {
        let src = r#"
let spin_speed = 1.5;
let count = 0;
let active = true;
let label = "hero";
let offset2 = vec2(1.0, -2.0);
let spawn_pos = vec3(1.0, 2.0, 3.0);

fn on_start() {
    events.log("Ready");
    transform.set_translation(spawn_pos);
}

fn on_update(dt) {
    let rate = dt * spin_speed;
    transform.rotate_y(rate);
    count += 1;
    if count >= 10 && !(!active) {
        events.emit("milestone", count);
        count = 0;
    } else if input.action_just_pressed("jump") {
        physics.apply_impulse_3d(0.0, 5.0, 0.0);
    } else {
        let axis = input.axis_2d("move");
        transform.translate(axis.x * dt, 0.0, axis.y * dt);
    }
}

fn on_fixed_update(dt) {
    for i in 0..3 {
        events.log(i);
    }
    while count > 0 {
        count -= 1;
    }
}
"#;
        let decompiled = decompile_rhai_to_graph(src, None);
        assert!(
            decompiled.ok,
            "decompile diagnostics: {:?}",
            decompiled.diagnostics
        );
        assert_eq!(decompiled.graph.variables.len(), 6);
        assert!(decompiled.graph.nodes.iter().any(|n| matches!(n.kind, VisualNodeKind::OnStart)));
        assert!(decompiled.graph.nodes.iter().any(|n| matches!(n.kind, VisualNodeKind::OnUpdate)));
        assert!(decompiled.graph.nodes.iter().any(|n| matches!(n.kind, VisualNodeKind::OnFixedUpdate)));
        assert!(decompiled.graph.nodes.iter().any(|n| matches!(n.kind, VisualNodeKind::ForRange { start: 0, end: 3 })));
        assert!(decompiled.graph.nodes.iter().any(|n| matches!(n.kind, VisualNodeKind::While)));
        assert!(decompiled.graph.nodes.iter().any(|n| matches!(n.kind, VisualNodeKind::InputAxis2D { .. })));
        assert!(!decompiled.line_to_node.is_empty());

        let recompiled = compile_visual_graph(&decompiled.graph);
        assert!(
            recompiled.ok,
            "recompiled diagnostics: {:?}\nsource:\n{}",
            recompiled.diagnostics, recompiled.rhai_source
        );

        // Second round-trip from compiled annotated Rhai should also succeed!
        let roundtrip2 = decompile_rhai_to_graph(&recompiled.rhai_source, Some(&decompiled.graph));
        assert!(
            roundtrip2.ok,
            "second round-trip diagnostics: {:?}",
            roundtrip2.diagnostics
        );
    }

    #[test]
    fn roundtrips_visual_demo_rhai_with_exact_node_ids() {
        let demo = include_str!("../../../samples/sandbox_3d/assets/scripts/visual_demo.rhai");
        let res = decompile_rhai_to_graph(demo, None);
        assert!(res.ok, "visual_demo decompile failed: {:?}", res.diagnostics);
        assert_eq!(res.graph.variables.len(), 2);
        assert!(res.graph.nodes.iter().any(|n| n.id == "ev_start"));
        assert!(res.graph.nodes.iter().any(|n| n.id == "ev_update"));
        assert!(res.graph.nodes.iter().any(|n| n.id == "prop_speed"));
        assert!(res.graph.nodes.iter().any(|n| n.id == "branch_pulse"));
        assert!(res.graph.nodes.iter().any(|n| n.id == "emit_pulse"));

        let compiled = compile_visual_graph(&res.graph);
        assert!(compiled.ok, "recompiled demo failed: {:?}", compiled.diagnostics);
    }

    #[test]
    fn roundtrips_all_42_node_kinds_from_code() {
        let src = r#"
let counter = 0;
let pos = vec3(1.0, 2.0, 3.0);

fn on_start() {
    // sequence
    let p = if ("speed" in props) { props["speed"] } else { 2.5 };
    let v2 = vec2(p, 1.0);
    let v3 = vec3(1.0, p, 3.0);
    let f = entity.get_field("Transform", "translation.x");
    entity.set_field("Transform", "translation.x", f + 1.0);
    transform.translate(v3.x, v3.y, v3.z);
    transform.set_translation(0.0, 1.0, 0.0);
    transform.rotate_y(0.5);
    physics.apply_impulse_2d(1.0, 2.0);
    physics.apply_impulse_3d(1.0, 2.0, 3.0);
    physics.move_character_2d(1.0, 0.0);
    physics.move_character_3d(1.0, 0.0, 0.0);
    audio.play("audio/hit.wav");
    audio.play_emitter();
    animation.play_sprite("run");
    animation.play_model("Walk");
    events.emit("ping", "ok");
    world.spawn_prefab("prefabs/box.prefab.ron", 1.0, 2.0, 3.0);
    events.log(v2);
}

fn on_update(dt) {
    let ray = physics.raycast_3d(0.0, 1.0, 0.0, 0.0, -1.0, 0.0, 5.0);
    let ax1 = input.axis_1d("move_x");
    let ax2 = input.axis_2d("move");
    let lit = 42;
    if input.action_pressed("jump") && ray != () {
        events.emit("hit_dist", ray.distance);
    }
    if input.action_just_pressed("fire") && !false {
        counter = lit;
        transform.translate(ax1, ax2.x, ax2.y);
    }
}

fn on_fixed_update(dt) {
    for i in 0..=2 {
        counter = counter + i;
    }
    while counter > 0 {
        counter = counter - 1;
    }
}

fn on_collision(other) {
    events.log(other);
}

fn on_trigger_enter(other) {
    events.log(other);
}

fn on_trigger_exit(other) {
    events.log(other);
}

fn on_animation_event(name) {
    events.log(name);
    world.despawn_self();
}
"#;
        let res = decompile_rhai_to_graph(src, None);
        assert!(res.ok, "decompile errors: {:?}", res.diagnostics);

        let recompiled = compile_visual_graph(&res.graph);
        assert!(
            recompiled.ok,
            "recompile errors: {:?}\nsource:\n{}",
            recompiled.diagnostics, recompiled.rhai_source
        );

        let kinds: HashSet<std::mem::Discriminant<VisualNodeKind>> = res
            .graph
            .nodes
            .iter()
            .map(|n| std::mem::discriminant(&n.kind))
            .collect();
        assert_eq!(kinds.len(), 42, "expected all 42 distinct VisualNodeKind variants");
    }

    #[test]
    fn preserves_existing_positions_for_tagged_nodes_and_deduplicates_duplicate_tags() {
        let existing = VisualScriptGraph {
            version: 1,
            variables: vec![],
            nodes: vec![
                VisualNode {
                    id: "ev_start".into(),
                    x: 120.0,
                    y: 240.0,
                    kind: VisualNodeKind::OnStart,
                },
                VisualNode {
                    id: "log_1".into(),
                    x: 480.0,
                    y: 240.0,
                    kind: VisualNodeKind::Log {
                        message: "old".into(),
                    },
                },
            ],
            edges: vec![VisualEdge {
                id: "e1".into(),
                from_node: "ev_start".into(),
                from_pin: "exec".into(),
                to_node: "log_1".into(),
                to_pin: "exec".into(),
            }],
        };

        // Edit message while keeping `@node:` tags -> positions preserved verbatim.
        let edited = "fn on_start() { // @node:ev_start\n    events.log(\"new\"); // @node:log_1\n}\n";
        let res = decompile_rhai_to_graph(edited, Some(&existing));
        assert!(res.ok, "unexpected diagnostics: {:?}", res.diagnostics);
        let ev = res.graph.nodes.iter().find(|n| n.id == "ev_start").unwrap();
        let lg = res.graph.nodes.iter().find(|n| n.id == "log_1").unwrap();
        assert_eq!((ev.x, ev.y), (120.0, 240.0));
        assert_eq!((lg.x, lg.y), (480.0, 240.0));

        // Duplicate `@node:log_1` tag on two exec lines -> second gets unique ID.
        let dup = "fn on_start() { // @node:ev_start\n    events.log(\"a\"); // @node:log_1\n    events.log(\"b\"); // @node:log_1\n}\n";
        let dup_res = decompile_rhai_to_graph(dup, Some(&existing));
        assert!(dup_res.ok, "unexpected diagnostics: {:?}", dup_res.diagnostics);
        let unique_ids: HashSet<&str> = dup_res.graph.nodes.iter().map(|n| n.id.as_str()).collect();
        assert_eq!(unique_ids.len(), 3);
    }

    #[test]
    fn reports_clear_diagnostics_with_line_numbers_on_errors() {
        // 1. Rhai syntax error
        let syn = decompile_rhai_to_graph("fn on_start() {\n    events.log(\n}", None);
        assert!(!syn.ok);
        assert!(syn.diagnostics.iter().any(|d| d.line.is_some()));

        // 2. Unsupported function name
        let bad_fn = decompile_rhai_to_graph("fn helper() {\n    events.log(\"x\");\n}", None);
        assert!(!bad_fn.ok);
        assert!(bad_fn
            .diagnostics
            .iter()
            .any(|d| d.line == Some(1) && d.message.contains("unsupported function")));

        // 3. Undeclared variable assignment
        let bad_var = decompile_rhai_to_graph("fn on_start() {\n    missing = 5;\n}", None);
        assert!(!bad_var.ok);
        assert!(bad_var
            .diagnostics
            .iter()
            .any(|d| d.line == Some(2) && d.message.contains("undeclared variable")));

        // 4. Local variable snapshot hazard across mutation
        let hazard = decompile_rhai_to_graph(
            "let x = 1;\nfn on_start() {\n    let old = x;\n    x = 2;\n    events.log(old);\n}",
            None,
        );
        assert!(!hazard.ok);
        assert!(hazard
            .diagnostics
            .iter()
            .any(|d| d.line == Some(5) && d.message.contains("modified before")));

        // 5. Unreachable code after despawn_self
        let unreachable = decompile_rhai_to_graph(
            "fn on_start() {\n    world.despawn_self();\n    events.log(\"never\");\n}",
            None,
        );
        assert!(!unreachable.ok);
        assert!(unreachable
            .diagnostics
            .iter()
            .any(|d| d.line == Some(3) && d.message.contains("unreachable")));
    }

    #[test]
    fn rejects_shadowed_local_reassignment_raw_raycast_and_scalar_field_access() {
        // Local variable shadowing top-level variable must NOT silently mutate global!
        let shadow = decompile_rhai_to_graph(
            "let x = 1;\nfn on_start() {\n    let x = 10;\n    x = 20;\n    events.log(x);\n}",
            None,
        );
        assert!(!shadow.ok);
        assert!(shadow
            .diagnostics
            .iter()
            .any(|d| d.line == Some(4) && d.message.contains("cannot reassign local variable")));

        // Loop index shadowing top-level variable
        let loop_shadow = decompile_rhai_to_graph(
            "let i = 0;\nfn on_start() {\n    for i in 0..3 {\n        i = 5;\n    }\n}",
            None,
        );
        assert!(!loop_shadow.ok);
        assert!(loop_shadow
            .diagnostics
            .iter()
            .any(|d| d.line == Some(4) && d.message.contains("cannot reassign local variable")));

        // Raw raycast handle cannot be logged or used directly as bool condition or read via .x/.point
        for (src, needle) in [
            (
                "fn on_start() {\n    let r = physics.raycast_3d(0.0, 1.0, 0.0, 0.0, -1.0, 0.0, 5.0);\n    events.log(r);\n}",
                "ray != ()",
            ),
            (
                "fn on_start() {\n    let r = physics.raycast_3d(0.0, 1.0, 0.0, 0.0, -1.0, 0.0, 5.0);\n    if r {\n        events.log(\"bad\");\n    }\n}",
                "ray != ()",
            ),
            (
                "fn on_start() {\n    let r = physics.raycast_3d(0.0, 1.0, 0.0, 0.0, -1.0, 0.0, 5.0);\n    events.log(r.x);\n}",
                "unsupported raycast field",
            ),
        ] {
            let res = decompile_rhai_to_graph(src, None);
            assert!(!res.ok, "expected failure for:\n{src}");
            assert!(
                res.diagnostics.iter().any(|d| d.message.contains(needle)),
                "expected '{needle}' in {:?}",
                res.diagnostics
            );
        }

        // BreakVec3 scalar output must NOT leak SpecialSource::BreakVec3 to allow `.x.y`!
        let chained_scalar = decompile_rhai_to_graph(
            "let p = vec3(1.0, 2.0, 3.0);\nfn on_start() {\n    let x = p.x;\n    events.log(x.y);\n}",
            None,
        );
        assert!(!chained_scalar.ok);
        assert!(chained_scalar
            .diagnostics
            .iter()
            .any(|d| d.line == Some(4) && d.message.contains("unsupported field access")));
    }

    #[test]
    fn handles_unary_neg_vec_backtick_interpolation_hex_ints_paren_ranges_and_prop_assign() {
        // Constant and dynamic unary negation on Vec2 and Vec3
        let vec_neg = r#"
let v3 = vec3(1.0, 2.0, 3.0);
let v2 = vec2(4.0, -5.0);
let neg_const = -vec3(1.0, 2.0, 3.0);
let mask = 0xff;
let bits = 0b1010;
let oct = 0o17;

fn on_start() {
    transform.translate(-v3);
    transform.translate(-vec3(1.0, 2.0, 3.0));
    events.log(-v2);
    events.log(`raw\path`);
    events.log(`escaped ``backtick```);
    for i in (0..3) {
        events.log(i);
    }
}
"#;
        let res = decompile_rhai_to_graph(vec_neg, None);
        assert!(res.ok, "unexpected diagnostics: {:?}", res.diagnostics);
        assert!(res
            .graph
            .variables
            .iter()
            .any(|v| v.name == "neg_const" && v.initial == VisualLiteral::Vec3([-1.0, -2.0, -3.0])));
        assert!(res
            .graph
            .variables
            .iter()
            .any(|v| v.name == "mask" && v.initial == VisualLiteral::Int(255)));
        assert!(res
            .graph
            .variables
            .iter()
            .any(|v| v.name == "bits" && v.initial == VisualLiteral::Int(10)));
        assert!(res
            .graph
            .variables
            .iter()
            .any(|v| v.name == "oct" && v.initial == VisualLiteral::Int(15)));

        let compiled = compile_visual_graph(&res.graph);
        assert!(compiled.ok, "recompile failed: {:?}", compiled.diagnostics);
        assert!(
            compiled.rhai_source.contains("(vec3(0.0, 0.0, 0.0) - "),
            "expected Vec3 zero subtraction for -v3:\n{}",
            compiled.rhai_source
        );
        assert!(
            compiled.rhai_source.contains("(vec2(0.0, 0.0) - "),
            "expected Vec2 zero subtraction for -v2:\n{}",
            compiled.rhai_source
        );
        assert!(
            compiled
                .rhai_source
                .contains("transform.translate(-1.0, -2.0, -3.0);"),
            "expected folded constant -vec3:\n{}",
            compiled.rhai_source
        );

        // String interpolation in backtick strings must fail clearly rather than corrupting text
        let interp = decompile_rhai_to_graph(
            "let x = 5;\nfn on_start() {\n    events.log(`count=${x}`);\n}",
            None,
        );
        assert!(!interp.ok);
        assert!(interp
            .diagnostics
            .iter()
            .any(|d| d.line == Some(3) && d.message.contains("string interpolation")));

        // Single-quoted char, object map literal, array literal, and compound prop assign
        for (src, needle) in [
            ("fn on_start() {\n    events.log('a');\n}", "single-quoted char"),
            ("fn on_start() {\n    events.emit(\"e\", #{ a: 1 });\n}", "object map literals"),
            ("fn on_start() {\n    events.log([1, 2]);\n}", "array literals"),
            ("fn on_start() {\n    props.hits += 1;\n}", "props.hits +="),
        ] {
            let err = decompile_rhai_to_graph(src, None);
            assert!(!err.ok, "expected error for:\n{src}");
            assert!(
                err.diagnostics.iter().any(|d| d.message.contains(needle)),
                "expected '{needle}' in {:?}",
                err.diagnostics
            );
        }
    }

    #[test]
    fn refines_shorthand_props_types_and_detects_transform_snapshot_hazards() {
        let props_src = r#"
let active = true;

fn on_start() {
    if !props.paused && props.enabled && active {
        if props.label == "boss" {
            for i in 0..props.steps {
                transform.translate(props.offset);
                events.log(props.origin.x);
            }
        }
    }
}
"#;
        let res = decompile_rhai_to_graph(props_src, None);
        assert!(res.ok, "decompile failed: {:?}", res.diagnostics);

        let prop_default = |name: &str| {
            res.graph
                .nodes
                .iter()
                .find_map(|n| match &n.kind {
                    VisualNodeKind::GetProp {
                        name: k,
                        default_value,
                    } if k == name => Some(default_value.clone()),
                    _ => None,
                })
                .unwrap_or_else(|| panic!("missing GetProp '{name}'"))
        };
        assert_eq!(prop_default("paused"), VisualLiteral::Bool(false));
        assert_eq!(prop_default("enabled"), VisualLiteral::Bool(false));
        assert_eq!(prop_default("label"), VisualLiteral::String(String::new()));
        assert_eq!(prop_default("steps"), VisualLiteral::Int(0));
        assert_eq!(prop_default("offset"), VisualLiteral::Vec3([0.0, 0.0, 0.0]));
        assert_eq!(prop_default("origin"), VisualLiteral::Vec3([0.0, 0.0, 0.0]));

        // Transform & component field snapshot hazards must be rejected cleanly
        let tfm_hazard = decompile_rhai_to_graph(
            "fn on_start() {\n    let before = transform.translation;\n    transform.translate(5.0, 0.0, 0.0);\n    events.log(before);\n}",
            None,
        );
        assert!(!tfm_hazard.ok);
        assert!(tfm_hazard
            .diagnostics
            .iter()
            .any(|d| d.line == Some(4) && d.message.contains("Transform state")));

        let field_hazard = decompile_rhai_to_graph(
            "fn on_start() {\n    let old_hp = entity.get_field(\"Health\", \"current\");\n    entity.set_field(\"Health\", \"current\", 50);\n    events.log(old_hp);\n}",
            None,
        );
        assert!(!field_hazard.ok);
        assert!(field_hazard
            .diagnostics
            .iter()
            .any(|d| d.line == Some(4) && d.message.contains("Health:current")));

        let loop_tfm_hazard = decompile_rhai_to_graph(
            "fn on_start() {\n    let start_pos = transform.translation;\n    for i in 0..2 {\n        events.log(start_pos);\n        transform.translate(1.0, 0.0, 0.0);\n    }\n}",
            None,
        );
        assert!(!loop_tfm_hazard.ok);
        assert!(loop_tfm_hazard
            .diagnostics
            .iter()
            .any(|d| d.line == Some(4) && d.message.contains("Transform state")));
    }

    #[test]
    fn maps_else_and_multiline_expressions_and_layouts_without_overlap() {
        let src = r#"let speed = 2.0;
let acc = 0;

fn on_update(dt) {
    transform.rotate_y(
        dt * speed
    );
    if acc == 0 {
        events.log("zero");
        acc += 1;
    } else if acc == 1 {
        events.log("one");
    } else {
        events.log("many");
    }
    events.log("after_branch");
    for i in 0..3 {
        while acc < i {
            acc += 1;
        }
    }
}
"#;
        let res = decompile_rhai_to_graph(src, None);
        assert!(res.ok, "decompile failed: {:?}", res.diagnostics);

        // Line 6 (`dt * speed`) must map to a node, and lines 11 & 13 (`else`) must map to Branch nodes.
        assert!(
            res.line_to_node.contains_key(&6),
            "expected multiline sub-expression line 6 in line_to_node: {:?}",
            res.line_to_node
        );
        assert!(
            res.line_to_node.contains_key(&11),
            "expected `else if` line 11 in line_to_node: {:?}",
            res.line_to_node
        );
        assert!(
            res.line_to_node.contains_key(&13),
            "expected `else` line 13 in line_to_node: {:?}",
            res.line_to_node
        );

        // `after_branch` (Branch.next) must sit strictly to the right of `then` branch nodes.
        let after_node = res
            .graph
            .nodes
            .iter()
            .find(|n| matches!(&n.kind, VisualNodeKind::Log { message } if message == "after_branch"))
            .unwrap();
        let zero_node = res
            .graph
            .nodes
            .iter()
            .find(|n| matches!(&n.kind, VisualNodeKind::Log { message } if message == "zero"))
            .unwrap();
        assert!(
            after_node.x > zero_node.x,
            "expected Branch.next ({}) right of Branch.then ({})",
            after_node.x,
            zero_node.x
        );

        // Round-trip nested while-in-for + else-if chain
        let recompiled = compile_visual_graph(&res.graph);
        assert!(recompiled.ok, "recompile failed: {:?}", recompiled.diagnostics);
        let rt2 = decompile_rhai_to_graph(&recompiled.rhai_source, Some(&res.graph));
        assert!(rt2.ok, "second round-trip failed: {:?}", rt2.diagnostics);

        // Layout overlap stress test: preserve 2 tagged nodes and insert 20 untagged statements!
        let existing = VisualScriptGraph {
            version: 1,
            variables: vec![],
            nodes: vec![
                VisualNode {
                    id: "ev_start".into(),
                    x: 60.0,
                    y: 60.0,
                    kind: VisualNodeKind::OnStart,
                },
                VisualNode {
                    id: "log_tail".into(),
                    x: 360.0,
                    y: 60.0,
                    kind: VisualNodeKind::Log {
                        message: "tail".into(),
                    },
                },
            ],
            edges: vec![VisualEdge {
                id: "e1".into(),
                from_node: "ev_start".into(),
                from_pin: "exec".into(),
                to_node: "log_tail".into(),
                to_pin: "exec".into(),
            }],
        };
        let mut stress_src = String::from("fn on_start() { // @node:ev_start\n");
        for k in 0..20 {
            stress_src.push_str(&format!("    events.log(\"msg_{k}\");\n"));
        }
        stress_src.push_str("    events.log(\"tail\"); // @node:log_tail\n}\n");

        let stress = decompile_rhai_to_graph(&stress_src, Some(&existing));
        assert!(stress.ok, "stress decompile failed: {:?}", stress.diagnostics);
        for (i, a) in stress.graph.nodes.iter().enumerate() {
            let ha = estimate_node_height(&a.kind);
            for b in &stress.graph.nodes[i + 1..] {
                let hb = estimate_node_height(&b.kind);
                let overlaps = (a.x - b.x).abs() < 248.0 && a.y < b.y + hb && a.y + ha > b.y;
                assert!(
                    !overlaps,
                    "nodes '{}' ({}, {}, h={ha}) and '{}' ({}, {}, h={hb}) overlap!",
                    a.id, a.x, a.y, b.id, b.x, b.y
                );
            }
        }
    }
}

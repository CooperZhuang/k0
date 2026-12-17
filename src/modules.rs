//! Source-module loader.
//!
//! `use "path";` is a top-level item. The loader reads imported files (or
//! embedded `std/...` modules) depth-first, checks cycles, shifts every AST
//! span into a global offset space backed by a multi-file `Source` map, and
//! flattens all definitions into one program. Imports have no namespaces:
//! imported top-level names become visible in the importer and collisions are
//! reported by the normal duplicate-definition check.

use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};

use crate::ast::{
    Expr, ExprKind, Item, MatchArm, Param, Pattern, PatternKind, Program, TypeDecl, TypeExpr,
    TypeExprKind, VariantDecl,
};
use crate::diag::{Diag, Source, Span};
use crate::parser;

pub const MAX_IMPORT_DEPTH: usize = 64;
/// Deterministic compile-time input bounds: one source file, all loaded
/// sources together, and the number of loaded modules.
pub const MAX_SOURCE_BYTES: usize = 16 * 1024 * 1024;
pub const MAX_TOTAL_SOURCE_BYTES: usize = 64 * 1024 * 1024;
pub const MAX_MODULES: usize = 1024;

const STDLIB: &[(&str, &str)] = &[
    ("std/list", include_str!("../stdlib/list.k0")),
    ("std/str", include_str!("../stdlib/str.k0")),
    ("std/test", include_str!("../stdlib/test.k0")),
    ("std/map", include_str!("../stdlib/map.k0")),
    ("std/option", include_str!("../stdlib/option.k0")),
    ("std/result", include_str!("../stdlib/result.k0")),
    ("std/path", include_str!("../stdlib/path.k0")),
    ("std/json", include_str!("../stdlib/json.k0")),
];

pub struct Loaded {
    pub program: Program,
    pub source: Source,
}

pub struct LoadError {
    pub diag: Diag,
    pub source: Source,
}

impl std::fmt::Debug for LoadError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LoadError")
            .field("diag", &self.diag)
            .finish()
    }
}

struct Loader {
    source: Source,
    loaded: HashSet<String>,
    stack: Vec<String>,
    stack_names: Vec<String>,
    out: Vec<Item>,
}

/// Load the entry source and all of its transitive imports.
/// `entry_name` is either the user-visible path (for file entries) or
/// `<eval>`; for `<eval>` relative imports resolve against the current
/// working directory and the entry itself is not canonicalized on disk.
pub fn load(entry_name: &str, entry_text: &str) -> Result<Loaded, Box<LoadError>> {
    let cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
    let (key, dir) = if entry_name == "<eval>" {
        ("<eval>".to_string(), cwd)
    } else {
        let p = Path::new(entry_name);
        let abs = if p.is_absolute() {
            p.to_path_buf()
        } else {
            cwd.join(p)
        };
        let canon = fs::canonicalize(&abs).unwrap_or(abs);
        let dir = canon
            .parent()
            .map(|d| d.to_path_buf())
            .unwrap_or_else(|| cwd.clone());
        (canon.to_string_lossy().to_string(), dir)
    };
    let mut loader = Loader {
        source: Source::default(),
        loaded: HashSet::new(),
        stack: Vec::new(),
        stack_names: Vec::new(),
        out: Vec::new(),
    };
    if entry_text.len() > MAX_SOURCE_BYTES {
        return Err(Box::new(LoadError {
            diag: Diag::bare(
                "E0301",
                format!(
                    "entry source `{entry_name}` is too large ({} bytes; limit {MAX_SOURCE_BYTES})",
                    entry_text.len()
                ),
            ),
            source: Source::default(),
        }));
    }
    loader
        .load_module(&key, entry_name, entry_text.to_string(), dir)
        .map_err(|mut e| {
            // Errors produced before any file was added still need a source.
            if e.source.files.is_empty() {
                e.source.add_file("<empty>", "");
            }
            e
        })?;
    Ok(Loaded {
        program: Program { items: loader.out },
        source: loader.source,
    })
}

impl Loader {
    fn err(&self, diag: Diag) -> Box<LoadError> {
        Box::new(LoadError {
            diag,
            source: self.source.clone(),
        })
    }

    fn load_module(
        &mut self,
        key: &str,
        display: &str,
        text: String,
        dir: PathBuf,
    ) -> Result<(), Box<LoadError>> {
        self.stack.push(key.to_string());
        self.stack_names.push(display.to_string());
        let base = self.source.add_file(display.to_string(), text.clone());
        let mut program = match parser::parse(&text) {
            Ok(p) => p,
            Err(mut d) => {
                shift_diag(&mut d, base);
                return Err(self.err(d));
            }
        };
        shift_program(&mut program, base);
        let imports: Vec<(String, Span)> = program
            .items
            .iter()
            .filter_map(|item| match item {
                Item::Use { path, span } => Some((path.clone(), *span)),
                _ => None,
            })
            .collect();
        for (path, span) in imports {
            self.import(&path, span, &dir)?;
        }
        for item in program.items {
            if !matches!(item, Item::Use { .. }) {
                self.out.push(item);
            }
        }
        self.stack.pop();
        self.stack_names.pop();
        self.loaded.insert(key.to_string());
        Ok(())
    }

    fn import(&mut self, path: &str, span: Span, caller_dir: &Path) -> Result<(), Box<LoadError>> {
        if path.is_empty() {
            return Err(self.err(Diag::new("E0601", "empty module path", span)));
        }
        // Accept both `std/list` and `std/list.k0`; the embedded module names
        // never carry the suffix.
        let std_path = path.strip_suffix(".k0").unwrap_or(path);
        let (key, display, text, dir) = if std_path.starts_with("std/") {
            match STDLIB.iter().find(|(name, _)| *name == std_path) {
                Some((name, text)) => (
                    format!("std:{name}"),
                    (*name).to_string(),
                    (*text).to_string(),
                    PathBuf::new(),
                ),
                None => {
                    return Err(self.err(Diag::new(
                        "E0604",
                        format!("unknown standard module `{path}`"),
                        span,
                    )));
                }
            }
        } else {
            let mut candidate = caller_dir.join(path);
            if !candidate.is_file() && !path.ends_with(".k0") {
                let alt = caller_dir.join(format!("{path}.k0"));
                if alt.is_file() {
                    candidate = alt;
                }
            }
            let canon = match fs::canonicalize(&candidate) {
                Ok(p) => p,
                Err(e) => {
                    return Err(self.err(Diag::new(
                        "E0601",
                        format!("cannot find module `{path}`: {e}"),
                        span,
                    )));
                }
            };
            let text = match fs::read_to_string(&canon) {
                Ok(t) => t,
                Err(e) => {
                    return Err(self.err(Diag::new(
                        "E0601",
                        format!("cannot read module `{path}`: {e}"),
                        span,
                    )));
                }
            };
            let dir = canon
                .parent()
                .map(|d| d.to_path_buf())
                .unwrap_or_else(|| PathBuf::from("."));
            (
                canon.to_string_lossy().to_string(),
                canon.to_string_lossy().to_string(),
                text,
                dir,
            )
        };

        if let Some(pos) = self.stack.iter().position(|k| *k == key) {
            let mut chain: Vec<String> = self.stack_names[pos..].to_vec();
            chain.push(display.clone());
            return Err(self.err(Diag::new(
                "E0602",
                format!("import cycle: {}", chain.join(" -> ")),
                span,
            )));
        }
        if self.loaded.contains(&key) {
            return Ok(());
        }
        if self.stack.len() >= MAX_IMPORT_DEPTH {
            return Err(self.err(Diag::new(
                "E0603",
                format!("import nesting exceeds {MAX_IMPORT_DEPTH} modules"),
                span,
            )));
        }
        if self.source.files.len() >= MAX_MODULES {
            return Err(self.err(Diag::new(
                "E0301",
                format!("too many imported modules (limit {MAX_MODULES})"),
                span,
            )));
        }
        if text.len() > MAX_SOURCE_BYTES {
            return Err(self.err(Diag::new(
                "E0301",
                format!(
                    "source `{display}` is too large ({} bytes; limit {MAX_SOURCE_BYTES})",
                    text.len()
                ),
                span,
            )));
        }
        if self.source.total_len.saturating_add(text.len()) > MAX_TOTAL_SOURCE_BYTES {
            return Err(self.err(Diag::new(
                "E0301",
                format!("total loaded source exceeds {MAX_TOTAL_SOURCE_BYTES} bytes (limit)"),
                span,
            )));
        }
        self.load_module(&key, &display, text, dir)
    }
}

fn shift_span(span: &mut Span, base: usize) {
    span.start += base;
    span.end += base;
}

fn shift_diag(diag: &mut Diag, base: usize) {
    if let Some(span) = &mut diag.span {
        shift_span(span, base);
    }
    for t in &mut diag.trace {
        if let Some(span) = &mut t.span {
            shift_span(span, base);
        }
    }
}

fn shift_expr(e: &mut Expr, base: usize) {
    shift_span(&mut e.span, base);
    match &mut e.kind {
        ExprKind::Int(_)
        | ExprKind::Bool(_)
        | ExprKind::Str(_)
        | ExprKind::Unit
        | ExprKind::Var(_) => {}
        ExprKind::List(xs) | ExprKind::Seq(xs) => {
            for x in xs {
                shift_expr(x, base);
            }
        }
        ExprKind::Lambda { params, body } => {
            for Param { span, .. } in params {
                shift_span(span, base);
            }
            shift_expr(body, base);
        }
        ExprKind::Call { callee, args } => {
            shift_expr(callee, base);
            for a in args {
                shift_expr(a, base);
            }
        }
        ExprKind::Let { value, body, .. } => {
            shift_expr(value, base);
            shift_expr(body, base);
        }
        ExprKind::If {
            cond,
            then_branch,
            else_branch,
        } => {
            shift_expr(cond, base);
            shift_expr(then_branch, base);
            shift_expr(else_branch, base);
        }
        ExprKind::Unary { operand, .. } => shift_expr(operand, base),
        ExprKind::Binary { lhs, rhs, .. } => {
            shift_expr(lhs, base);
            shift_expr(rhs, base);
        }
        ExprKind::Match { scrutinee, arms } => {
            shift_expr(scrutinee, base);
            for arm in arms {
                shift_pattern(&mut arm.pattern, base);
                if let Some(guard) = &mut arm.guard {
                    shift_expr(guard, base);
                }
                shift_expr(&mut arm.body, base);
            }
        }
    }
}

fn shift_pattern(p: &mut Pattern, base: usize) {
    shift_span(&mut p.span, base);
    match &mut p.kind {
        PatternKind::Ctor { args, .. } | PatternKind::List(args) => {
            for a in args {
                shift_pattern(a, base);
            }
        }
        _ => {}
    }
}

fn shift_type_expr(t: &mut TypeExpr, base: usize) {
    shift_span(&mut t.span, base);
    match &mut t.kind {
        TypeExprKind::Named(_, args) => {
            for a in args {
                shift_type_expr(a, base);
            }
        }
        TypeExprKind::List(inner) => shift_type_expr(inner, base),
        TypeExprKind::Unit => {}
    }
}

fn shift_type_decl(td: &mut TypeDecl, base: usize) {
    shift_span(&mut td.name_span, base);
    shift_span(&mut td.span, base);
    for p in &mut td.params {
        shift_span(&mut p.span, base);
    }
    for v in &mut td.variants {
        shift_variant(v, base);
    }
}

fn shift_variant(v: &mut VariantDecl, base: usize) {
    shift_span(&mut v.name_span, base);
    shift_span(&mut v.span, base);
    for f in &mut v.fields {
        shift_type_expr(f, base);
    }
}

#[allow(dead_code)]
fn _shift_arm(arm: &mut MatchArm, base: usize) {
    shift_pattern(&mut arm.pattern, base);
    if let Some(guard) = &mut arm.guard {
        shift_expr(guard, base);
    }
    shift_expr(&mut arm.body, base);
}

fn shift_program(program: &mut Program, base: usize) {
    for item in &mut program.items {
        match item {
            Item::Def {
                name_span, expr, ..
            } => {
                shift_span(name_span, base);
                shift_expr(expr, base);
            }
            Item::Expr(e) => shift_expr(e, base),
            Item::Use { span, .. } => shift_span(span, base),
            Item::Type(td) => shift_type_decl(td, base),
        }
    }
}

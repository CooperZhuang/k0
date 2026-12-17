//! Source-module loader.
//!
//! `use "path";` is a top-level item. The loader reads imported files (or
//! embedded `std/...` modules) depth-first, checks cycles, shifts every AST
//! span into a global offset space backed by a multi-file `Source` map, and
//! flattens all definitions into one program. A plain `use "path";` imports
//! top-level names unqualified (the original flat behavior). `use "path" as
//! ns;` emits a renamed copy of the target's flattened scope, so its names are
//! reached as `ns.name` (or `ns.sub.name`) and do not collide with other
//! modules. There is no privacy/export marker yet; the namespace exposes all
//! names the target module sees through its own imports.

use std::collections::{HashMap, HashSet};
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
    raw: HashMap<String, RawModule>,
    visiting: Vec<String>,
    visiting_names: Vec<String>,
}

#[derive(Clone)]
struct UseRef {
    target: String,
    alias: Option<String>,
    span: Span,
}

struct RawModule {
    items: Vec<Item>,
    /// Imports in source order (aliases enabled/disabled per item).
    uses: Vec<UseRef>,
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
    let mut loader = Loader {
        source: Source::default(),
        raw: HashMap::new(),
        visiting: Vec::new(),
        visiting_names: Vec::new(),
    };
    loader
        .load_raw(&key, entry_name, entry_text.to_string(), dir)
        .map_err(|mut e| {
            if e.source.files.is_empty() {
                e.source.add_file("<empty>", "");
            }
            e
        })?;
    let mut out = Vec::new();
    let mut emitted = HashSet::new();
    let mut alias_targets = HashMap::new();
    let mut name_cache = HashMap::new();
    let mut ctor_cache = HashMap::new();
    loader.emit_module(
        &key,
        "",
        &mut out,
        &mut emitted,
        &mut alias_targets,
        &mut name_cache,
        &mut ctor_cache,
    )?;
    Ok(Loaded {
        program: Program { items: out },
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

    fn load_raw(
        &mut self,
        key: &str,
        display: &str,
        text: String,
        dir: PathBuf,
    ) -> Result<(), Box<LoadError>> {
        self.visiting.push(key.to_string());
        self.visiting_names.push(display.to_string());
        let base = self.source.add_file(display.to_string(), text.clone());
        let mut program = match parser::parse(&text) {
            Ok(p) => p,
            Err(mut d) => {
                shift_diag(&mut d, base);
                return Err(self.err(d));
            }
        };
        shift_program(&mut program, base);
        let use_specs: Vec<(String, Option<String>, Span)> = program
            .items
            .iter()
            .filter_map(|item| match item {
                Item::Use { path, alias, span } => Some((path.clone(), alias.clone(), *span)),
                _ => None,
            })
            .collect();
        let mut uses = Vec::new();
        for (path, alias, span) in use_specs {
            let (target, target_display, target_text, target_dir) =
                self.resolve_import(&path, span, &dir)?;
            if let Some(pos) = self.visiting.iter().position(|k| *k == target) {
                let mut chain: Vec<String> = self.visiting_names[pos..].to_vec();
                chain.push(target_display.clone());
                return Err(self.err(Diag::new(
                    "E0602",
                    format!("import cycle: {}", chain.join(" -> ")),
                    span,
                )));
            }
            if !self.raw.contains_key(&target) {
                if self.visiting.len() >= MAX_IMPORT_DEPTH {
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
                if target_text.len() > MAX_SOURCE_BYTES {
                    return Err(self.err(Diag::new(
                        "E0301",
                        format!(
                            "source `{target_display}` is too large ({} bytes; limit {MAX_SOURCE_BYTES})",
                            target_text.len()
                        ),
                        span,
                    )));
                }
                if self.source.total_len.saturating_add(target_text.len()) > MAX_TOTAL_SOURCE_BYTES
                {
                    return Err(self.err(Diag::new(
                        "E0301",
                        format!(
                            "total loaded source exceeds {MAX_TOTAL_SOURCE_BYTES} bytes (limit)"
                        ),
                        span,
                    )));
                }
                self.load_raw(&target, &target_display, target_text, target_dir)?;
            }
            uses.push(UseRef {
                target,
                alias,
                span,
            });
        }
        let items: Vec<Item> = program
            .items
            .into_iter()
            .filter(|item| !matches!(item, Item::Use { .. }))
            .collect();
        self.raw.insert(key.to_string(), RawModule { items, uses });
        self.visiting.pop();
        self.visiting_names.pop();
        Ok(())
    }

    /// Resolve an import path to a canonical key and source text. `std/...`
    /// names only consult the embedded table; filesystem paths resolve
    /// relative to the importing file's directory.
    fn resolve_import(
        &self,
        path: &str,
        span: Span,
        caller_dir: &Path,
    ) -> Result<(String, String, String, PathBuf), Box<LoadError>> {
        if path.is_empty() {
            return Err(self.err(Diag::new("E0601", "empty module path", span)));
        }
        let std_path = path.strip_suffix(".k0").unwrap_or(path);
        if std_path.starts_with("std/") {
            return match STDLIB.iter().find(|(name, _)| *name == std_path) {
                Some((name, text)) => Ok((
                    format!("std:{name}"),
                    (*name).to_string(),
                    (*text).to_string(),
                    PathBuf::new(),
                )),
                None => Err(self.err(Diag::new(
                    "E0604",
                    format!("unknown standard module `{path}`"),
                    span,
                ))),
            };
        }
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
        Ok((
            canon.to_string_lossy().to_string(),
            canon.to_string_lossy().to_string(),
            text,
            dir,
        ))
    }

    fn exposed_names(
        &self,
        key: &str,
        cache: &mut HashMap<String, HashSet<String>>,
    ) -> HashSet<String> {
        if let Some(names) = cache.get(key) {
            return names.clone();
        }
        let mut names = HashSet::new();
        let Some(module) = self.raw.get(key) else {
            return names;
        };
        for item in &module.items {
            match item {
                Item::Def { name, .. } => {
                    names.insert(name.clone());
                }
                Item::Type(td) => {
                    names.insert(td.name.clone());
                    for v in &td.variants {
                        names.insert(v.name.clone());
                    }
                }
                _ => {}
            }
        }
        for u in &module.uses {
            let sub = self.exposed_names(&u.target, cache);
            if let Some(alias) = &u.alias {
                for n in sub {
                    names.insert(format!("{alias}.{n}"));
                }
            } else {
                names.extend(sub);
            }
        }
        cache.insert(key.to_string(), names.clone());
        names
    }

    fn exposed_ctors(
        &self,
        key: &str,
        cache: &mut HashMap<String, HashSet<String>>,
    ) -> HashSet<String> {
        if let Some(names) = cache.get(key) {
            return names.clone();
        }
        let mut names = HashSet::new();
        let Some(module) = self.raw.get(key) else {
            return names;
        };
        for item in &module.items {
            if let Item::Type(td) = item {
                for v in &td.variants {
                    names.insert(v.name.clone());
                }
            }
        }
        for u in &module.uses {
            let sub = self.exposed_ctors(&u.target, cache);
            if let Some(alias) = &u.alias {
                for n in sub {
                    names.insert(format!("{alias}.{n}"));
                }
            } else {
                names.extend(sub);
            }
        }
        cache.insert(key.to_string(), names.clone());
        names
    }

    #[allow(clippy::too_many_arguments)]
    fn emit_module(
        &self,
        key: &str,
        prefix: &str,
        out: &mut Vec<Item>,
        emitted: &mut HashSet<String>,
        alias_targets: &mut HashMap<String, String>,
        name_cache: &mut HashMap<String, HashSet<String>>,
        ctor_cache: &mut HashMap<String, HashSet<String>>,
    ) -> Result<(), Box<LoadError>> {
        let state_key = format!("{prefix}|{key}");
        if emitted.contains(&state_key) {
            return Ok(());
        }
        emitted.insert(state_key);
        let Some(module) = self.raw.get(key) else {
            return Err(self.err(Diag::bare(
                "E0301",
                format!("internal loader error: missing module `{key}`"),
            )));
        };
        for u in &module.uses {
            let child_prefix = match &u.alias {
                None => prefix.to_string(),
                Some(alias) => {
                    let joined = if prefix.is_empty() {
                        alias.clone()
                    } else {
                        format!("{prefix}.{alias}")
                    };
                    if let Some(prev) = alias_targets.get(&joined) {
                        if prev != &u.target {
                            return Err(self.err(Diag::new(
                                "E0206",
                                format!(
                                    "namespace alias `{alias}` is already used for another module"
                                ),
                                u.span,
                            )));
                        }
                    } else {
                        alias_targets.insert(joined.clone(), u.target.clone());
                    }
                    joined
                }
            };
            self.emit_module(
                &u.target,
                &child_prefix,
                out,
                emitted,
                alias_targets,
                name_cache,
                ctor_cache,
            )?;
        }
        if prefix.is_empty() {
            out.extend(module.items.iter().cloned());
        } else {
            let names = self.exposed_names(key, name_cache);
            let ctors = self.exposed_ctors(key, ctor_cache);
            let rename: HashMap<String, String> = names
                .iter()
                .map(|n| (n.clone(), format!("{prefix}.{n}")))
                .collect();
            for item in &module.items {
                out.push(rename_item(item, &rename, &ctors));
            }
        }
        Ok(())
    }
}

fn mapped(name: &str, map: &HashMap<String, String>) -> String {
    map.get(name).cloned().unwrap_or_else(|| name.to_string())
}

fn rename_item(item: &Item, map: &HashMap<String, String>, ctors: &HashSet<String>) -> Item {
    match item {
        Item::Def {
            name,
            name_span,
            expr,
        } => Item::Def {
            name: mapped(name, map),
            name_span: *name_span,
            expr: rename_expr(expr, map, ctors, &HashSet::new()),
        },
        Item::Expr(expr) => Item::Expr(rename_expr(expr, map, ctors, &HashSet::new())),
        Item::Type(td) => Item::Type(rename_type_decl(td, map)),
        Item::Use { .. } => item.clone(),
    }
}

fn rename_expr(
    expr: &Expr,
    map: &HashMap<String, String>,
    ctors: &HashSet<String>,
    bound: &HashSet<String>,
) -> Expr {
    let kind = match &expr.kind {
        ExprKind::Int(n) => ExprKind::Int(*n),
        ExprKind::Bool(b) => ExprKind::Bool(*b),
        ExprKind::Str(s) => ExprKind::Str(s.clone()),
        ExprKind::Unit => ExprKind::Unit,
        ExprKind::Var(name) => ExprKind::Var(if bound.contains(name) {
            name.clone()
        } else {
            mapped(name, map)
        }),
        ExprKind::List(xs) => ExprKind::List(
            xs.iter()
                .map(|x| rename_expr(x, map, ctors, bound))
                .collect(),
        ),
        ExprKind::Seq(xs) => ExprKind::Seq(
            xs.iter()
                .map(|x| rename_expr(x, map, ctors, bound))
                .collect(),
        ),
        ExprKind::Lambda { params, body } => {
            let mut inner = bound.clone();
            for p in params {
                inner.insert(p.name.clone());
            }
            ExprKind::Lambda {
                params: params.clone(),
                body: Box::new(rename_expr(body, map, ctors, &inner)),
            }
        }
        ExprKind::Call { callee, args } => ExprKind::Call {
            callee: Box::new(rename_expr(callee, map, ctors, bound)),
            args: args
                .iter()
                .map(|a| rename_expr(a, map, ctors, bound))
                .collect(),
        },
        ExprKind::Let { name, value, body } => {
            let value = rename_expr(value, map, ctors, bound);
            let mut inner = bound.clone();
            inner.insert(name.clone());
            ExprKind::Let {
                name: name.clone(),
                value: Box::new(value),
                body: Box::new(rename_expr(body, map, ctors, &inner)),
            }
        }
        ExprKind::If {
            cond,
            then_branch,
            else_branch,
        } => ExprKind::If {
            cond: Box::new(rename_expr(cond, map, ctors, bound)),
            then_branch: Box::new(rename_expr(then_branch, map, ctors, bound)),
            else_branch: Box::new(rename_expr(else_branch, map, ctors, bound)),
        },
        ExprKind::Unary { op, operand } => ExprKind::Unary {
            op: *op,
            operand: Box::new(rename_expr(operand, map, ctors, bound)),
        },
        ExprKind::Binary { op, lhs, rhs } => ExprKind::Binary {
            op: *op,
            lhs: Box::new(rename_expr(lhs, map, ctors, bound)),
            rhs: Box::new(rename_expr(rhs, map, ctors, bound)),
        },
        ExprKind::Match { scrutinee, arms } => ExprKind::Match {
            scrutinee: Box::new(rename_expr(scrutinee, map, ctors, bound)),
            arms: arms
                .iter()
                .map(|arm| {
                    let mut inner = bound.clone();
                    let pattern = rename_pattern(&arm.pattern, map, ctors, &mut inner);
                    let guard = arm
                        .guard
                        .as_ref()
                        .map(|g| rename_expr(g, map, ctors, &inner));
                    let body = rename_expr(&arm.body, map, ctors, &inner);
                    MatchArm {
                        pattern,
                        guard,
                        body,
                    }
                })
                .collect(),
        },
    };
    Expr {
        kind,
        span: expr.span,
    }
}

fn rename_pattern(
    pattern: &Pattern,
    map: &HashMap<String, String>,
    ctors: &HashSet<String>,
    bound: &mut HashSet<String>,
) -> Pattern {
    let kind = match &pattern.kind {
        PatternKind::Wildcard => PatternKind::Wildcard,
        PatternKind::Int(n) => PatternKind::Int(*n),
        PatternKind::Bool(b) => PatternKind::Bool(*b),
        PatternKind::Str(s) => PatternKind::Str(s.clone()),
        PatternKind::Unit => PatternKind::Unit,
        PatternKind::Name(name) => {
            if ctors.contains(name) {
                PatternKind::Name(mapped(name, map))
            } else {
                bound.insert(name.clone());
                PatternKind::Name(name.clone())
            }
        }
        PatternKind::Ctor { name, args } => PatternKind::Ctor {
            name: mapped(name, map),
            args: args
                .iter()
                .map(|a| rename_pattern(a, map, ctors, bound))
                .collect(),
        },
        PatternKind::List(items) => PatternKind::List(
            items
                .iter()
                .map(|a| rename_pattern(a, map, ctors, bound))
                .collect(),
        ),
    };
    Pattern {
        kind,
        span: pattern.span,
    }
}

fn rename_type_decl(td: &TypeDecl, map: &HashMap<String, String>) -> TypeDecl {
    let params: HashSet<String> = td.params.iter().map(|p| p.name.clone()).collect();
    TypeDecl {
        name: mapped(&td.name, map),
        name_span: td.name_span,
        params: td.params.clone(),
        variants: td
            .variants
            .iter()
            .map(|v| VariantDecl {
                name: mapped(&v.name, map),
                name_span: v.name_span,
                fields: v
                    .fields
                    .iter()
                    .map(|f| rename_type_expr(f, map, &params))
                    .collect(),
                span: v.span,
            })
            .collect(),
        span: td.span,
    }
}

fn rename_type_expr(
    t: &TypeExpr,
    map: &HashMap<String, String>,
    params: &HashSet<String>,
) -> TypeExpr {
    let kind = match &t.kind {
        TypeExprKind::Unit => TypeExprKind::Unit,
        TypeExprKind::List(inner) => {
            TypeExprKind::List(Box::new(rename_type_expr(inner, map, params)))
        }
        TypeExprKind::Named(name, args) => TypeExprKind::Named(
            if params.contains(name) {
                name.clone()
            } else {
                mapped(name, map)
            },
            args.iter()
                .map(|a| rename_type_expr(a, map, params))
                .collect(),
        ),
    };
    TypeExpr { kind, span: t.span }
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

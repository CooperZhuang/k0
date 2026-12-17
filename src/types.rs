//! Hindley-Milner type inference.

use std::collections::{HashMap, HashSet};

use crate::adt::Layout;
use crate::ast::*;
use crate::builtins::Builtin;
use crate::diag::{Diag, Span};

pub const MAX_TYPE_DEPTH: usize = 1024;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Ty {
    Int,
    Bool,
    Str,
    Unit,
    List(Box<Ty>),
    /// Named ADT with type arguments, e.g. `Option(Int)`.
    Adt(String, Vec<Ty>),
    Fun(Vec<Ty>, Box<Ty>),
    Var(u32),
}

pub fn list_t(t: Ty) -> Ty {
    Ty::List(Box::new(t))
}

pub fn fun_t(params: Vec<Ty>, ret: Ty) -> Ty {
    Ty::Fun(params, Box::new(ret))
}

#[derive(Clone, Debug)]
pub struct Scheme {
    pub vars: Vec<u32>,
    pub ty: Ty,
}

impl Scheme {
    pub fn new(vars: Vec<u32>, ty: Ty) -> Scheme {
        Scheme { vars, ty }
    }

    pub fn mono(ty: Ty) -> Scheme {
        Scheme {
            vars: Vec::new(),
            ty,
        }
    }
}

#[derive(Clone, Debug)]
pub struct TypeReport {
    pub defs: Vec<(String, String)>,
    pub result: String,
}

#[derive(Clone, Debug)]
enum UnifyErr {
    Mismatch(Ty, Ty),
    Arity(usize, usize),
    Occurs(Ty),
}

pub fn check_program(program: &Program) -> Result<TypeReport, Diag> {
    let layout = crate::adt::collect(program)?;
    let ctor_schemes = build_ctor_schemes(&layout)?;
    let mut inf = Infer::new(layout, ctor_schemes);
    let mut last_ty = Ty::Unit;
    for item in &program.items {
        match item {
            Item::Def {
                name,
                name_span,
                expr,
            } => inf.infer_def(name, *name_span, expr)?,
            Item::Expr(e) => {
                last_ty = inf.infer_expr(e)?;
            }
            Item::Use { .. } | Item::Type(_) => {
                // Imports are stripped by the loader; type declarations were
                // registered by `adt::collect` above.
            }
        }
    }
    let result = if matches!(program.items.last(), Some(Item::Expr(_))) {
        inf.render_ty(&last_ty)
    } else {
        "()".to_string()
    };
    Ok(TypeReport {
        defs: inf.defs,
        result,
    })
}

struct Infer {
    subst: Vec<Option<Ty>>,
    next_var: u32,
    scopes: Vec<HashMap<String, Scheme>>,
    globals: HashMap<String, Scheme>,
    /// Monomorphic placeholders of top-level definitions currently being
    /// inferred. A local `let` inside the body may alias the recursive name
    /// before the placeholder is generalized, so these variables must count
    /// as free in the current environment and must not be quantified.
    open_globals: Vec<Ty>,
    ctor_schemes: HashMap<String, Scheme>,
    layout: Layout,
    defs: Vec<(String, String)>,
}

impl Infer {
    fn new(layout: Layout, ctor_schemes: HashMap<String, Scheme>) -> Infer {
        Infer {
            subst: Vec::new(),
            next_var: 0,
            scopes: Vec::new(),
            globals: HashMap::new(),
            open_globals: Vec::new(),
            ctor_schemes,
            layout,
            defs: Vec::new(),
        }
    }

    // ---------- union-find-ish substitution ----------

    fn fresh(&mut self) -> Ty {
        let id = self.next_var;
        self.next_var += 1;
        self.subst.push(None);
        Ty::Var(id)
    }

    /// Follow bound type variables without cloning. Recursive traversals
    /// (`deep`, `occurs`) use this so they are linear in the type size; the
    /// previous clone-every-subtree versions were quadratic per traversal and
    /// made chains like `p1=[p0]; p2=[p1]; ...` take minutes.
    fn shallow_ref<'a>(&'a self, t: &'a Ty) -> &'a Ty {
        let mut cur = t;
        loop {
            match cur {
                Ty::Var(id) => {
                    let bound = self.subst.get(*id as usize).and_then(|x| x.as_ref());
                    match bound {
                        Some(next) => cur = next,
                        None => return cur,
                    }
                }
                _ => return cur,
            }
        }
    }

    fn resolve_shallow(&self, t: &Ty) -> Ty {
        self.shallow_ref(t).clone()
    }

    fn deep(&self, t: &Ty) -> Ty {
        let t = self.shallow_ref(t);
        match t {
            Ty::List(x) => Ty::List(Box::new(self.deep(x))),
            Ty::Adt(name, args) => {
                Ty::Adt(name.clone(), args.iter().map(|a| self.deep(a)).collect())
            }
            Ty::Fun(ps, r) => Ty::Fun(
                ps.iter().map(|p| self.deep(p)).collect(),
                Box::new(self.deep(r)),
            ),
            other => other.clone(),
        }
    }

    fn occurs(&self, id: u32, t: &Ty) -> bool {
        let t = self.shallow_ref(t);
        match t {
            Ty::Var(v) => *v == id,
            Ty::List(x) => self.occurs(id, x),
            Ty::Adt(_, args) => args.iter().any(|a| self.occurs(id, a)),
            Ty::Fun(ps, r) => ps.iter().any(|p| self.occurs(id, p)) || self.occurs(id, r),
            _ => false,
        }
    }

    fn bind(&mut self, id: u32, t: Ty) -> Result<(), UnifyErr> {
        let t = self.resolve_shallow(&t);
        if let Ty::Var(v) = t
            && v == id
        {
            return Ok(());
        }
        if self.occurs(id, &t) {
            return Err(UnifyErr::Occurs(t));
        }
        self.subst[id as usize] = Some(t);
        Ok(())
    }

    fn unify(&mut self, a: &Ty, b: &Ty) -> Result<(), UnifyErr> {
        let a = self.resolve_shallow(a);
        let b = self.resolve_shallow(b);
        match (&a, &b) {
            (Ty::Var(x), Ty::Var(y)) if x == y => Ok(()),
            (Ty::Var(x), t) => self.bind(*x, t.clone()),
            (t, Ty::Var(x)) => self.bind(*x, t.clone()),
            (Ty::Int, Ty::Int)
            | (Ty::Bool, Ty::Bool)
            | (Ty::Str, Ty::Str)
            | (Ty::Unit, Ty::Unit) => Ok(()),
            (Ty::List(x), Ty::List(y)) => self.unify(x, y),
            (Ty::Adt(n1, a1), Ty::Adt(n2, a2)) => {
                if n1 != n2 || a1.len() != a2.len() {
                    return Err(UnifyErr::Mismatch(a.clone(), b.clone()));
                }
                for (x, y) in a1.iter().zip(a2.iter()) {
                    self.unify(x, y)?;
                }
                Ok(())
            }
            (Ty::Fun(p1, r1), Ty::Fun(p2, r2)) => {
                if p1.len() != p2.len() {
                    return Err(UnifyErr::Arity(p1.len(), p2.len()));
                }
                for (x, y) in p1.iter().zip(p2.iter()) {
                    self.unify(x, y)?;
                }
                self.unify(r1, r2)
            }
            (x, y) => Err(UnifyErr::Mismatch(x.clone(), y.clone())),
        }
    }

    fn diag_from_unify(&self, err: UnifyErr, span: Span, context: &str) -> Diag {
        match err {
            UnifyErr::Mismatch(a, b) => Diag::new(
                "E0202",
                format!(
                    "{context}: {} and {} have different types",
                    self.render_ty(&a),
                    self.render_ty(&b)
                ),
                span,
            ),
            UnifyErr::Arity(got, expected) => Diag::new(
                "E0202",
                format!(
                    "{context}: expected a function with {expected} parameter(s), found one with {got}"
                ),
                span,
            ),
            UnifyErr::Occurs(t) => Diag::new(
                "E0203",
                format!(
                    "{context}: cannot construct infinite type (a type variable occurs inside {})",
                    self.render_ty(&t)
                ),
                span,
            ),
        }
    }

    fn require(&mut self, got: &Ty, expected: &Ty, span: Span, context: &str) -> Result<(), Diag> {
        match self.unify(got, expected) {
            Ok(()) => Ok(()),
            Err(UnifyErr::Mismatch(g, e)) => Err(Diag::new(
                "E0202",
                format!(
                    "{context}: expected {}, found {}",
                    self.render_ty(&e),
                    self.render_ty(&g)
                ),
                span,
            )),
            Err(e) => Err(self.diag_from_unify(e, span, context)),
        }
    }

    // ---------- schemes ----------

    fn instantiate(&mut self, s: &Scheme) -> Ty {
        if s.vars.is_empty() {
            return s.ty.clone();
        }
        let mut map = HashMap::new();
        for &v in &s.vars {
            let nid = self.next_var;
            self.next_var += 1;
            self.subst.push(None);
            map.insert(v, nid);
        }
        replace_vars(&s.ty, &map)
    }

    fn generalize(&self, ty: &Ty) -> Scheme {
        let ty = self.deep(ty);
        let mut env_vars = HashSet::new();
        for scope in &self.scopes {
            for s in scope.values() {
                self.collect_env_scheme_free_vars(s, &mut env_vars);
            }
        }
        // The recursive placeholder of the top-level definition currently
        // being inferred is still in `globals` as a monomorphic scheme.
        // `let g=f` inside that body can generalize `g`'s inferred type, so
        // variables shared with the open placeholder must stay monomorphic
        // here. Previous top-level schemes are closed and need not be walked
        // (doing so would be quadratic for growing inferred types).
        for ty in &self.open_globals {
            let resolved = self.deep(ty);
            collect_ty_vars(&resolved, &mut env_vars);
        }
        let mut ty_vars = HashSet::new();
        collect_ty_vars(&ty, &mut ty_vars);
        let mut vars: Vec<u32> = ty_vars.difference(&env_vars).copied().collect();
        vars.sort_unstable();
        Scheme { vars, ty }
    }

    /// A scheme stored in the environment may still contain type variables
    /// whose substitution has since been bound (e.g. a lambda parameter's
    /// monomorphic scheme). Resolve those bindings before deciding which
    /// variables are free in the environment; otherwise `generalize` can
    /// quantify a variable that is still shared with the enclosing scope.
    fn collect_env_scheme_free_vars(&self, s: &Scheme, out: &mut HashSet<u32>) {
        let resolved = self.deep(&s.ty);
        let mut tmp = HashSet::new();
        collect_ty_vars(&resolved, &mut tmp);
        for v in &s.vars {
            tmp.remove(v);
        }
        out.extend(tmp);
    }

    fn lookup(&self, name: &str) -> Option<Scheme> {
        for scope in self.scopes.iter().rev() {
            if let Some(s) = scope.get(name) {
                return Some(s.clone());
            }
        }
        if let Some(s) = self.globals.get(name) {
            return Some(s.clone());
        }
        if let Some(s) = self.ctor_schemes.get(name) {
            return Some(s.clone());
        }
        Builtin::by_name(name).map(|b| b.scheme())
    }

    fn suggest(&self, name: &str) -> Option<String> {
        let mut candidates: Vec<String> = Vec::new();
        for scope in &self.scopes {
            candidates.extend(scope.keys().cloned());
        }
        candidates.extend(self.globals.keys().cloned());
        candidates.extend(Builtin::ALL.iter().map(|b| b.name().to_string()));
        candidates.sort();
        candidates.dedup();
        let mut best: Option<(usize, String)> = None;
        for c in candidates {
            if c == name {
                continue;
            }
            let d = levenshtein(name, &c);
            let good = d <= 2 || c.starts_with(name) || name.starts_with(&c);
            if good {
                match &best {
                    Some((bd, _)) if *bd <= d => {}
                    _ => best = Some((d, c)),
                }
            }
        }
        best.map(|(_, c)| c)
    }

    fn render_ty(&self, t: &Ty) -> String {
        let t = self.deep(t);
        let mut names = HashMap::new();
        fmt_ty(&t, &mut names)
    }

    // ---------- inference ----------

    fn infer_def(&mut self, name: &str, name_span: Span, expr: &Expr) -> Result<(), Diag> {
        if self.globals.contains_key(name) {
            return Err(Diag::new(
                "E0206",
                format!("`{name}` is already defined"),
                name_span,
            ));
        }
        if Builtin::by_name(name).is_some() {
            return Err(Diag::new(
                "E0206",
                format!("`{name}` is a builtin name and cannot be redefined"),
                name_span,
            ));
        }
        if self.ctor_schemes.contains_key(name) {
            return Err(Diag::new(
                "E0206",
                format!("`{name}` is a constructor name and cannot be redefined"),
                name_span,
            ));
        }
        let tv = self.fresh();
        self.globals
            .insert(name.to_string(), Scheme::mono(tv.clone()));
        self.open_globals.push(tv.clone());
        let inferred = self.infer_expr(expr);
        let ty = match inferred {
            Ok(t) => t,
            Err(e) => {
                self.globals.remove(name);
                self.open_globals.pop();
                return Err(e);
            }
        };
        if let Err(e) = self.unify(&tv, &ty) {
            self.globals.remove(name);
            self.open_globals.pop();
            return Err(self.diag_from_unify(e, expr.span, &format!("definition `{name}`")));
        }
        let final_ty = self.deep(&tv);
        if type_depth_exceeds(&final_ty, MAX_TYPE_DEPTH) {
            self.globals.remove(name);
            self.open_globals.pop();
            return Err(Diag::new(
                "E0301",
                format!(
                    "inferred type of `{name}` exceeds the type depth limit ({MAX_TYPE_DEPTH})"
                ),
                expr.span,
            ));
        }
        self.globals.remove(name);
        self.open_globals.pop();
        let scheme = self.generalize(&final_ty);
        self.defs
            .push((name.to_string(), scheme_to_string(&scheme)));
        self.globals.insert(name.to_string(), scheme);
        Ok(())
    }

    fn check_pattern(
        &mut self,
        pat: &Pattern,
        expected: &Ty,
        bindings: &mut HashMap<String, Scheme>,
    ) -> Result<(), Diag> {
        match &pat.kind {
            PatternKind::Wildcard => Ok(()),
            PatternKind::Name(name) => {
                if self.ctor_schemes.contains_key(name) {
                    self.check_ctor_pattern(name, &[], expected, bindings, pat.span)
                } else {
                    if bindings.contains_key(name) {
                        return Err(Diag::new(
                            "E0207",
                            format!("duplicate binding `{name}` in pattern"),
                            pat.span,
                        ));
                    }
                    bindings.insert(name.clone(), Scheme::mono(expected.clone()));
                    Ok(())
                }
            }
            PatternKind::Int(_) => self.require(expected, &Ty::Int, pat.span, "integer pattern"),
            PatternKind::Bool(_) => self.require(expected, &Ty::Bool, pat.span, "boolean pattern"),
            PatternKind::Str(_) => self.require(expected, &Ty::Str, pat.span, "string pattern"),
            PatternKind::Unit => self.require(expected, &Ty::Unit, pat.span, "unit pattern"),
            PatternKind::List(items) => {
                let elem = self.fresh();
                let list_ty = Ty::List(Box::new(elem.clone()));
                self.require(expected, &list_ty, pat.span, "list pattern")?;
                for item in items {
                    self.check_pattern(item, &elem, bindings)?;
                }
                Ok(())
            }
            PatternKind::Ctor { name, args } => {
                self.check_ctor_pattern(name, args, expected, bindings, pat.span)
            }
        }
    }

    fn check_ctor_pattern(
        &mut self,
        name: &str,
        args: &[Pattern],
        expected: &Ty,
        bindings: &mut HashMap<String, Scheme>,
        span: Span,
    ) -> Result<(), Diag> {
        let Some(scheme) = self.ctor_schemes.get(name).cloned() else {
            return Err(Diag::new(
                "E0212",
                format!("`{name}` is not a constructor and cannot take pattern arguments"),
                span,
            ));
        };
        let ty = self.instantiate(&scheme);
        match ty {
            Ty::Fun(fields, ret) => {
                if args.len() != fields.len() {
                    return Err(Diag::new(
                        "E0204",
                        format!(
                            "constructor `{name}` expects {} pattern argument(s), got {}",
                            fields.len(),
                            args.len()
                        ),
                        span,
                    ));
                }
                if let Err(err) = self.unify(expected, &ret) {
                    return Err(self.diag_from_unify(err, span, &format!("pattern `{name}`")));
                }
                for (a, f) in args.iter().zip(fields.iter()) {
                    self.check_pattern(a, f, bindings)?;
                }
                Ok(())
            }
            other => {
                if !args.is_empty() {
                    return Err(Diag::new(
                        "E0204",
                        format!("constructor `{name}` takes no arguments"),
                        span,
                    ));
                }
                if let Err(err) = self.unify(expected, &other) {
                    return Err(self.diag_from_unify(err, span, &format!("pattern `{name}`")));
                }
                Ok(())
            }
        }
    }

    fn pattern_catches_all(&self, pat: &Pattern) -> bool {
        match &pat.kind {
            PatternKind::Wildcard => true,
            PatternKind::Name(name) => !self.ctor_schemes.contains_key(name),
            _ => false,
        }
    }

    fn check_match_exhaustive(
        &self,
        scrutinee_ty: &Ty,
        arms: &[MatchArm],
        span: Span,
    ) -> Result<(), Diag> {
        if arms
            .iter()
            .any(|a| a.guard.is_none() && self.pattern_catches_all(&a.pattern))
        {
            return Ok(());
        }
        let ty = self.deep(scrutinee_ty);
        match ty {
            Ty::Adt(name, _) => {
                let Some(&adt_id) = self.layout.adt_by_name.get(&name) else {
                    return Ok(());
                };
                let adt = &self.layout.adts[adt_id as usize];
                let mut covered = HashSet::new();
                for arm in arms {
                    if arm.guard.is_some() {
                        continue;
                    }
                    let ctor = match &arm.pattern.kind {
                        PatternKind::Name(n) => self.layout.ctor_by_name.get(n).copied(),
                        PatternKind::Ctor { name, .. } => {
                            self.layout.ctor_by_name.get(name).copied()
                        }
                        _ => None,
                    };
                    if let Some(cid) = ctor
                        && adt.variants.iter().any(|v| v.ctor.id == cid)
                    {
                        covered.insert(cid);
                    }
                }
                let missing: Vec<String> = adt
                    .variants
                    .iter()
                    .filter(|v| !covered.contains(&v.ctor.id))
                    .map(|v| v.ctor.name.clone())
                    .collect();
                if missing.is_empty() {
                    Ok(())
                } else {
                    Err(Diag::new(
                        "E0213",
                        format!(
                            "non-exhaustive match on `{name}`: missing constructor(s) {}",
                            missing.join(", ")
                        ),
                        span,
                    ))
                }
            }
            Ty::Bool => {
                let mut seen_true = false;
                let mut seen_false = false;
                for arm in arms {
                    if arm.guard.is_some() {
                        continue;
                    }
                    if let PatternKind::Bool(b) = arm.pattern.kind {
                        if b {
                            seen_true = true;
                        } else {
                            seen_false = true;
                        }
                    }
                }
                if seen_true && seen_false {
                    Ok(())
                } else {
                    let missing = if seen_true { "false" } else { "true" };
                    Err(Diag::new(
                        "E0213",
                        format!(
                            "non-exhaustive match on Bool: missing `{missing}` (or a wildcard `_` arm)"
                        ),
                        span,
                    ))
                }
            }
            Ty::Unit => {
                if arms
                    .iter()
                    .any(|a| a.guard.is_none() && matches!(a.pattern.kind, PatternKind::Unit))
                {
                    Ok(())
                } else {
                    Err(Diag::new(
                        "E0213",
                        "non-exhaustive match on (): add a `()` or wildcard arm",
                        span,
                    ))
                }
            }
            _ => Err(Diag::new(
                "E0213",
                "non-exhaustive match: add a wildcard `_ => ...` arm (or cover all constructors)",
                span,
            )),
        }
    }

    fn infer_expr(&mut self, e: &Expr) -> Result<Ty, Diag> {
        let span = e.span;
        match &e.kind {
            ExprKind::Int(_) => Ok(Ty::Int),
            ExprKind::Bool(_) => Ok(Ty::Bool),
            ExprKind::Str(_) => Ok(Ty::Str),
            ExprKind::Unit => Ok(Ty::Unit),
            ExprKind::Var(name) => match self.lookup(name) {
                Some(s) => Ok(self.instantiate(&s)),
                None => {
                    let mut d = Diag::new("E0201", format!("unbound name `{name}`"), span);
                    if let Some(s) = self.suggest(name) {
                        d = d.with_note(format!("did you mean `{s}`?"));
                    }
                    Err(d)
                }
            },
            ExprKind::List(items) => {
                let elem = self.fresh();
                for item in items {
                    let t = self.infer_expr(item)?;
                    if let Err(err) = self.unify(&t, &elem) {
                        return Err(self.diag_from_unify(err, item.span, "list elements"));
                    }
                }
                Ok(Ty::List(Box::new(self.deep(&elem))))
            }
            ExprKind::Seq(items) => {
                let mut last = Ty::Unit;
                for item in items {
                    last = self.infer_expr(item)?;
                }
                Ok(last)
            }
            ExprKind::Lambda { params, body } => {
                let mut map = HashMap::new();
                let mut ptypes = Vec::new();
                for p in params {
                    if map.contains_key(&p.name) {
                        return Err(Diag::new(
                            "E0207",
                            format!("duplicate parameter `{}`", p.name),
                            p.span,
                        ));
                    }
                    let tv = self.fresh();
                    map.insert(p.name.clone(), Scheme::mono(tv.clone()));
                    ptypes.push(tv);
                }
                self.scopes.push(map);
                let result = self.infer_expr(body);
                self.scopes.pop();
                let r = result?;
                Ok(Ty::Fun(ptypes, Box::new(r)))
            }
            ExprKind::Call { callee, args } => {
                let ct = self.infer_expr(callee)?;
                let mut arg_tys = Vec::with_capacity(args.len());
                for a in args {
                    arg_tys.push(self.infer_expr(a)?);
                }
                let ct_res = self.resolve_shallow(&ct);
                match ct_res {
                    Ty::Var(_) => {
                        let ret = self.fresh();
                        let expected = Ty::Fun(arg_tys.clone(), Box::new(ret.clone()));
                        if let Err(err) = self.unify(&ct, &expected) {
                            return Err(self.diag_from_unify(err, span, "call"));
                        }
                        Ok(self.deep(&ret))
                    }
                    Ty::Fun(ps, ret) => {
                        if ps.len() != arg_tys.len() {
                            return Err(Diag::new(
                                "E0204",
                                format!(
                                    "function expects {} argument(s), got {}",
                                    ps.len(),
                                    arg_tys.len()
                                ),
                                span,
                            ));
                        }
                        for (i, (a, p)) in arg_tys.iter().zip(ps.iter()).enumerate() {
                            self.require(
                                a,
                                p,
                                args[i].span,
                                &format!("argument {} of call", i + 1),
                            )?;
                        }
                        Ok(self.deep(&ret))
                    }
                    other => Err(Diag::new(
                        "E0205",
                        format!("cannot call a value of type {}", self.render_ty(&other)),
                        span,
                    )),
                }
            }
            ExprKind::Let {
                name, value, body, ..
            } => {
                let vt = self.infer_expr(value)?;
                let scheme = self.generalize(&vt);
                if type_depth_exceeds(&scheme.ty, MAX_TYPE_DEPTH) {
                    return Err(Diag::new(
                        "E0301",
                        format!(
                            "inferred type of `let {name}` exceeds the type depth limit ({MAX_TYPE_DEPTH})"
                        ),
                        span,
                    ));
                }
                let mut map = HashMap::new();
                map.insert(name.clone(), scheme);
                self.scopes.push(map);
                let result = self.infer_expr(body);
                self.scopes.pop();
                result
            }
            ExprKind::If {
                cond,
                then_branch,
                else_branch,
            } => {
                let c = self.infer_expr(cond)?;
                self.require(&c, &Ty::Bool, cond.span, "condition")?;
                let t1 = self.infer_expr(then_branch)?;
                let t2 = self.infer_expr(else_branch)?;
                if let Err(err) = self.unify(&t1, &t2) {
                    match err {
                        UnifyErr::Mismatch(a, b) => {
                            return Err(Diag::new(
                                "E0202",
                                format!(
                                    "ternary branches have different types: {} and {}",
                                    self.render_ty(&a),
                                    self.render_ty(&b)
                                ),
                                span,
                            ));
                        }
                        other => {
                            return Err(self.diag_from_unify(other, span, "ternary branches"));
                        }
                    }
                }
                Ok(self.deep(&t1))
            }
            ExprKind::Match { scrutinee, arms } => {
                let st = self.infer_expr(scrutinee)?;
                let result = self.fresh();
                for arm in arms {
                    let mut bindings = HashMap::new();
                    self.check_pattern(&arm.pattern, &st, &mut bindings)?;
                    self.scopes.push(bindings);
                    let body_ty = match &arm.guard {
                        Some(g) => self.infer_expr(g).and_then(|gt| {
                            self.require(&gt, &Ty::Bool, g.span, "match guard")?;
                            self.infer_expr(&arm.body)
                        }),
                        None => self.infer_expr(&arm.body),
                    };
                    self.scopes.pop();
                    let body_ty = body_ty?;
                    if let Err(err) = self.unify(&result, &body_ty) {
                        return Err(self.diag_from_unify(err, arm.body.span, "match arms"));
                    }
                }
                self.check_match_exhaustive(&st, arms, span)?;
                Ok(self.deep(&result))
            }
            ExprKind::Unary { op, operand } => {
                let t = self.infer_expr(operand)?;
                match op {
                    UnOp::Neg => {
                        self.require(&t, &Ty::Int, operand.span, "operand of unary `-`")?;
                        Ok(Ty::Int)
                    }
                    UnOp::Not => {
                        self.require(&t, &Ty::Bool, operand.span, "operand of `!`")?;
                        Ok(Ty::Bool)
                    }
                }
            }
            ExprKind::Binary { op, lhs, rhs } => {
                let lt = self.infer_expr(lhs)?;
                let rt = self.infer_expr(rhs)?;
                let sym = op.symbol();
                match op {
                    BinOp::Add | BinOp::Sub | BinOp::Mul | BinOp::Div | BinOp::Mod => {
                        self.require(&lt, &Ty::Int, lhs.span, &format!("left operand of `{sym}`"))?;
                        self.require(
                            &rt,
                            &Ty::Int,
                            rhs.span,
                            &format!("right operand of `{sym}`"),
                        )?;
                        Ok(Ty::Int)
                    }
                    BinOp::Concat => {
                        self.require(&lt, &Ty::Str, lhs.span, "left operand of `++`")?;
                        self.require(&rt, &Ty::Str, rhs.span, "right operand of `++`")?;
                        Ok(Ty::Str)
                    }
                    BinOp::Lt | BinOp::Le | BinOp::Gt | BinOp::Ge => {
                        self.require(&lt, &Ty::Int, lhs.span, &format!("left operand of `{sym}`"))?;
                        self.require(
                            &rt,
                            &Ty::Int,
                            rhs.span,
                            &format!("right operand of `{sym}`"),
                        )?;
                        Ok(Ty::Bool)
                    }
                    BinOp::Eq | BinOp::Ne => {
                        if let Err(err) = self.unify(&lt, &rt) {
                            match err {
                                UnifyErr::Mismatch(a, b) => {
                                    return Err(Diag::new(
                                        "E0202",
                                        format!(
                                            "`{sym}` operands have different types: {} and {}",
                                            self.render_ty(&a),
                                            self.render_ty(&b)
                                        ),
                                        span,
                                    ));
                                }
                                other => {
                                    return Err(self.diag_from_unify(
                                        other,
                                        span,
                                        &format!("operator `{sym}`"),
                                    ));
                                }
                            }
                        }
                        Ok(Ty::Bool)
                    }
                    BinOp::And | BinOp::Or => {
                        self.require(
                            &lt,
                            &Ty::Bool,
                            lhs.span,
                            &format!("left operand of `{sym}`"),
                        )?;
                        self.require(
                            &rt,
                            &Ty::Bool,
                            rhs.span,
                            &format!("right operand of `{sym}`"),
                        )?;
                        Ok(Ty::Bool)
                    }
                }
            }
        }
    }
}

fn replace_vars(t: &Ty, map: &HashMap<u32, u32>) -> Ty {
    match t {
        Ty::Var(v) => match map.get(v) {
            Some(n) => Ty::Var(*n),
            None => Ty::Var(*v),
        },
        Ty::List(x) => Ty::List(Box::new(replace_vars(x, map))),
        Ty::Adt(name, args) => Ty::Adt(
            name.clone(),
            args.iter().map(|a| replace_vars(a, map)).collect(),
        ),
        Ty::Fun(ps, r) => Ty::Fun(
            ps.iter().map(|p| replace_vars(p, map)).collect(),
            Box::new(replace_vars(r, map)),
        ),
        other => other.clone(),
    }
}

fn collect_ty_vars(t: &Ty, out: &mut HashSet<u32>) {
    match t {
        Ty::Var(v) => {
            out.insert(*v);
        }
        Ty::List(x) => collect_ty_vars(x, out),
        Ty::Adt(_, args) => {
            for a in args {
                collect_ty_vars(a, out);
            }
        }
        Ty::Fun(ps, r) => {
            for p in ps {
                collect_ty_vars(p, out);
            }
            collect_ty_vars(r, out);
        }
        _ => {}
    }
}

fn type_depth_exceeds(t: &Ty, max_depth: usize) -> bool {
    let mut stack: Vec<(&Ty, usize)> = vec![(t, 1)];
    while let Some((t, depth)) = stack.pop() {
        if depth > max_depth {
            return true;
        }
        let child_depth = depth + 1;
        match t {
            Ty::List(x) => stack.push((x, child_depth)),
            Ty::Adt(_, args) => {
                for a in args {
                    stack.push((a, child_depth));
                }
            }
            Ty::Fun(ps, r) => {
                for p in ps {
                    stack.push((p, child_depth));
                }
                stack.push((r, child_depth));
            }
            _ => {}
        }
    }
    false
}

fn levenshtein(a: &str, b: &str) -> usize {
    let a: Vec<char> = a.chars().collect();
    let b: Vec<char> = b.chars().collect();
    let mut prev: Vec<usize> = (0..=b.len()).collect();
    for i in 1..=a.len() {
        let mut cur = vec![i; b.len() + 1];
        for j in 1..=b.len() {
            let cost = if a[i - 1] == b[j - 1] { 0 } else { 1 };
            cur[j] = (prev[j] + 1).min(cur[j - 1] + 1).min(prev[j - 1] + cost);
        }
        prev = cur;
    }
    prev[b.len()]
}

fn var_name(idx: usize) -> String {
    if idx < 26 {
        ((b'a' + idx as u8) as char).to_string()
    } else {
        format!("{}{}", (b'a' + (idx % 26) as u8) as char, idx / 26)
    }
}

fn resolve_type_expr(
    t: &TypeExpr,
    params: &HashMap<String, Ty>,
    layout: &Layout,
) -> Result<Ty, Diag> {
    match &t.kind {
        TypeExprKind::Unit => Ok(Ty::Unit),
        TypeExprKind::List(inner) => Ok(Ty::List(Box::new(resolve_type_expr(
            inner, params, layout,
        )?))),
        TypeExprKind::Named(name, args) => {
            if let Some(p) = params.get(name) {
                if !args.is_empty() {
                    return Err(Diag::new(
                        "E0211",
                        format!("type parameter `{name}` cannot take type arguments"),
                        t.span,
                    ));
                }
                return Ok(p.clone());
            }
            let builtin = match name.as_str() {
                "Int" => Some(Ty::Int),
                "Bool" => Some(Ty::Bool),
                "Str" => Some(Ty::Str),
                _ => None,
            };
            if let Some(b) = builtin {
                if !args.is_empty() {
                    return Err(Diag::new(
                        "E0211",
                        format!("builtin type `{name}` takes no type arguments"),
                        t.span,
                    ));
                }
                return Ok(b);
            }
            let Some(adt_id) = layout.adt_by_name.get(name).copied() else {
                return Err(Diag::new("E0210", format!("unknown type `{name}`"), t.span));
            };
            let adt = &layout.adts[adt_id as usize];
            if args.len() != adt.params.len() {
                return Err(Diag::new(
                    "E0211",
                    format!(
                        "type `{name}` expects {} type argument(s), got {}",
                        adt.params.len(),
                        args.len()
                    ),
                    t.span,
                ));
            }
            let mut resolved = Vec::with_capacity(args.len());
            for a in args {
                resolved.push(resolve_type_expr(a, params, layout)?);
            }
            Ok(Ty::Adt(name.clone(), resolved))
        }
    }
}

fn build_ctor_schemes(layout: &Layout) -> Result<HashMap<String, Scheme>, Diag> {
    let mut out = HashMap::new();
    for adt in &layout.adts {
        let vars: Vec<u32> = (0..adt.params.len() as u32).collect();
        let mut params = HashMap::new();
        for (i, name) in adt.params.iter().enumerate() {
            params.insert(name.clone(), Ty::Var(i as u32));
        }
        let result_ty = Ty::Adt(
            adt.name.clone(),
            (0..adt.params.len() as u32).map(Ty::Var).collect(),
        );
        for v in &adt.variants {
            let mut field_tys = Vec::with_capacity(v.fields.len());
            for f in &v.fields {
                field_tys.push(resolve_type_expr(f, &params, layout)?);
            }
            let ty = if field_tys.is_empty() {
                result_ty.clone()
            } else {
                Ty::Fun(field_tys, Box::new(result_ty.clone()))
            };
            out.insert(v.ctor.name.clone(), Scheme::new(vars.clone(), ty));
        }
    }
    Ok(out)
}

fn fmt_param(p: &Ty, names: &mut HashMap<u32, usize>) -> String {
    match p {
        Ty::Fun(_, _) => format!("({})", fmt_ty(p, names)),
        _ => fmt_ty(p, names),
    }
}

fn fmt_ty(t: &Ty, names: &mut HashMap<u32, usize>) -> String {
    match t {
        Ty::Int => "Int".to_string(),
        Ty::Bool => "Bool".to_string(),
        Ty::Str => "Str".to_string(),
        Ty::Unit => "()".to_string(),
        Ty::List(x) => format!("[{}]", fmt_ty(x, names)),
        Ty::Adt(name, args) => {
            if args.is_empty() {
                name.clone()
            } else {
                let rendered: Vec<String> = args.iter().map(|a| fmt_ty(a, names)).collect();
                format!("{name}({})", rendered.join(", "))
            }
        }
        Ty::Var(id) => {
            let next = names.len();
            let idx = *names.entry(*id).or_insert(next);
            var_name(idx)
        }
        Ty::Fun(ps, ret) => {
            if ps.is_empty() {
                format!("() -> {}", fmt_ty(ret, names))
            } else if ps.len() == 1 {
                let p = fmt_param(&ps[0], names);
                format!("{p} -> {}", fmt_ty(ret, names))
            } else {
                let joined = ps
                    .iter()
                    .map(|p| fmt_param(p, names))
                    .collect::<Vec<_>>()
                    .join(", ");
                format!("({joined}) -> {}", fmt_ty(ret, names))
            }
        }
    }
}

pub fn scheme_to_string(s: &Scheme) -> String {
    let mut names = HashMap::new();
    fmt_ty(&s.ty, &mut names)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parser::parse;

    fn check(src: &str) -> Result<TypeReport, Diag> {
        let program = parse(src)?;
        check_program(&program)
    }

    fn ok(src: &str) -> TypeReport {
        match check(src) {
            Ok(r) => r,
            Err(e) => panic!("unexpected error {e:?} for `{src}`"),
        }
    }

    fn err_code(src: &str) -> &'static str {
        match check(src) {
            Ok(_) => panic!("expected an error for `{src}`"),
            Err(e) => e.code,
        }
    }

    /// Recursive-descent parsing uses the caller's stack. The test harness
    /// runs tests on smaller threads than `main`, so exercise deep inputs on
    /// an explicitly sized thread (the CLI's main thread has a larger stack).
    fn parse_with_stack(src: String) -> Result<Program, Diag> {
        std::thread::Builder::new()
            .stack_size(32 * 1024 * 1024)
            .spawn(move || parse(&src))
            .expect("spawn parser thread")
            .join()
            .expect("parser thread")
    }

    fn sig<'a>(r: &'a TypeReport, name: &str) -> &'a str {
        r.defs
            .iter()
            .find(|(n, _)| n == name)
            .map(|(_, t)| t.as_str())
            .unwrap_or_else(|| panic!("no definition {name}"))
    }

    #[test]
    fn principal_types() {
        let r = ok(
            "id(x)=x;const(x,y)=x;compose(f,g)=\\x.f(g(x));empty=[];pair(x)=[x,x];swap(p)=[nth(p,1),nth(p,0)];apply(f,x)=f(x);lenmap(f,xs)=map(f,xs)",
        );
        assert_eq!(sig(&r, "id"), "a -> a");
        assert_eq!(sig(&r, "const"), "(a, b) -> a");
        assert_eq!(sig(&r, "compose"), "((a -> b), (c -> a)) -> c -> b");
        assert_eq!(sig(&r, "empty"), "[a]");
        assert_eq!(sig(&r, "pair"), "a -> [a]");
        assert_eq!(sig(&r, "swap"), "[a] -> [a]");
        assert_eq!(sig(&r, "apply"), "((a -> b), a) -> b");
        assert_eq!(sig(&r, "lenmap"), "((a -> b), [a]) -> [b]");
        assert_eq!(r.result, "()");

        let builtins = ok("m=map;f=filter;fo=fold;sh=show;pr=print");
        assert_eq!(sig(&builtins, "m"), "((a -> b), [a]) -> [b]");
        assert_eq!(sig(&builtins, "f"), "((a -> Bool), [a]) -> [a]");
        assert_eq!(sig(&builtins, "fo"), "(((a, b) -> a), a, [b]) -> a");
        assert_eq!(sig(&builtins, "sh"), "a -> Str");
        assert_eq!(sig(&builtins, "pr"), "a -> ()");
    }

    #[test]
    fn let_polymorphism() {
        let r = ok("let id=\\x.x;[show(id(1)),id(\"a\"),show(id(true))]");
        assert_eq!(r.result, "[Str]");
        let r2 = ok("let f=\\x.\\y.x;let a=f(1);let b=f(\"a\");[show(a(0)),b(2)]");
        assert_eq!(r2.result, "[Str]");
        // let is not recursive.
        assert_eq!(err_code("let f=\\x.f(x);1"), "E0201");
    }

    #[test]
    fn generalization_resolves_environment_bindings() {
        // The lambda parameter `x` is monomorphic, but its type variable gets
        // unified with a function type during inference. A `let` inside the
        // body must not generalize the result variable that is shared with x.
        let e = check("f(x)=let a=x(1);a+1;f(\\n.\"s\")").unwrap_err();
        assert_eq!(e.code, "E0202");
        let e = check("h(x)=let f=\\y.[x,y];nth(f(1),1);h(\"s\")").unwrap_err();
        assert_eq!(e.code, "E0202");
        let e = check("f(x)=let a=x(0);a==1;f(\\n.true)").unwrap_err();
        assert_eq!(e.code, "E0202");
        // Correctly polymorphic lets still generalize.
        let r = ok("let id=\\x.x;[show(id(1)),id(\"a\")]");
        assert_eq!(r.result, "[Str]");
        let r = ok("apply(x)=let a=x(1);a+1;apply(\\n.n*2)");
        assert_eq!(sig(&r, "apply"), "(Int -> Int) -> Int");
        assert_eq!(r.result, "Int");
    }

    #[test]
    fn recursion_is_typed() {
        let r = ok(
            "fib(n)=n<2?n:fib(n-1)+fib(n-2);sum(n,a)=n==0?a:sum(n-1,a+n);tail(n,acc)=n==0?acc:tail(n-1,acc);x=x",
        );
        assert_eq!(sig(&r, "fib"), "Int -> Int");
        assert_eq!(sig(&r, "sum"), "(Int, Int) -> Int");
        assert_eq!(sig(&r, "tail"), "(Int, a) -> a");
        assert_eq!(sig(&r, "x"), "a");
        assert_eq!(r.result, "()");
        // No polymorphic recursion: a recursive call keeps the monomorphic type.
        assert_eq!(err_code("f(x)=f([x])"), "E0203");
        // Later definitions are not visible to earlier ones.
        assert_eq!(err_code("f(x)=g(x);g(x)=x"), "E0201");
    }

    #[test]
    fn local_shadowing_and_builtin_overrides() {
        let r = ok("let len=5;len");
        assert_eq!(r.result, "Int");
        let r = ok("(\\len.len)(3)");
        assert_eq!(r.result, "Int");
        let r = ok("let x=1;let f=\\y.x+y;let x=100;f(2)");
        assert_eq!(r.result, "Int");
        // Top-level definitions may not shadow builtins or each other.
        assert_eq!(err_code("len=5;len"), "E0206");
        assert_eq!(err_code("a=1;a=2;a"), "E0206");
        // Local let values are not recursive.
        assert_eq!(err_code("let x=x+1;x"), "E0201");
    }

    #[test]
    fn type_errors_are_specific() {
        let e = check("1+\"x\"").unwrap_err();
        assert_eq!(e.code, "E0202");
        assert!(e.message.contains("right operand of `+`"), "{}", e.message);
        assert!(
            e.message.contains("expected Int, found Str"),
            "{}",
            e.message
        );

        assert_eq!(err_code("f(x)=x;f(1,2)"), "E0204");
        assert_eq!(err_code("1(2)"), "E0205");
        assert_eq!(err_code("(\\x.x(x))(\\x.x)"), "E0203");
        assert_eq!(err_code("(\"a\")(1)"), "E0205");
        assert_eq!(err_code("true?1:\"a\""), "E0202");
        assert_eq!(err_code("1?2:3"), "E0202");
        assert_eq!(err_code("!1"), "E0202");
        assert_eq!(err_code("-\"a\""), "E0202");
        assert_eq!(err_code("1&&true"), "E0202");
        assert_eq!(err_code("1==\"a\""), "E0202");
        assert_eq!(err_code("[1,\"a\"]"), "E0202");
        assert_eq!(ok("f(x)=x;f").result, "a -> a");
    }

    #[test]
    fn unbound_names_suggest() {
        let e = check("f(x)=x+1;g(x)=f(x)+lenx([1])").unwrap_err();
        assert_eq!(e.code, "E0201");
        assert!(e.message.contains("unbound name `lenx`"));
        assert!(e.notes.iter().any(|n| n.contains("len")), "{:?}", e.notes);
        let e = check("fib(n)=n<2?n:fib(n-1)+fibb(n-2)").unwrap_err();
        assert_eq!(e.code, "E0201");
        assert!(e.notes.iter().any(|n| n.contains("fib")), "{:?}", e.notes);
    }

    #[test]
    fn parser_contracts() {
        assert_eq!(parse("f()=1").unwrap_err().code, "E0104");
        assert_eq!(parse("f(x,x)=x").unwrap_err().code, "E0207");
        assert_eq!(parse("let x=1").unwrap_err().code, "E0102");
        assert_eq!(parse("1\n2").unwrap_err().code, "E0101");
        assert_eq!(parse("1.5").unwrap_err().code, "E0004");
        assert_eq!(parse("\"abc").unwrap_err().code, "E0002");
        assert_eq!(parse("\"\\q\"").unwrap_err().code, "E0003");
        assert_eq!(parse("1 & 2").unwrap_err().code, "E0001");
        // Newlines are whitespace, not item separators; semicolons are required.
        assert!(parse("a=1\n;b=2;b").is_ok());
        assert!(parse("a=1;b=2;b;").is_ok());
        assert!(parse("").is_ok());
        // Pathological nesting is rejected as a diagnostic, never by
        // overflowing the Rust stack.
        let deep_parens = format!("{}1{}", "(".repeat(2000), ")".repeat(2000));
        let e = parse_with_stack(deep_parens).unwrap_err();
        assert_eq!(e.code, "E0301");
        assert!(e.message.contains("nested too deeply"), "{}", e.message);
        let deep_unary = format!("{}1", "-".repeat(2000));
        assert_eq!(parse_with_stack(deep_unary).unwrap_err().code, "E0301");
        let wide = vec!["1"; 2000].join("+");
        assert_eq!(parse_with_stack(wide).unwrap_err().code, "E0301");
        // Reasonable nesting still parses.
        assert!(parse_with_stack(format!("{}1{}", "(".repeat(100), ")".repeat(100))).is_ok());
        assert!(parse_with_stack(vec!["1"; 100].join("+")).is_ok());
    }

    #[test]
    fn result_type_follows_last_item() {
        assert_eq!(ok("1;\"a\"").result, "Str");
        assert_eq!(ok("x=1").result, "()");
        assert_eq!(ok("x=1;").result, "()");
        assert_eq!(ok("[]").result, "[a]");
        assert_eq!(ok("\\x.x").result, "a -> a");
        assert_eq!(ok("").result, "()");
    }

    #[test]
    fn inferred_type_depth_is_bounded() {
        // Cheap, flat source could otherwise build an arbitrarily deep type
        // (`p1=[p0]; p2=[p1]; ...`). The cap turns that into a diagnostic
        // before type inference or display can recurse without bound.
        let mut ok_src = String::from("p0=1;");
        for i in 1..=600 {
            ok_src.push_str(&format!("p{i}=[p{}];", i - 1));
        }
        ok_src.push_str("print(1)");
        assert!(check(&ok_src).is_ok());
        let mut bad_src = String::from("p0=1;");
        for i in 1..=1100 {
            bad_src.push_str(&format!("p{i}=[p{}];", i - 1));
        }
        bad_src.push_str("print(1)");
        let e = check(&bad_src).unwrap_err();
        assert_eq!(e.code, "E0301");
        assert!(e.message.contains("type depth limit"), "{}", e.message);
    }
}

//! ADT layouts: named, possibly generic algebraic data types and pattern
//! matching. The prelude defines Option(a) and Result(a,e) for every module.

use std::collections::HashMap;

use crate::ast::{Item, TypeExpr, TypeExprKind};
use crate::builtins::Builtin;
use crate::bytecode::MAX_ARGC;
use crate::diag::{Diag, Span};

/// Reserved constructor ids of the prelude types (see `collect`).
pub const CTOR_SOME: u32 = 0;
pub const CTOR_NONE: u32 = 1;
pub const CTOR_OK: u32 = 2;
pub const CTOR_ERR: u32 = 3;
pub const CTOR_JNULL: u32 = 4;
pub const CTOR_JBOOL: u32 = 5;
pub const CTOR_JNUM: u32 = 6;
pub const CTOR_JSTR: u32 = 7;
pub const CTOR_JARR: u32 = 8;
pub const CTOR_JOBJ: u32 = 9;
pub const CTOR_JFIELD: u32 = 10;

#[allow(dead_code)]
#[derive(Clone, Debug)]
pub struct CtorInfo {
    pub id: u32,
    pub name: String,
    pub arity: u32,
    pub adt_id: u32,
    pub span: Span,
}

#[derive(Clone, Debug)]
pub struct VariantInfo {
    pub ctor: CtorInfo,
    /// Field type expressions from the declaration (unresolved; the type
    /// checker resolves them with the declaration's parameters in scope).
    pub fields: Vec<TypeExpr>,
}

#[allow(dead_code)]
#[derive(Clone, Debug)]
pub struct AdtInfo {
    pub id: u32,
    pub name: String,
    pub params: Vec<String>,
    pub variants: Vec<VariantInfo>,
    pub span: Span,
}

#[derive(Clone, Debug)]
pub struct Layout {
    pub adts: Vec<AdtInfo>,
    /// Constructor name -> constructor id.
    pub ctor_by_name: HashMap<String, u32>,
    /// Type name -> ADT id.
    pub adt_by_name: HashMap<String, u32>,
    /// Constructor id -> field count.
    pub ctor_arity: Vec<u32>,
}

fn named(name: &str) -> TypeExpr {
    TypeExpr {
        kind: TypeExprKind::Named(name.to_string(), Vec::new()),
        span: Span::zero(),
    }
}

fn list_named(name: &str) -> TypeExpr {
    TypeExpr {
        kind: TypeExprKind::List(Box::new(named(name))),
        span: Span::zero(),
    }
}

pub fn collect(program: &crate::ast::Program) -> Result<Layout, Diag> {
    let mut adts: Vec<AdtInfo> = Vec::new();
    let mut ctor_by_name: HashMap<String, u32> = HashMap::new();
    let mut adt_by_name: HashMap<String, u32> = HashMap::new();
    let mut ctor_arity: Vec<u32> = Vec::new();

    // ---- prelude: Option(a) = Some(a) | None; Result(a,e) = Ok(a) | Err(e)
    let option_variants = vec![("Some", vec![named("a")]), ("None", Vec::new())];
    let result_variants = vec![("Ok", vec![named("a")]), ("Err", vec![named("e")])];
    let json_variants = vec![
        ("JNull", vec![]),
        ("JBool", vec![named("Bool")]),
        ("JNum", vec![named("Int")]),
        ("JStr", vec![named("Str")]),
        ("JArr", vec![list_named("Json")]),
        ("JObj", vec![list_named("JField")]),
    ];
    let field_variants = vec![("JField", vec![named("Str"), named("Json")])];
    for (name, params, variants) in [
        ("Option", vec!["a".to_string()], option_variants),
        (
            "Result",
            vec!["a".to_string(), "e".to_string()],
            result_variants,
        ),
        ("Json", vec![], json_variants),
        ("JField", vec![], field_variants),
    ] {
        let adt_id = adts.len() as u32;
        adt_by_name.insert(name.to_string(), adt_id);
        let mut vis = Vec::new();
        for (vname, fields) in variants {
            let cid = ctor_arity.len() as u32;
            ctor_arity.push(fields.len() as u32);
            ctor_by_name.insert(vname.to_string(), cid);
            vis.push(VariantInfo {
                ctor: CtorInfo {
                    id: cid,
                    name: vname.to_string(),
                    arity: fields.len() as u32,
                    adt_id,
                    span: Span::zero(),
                },
                fields,
            });
        }
        adts.push(AdtInfo {
            id: adt_id,
            name: name.to_string(),
            params,
            variants: vis,
            span: Span::zero(),
        });
    }

    for item in &program.items {
        let Item::Type(td) = item else { continue };
        if matches!(td.name.as_str(), "Int" | "Bool" | "Str" | "Unit") {
            return Err(Diag::new(
                "E0206",
                format!("type `{}` conflicts with a builtin type", td.name),
                td.name_span,
            ));
        }
        if adt_by_name.contains_key(&td.name) {
            return Err(Diag::new(
                "E0206",
                format!("type `{}` is already defined", td.name),
                td.name_span,
            ));
        }
        // Duplicate type parameters.
        let mut seen_params = std::collections::HashSet::new();
        for p in &td.params {
            if !seen_params.insert(p.name.clone()) {
                return Err(Diag::new(
                    "E0207",
                    format!("duplicate type parameter `{}`", p.name),
                    p.span,
                ));
            }
        }
        let adt_id = adts.len() as u32;
        adt_by_name.insert(td.name.clone(), adt_id);
        let mut variants = Vec::new();
        for v in &td.variants {
            if let Some(prev) = ctor_by_name.get(&v.name) {
                let _ = prev;
                return Err(Diag::new(
                    "E0206",
                    format!("constructor `{}` is already defined", v.name),
                    v.name_span,
                ));
            }
            if Builtin::by_name(&v.name).is_some() {
                return Err(Diag::new(
                    "E0206",
                    format!(
                        "constructor `{}` conflicts with a builtin value name",
                        v.name
                    ),
                    v.name_span,
                ));
            }
            if v.fields.len() > MAX_ARGC as usize {
                return Err(Diag::new(
                    "E0301",
                    format!(
                        "constructor `{}` has {} fields; the maximum is {MAX_ARGC}",
                        v.name,
                        v.fields.len()
                    ),
                    v.span,
                ));
            }
            let cid = ctor_arity.len() as u32;
            ctor_arity.push(v.fields.len() as u32);
            ctor_by_name.insert(v.name.clone(), cid);
            variants.push(VariantInfo {
                ctor: CtorInfo {
                    id: cid,
                    name: v.name.clone(),
                    arity: v.fields.len() as u32,
                    adt_id,
                    span: v.name_span,
                },
                fields: v.fields.clone(),
            });
        }
        adts.push(AdtInfo {
            id: adt_id,
            name: td.name.clone(),
            params: td.params.iter().map(|p| p.name.clone()).collect(),
            variants,
            span: td.span,
        });
    }
    Ok(Layout {
        adts,
        ctor_by_name,
        adt_by_name,
        ctor_arity,
    })
}

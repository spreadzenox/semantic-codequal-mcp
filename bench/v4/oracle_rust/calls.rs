//! What the compiler says every call of a crate reaches. A wrapper around
//! rustc (`RUSTC_WORKSPACE_WRAPPER`), needs the `rustc-dev` component:
//!
//!     CALLS_ROOT=<repository> CALLS_OUT=<directory> cargo check --all-targets
//!
//! One line per call: file, first and last byte, declared target, its place
//! (file, first and last byte), kind, target after choosing the
//! implementation, its place.
#![feature(rustc_private)]
extern crate rustc_driver;
extern crate rustc_hir;
extern crate rustc_interface;
extern crate rustc_middle;
extern crate rustc_span;

use rustc_hir::def::{CtorOf, DefKind, Res};
use rustc_hir::def_id::DefId;
use rustc_hir::intravisit::{self, Visitor};
use rustc_hir::{Expr, ExprKind};
use rustc_middle::hir::nested_filter;
use rustc_middle::ty::{self, GenericArgsRef, Instance, Ty, TyCtxt, TypeckResults, TypingEnv};
use rustc_span::Span;
use std::collections::BTreeSet;
use std::fmt::Write as _;
use std::io::Write as _;

struct Calls;

struct Walk<'tcx> {
    tcx: TyCtxt<'tcx>,
    types: &'tcx TypeckResults<'tcx>,
    env: TypingEnv<'tcx>,
    out: BTreeSet<String>,
    root: String,
}

fn head(tcx: TyCtxt<'_>, ty: Ty<'_>) -> String {
    match ty.kind() {
        ty::Adt(d, _) => tcx.item_name(d.did()).to_string(),
        ty::Ref(_, t, _) => format!("&{}", head(tcx, *t)),
        ty::Dynamic(..) => "dyn".into(),
        ty::Param(p) => p.name.to_string(),
        ty::Slice(_) => "[]".into(),
        ty::Array(..) => "[;]".into(),
        ty::RawPtr(..) => "*".into(),
        ty::Tuple(_) => "()".into(),
        _ => ty.to_string(),
    }
}

impl<'tcx> Walk<'tcx> {
    fn place(&self, span: Span) -> String {
        let map = self.tcx.sess.source_map();
        let span = span.source_callsite();
        let file = map.lookup_source_file(span.lo());
        let name = file.name.prefer_local_unconditionally().to_string();
        let full = std::path::absolute(&name).map_or(name, |p| p.display().to_string());
        let name = full.strip_prefix(&self.root).map_or("", |n| n.trim_start_matches('/'));
        let at = |p| file.original_relative_byte_pos(p).0;
        format!("{name}#{}-{}", at(span.lo()), at(span.hi()))
    }

    /// `crate|type or module|trait|name`
    fn name(&self, id: DefId) -> String {
        let tcx = self.tcx;
        let id = if tcx.is_constructor(id) { tcx.parent(id) } else { id };
        let krate = tcx.crate_name(id.krate);
        let own = tcx.opt_item_name(id).map_or("?".to_string(), |n| n.to_string());
        let (mut of, mut trait_) = (String::new(), String::new());
        if let Some(t) = tcx.trait_of_assoc(id) {
            trait_ = tcx.item_name(t).to_string();
        } else if let Some(i) = tcx.impl_of_assoc(id) {
            of = head(tcx, tcx.type_of(i).skip_binder());
            if let Some(t) = tcx.impl_opt_trait_ref(i) {
                trait_ = tcx.item_name(t.skip_binder().def_id).to_string();
            }
        } else if let DefKind::Variant = tcx.def_kind(id) {
            of = tcx.item_name(tcx.parent(id)).to_string();
        }
        format!("{krate}|{of}|{trait_}|{own}")
    }

    fn emit(&mut self, call: Span, id: Option<DefId>, kind: &str, then: Option<DefId>) {
        let at = self.place(call);
        let Some((file, range)) = at.split_once('#') else { return };
        if file.is_empty() {
            return;
        }
        let (lo, hi) = range.split_once('-').unwrap();
        let mut line = format!("{file}\t{lo}\t{hi}");
        for (id, kind) in [(id, Some(kind)), (then.or(id), None)] {
            let (name, place) = match id {
                Some(id) => {
                    let span = match kind {
                        Some("closure") => self.tcx.def_span(id),
                        _ => self.tcx.def_ident_span(id).unwrap_or(self.tcx.def_span(id)),
                    };
                    (self.name(id), self.place(span))
                }
                None => ("?".into(), String::new()),
            };
            let place = if place.starts_with('#') { String::new() } else { place };
            write!(line, "\t{name}\t{place}").unwrap();
            if let Some(kind) = kind {
                write!(line, "\t{kind}").unwrap();
            }
        }
        self.out.insert(line);
    }

    fn reached(&mut self, call: Span, id: DefId, args: GenericArgsRef<'tcx>, method: bool) {
        let tcx = self.tcx;
        let kind = match tcx.def_kind(id) {
            DefKind::Ctor(CtorOf::Struct, _) => return self.emit(call, Some(id), "make", None),
            DefKind::Ctor(CtorOf::Variant, _) => {
                return self.emit(call, Some(tcx.parent(id)), "make", None)
            }
            DefKind::Fn => "function",
            DefKind::AssocFn if tcx.trait_of_assoc(id).is_some() => "trait",
            DefKind::AssocFn if method => "method",
            DefKind::AssocFn => "assoc",
            _ => "other",
        };
        let args = tcx.erase_and_anonymize_regions(args);
        let then = match kind {
            "trait" => Instance::try_resolve(tcx, self.env, id, args).ok().flatten().map(|i| i.def_id()),
            _ => None,
        };
        self.emit(call, Some(id), kind, then);
    }
}

impl<'tcx> Visitor<'tcx> for Walk<'tcx> {
    type NestedFilter = nested_filter::OnlyBodies;

    fn maybe_tcx(&mut self) -> TyCtxt<'tcx> {
        self.tcx
    }

    fn visit_expr(&mut self, e: &'tcx Expr<'tcx>) {
        let mut span = e.span;
        while span.from_expansion() {
            let data = span.ctxt().outer_expn_data();
            if let (Some(id), false) = (data.macro_def_id, data.call_site.from_expansion()) {
                self.emit(data.call_site, Some(id), "macro", None);
            }
            span = data.call_site;
        }
        if !e.span.from_expansion() {
            match e.kind {
                ExprKind::MethodCall(..) => {
                    if let Some(id) = self.types.type_dependent_def_id(e.hir_id) {
                        let args = self.types.node_args(e.hir_id);
                        self.reached(e.span, id, args, true);
                    }
                }
                ExprKind::Call(f, _) => {
                    let res = match &f.kind {
                        ExprKind::Path(q) => self.types.qpath_res(q, f.hir_id),
                        _ => Res::Err,
                    };
                    let ty = self.types.expr_ty(f);
                    match (res, ty.kind()) {
                        (Res::Def(DefKind::Fn | DefKind::AssocFn | DefKind::Ctor(..), id), _) => {
                            self.reached(e.span, id, self.types.node_args(f.hir_id), false)
                        }
                        (Res::SelfCtor(_), ty::FnDef(id, _)) => {
                            self.emit(e.span, Some(*id), "make", None)
                        }
                        (_, ty::Closure(id, _)) => self.emit(e.span, Some(*id), "closure", None),
                        (_, ty::FnDef(id, _)) => self.emit(e.span, Some(*id), "held", None),
                        _ => self.emit(e.span, None, "value", None),
                    }
                }
                _ => {}
            }
        }
        intravisit::walk_expr(self, e);
    }
}

impl rustc_driver::Callbacks for Calls {
    fn after_analysis<'tcx>(
        &mut self,
        _: &rustc_interface::interface::Compiler,
        tcx: TyCtxt<'tcx>,
    ) -> rustc_driver::Compilation {
        let (Ok(root), Ok(dir)) = (std::env::var("CALLS_ROOT"), std::env::var("CALLS_OUT")) else {
            return rustc_driver::Compilation::Continue;
        };
        let mut out = BTreeSet::new();
        for owner in tcx.hir_body_owners() {
            if tcx.is_typeck_child(owner.to_def_id()) {
                continue;
            }
            let mut walk = Walk {
                tcx,
                types: tcx.typeck(owner),
                env: TypingEnv::post_analysis(tcx, owner),
                out: std::mem::take(&mut out),
                root: root.clone(),
            };
            walk.visit_body(tcx.hir_body_owned_by(owner));
            out = walk.out;
        }
        let name = format!("{dir}/{}-{}.tsv", tcx.crate_name(rustc_hir::def_id::LOCAL_CRATE), std::process::id());
        let mut file = std::fs::File::create(name).unwrap();
        for line in out {
            writeln!(file, "{line}").unwrap();
        }
        rustc_driver::Compilation::Continue
    }
}

fn main() {
    // `wrapper rustc args…`
    let args: Vec<String> = std::env::args().skip(1).collect();
    rustc_driver::run_compiler(&args, &mut Calls);
}

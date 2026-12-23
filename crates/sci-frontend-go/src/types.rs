//! Local nominal type lookup, embedded fields/methods and closed interface sets.
use crate::scope::*;
use sci_ir::*;
use std::collections::BTreeSet;

fn strip_pointer(ty: &str) -> &str {
    ty.trim().trim_start_matches('*').trim()
}

fn base_name(ty: &str) -> &str {
    let ty = strip_pointer(ty);
    ty.split(['[', ' ', '{']).next().unwrap_or("").trim()
}

fn stars(ty: &str) -> usize {
    ty.trim().chars().take_while(|c| *c == '*').count()
}

fn preserve_stars(original: &str, next: &str) -> String {
    let count = stars(original);
    if count == 0 || next.trim().starts_with('*') {
        next.trim().to_owned()
    } else {
        format!("{}{}", "*".repeat(count), next.trim())
    }
}

impl File<'_> {
    /// Follow local named type/alias definitions while preserving pointer depth.
    pub fn underlying(&self, ty: &str, src: &str) -> String {
        let mut current = ty.trim().to_owned();
        for _ in 0..=self.types.len() {
            let base = base_name(&current).to_owned();
            let Some(node) = self.types.get(&base) else {
                return current;
            };
            let Some(ty_node) = field(*node, "type") else {
                return current;
            };
            let next = text(ty_node, src).trim();
            if next.is_empty() || next == current {
                return current;
            }
            let resolved = preserve_stars(&current, next);
            if node.kind() == "type_alias" {
                current = resolved;
            } else {
                return resolved;
            }
        }
        current
    }

    pub fn is_interface(&self, ty: &str, src: &str) -> bool {
        let raw = strip_pointer(ty).trim();
        if matches!(raw, "any" | "error" | "interface{}" | "interface {}") {
            return true;
        }
        if raw.starts_with("interface") {
            return true;
        }
        let base = base_name(ty).to_owned();
        if matches!(base.as_str(), "any" | "error") {
            return true;
        }
        if let Some(node) = self.types.get(&base) {
            if let Some(ty_node) = field(*node, "type") {
                let resolved = text(ty_node, src).trim();
                if resolved.starts_with("interface") {
                    return true;
                }
                if node.kind() == "type_alias" {
                    return self.is_interface(resolved, src);
                }
                let next_base = base_name(resolved);
                if next_base != base {
                    if matches!(next_base, "any" | "error") {
                        return true;
                    }
                    return self
                        .types
                        .get(next_base)
                        .and_then(|n| field(*n, "type"))
                        .is_some_and(|n| text(n, src).trim().starts_with("interface"));
                }
            }
        }
        false
    }

    /// Return the locally closed method set of an interface, or `None` when the
    /// interface is external/open and its dispatch must stay dynamic.
    pub fn interface_methods(&self, ty: &str, src: &str) -> Option<Vec<String>> {
        let mut seen = BTreeSet::new();
        let mut out = BTreeSet::new();
        self.collect_interface_methods(ty, src, &mut seen, &mut out)?;
        if out.is_empty() {
            None
        } else {
            Some(out.into_iter().collect())
        }
    }

    fn collect_interface_methods(
        &self,
        ty: &str,
        src: &str,
        seen: &mut BTreeSet<String>,
        out: &mut BTreeSet<String>,
    ) -> Option<()> {
        let raw = strip_pointer(ty).trim();
        if matches!(raw, "any" | "error")
            || raw.starts_with("interface") && !self.types.contains_key(raw)
        {
            return None;
        }
        let base = base_name(ty).to_owned();
        if base.is_empty() || base.contains('.') {
            return None;
        }
        if !seen.insert(base.clone()) {
            return Some(());
        }
        let node = self.types.get(&base)?;
        let ty_node = field(*node, "type")?;
        if node.kind() == "type_alias" {
            return self.collect_interface_methods(text(ty_node, src), src, seen, out);
        }
        if ty_node.kind() != "interface_type" {
            let next = text(ty_node, src).trim();
            if matches!(next, "any" | "error") {
                return None;
            }
            return Some(());
        }
        for elem in children(ty_node) {
            match elem.kind() {
                "method_elem" => {
                    let name = part(elem, "name", src).trim();
                    if name.is_empty() {
                        return None;
                    }
                    out.insert(name.to_owned());
                }
                "type_elem" => {
                    let embedded = text(elem, src).trim();
                    if embedded.contains('|') || embedded.contains('~') {
                        return None;
                    }
                    self.collect_interface_methods(embedded, src, seen, out)?;
                }
                _ => {}
            }
        }
        Some(())
    }

    pub fn member(&self, ty: &str, name: &str, src: &str) -> Option<(Option<FnId>, String)> {
        self.lookup(ty, name, src, &mut BTreeSet::new(), 0)
    }

    fn lookup(
        &self,
        ty: &str,
        name: &str,
        src: &str,
        seen: &mut BTreeSet<String>,
        depth: usize,
    ) -> Option<(Option<FnId>, String)> {
        if depth > 8 {
            return None;
        }
        let base = base_name(ty).to_owned();
        if base.is_empty() || base.contains('.') || !seen.insert(base.clone()) {
            return None;
        }
        let decl = *self.types.get(&base)?;
        if decl.kind() == "type_alias" {
            if let Some(target) = field(decl, "type") {
                return self.lookup(text(target, src), name, src, seen, depth + 1);
            }
        }
        if let Some(&id) = self.funcs.get(&(base.clone(), name.to_owned())) {
            return Some((Some(id), String::new()));
        }
        let node = field(decl, "type")?;
        if node.kind() != "struct_type" {
            return None;
        }
        let fields_node = children(node).first().copied()?;
        let mut promoted: Option<(Option<FnId>, String)> = None;
        for member in children(fields_node) {
            if member.kind() != "field_declaration" {
                continue;
            }
            let names = fields(member, "name");
            let ty_text = part(member, "type", src).trim().to_owned();
            if !names.is_empty() {
                if names.iter().any(|n| text(*n, src).trim() == name) {
                    return Some((None, ty_text));
                }
                continue;
            }
            // Embedded field: either an embedded type or promoted method.
            let type_node = field(member, "type")?;
            let prefix = src
                .get(member.start_byte()..type_node.start_byte())
                .unwrap_or_default();
            let embedded = if prefix.trim().contains('*') {
                format!("*{ty_text}")
            } else {
                ty_text.clone()
            };
            if base_name(&embedded) == name {
                return Some((None, embedded));
            }
            let mut branch_seen = seen.clone();
            if let Some(found) = self.lookup(&embedded, name, src, &mut branch_seen, depth + 1) {
                if promoted.is_some() {
                    return None;
                }
                promoted = Some(found);
            }
        }
        promoted
    }

    /// Unique local implementation of every interface method, if the file closes
    /// the implementing set to a single concrete type.
    pub fn local_interface_unique(&self, iface: &str, method: &str, src: &str) -> Option<FnId> {
        let methods = self.interface_methods(iface, src)?;
        if !methods.iter().any(|name| name == method) {
            return None;
        }
        let iface_base = base_name(iface).to_owned();
        let mut implementers = 0usize;
        let mut found = None;
        for name in self.types.keys() {
            if *name == iface_base || self.is_interface(name, src) {
                continue;
            }
            let implements = methods
                .iter()
                .all(|method| matches!(self.member(name, method, src), Some((Some(_), _))));
            if implements {
                implementers += 1;
                found = self
                    .member(name, method, src)
                    .and_then(|(function, _)| function);
            }
        }
        if implementers == 1 {
            found
        } else {
            None
        }
    }
}

pub(crate) fn builtin_name(s: &str) -> bool {
    matches!(
        s,
        "make"
            | "new"
            | "append"
            | "len"
            | "cap"
            | "copy"
            | "delete"
            | "clear"
            | "min"
            | "max"
            | "complex"
            | "real"
            | "imag"
            | "close"
            | "panic"
            | "recover"
            | "print"
            | "println"
            | "iota"
            | "bool"
            | "byte"
            | "rune"
            | "string"
            | "int"
            | "int8"
            | "int16"
            | "int32"
            | "int64"
            | "uint"
            | "uint8"
            | "uint16"
            | "uint32"
            | "uint64"
            | "uintptr"
            | "float32"
            | "float64"
            | "complex64"
            | "complex128"
    )
}

pub(crate) fn barrier_bits() -> u32 {
    EffectMask::READ
        | EffectMask::WRITE
        | EffectMask::IO
        | EffectMask::SUSPEND
        | EffectMask::NONDETERMINISTIC
        | EffectMask::EXTERNAL_CALL
        | EffectMask::DIVERGE
}

pub(crate) fn channel_bits() -> u32 {
    EffectMask::READ | EffectMask::WRITE | EffectMask::SUSPEND | EffectMask::NONDETERMINISTIC
}

pub(crate) fn map_range_bits() -> u32 {
    EffectMask::READ | EffectMask::WRITE | EffectMask::NONDETERMINISTIC
}

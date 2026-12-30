use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

use crate::ast::*;
use crate::diag::{CompileError, Span};
use crate::parser;

/// Loads external module files, resolves imports and flattens the module tree
/// into the flat item list expected by semantic analysis. All modules keep
/// their own namespace: nested declarations get a `module__name` internal name
/// and references inside the defining module / via imports are rewritten to it.
pub fn build_program(src: &str, source_path: Option<&Path>) -> Result<Program, CompileError> {
    let root_items = parser::parse_program(src)?.items;
    let root_dir = source_path.map(|p| {
        let parent = p.parent().unwrap_or_else(|| Path::new("."));
        let parent = if parent.as_os_str().is_empty() { Path::new(".") } else { parent };
        parent.to_path_buf()
    });
    let search_dirs: Vec<PathBuf> = root_dir.into_iter().collect();
    let expanded = expand_items(root_items, &search_dirs, &mut Vec::new())?;
    let mut modules = Vec::new();
    add_module(&mut modules, expanded, Vec::new(), None, true, Span::default())?;
    let envs = resolve_imports(&mut modules)?;
    let items = rewrite_all(&mut modules, &envs)?;
    Ok(Program { items })
}

// ---------------------------------------------------------------- file loader

fn expand_items(
    items: Vec<Item>,
    search_dirs: &[PathBuf],
    stack: &mut Vec<(PathBuf, String)>,
) -> Result<Vec<Item>, CompileError> {
    let mut out = Vec::new();
    for item in items {
        match item {
            Item::Mod(mut m) if m.inline => {
                m.items = expand_items(m.items, search_dirs, stack)?;
                out.push(Item::Mod(m));
            }
            Item::Mod(mut m) => {
                if search_dirs.is_empty() {
                    return Err(CompileError::new(
                        format!(
                            "file module '{}' cannot be loaded when compiling from a string; compile a source file instead",
                            m.name
                        ),
                        m.span,
                    ));
                }
                let mut found = None;
                for dir in search_dirs {
                    let flat = dir.join(format!("{}.flux", m.name));
                    let nested = dir.join(&m.name).join("mod.flux");
                    if flat.is_file() {
                        found = Some(flat);
                        break;
                    }
                    if nested.is_file() {
                        found = Some(nested);
                        break;
                    }
                }
                let Some(found) = found else {
                    let primary = &search_dirs[0];
                    return Err(CompileError::new(
                        format!(
                            "cannot find module '{}': expected '{}' or '{}'",
                            m.name,
                            primary.join(format!("{}.flux", m.name)).display(),
                            primary.join(&m.name).join("mod.flux").display()
                        ),
                        m.span,
                    ));
                };
                let canon = fs::canonicalize(&found).unwrap_or_else(|_| found.clone());
                if let Some(pos) = stack.iter().position(|(p, _)| p == &canon) {
                    let mut chain: Vec<String> = stack[pos..].iter().map(|(_, n)| n.clone()).collect();
                    chain.push(m.name.clone());
                    return Err(CompileError::new(
                        format!("circular module dependency: {}", chain.join(" -> ")),
                        m.span,
                    ));
                }
                let src = fs::read_to_string(&found).map_err(|e| {
                    CompileError::new(format!("cannot read module file '{}': {e}", found.display()), m.span)
                })?;
                let parsed = parser::parse_program(&src)?;
                let mut child_dirs = vec![search_dirs[0].join(&m.name)];
                child_dirs.extend(search_dirs.iter().cloned());
                stack.push((canon, m.name.clone()));
                let child_items = expand_items(parsed.items, &child_dirs, stack)?;
                stack.pop();
                m.items = child_items;
                out.push(Item::Mod(m));
            }
            other => out.push(other),
        }
    }
    Ok(out)
}

// ------------------------------------------------------------- module metadata

#[derive(Clone, Copy, PartialEq, Eq)]
enum ItemKind {
    Fn,
    Const,
    Struct,
    Enum,
    Trait,
}

#[derive(Clone)]
struct ItemInfo {
    kind: ItemKind,
    flat_name: String,
    is_pub: bool,
}

#[derive(Clone, PartialEq, Eq)]
enum ExportKind {
    Fn,
    Const,
    Struct,
    Enum,
    Trait,
    Module(usize),
}

#[derive(Clone)]
struct Export {
    kind: ExportKind,
    flat_name: String,
    is_pub: bool,
}

#[derive(Clone)]
struct UseEntry {
    tree: UseTree,
    is_pub: bool,
    span: Span,
}

struct ModuleInfo {
    path: Vec<String>,
    is_pub: bool,
    parent: Option<usize>,
    children: HashMap<String, usize>,
    items: HashMap<String, ItemInfo>,
    item_order: Vec<Item>,
    uses: Vec<UseEntry>,
    exports: HashMap<String, Export>,
}

#[derive(Clone, Default)]
struct ModuleEnv {
    type_names: HashMap<String, String>,
    value_names: HashMap<String, String>,
    const_names: HashMap<String, String>,
    module_names: HashMap<String, usize>,
}

fn flat_item_name(path: &[String], name: &str) -> String {
    if path.is_empty() {
        name.to_string()
    } else {
        format!("{}__{}", path.join("__"), name)
    }
}

fn module_label(path: &[String]) -> String {
    if path.is_empty() {
        "crate root".to_string()
    } else {
        path.join("::")
    }
}

fn kind_to_export(kind: ItemKind) -> ExportKind {
    match kind {
        ItemKind::Fn => ExportKind::Fn,
        ItemKind::Const => ExportKind::Const,
        ItemKind::Struct => ExportKind::Struct,
        ItemKind::Enum => ExportKind::Enum,
        ItemKind::Trait => ExportKind::Trait,
    }
}

fn add_module(
    modules: &mut Vec<ModuleInfo>,
    items: Vec<Item>,
    path: Vec<String>,
    parent: Option<usize>,
    is_pub: bool,
    _span: Span,
) -> Result<usize, CompileError> {
    let idx = modules.len();
    let mut info = ModuleInfo {
        path: path.clone(),
        is_pub,
        parent,
        children: HashMap::new(),
        items: HashMap::new(),
        item_order: Vec::new(),
        uses: Vec::new(),
        exports: HashMap::new(),
    };
    let mut mods = Vec::new();
    let mut seen_mods = HashSet::new();
    for item in items {
        match item {
            Item::Mod(m) => {
                if !seen_mods.insert(m.name.clone()) {
                    return Err(CompileError::new(
                        format!("duplicate module '{}' in module '{}'", m.name, module_label(&path)),
                        m.span,
                    ));
                }
                mods.push(m);
            }
            Item::Use(u) => info.uses.push(UseEntry { tree: u.tree, is_pub: u.is_pub, span: u.span }),
            Item::Impl(im) => info.item_order.push(Item::Impl(im)),
            other => {
                let (name, kind, is_pub, span) = match &other {
                    Item::Fn(f) | Item::ComptimeFn(f) | Item::GpuFn(f) => {
                        (f.name.clone(), ItemKind::Fn, f.is_pub, f.span)
                    }
                    Item::Struct(s) => (s.name.clone(), ItemKind::Struct, s.is_pub, s.span),
                    Item::Enum(e) => (e.name.clone(), ItemKind::Enum, e.is_pub, e.span),
                    Item::Trait(t) => (t.name.clone(), ItemKind::Trait, t.is_pub, t.span),
                    Item::Const(c) => (c.name.clone(), ItemKind::Const, c.is_pub, c.span),
                    Item::ExternFn(e) => {
                        if !path.is_empty() {
                            return Err(CompileError::new(
                                "extern \"C\" declarations must be at the crate root",
                                e.span,
                            ));
                        }
                        (e.name.clone(), ItemKind::Fn, true, e.span)
                    }
                    _ => unreachable!(),
                };
                if info.items.contains_key(&name) {
                    return Err(CompileError::new(
                        format!("duplicate item '{}' in module '{}'", name, module_label(&path)),
                        span,
                    ));
                }
                let flat = flat_item_name(&path, &name);
                info.items.insert(name.clone(), ItemInfo { kind, flat_name: flat.clone(), is_pub });
                info.exports.insert(
                    name,
                    Export { kind: kind_to_export(kind), flat_name: flat, is_pub },
                );
                info.item_order.push(other);
            }
        }
    }
    modules.push(info);
    for m in mods {
        let mut child_path = path.clone();
        child_path.push(m.name.clone());
        let child_idx = add_module(modules, m.items, child_path, Some(idx), m.is_pub, m.span)?;
        modules[idx].children.insert(m.name, child_idx);
    }
    Ok(idx)
}

// ----------------------------------------------------------- import resolution

fn resolve_imports(modules: &mut Vec<ModuleInfo>) -> Result<Vec<ModuleEnv>, CompileError> {
    let n = modules.len();
    let mut envs: Vec<Option<ModuleEnv>> = vec![None; n];
    let mut done = vec![false; n];
    let mut visiting = Vec::new();
    for mid in 0..n {
        ensure_module(mid, modules, &mut envs, &mut done, &mut visiting)?;
    }
    Ok(envs.into_iter().map(|e| e.unwrap_or_default()).collect())
}

fn ensure_module(
    mid: usize,
    modules: &mut Vec<ModuleInfo>,
    envs: &mut Vec<Option<ModuleEnv>>,
    done: &mut Vec<bool>,
    visiting: &mut Vec<usize>,
) -> Result<(), CompileError> {
    if done[mid] {
        return Ok(());
    }
    if visiting.contains(&mid) {
        let pos = visiting.iter().position(|&m| m == mid).unwrap_or(0);
        let mut chain: Vec<String> = visiting[pos..].iter().map(|&m| module_label(&modules[m].path)).collect();
        chain.push(module_label(&modules[mid].path));
        let span = modules[mid].uses.first().map(|u| u.span).unwrap_or_default();
        return Err(CompileError::new(
            format!("circular import dependency: {}", chain.join(" -> ")),
            span,
        ));
    }
    visiting.push(mid);
    let mut env = ModuleEnv::default();
    for (name, info) in &modules[mid].items {
        match info.kind {
            ItemKind::Struct | ItemKind::Enum | ItemKind::Trait => {
                env.type_names.insert(name.clone(), info.flat_name.clone());
            }
            ItemKind::Fn => {
                env.value_names.insert(name.clone(), info.flat_name.clone());
            }
            ItemKind::Const => {
                env.value_names.insert(name.clone(), info.flat_name.clone());
                env.const_names.insert(name.clone(), info.flat_name.clone());
            }
        }
    }
    for (name, &cid) in &modules[mid].children {
        env.module_names.insert(name.clone(), cid);
    }
    let uses = modules[mid].uses.clone();
    // Process explicit imports before glob imports regardless of source order,
    // so explicit/local names always take precedence over globs.
    let mut leaves = Vec::new();
    for u in &uses {
        for tree in flatten_use_tree(&u.tree) {
            leaves.push(UseEntry { tree, is_pub: u.is_pub, span: u.span });
        }
    }
    let explicit: Vec<UseEntry> = leaves
        .iter()
        .filter(|u| !matches!(u.tree, UseTree::Glob { .. }))
        .cloned()
        .collect();
    let globs: Vec<UseEntry> = leaves
        .iter()
        .filter(|u| matches!(u.tree, UseTree::Glob { .. }))
        .cloned()
        .collect();
    for u in explicit.into_iter().chain(globs.into_iter()) {
        let mut reexports = Vec::new();
        process_use(&u, mid, &mut env, modules, envs, done, visiting, &mut reexports)?;
        for (name, exp) in reexports {
            if let Some(existing) = modules[mid].exports.get(&name) {
                if existing.flat_name != exp.flat_name || existing.kind != exp.kind {
                    return Err(CompileError::new(
                        format!("conflicting re-export for '{}'", name),
                        u.span,
                    ));
                }
            }
            modules[mid].exports.insert(name, exp);
        }
    }
    envs[mid] = Some(env);
    done[mid] = true;
    visiting.pop();
    Ok(())
}

fn flatten_use_tree(tree: &UseTree) -> Vec<UseTree> {
    match tree {
        UseTree::Group { items, .. } => items.iter().flat_map(flatten_use_tree).collect(),
        other => vec![other.clone()],
    }
}

fn process_use(
    u: &UseEntry,
    mid: usize,
    env: &mut ModuleEnv,
    modules: &mut Vec<ModuleInfo>,
    envs: &mut Vec<Option<ModuleEnv>>,
    done: &mut Vec<bool>,
    visiting: &mut Vec<usize>,
    reexports: &mut Vec<(String, Export)>,
) -> Result<(), CompileError> {
    match &u.tree {
        UseTree::Group { items, .. } => {
            for item in items {
                let nested = UseEntry { tree: item.clone(), is_pub: u.is_pub, span: u.span };
                process_use(&nested, mid, env, modules, envs, done, visiting, reexports)?;
            }
            Ok(())
        }
        UseTree::Path { segments, alias } => {
            let target = resolve_target(segments, u.span, mid, env, modules, envs, done, visiting)?;
            let alias_name = alias
                .clone()
                .unwrap_or_else(|| segments.last().cloned().unwrap_or_default());
            import_target(&alias_name, target, u.is_pub, u.span, mid, env, modules, reexports)
        }
        UseTree::Glob { prefix } => {
            let target = resolve_target(prefix, u.span, mid, env, modules, envs, done, visiting)?;
            let ResolvedTarget::Module(target_mid) = target else {
                return Err(CompileError::new("glob imports must refer to a module", u.span));
            };
            let exports = accessible_exports(target_mid, mid, modules, envs, done, visiting, u.span)?;
            for (name, exp) in exports {
                // Glob imports have lower priority than explicit/local names;
                // skip a conflicting name instead of rejecting the glob.
                let collides = match exp.kind {
                    ExportKind::Struct | ExportKind::Enum | ExportKind::Trait => env.type_names.contains_key(&name),
                    ExportKind::Fn | ExportKind::Const => env.value_names.contains_key(&name),
                    ExportKind::Module(_) => env.module_names.contains_key(&name),
                };
                if collides {
                    continue;
                }
                let was_pub = exp.is_pub;
                let target = if let ExportKind::Module(target_mid) = exp.kind {
                    ResolvedTarget::Module(target_mid)
                } else {
                    ResolvedTarget::Item(exp.clone())
                };
                import_target(&name, target, false, u.span, mid, env, modules, reexports)?;
                if was_pub && u.is_pub {
                    reexports.push((
                        name,
                        Export { kind: exp.kind.clone(), flat_name: exp.flat_name.clone(), is_pub: true },
                    ));
                }
            }
            Ok(())
        }
    }
}

#[derive(Clone)]
enum ResolvedTarget {
    Module(usize),
    Item(Export),
}

fn import_target(
    alias_name: &str,
    target: ResolvedTarget,
    is_pub: bool,
    span: Span,
    mid: usize,
    env: &mut ModuleEnv,
    modules: &[ModuleInfo],
    reexports: &mut Vec<(String, Export)>,
) -> Result<(), CompileError> {
    match target {
        ResolvedTarget::Module(target_mid) => {
            if is_pub && !modules[target_mid].is_pub {
                return Err(CompileError::new(
                    format!("cannot re-export private module '{}'", module_label(&modules[target_mid].path)),
                    span,
                ));
            }
            if let Some(prev) = env.module_names.get(alias_name) {
                if *prev != target_mid {
                    return Err(CompileError::new(
                        format!("conflicting imports for '{}'", alias_name),
                        span,
                    ));
                }
            }
            env.module_names.insert(alias_name.to_string(), target_mid);
            if is_pub {
                reexports.push((
                    alias_name.to_string(),
                    Export { kind: ExportKind::Module(target_mid), flat_name: String::new(), is_pub: true },
                ));
            }
            Ok(())
        }
        ResolvedTarget::Item(exp) => {
            if let ExportKind::Module(target_mid) = exp.kind {
                return import_target(
                    alias_name,
                    ResolvedTarget::Module(target_mid),
                    is_pub,
                    span,
                    mid,
                    env,
                    modules,
                    reexports,
                );
            }
            if is_pub && !exp.is_pub {
                return Err(CompileError::new(
                    format!("cannot re-export private item '{}'", alias_name),
                    span,
                ));
            }
            match exp.kind {
                ExportKind::Struct | ExportKind::Enum | ExportKind::Trait => {
                    insert_name(&mut env.type_names, alias_name, &exp.flat_name, "type", span)?;
                }
                ExportKind::Fn => {
                    insert_name(&mut env.value_names, alias_name, &exp.flat_name, "value", span)?;
                }
                ExportKind::Const => {
                    insert_name(&mut env.value_names, alias_name, &exp.flat_name, "value", span)?;
                    insert_name(&mut env.const_names, alias_name, &exp.flat_name, "value", span)?;
                }
                ExportKind::Module(_) => unreachable!(),
            }
            if is_pub {
                reexports.push((
                    alias_name.to_string(),
                    Export { kind: exp.kind.clone(), flat_name: exp.flat_name.clone(), is_pub: true },
                ));
            }
            Ok(())
        }
    }
}

fn insert_name(
    map: &mut HashMap<String, String>,
    alias: &str,
    flat: &str,
    ns: &str,
    span: Span,
) -> Result<(), CompileError> {
    if let Some(prev) = map.get(alias) {
        if prev != flat {
            return Err(CompileError::new(
                format!("conflicting imports for '{}' in the {} namespace", alias, ns),
                span,
            ));
        }
    }
    map.insert(alias.to_string(), flat.to_string());
    Ok(())
}

fn check_module_access(child: usize, from: usize, modules: &[ModuleInfo], span: Span) -> Result<(), CompileError> {
    let parent = modules[child].parent.unwrap_or(0);
    if modules[child].is_pub || modules[from].path.starts_with(&modules[parent].path) {
        Ok(())
    } else {
        Err(CompileError::new(
            format!("module '{}' is private", module_label(&modules[child].path)),
            span,
        ))
    }
}

fn descend_module(
    cur: usize,
    segment: &str,
    from: usize,
    modules: &[ModuleInfo],
    span: Span,
) -> Result<usize, CompileError> {
    let child = if let Some(&child) = modules[cur].children.get(segment) {
        child
    } else if let Some(exp) = modules[cur].exports.get(segment) {
        if let ExportKind::Module(child) = exp.kind {
            child
        } else {
            return Err(CompileError::new(
                format!("module '{}' has no child module '{}'", module_label(&modules[cur].path), segment),
                span,
            ));
        }
    } else {
        return Err(CompileError::new(
            format!("module '{}' has no child module '{}'", module_label(&modules[cur].path), segment),
            span,
        ));
    };
    check_module_access(child, from, modules, span)?;
    Ok(child)
}

fn resolve_first_module(name: &str, cur: usize, env: &ModuleEnv, modules: &[ModuleInfo]) -> Option<usize> {
    if let Some(&child) = modules[cur].children.get(name) {
        return Some(child);
    }
    if let Some(&m) = env.module_names.get(name) {
        return Some(m);
    }
    if cur != 0 {
        if let Some(&child) = modules[0].children.get(name) {
            return Some(child);
        }
    }
    None
}

fn lookup_module_export(
    target_mid: usize,
    name: &str,
    from: usize,
    modules: &mut Vec<ModuleInfo>,
    envs: &mut Vec<Option<ModuleEnv>>,
    done: &mut Vec<bool>,
    visiting: &mut Vec<usize>,
    span: Span,
) -> Result<Option<Export>, CompileError> {
    if target_mid == from {
        if let Some(info) = modules[target_mid].items.get(name) {
            return Ok(Some(Export {
                kind: kind_to_export(info.kind),
                flat_name: info.flat_name.clone(),
                is_pub: info.is_pub,
            }));
        }
        return Ok(modules[target_mid].exports.get(name).cloned());
    }
    if visiting.contains(&target_mid) && target_mid == 0 {
        // The crate root can satisfy lookups for its local items while its own
        // imports are still being resolved (root imports a module whose code
        // uses a crate-root helper). Real module-to-module cycles still error.
        if let Some(exp) = modules[0].exports.get(name).cloned() {
            return Ok(Some(exp));
        }
    }
    ensure_module(target_mid, modules, envs, done, visiting)?;
    let Some(exp) = modules[target_mid].exports.get(name).cloned() else {
        return Ok(None);
    };
    if !exp.is_pub && !modules[from].path.starts_with(&modules[target_mid].path) {
        return Err(CompileError::new(
            format!(
                "item '{}' in module '{}' is private",
                name,
                module_label(&modules[target_mid].path)
            ),
            span,
        ));
    }
    Ok(Some(exp))
}

fn resolve_final_in_module(
    cur: usize,
    name: &str,
    from: usize,
    modules: &mut Vec<ModuleInfo>,
    envs: &mut Vec<Option<ModuleEnv>>,
    done: &mut Vec<bool>,
    visiting: &mut Vec<usize>,
    span: Span,
) -> Result<ResolvedTarget, CompileError> {
    if let Some(&child) = modules[cur].children.get(name) {
        check_module_access(child, from, modules, span)?;
        return Ok(ResolvedTarget::Module(child));
    }
    if let Some(exp) = lookup_module_export(cur, name, from, modules, envs, done, visiting, span)? {
        if let ExportKind::Module(target_mid) = exp.kind {
            return Ok(ResolvedTarget::Module(target_mid));
        }
        return Ok(ResolvedTarget::Item(exp));
    }
    Err(CompileError::new(
        format!("cannot find '{}' in module '{}'", name, module_label(&modules[cur].path)),
        span,
    ))
}

#[allow(clippy::too_many_arguments)]
fn resolve_target(
    segments: &[String],
    span: Span,
    from: usize,
    env: &ModuleEnv,
    modules: &mut Vec<ModuleInfo>,
    envs: &mut Vec<Option<ModuleEnv>>,
    done: &mut Vec<bool>,
    visiting: &mut Vec<usize>,
) -> Result<ResolvedTarget, CompileError> {
    if segments.is_empty() {
        return Err(CompileError::new("empty use path", span));
    }
    let mut i = 0usize;
    let mut cur = from;
    let mut qualified = false;
    while i < segments.len() {
        match segments[i].as_str() {
            "crate" => {
                cur = 0;
                i += 1;
                qualified = true;
            }
            "self" => {
                i += 1;
                qualified = true;
            }
            "super" => {
                let Some(parent) = modules[cur].parent else {
                    return Err(CompileError::new("'super' has no parent module at the crate root", span));
                };
                cur = parent;
                i += 1;
                qualified = true;
            }
            _ => break,
        }
    }
    if i >= segments.len() {
        if qualified {
            return Ok(ResolvedTarget::Module(cur));
        }
        return Err(CompileError::new("use path must name an item or module", span));
    }
    if qualified {
        for seg in &segments[i..segments.len() - 1] {
            if cur != from && !visiting.contains(&cur) && !modules[cur].children.contains_key(seg) {
                ensure_module(cur, modules, envs, done, visiting)?;
            }
            cur = descend_module(cur, seg, from, modules, span)?;
        }
        return resolve_final_in_module(
            cur,
            segments.last().unwrap(),
            from,
            modules,
            envs,
            done,
            visiting,
            span,
        );
    }
    if segments.len() == 1 {
        let name = &segments[0];
        if cur != from && !visiting.contains(&cur) && !modules[cur].children.contains_key(name) {
            ensure_module(cur, modules, envs, done, visiting)?;
        }
        if let Some(&child) = modules[cur].children.get(name) {
            check_module_access(child, from, modules, span)?;
            return Ok(ResolvedTarget::Module(child));
        }
        if let Some(&m) = env.module_names.get(name) {
            if modules[m].path != modules[cur].path {
                check_module_access(m, from, modules, span)?;
            }
            return Ok(ResolvedTarget::Module(m));
        }
        if let Some(exp) = lookup_module_export(cur, name, from, modules, envs, done, visiting, span)? {
            if let ExportKind::Module(target_mid) = exp.kind {
                return Ok(ResolvedTarget::Module(target_mid));
            }
            return Ok(ResolvedTarget::Item(exp));
        }
        return Err(CompileError::new(
            format!("cannot find '{}' in module '{}'", name, module_label(&modules[cur].path)),
            span,
        ));
    }
    let first = &segments[0];
    let Some(first_mod) = resolve_first_module(first, cur, env, modules) else {
        return Err(CompileError::new(format!("unknown module '{}'", first), span));
    };
    check_module_access(first_mod, from, modules, span)?;
    if first_mod != from && !visiting.contains(&first_mod) {
        ensure_module(first_mod, modules, envs, done, visiting)?;
    }
    let mut module = first_mod;
    for seg in &segments[1..segments.len() - 1] {
        if module != from && !visiting.contains(&module) && !modules[module].children.contains_key(seg) {
            ensure_module(module, modules, envs, done, visiting)?;
        }
        module = descend_module(module, seg, from, modules, span)?;
    }
    resolve_final_in_module(
        module,
        segments.last().unwrap(),
        from,
        modules,
        envs,
        done,
        visiting,
        span,
    )
}

fn accessible_exports(
    target_mid: usize,
    from: usize,
    modules: &mut Vec<ModuleInfo>,
    envs: &mut Vec<Option<ModuleEnv>>,
    done: &mut Vec<bool>,
    visiting: &mut Vec<usize>,
    span: Span,
) -> Result<Vec<(String, Export)>, CompileError> {
    if target_mid != from {
        ensure_module(target_mid, modules, envs, done, visiting)?;
    }
    let mut out: HashMap<String, Export> = HashMap::new();
    for (name, info) in &modules[target_mid].items {
        out.insert(
            name.clone(),
            Export { kind: kind_to_export(info.kind), flat_name: info.flat_name.clone(), is_pub: info.is_pub },
        );
    }
    for (name, exp) in &modules[target_mid].exports {
        out.insert(name.clone(), exp.clone());
    }
    for (name, &cid) in &modules[target_mid].children {
        out.insert(
            name.clone(),
            Export { kind: ExportKind::Module(cid), flat_name: String::new(), is_pub: modules[cid].is_pub },
        );
    }
    let allowed_prefix = modules[from].path.starts_with(&modules[target_mid].path);
    let mut list: Vec<(String, Export)> = out
        .into_iter()
        .filter(|(_, exp)| exp.is_pub || allowed_prefix || target_mid == from)
        .collect();
    list.sort_by(|a, b| a.0.cmp(&b.0));
    let _ = span;
    Ok(list)
}

// --------------------------------------------------------------- AST rewriting

struct RewriteCtx<'a> {
    env: &'a ModuleEnv,
    modules: &'a [ModuleInfo],
    current: usize,
    type_shadow: HashSet<String>,
    scopes: Vec<HashSet<String>>,
    next_id: NodeId,
    errors: Vec<CompileError>,
}

impl<'a> RewriteCtx<'a> {
    fn current_module_path(&self) -> Vec<String> {
        self.modules[self.current].path.clone()
    }
    fn fresh_id(&mut self) -> NodeId {
        let id = self.next_id;
        self.next_id += 1;
        id
    }
    fn is_bound(&self, name: &str) -> bool {
        self.scopes.iter().any(|s| s.contains(name))
    }
    fn bind(&mut self, name: String) {
        if let Some(scope) = self.scopes.last_mut() {
            scope.insert(name);
        }
    }
    fn rewrite_type(&mut self, te: &TypeExpr) -> TypeExpr {
        let span = te.span;
        let kind = match &te.kind {
            TypeExprKind::Named(name, args) => {
                let name = if self.type_shadow.contains(name) {
                    name.clone()
                } else {
                    self.env.type_names.get(name).cloned().unwrap_or_else(|| name.clone())
                };
                TypeExprKind::Named(name, args.iter().map(|a| self.rewrite_type(a)).collect())
            }
            TypeExprKind::Ref(m, inner) => TypeExprKind::Ref(*m, Box::new(self.rewrite_type(inner))),
            TypeExprKind::Ptr(m, inner) => TypeExprKind::Ptr(*m, Box::new(self.rewrite_type(inner))),
            TypeExprKind::Slice(inner) => TypeExprKind::Slice(Box::new(self.rewrite_type(inner))),
            TypeExprKind::Array(inner, len) => {
                let inner = self.rewrite_type(inner);
                let len = self.rewrite_expr(len);
                TypeExprKind::Array(Box::new(inner), Box::new(len))
            }
            TypeExprKind::Fn { params, ret } => TypeExprKind::Fn {
                params: params.iter().map(|p| self.rewrite_type(p)).collect(),
                ret: Box::new(self.rewrite_type(ret)),
            },
        };
        TypeExpr { kind, span }
    }
    fn rewrite_bounds(&self, bounds: &[Vec<String>]) -> Vec<Vec<String>> {
        bounds
            .iter()
            .map(|bs| {
                bs.iter()
                    .map(|b| self.env.type_names.get(b).cloned().unwrap_or_else(|| b.clone()))
                    .collect()
            })
            .collect()
    }
    fn module_alias(&self, name: &str) -> Option<usize> {
        match name {
            "crate" => return Some(0),
            "self" => return Some(self.current),
            "super" => return self.modules[self.current].parent,
            _ => {}
        }
        if let Some(&m) = self.env.module_names.get(name) {
            return Some(m);
        }
        if self.current != 0 {
            if let Some(&m) = self.modules[0].children.get(name) {
                return Some(m);
            }
        }
        None
    }
    fn resolve_module_segments(&self, segs: &[String], span: Span) -> Result<Option<usize>, CompileError> {
        if segs.is_empty() {
            return Ok(None);
        }
        let Some(mut cur) = self.module_alias(&segs[0]) else {
            return Ok(None);
        };
        for seg in &segs[1..] {
            let child = if let Some(&child) = self.modules[cur].children.get(seg) {
                if !self.modules[child].is_pub
                    && !self.modules[self.current].path.starts_with(&self.modules[cur].path)
                {
                    return Err(CompileError::new(
                        format!("module '{}' is private", module_label(&self.modules[child].path)),
                        span,
                    ));
                }
                child
            } else if let Some(exp) = self.modules[cur].exports.get(seg) {
                if let ExportKind::Module(child) = exp.kind {
                    if !exp.is_pub && !self.modules[self.current].path.starts_with(&self.modules[cur].path) {
                        return Err(CompileError::new(
                            format!("module '{}' is private", module_label(&self.modules[child].path)),
                            span,
                        ));
                    }
                    child
                } else {
                    return Ok(None);
                }
            } else {
                return Ok(None);
            };
            cur = child;
        }
        Ok(Some(cur))
    }
    fn lookup_export_in(&self, target: usize, item: &str, span: Span) -> Result<Export, CompileError> {
        let Some(exp) = self.modules[target].exports.get(item).cloned() else {
            return Err(CompileError::new(
                format!("cannot find '{}' in module '{}'", item, module_label(&self.modules[target].path)),
                span,
            ));
        };
        if !exp.is_pub && !self.modules[self.current].path.starts_with(&self.modules[target].path) {
            return Err(CompileError::new(
                format!(
                    "item '{}' in module '{}' is private",
                    item,
                    module_label(&self.modules[target].path)
                ),
                span,
            ));
        }
        Ok(exp)
    }
    fn module_item_expr(
        &mut self,
        source: &str,
        variant: &str,
        exp: Export,
        type_args: &[TypeExpr],
        args: Option<&Vec<Expr>>,
        fields: Option<&Vec<(String, Expr)>>,
        span: Span,
    ) -> ExprKind {
        match exp.kind {
            ExportKind::Fn => {
                if fields.is_some() {
                    self.errors.push(CompileError::new(
                        format!("cannot call module function '{}' with named fields", variant),
                        span,
                    ));
                    return ExprKind::Var("__module_error__".to_string());
                }
                let type_args = self.rewrite_type_args(type_args);
                let call_args = match args {
                    Some(args) => args.iter().map(|a| self.rewrite_expr(a)).collect(),
                    None => Vec::new(),
                };
                ExprKind::Call { name: exp.flat_name, type_args, args: call_args }
            }
            ExportKind::Const => {
                if args.is_some() || fields.is_some() {
                    self.errors.push(CompileError::new(
                        format!("module constant '{}' is not callable", variant),
                        span,
                    ));
                    return ExprKind::Var("__module_error__".to_string());
                }
                ExprKind::Var(exp.flat_name)
            }
            ExportKind::Struct => {
                if let Some(fields) = fields {
                    let type_args = self.rewrite_type_args(type_args);
                    let fields = fields.iter().map(|(n, v)| (n.clone(), self.rewrite_expr(v))).collect();
                    return ExprKind::StructLit { name: exp.flat_name, type_args, fields };
                }
                self.errors.push(CompileError::new(
                    format!("qualified struct path '{}::{}' requires a struct literal or use import", source, variant),
                    span,
                ));
                ExprKind::Var("__module_error__".to_string())
            }
            ExportKind::Enum | ExportKind::Trait => {
                self.errors.push(CompileError::new(
                    format!(
                        "qualified type path '{}::{}' is not supported in expressions; import '{}' with use",
                        source, variant, variant
                    ),
                    span,
                ));
                ExprKind::Var("__module_error__".to_string())
            }
            ExportKind::Module(_) => {
                self.errors.push(CompileError::new(
                    format!(
                        "module path '{}::{}' is not an expression; import nested items with use",
                        source, variant
                    ),
                    span,
                ));
                ExprKind::Var("__module_error__".to_string())
            }
        }
    }
    fn rewrite_block(&mut self, b: &Block) -> Block {
        self.scopes.push(HashSet::new());
        let stmts = b.stmts.iter().map(|s| self.rewrite_stmt(s)).collect();
        let tail = b.tail.as_ref().map(|e| Box::new(self.rewrite_expr(e)));
        self.scopes.pop();
        Block { stmts, tail, span: b.span }
    }
    fn rewrite_stmt(&mut self, s: &Stmt) -> Stmt {
        let kind = match &s.kind {
            StmtKind::Let { name, mutable, ty, init } => {
                let ty = ty.as_ref().map(|t| self.rewrite_type(t));
                let init = self.rewrite_expr(init);
                self.bind(name.clone());
                StmtKind::Let { name: name.clone(), mutable: *mutable, ty, init }
            }
            StmtKind::Expr(e) => StmtKind::Expr(self.rewrite_expr(e)),
        };
        Stmt { id: self.fresh_id(), kind, span: s.span }
    }
    fn rewrite_type_args(&mut self, args: &[TypeExpr]) -> Vec<TypeExpr> {
        args.iter().map(|a| self.rewrite_type(a)).collect()
    }
    fn rewrite_type_path(&mut self, name: &str, span: Span) -> String {
        if self.type_shadow.contains(name) {
            return name.to_string();
        }
        if let Some(flat) = self.env.type_names.get(name) {
            return flat.clone();
        }
        if name.contains("::") {
            let segs: Vec<String> = name.split("::").map(str::to_string).collect();
            for k in (1..segs.len()).rev() {
                match self.resolve_module_segments(&segs[..k], span) {
                    Ok(Some(target)) => {
                        if segs.len() - k != 1 {
                            self.errors.push(CompileError::new(
                                format!("nested type path '{}' is not supported; import the type with use", name),
                                span,
                            ));
                            return name.to_string();
                        }
                        match self.lookup_export_in(target, &segs[k], span) {
                            Ok(exp) => match exp.kind {
                                ExportKind::Struct | ExportKind::Enum | ExportKind::Trait => return exp.flat_name,
                                _ => {
                                    self.errors.push(CompileError::new(
                                        format!("module item '{}' is not a type", segs[k]),
                                        span,
                                    ));
                                    return name.to_string();
                                }
                            },
                            Err(err) => {
                                self.errors.push(err);
                                return name.to_string();
                            }
                        }
                    }
                    Ok(None) => {}
                    Err(err) => {
                        self.errors.push(err);
                        return name.to_string();
                    }
                }
            }
        }
        name.to_string()
    }
    fn rewrite_pattern(&mut self, p: &Pattern) -> Pattern {
        match p {
            Pattern::Wildcard { span } => Pattern::Wildcard { span: *span },
            Pattern::Binding { name, span } => Pattern::Binding { name: name.clone(), span: *span },
            Pattern::Bool { value, span } => Pattern::Bool { value: *value, span: *span },
            Pattern::Int { value, span } => Pattern::Int { value: *value, span: *span },
            Pattern::Unit { span } => Pattern::Unit { span: *span },
            Pattern::Path { enum_name, type_args, variant, fields, span } => {
                let enum_name = enum_name.as_ref().map(|n| self.rewrite_type_path(n, *span));
                let type_args = self.rewrite_type_args(type_args);
                let fields = match fields {
                    PatternFields::Unit => PatternFields::Unit,
                    PatternFields::Tuple(ps) => PatternFields::Tuple(ps.iter().map(|x| self.rewrite_pattern(x)).collect()),
                    PatternFields::Named(fs) => PatternFields::Named(
                        fs.iter().map(|(n, x)| (n.clone(), self.rewrite_pattern(x))).collect(),
                    ),
                };
                Pattern::Path { enum_name, type_args, variant: variant.clone(), fields, span: *span }
            }
        }
    }
    fn rewrite_expr(&mut self, e: &Expr) -> Expr {
        let span = e.span;
        let kind = match &e.kind {
            ExprKind::Int(v, s) => ExprKind::Int(*v, s.clone()),
            ExprKind::Float(v, s) => ExprKind::Float(*v, s.clone()),
            ExprKind::Bool(v) => ExprKind::Bool(*v),
            ExprKind::Str(s) => ExprKind::Str(s.clone()),
            ExprKind::Var(name) => {
                if self.is_bound(name) {
                    ExprKind::Var(name.clone())
                } else if let Some(flat) = self.env.value_names.get(name) {
                    ExprKind::Var(flat.clone())
                } else {
                    ExprKind::Var(name.clone())
                }
            }
            ExprKind::Unary { op, expr } => ExprKind::Unary { op: *op, expr: Box::new(self.rewrite_expr(expr)) },
            ExprKind::Binary { op, lhs, rhs } => ExprKind::Binary {
                op: *op,
                lhs: Box::new(self.rewrite_expr(lhs)),
                rhs: Box::new(self.rewrite_expr(rhs)),
            },
            ExprKind::Assign { op, lhs, rhs } => ExprKind::Assign {
                op: *op,
                lhs: Box::new(self.rewrite_expr(lhs)),
                rhs: Box::new(self.rewrite_expr(rhs)),
            },
            ExprKind::Cast { expr, ty } => ExprKind::Cast {
                expr: Box::new(self.rewrite_expr(expr)),
                ty: self.rewrite_type(ty),
            },
            ExprKind::Call { name, type_args, args } => {
                let name = if self.is_bound(name) {
                    name.clone()
                } else {
                    self.env.value_names.get(name).cloned().unwrap_or_else(|| name.clone())
                };
                let type_args = self.rewrite_type_args(type_args);
                let args = args.iter().map(|a| self.rewrite_expr(a)).collect();
                ExprKind::Call { name, type_args, args }
            }
            ExprKind::CallValue { callee, args } => ExprKind::CallValue {
                callee: Box::new(self.rewrite_expr(callee)),
                args: args.iter().map(|a| self.rewrite_expr(a)).collect(),
            },
            ExprKind::Closure { is_move, params, ret, body } => {
                self.scopes.push(HashSet::new());
                for p in params {
                    self.bind(p.name.clone());
                }
                let body = self.rewrite_block(body);
                self.scopes.pop();
                ExprKind::Closure {
                    is_move: *is_move,
                    params: params
                        .iter()
                        .map(|p| ClosureParam {
                            name: p.name.clone(),
                            ty: p.ty.as_ref().map(|t| self.rewrite_type(t)),
                            span: p.span,
                        })
                        .collect(),
                    ret: ret.as_ref().map(|t| self.rewrite_type(t)),
                    body,
                }
            }
            ExprKind::MethodCall { receiver, name, type_args, args } => {
                let receiver = Box::new(self.rewrite_expr(receiver));
                let type_args = self.rewrite_type_args(type_args);
                let args = args.iter().map(|a| self.rewrite_expr(a)).collect();
                ExprKind::MethodCall { receiver, name: name.clone(), type_args, args }
            }
            ExprKind::GpuCall { name, type_args, args } => {
                let type_args = self.rewrite_type_args(type_args);
                let args = args.iter().map(|a| self.rewrite_expr(a)).collect();
                ExprKind::GpuCall { name: name.clone(), type_args, args }
            }
            ExprKind::SchedCall { name, type_args, args } => {
                let type_args = self.rewrite_type_args(type_args);
                let args = args.iter().map(|a| self.rewrite_expr(a)).collect();
                ExprKind::SchedCall { name: name.clone(), type_args, args }
            }
            ExprKind::Field { base, name } => {
                ExprKind::Field { base: Box::new(self.rewrite_expr(base)), name: name.clone() }
            }
            ExprKind::Index { base, index } => ExprKind::Index {
                base: Box::new(self.rewrite_expr(base)),
                index: Box::new(self.rewrite_expr(index)),
            },
            ExprKind::StructLit { name, type_args, fields } => {
                let name = self.env.type_names.get(name).cloned().unwrap_or_else(|| name.clone());
                let type_args = self.rewrite_type_args(type_args);
                let fields = fields
                    .iter()
                    .map(|(n, v)| (n.clone(), self.rewrite_expr(v)))
                    .collect();
                ExprKind::StructLit { name, type_args, fields }
            }
            ExprKind::EnumPath { enum_name, type_args, variant } => {
                self.rewrite_enum_expr(enum_name, type_args, variant, None, None, span)
            }
            ExprKind::EnumTupleLit { enum_name, type_args, variant, args } => {
                self.rewrite_enum_expr(enum_name, type_args, variant, Some(args), None, span)
            }
            ExprKind::EnumNamedLit { enum_name, type_args, variant, fields } => {
                self.rewrite_enum_expr(enum_name, type_args, variant, None, Some(fields), span)
            }
            ExprKind::Match { scrutinee, arms } => {
                let scrutinee = Box::new(self.rewrite_expr(scrutinee));
                let mut out_arms = Vec::new();
                for arm in arms {
                    self.scopes.push(HashSet::new());
                    let pattern = self.rewrite_pattern(&arm.pattern);
                    collect_pattern_bindings(&arm.pattern, &mut |name| self.bind(name.to_string()));
                    let guard = arm.guard.as_ref().map(|g| self.rewrite_expr(g));
                    let body = self.rewrite_expr(&arm.body);
                    self.scopes.pop();
                    out_arms.push(MatchArm { pattern, guard, body, span: arm.span });
                }
                ExprKind::Match { scrutinee, arms: out_arms }
            }
            ExprKind::ArrayLit(elems) => {
                ExprKind::ArrayLit(elems.iter().map(|x| self.rewrite_expr(x)).collect())
            }
            ExprKind::ArrayRepeat(v, n) => ExprKind::ArrayRepeat(
                Box::new(self.rewrite_expr(v)),
                Box::new(self.rewrite_expr(n)),
            ),
            ExprKind::Block(b) => ExprKind::Block(self.rewrite_block(b)),
            ExprKind::If { cond, then_block, else_branch } => {
                let cond = Box::new(self.rewrite_expr(cond));
                let then_block = self.rewrite_block(then_block);
                let else_branch = else_branch.as_ref().map(|b| Box::new(self.rewrite_expr(b)));
                ExprKind::If { cond, then_block, else_branch }
            }
            ExprKind::While { cond, body } => {
                let cond = Box::new(self.rewrite_expr(cond));
                let body = self.rewrite_block(body);
                ExprKind::While { cond, body }
            }
            ExprKind::For { var, start, end, body } => {
                let start = Box::new(self.rewrite_expr(start));
                let end = Box::new(self.rewrite_expr(end));
                self.scopes.push(HashSet::new());
                self.bind(var.clone());
                let body = self.rewrite_block(body);
                self.scopes.pop();
                ExprKind::For { var: var.clone(), start, end, body }
            }
            ExprKind::Loop { body } => ExprKind::Loop { body: self.rewrite_block(body) },
            ExprKind::Unsafe(b) => ExprKind::Unsafe(self.rewrite_block(b)),
            ExprKind::Return(v) => ExprKind::Return(v.as_ref().map(|x| Box::new(self.rewrite_expr(x)))),
            ExprKind::Break => ExprKind::Break,
            ExprKind::Continue => ExprKind::Continue,
            ExprKind::Spawn(inner) => ExprKind::Spawn(Box::new(self.rewrite_expr(inner))),
            ExprKind::Try(inner) => ExprKind::Try(Box::new(self.rewrite_expr(inner))),
        };
        Expr { id: self.fresh_id(), kind, span }
    }
    fn rewrite_enum_expr(
        &mut self,
        enum_name: &str,
        type_args: &[TypeExpr],
        variant: &str,
        args: Option<&Vec<Expr>>,
        fields: Option<&Vec<(String, Expr)>>,
        span: Span,
    ) -> ExprKind {
        let is_type = self.type_shadow.contains(enum_name) || self.env.type_names.contains_key(enum_name);
        if is_type {
            let mapped = if self.type_shadow.contains(enum_name) {
                enum_name.to_string()
            } else {
                self.env.type_names.get(enum_name).cloned().unwrap_or_else(|| enum_name.to_string())
            };
            let type_args = self.rewrite_type_args(type_args);
            return match (args, fields) {
                (Some(args), _) => ExprKind::EnumTupleLit {
                    enum_name: mapped,
                    type_args,
                    variant: variant.to_string(),
                    args: args.iter().map(|a| self.rewrite_expr(a)).collect(),
                },
                (_, Some(fields)) => ExprKind::EnumNamedLit {
                    enum_name: mapped,
                    type_args,
                    variant: variant.to_string(),
                    fields: fields.iter().map(|(n, v)| (n.clone(), self.rewrite_expr(v))).collect(),
                },
                _ => ExprKind::EnumPath { enum_name: mapped, type_args, variant: variant.to_string() },
            };
        }
        let mut mapped_enum_name: Option<String> = None;
        if enum_name.contains("::") {
            let segs: Vec<String> = enum_name.split("::").map(str::to_string).collect();
            match self.resolve_module_segments(&segs, span) {
                Ok(Some(target)) => {
                    let exp = match self.lookup_export_in(target, variant, span) {
                        Ok(e) => e,
                        Err(err) => {
                            self.errors.push(err);
                            return ExprKind::Var("__module_error__".to_string());
                        }
                    };
                    return self.module_item_expr(enum_name, variant, exp, type_args, args, fields, span);
                }
                Ok(None) => {}
                Err(err) => {
                    self.errors.push(err);
                    return ExprKind::Var("__module_error__".to_string());
                }
            }
            let mut found = false;
            for k in (1..segs.len()).rev() {
                match self.resolve_module_segments(&segs[..k], span) {
                    Ok(Some(target)) => {
                        if segs.len() - k != 1 {
                            self.errors.push(CompileError::new(
                                format!("nested type path '{}' is not supported; import the type with use", enum_name),
                                span,
                            ));
                            return ExprKind::Var("__module_error__".to_string());
                        }
                        let type_name = &segs[k];
                        let exp = match self.lookup_export_in(target, type_name, span) {
                            Ok(e) => e,
                            Err(err) => {
                                self.errors.push(err);
                                return ExprKind::Var("__module_error__".to_string());
                            }
                        };
                        match exp.kind {
                            ExportKind::Struct | ExportKind::Enum | ExportKind::Trait => {
                                mapped_enum_name = Some(exp.flat_name);
                                found = true;
                            }
                            _ => {
                                self.errors.push(CompileError::new(
                                    format!("module item '{}' is not a type", type_name),
                                    span,
                                ));
                                return ExprKind::Var("__module_error__".to_string());
                            }
                        }
                        break;
                    }
                    Ok(None) => {}
                    Err(err) => {
                        self.errors.push(err);
                        return ExprKind::Var("__module_error__".to_string());
                    }
                }
            }
            if !found {
                mapped_enum_name = Some(enum_name.to_string());
            }
        } else if let Some(target) = self.module_alias(enum_name) {
            let exp = match self.lookup_export_in(target, variant, span) {
                Ok(e) => e,
                Err(err) => {
                    self.errors.push(err);
                    return ExprKind::Var("__module_error__".to_string());
                }
            };
            return self.module_item_expr(enum_name, variant, exp, type_args, args, fields, span);
        }
        // Type path (local, imported or module-qualified).
        let type_args = self.rewrite_type_args(type_args);
        let out_name = mapped_enum_name.unwrap_or_else(|| enum_name.to_string());
        match (args, fields) {
            (Some(args), _) => ExprKind::EnumTupleLit {
                enum_name: out_name,
                type_args,
                variant: variant.to_string(),
                args: args.iter().map(|a| self.rewrite_expr(a)).collect(),
            },
            (_, Some(fields)) => ExprKind::EnumNamedLit {
                enum_name: out_name,
                type_args,
                variant: variant.to_string(),
                fields: fields.iter().map(|(n, v)| (n.clone(), self.rewrite_expr(v))).collect(),
            },
            _ => ExprKind::EnumPath { enum_name: out_name, type_args, variant: variant.to_string() },
        }
    }
}

fn collect_pattern_bindings(p: &Pattern, f: &mut impl FnMut(&str)) {
    match p {
        Pattern::Binding { name, .. } => f(name),
        Pattern::Unit { .. } | Pattern::Wildcard { .. } | Pattern::Bool { .. } | Pattern::Int { .. } => {}
        Pattern::Path { fields, .. } => match fields {
            PatternFields::Unit => {}
            PatternFields::Tuple(ps) => {
                for p in ps {
                    collect_pattern_bindings(p, f);
                }
            }
            PatternFields::Named(fs) => {
                for (_, p) in fs {
                    collect_pattern_bindings(p, f);
                }
            }
        },
    }
}

fn rewrite_fn(f: &FnDecl, ctx: &mut RewriteCtx) -> Result<FnDecl, CompileError> {
    let is_pub = f.is_pub;
    let module_path = ctx.current_module_path();
    let name = f.name.clone();
    let type_bounds = ctx.rewrite_bounds(&f.type_bounds);
    let saved_shadow = ctx.type_shadow.clone();
    let saved_scopes = std::mem::take(&mut ctx.scopes);
    for tp in &f.type_params {
        ctx.type_shadow.insert(tp.clone());
    }
    ctx.scopes.push(HashSet::new());
    for p in &f.params {
        ctx.bind(p.name.clone());
    }
    let params = f
        .params
        .iter()
        .map(|p| Param { name: p.name.clone(), ty: ctx.rewrite_type(&p.ty), span: p.span })
        .collect();
    let ret = f.ret.as_ref().map(|t| ctx.rewrite_type(t));
    let body = ctx.rewrite_block(&f.body);
    ctx.type_shadow = saved_shadow;
    ctx.scopes = saved_scopes;
    Ok(FnDecl { name, is_pub, is_async: f.is_async, module_path, type_params: f.type_params.clone(), type_bounds, params, ret, body, span: f.span })
}

fn rewrite_item(
    item: Item,
    ctx: &mut RewriteCtx,
    module_path_nonempty: bool,
) -> Result<Item, CompileError> {
    match item {
        Item::Fn(f) => {
            let mut f = f;
            f.name = ctx.env.value_names.get(&f.name).cloned().unwrap_or(f.name);
            Ok(Item::Fn(rewrite_fn(&f, ctx)?))
        }
        Item::ComptimeFn(f) => {
            let mut f = f;
            f.name = ctx.env.value_names.get(&f.name).cloned().unwrap_or(f.name);
            Ok(Item::ComptimeFn(rewrite_fn(&f, ctx)?))
        }
        Item::GpuFn(f) => {
            let mut f = f;
            f.name = ctx.env.value_names.get(&f.name).cloned().unwrap_or(f.name);
            Ok(Item::GpuFn(rewrite_fn(&f, ctx)?))
        }
        Item::Struct(s) => {
            let name = ctx.env.type_names.get(&s.name).cloned().unwrap_or(s.name);
            let saved_shadow = ctx.type_shadow.clone();
            let saved_scopes = std::mem::take(&mut ctx.scopes);
            for tp in &s.type_params {
                ctx.type_shadow.insert(tp.clone());
            }
            let fields = s
                .fields
                .iter()
                .map(|f| FieldDecl { name: f.name.clone(), ty: ctx.rewrite_type(&f.ty), is_pub: f.is_pub, span: f.span })
                .collect();
            ctx.type_shadow = saved_shadow;
            ctx.scopes = saved_scopes;
            let module_path = ctx.current_module_path();
            Ok(Item::Struct(StructDecl { name, is_pub: s.is_pub, module_path, type_params: s.type_params, fields, span: s.span }))
        }
        Item::Enum(e) => {
            let name = ctx.env.type_names.get(&e.name).cloned().unwrap_or(e.name);
            let saved_shadow = ctx.type_shadow.clone();
            let saved_scopes = std::mem::take(&mut ctx.scopes);
            for tp in &e.type_params {
                ctx.type_shadow.insert(tp.clone());
            }
            let mut variants = Vec::new();
            for v in e.variants {
                let payload = match v.payload {
                    VariantPayloadDecl::Unit => VariantPayloadDecl::Unit,
                    VariantPayloadDecl::Tuple(tys) => {
                        VariantPayloadDecl::Tuple(tys.iter().map(|t| ctx.rewrite_type(t)).collect())
                    }
                    VariantPayloadDecl::Named(fs) => VariantPayloadDecl::Named(
                        fs.iter()
                            .map(|f| FieldDecl { name: f.name.clone(), ty: ctx.rewrite_type(&f.ty), is_pub: f.is_pub, span: f.span })
                            .collect(),
                    ),
                };
                variants.push(EnumVariantDecl { name: v.name, payload, span: v.span });
            }
            ctx.type_shadow = saved_shadow;
            ctx.scopes = saved_scopes;
            let module_path = ctx.current_module_path();
            Ok(Item::Enum(EnumDecl { name, is_pub: e.is_pub, module_path, type_params: e.type_params, variants, span: e.span }))
        }
        Item::Impl(im) => {
            let trait_name = im.trait_name.map(|t| ctx.env.type_names.get(&t).cloned().unwrap_or(t));
            let type_bounds = ctx.rewrite_bounds(&im.type_bounds);
            let saved_shadow = ctx.type_shadow.clone();
            for tp in &im.type_params {
                ctx.type_shadow.insert(tp.clone());
            }
            let target = ctx.rewrite_type(&im.target);
            let mut methods = Vec::new();
            for m in &im.methods {
                let method_shadow = ctx.type_shadow.clone();
                let mut m2 = m.clone();
                for tp in &m.type_params {
                    ctx.type_shadow.insert(tp.clone());
                }
                m2 = rewrite_fn(&m2, ctx)?;
                ctx.type_shadow = method_shadow;
                methods.push(m2);
            }
            ctx.type_shadow = saved_shadow;
            Ok(Item::Impl(ImplDecl {
                is_pub: im.is_pub,
                type_params: im.type_params,
                type_bounds,
                trait_name,
                target,
                methods,
                span: im.span,
            }))
        }
        Item::Trait(t) => {
            let name = ctx.env.type_names.get(&t.name).cloned().unwrap_or(t.name);
            let saved_shadow = ctx.type_shadow.clone();
            for tp in &t.type_params {
                ctx.type_shadow.insert(tp.clone());
            }
            let mut methods = Vec::new();
            for m in t.methods {
                let method_shadow = ctx.type_shadow.clone();
                for tp in &m.decl.type_params {
                    ctx.type_shadow.insert(tp.clone());
                }
                let decl = rewrite_fn(&m.decl, ctx)?;
                ctx.type_shadow = method_shadow;
                methods.push(TraitMethodDecl { decl, has_default: m.has_default });
            }
            ctx.type_shadow = saved_shadow;
            let module_path = ctx.current_module_path();
            Ok(Item::Trait(TraitDecl { name, is_pub: t.is_pub, module_path, type_params: t.type_params, methods, span: t.span }))
        }
        Item::Const(c) => {
            let name = ctx.env.value_names.get(&c.name).cloned().unwrap_or(c.name);
            let ty = ctx.rewrite_type(&c.ty);
            let saved_scopes = std::mem::take(&mut ctx.scopes);
            let value = ctx.rewrite_expr(&c.value);
            ctx.scopes = saved_scopes;
            Ok(Item::Const(ConstDecl { name, is_pub: c.is_pub, ty, value, span: c.span }))
        }
        Item::ExternFn(e) => {
            if module_path_nonempty {
                return Err(CompileError::new("extern \"C\" declarations must be at the crate root", e.span));
            }
            let params = e
                .params
                .iter()
                .map(|p| Param { name: p.name.clone(), ty: ctx.rewrite_type(&p.ty), span: p.span })
                .collect();
            let ret = e.ret.as_ref().map(|t| ctx.rewrite_type(t));
            Ok(Item::ExternFn(ExternFnDecl { name: e.name, is_pub: e.is_pub, params, ret, span: e.span }))
        }
        Item::Mod(_) | Item::Use(_) => unreachable!("modules and uses are removed before rewriting"),
    }
}

fn rewrite_all(modules: &mut Vec<ModuleInfo>, envs: &[ModuleEnv]) -> Result<Vec<Item>, CompileError> {
    let mut all_items: Vec<Vec<Item>> = modules
        .iter_mut()
        .map(|m| std::mem::take(&mut m.item_order))
        .collect();
    let module_paths: Vec<Vec<String>> = modules.iter().map(|m| m.path.clone()).collect();
    let modules_ref: &[ModuleInfo] = modules;
    let mut out = Vec::new();
    let mut next_id: NodeId = 1;
    for mid in 0..modules_ref.len() {
        let mut ctx = RewriteCtx {
            env: &envs[mid],
            modules: modules_ref,
            current: mid,
            type_shadow: HashSet::new(),
            scopes: Vec::new(),
            next_id,
            errors: Vec::new(),
        };
        for item in all_items[mid].drain(..) {
            let rewritten = rewrite_item(item, &mut ctx, !module_paths[mid].is_empty())?;
            out.push(rewritten);
        }
        if let Some(err) = ctx.errors.into_iter().next() {
            return Err(err);
        }
        next_id = ctx.next_id;
    }
    Ok(out)
}

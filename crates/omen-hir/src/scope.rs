//! Module scopes, and lookup of possibly qualified names.

use crate::hir::{Definition, ModuleId, Scope, Symbol, SymbolId, SymbolKind};
use crate::loader::LoadedModule;
use crate::prelude::renamed;
use crate::prelude::{Builtin, BuiltinKind, absent_hint};
use omen_diag::{Code, Diagnostic, Edit, Fix, SourceFile, SourceMap, Span, closest};
use omen_syntax::ast::{Ident, ItemKind, Path};
use std::collections::BTreeMap;

/// State shared while lowering every module.
pub(crate) struct Context<'a> {
    pub modules: &'a [LoadedModule],
    pub sources: &'a SourceMap,
    pub symbols: Vec<Symbol>,
    /// Start of each symbol's item, where `pub` would go.
    item_starts: Vec<usize>,
    scopes: Vec<BTreeMap<String, Named>>,
    pub diagnostics: Vec<Diagnostic>,
}

#[derive(Clone, Copy)]
struct Named {
    what: What,
    span: Span,
}

#[derive(Clone, Copy)]
enum What {
    Symbol(SymbolId),
    /// An import alias. `None` when the import failed.
    Module(Option<usize>),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Found {
    Symbol(SymbolId),
    Builtin(Builtin),
}

/// What a position accepts. Drives suggestions and wrong-kind messages.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Want {
    Value,
    Type,
    /// The suffix of a number.
    Unit,
    Policy,
    Hook,
    Constructor,
    Struct,
    Enum,
    Function,
}

impl Want {
    fn describe(self) -> &'static str {
        match self {
            Want::Value => "a value",
            Want::Type => "a type",
            Want::Unit => "a unit",
            Want::Policy => "a policy",
            Want::Hook => "a data hook",
            Want::Constructor => "a constructor",
            Want::Struct => "a struct",
            Want::Enum => "an enum",
            Want::Function => "a function",
        }
    }

    fn accepts_symbol(self, kind: SymbolKind) -> bool {
        match self {
            Want::Value => true,
            Want::Type => kind.is_type(),
            // An alias may expand to a unit. The type checker decides.
            Want::Unit => matches!(kind, SymbolKind::Unit | SymbolKind::Alias),
            Want::Policy => kind == SymbolKind::Policy,
            Want::Hook => kind == SymbolKind::Data,
            Want::Constructor => kind == SymbolKind::Variant,
            Want::Struct => kind == SymbolKind::Struct,
            Want::Enum => kind == SymbolKind::Enum,
            Want::Function => kind == SymbolKind::Fn,
        }
    }

    fn accepts_builtin(self, builtin: Builtin) -> bool {
        match self {
            Want::Value => true,
            Want::Type => builtin.is_type(),
            Want::Unit => builtin.kind() == BuiltinKind::Unit,
            Want::Constructor => matches!(builtin.kind(), BuiltinKind::Constructor { .. }),
            Want::Policy | Want::Hook | Want::Struct | Want::Enum | Want::Function => false,
        }
    }
}

impl<'a> Context<'a> {
    /// Declares every module's names. Returns the symbols each item
    /// declares, by module and item index.
    pub fn declare(
        modules: &'a [LoadedModule],
        sources: &'a SourceMap,
    ) -> (Self, Vec<Vec<Vec<SymbolId>>>) {
        let mut cx = Context {
            modules,
            sources,
            symbols: Vec::new(),
            item_starts: Vec::new(),
            scopes: Vec::new(),
            diagnostics: Vec::new(),
        };
        let mut items = Vec::new();
        for (index, module) in modules.iter().enumerate() {
            cx.scopes.push(BTreeMap::new());
            let mut imports = module.imports.iter();
            let mut symbols = Vec::new();
            for item in &module.tree.items {
                let (name, kind) = match &item.kind {
                    ItemKind::Import { alias, .. } => {
                        let target = imports.next().and_then(|i| i.target);
                        cx.bind(index, alias, What::Module(target));
                        symbols.push(Vec::new());
                        continue;
                    }
                    ItemKind::Group { lets, .. } => {
                        let ids = lets.iter().map(|l| {
                            cx.symbol(index, &l.name, SymbolKind::Const, l.public, l.span.start)
                        });
                        symbols.push(ids.collect());
                        continue;
                    }
                    ItemKind::Sensor { name, .. } => (name, SymbolKind::Sensor),
                    ItemKind::Credal { name, .. } => (name, SymbolKind::Credal),
                    ItemKind::Data { name, .. } => (name, SymbolKind::Data),
                    ItemKind::Let { name, .. } => (name, SymbolKind::Const),
                    ItemKind::Type { name, .. } => (name, SymbolKind::Alias),
                    ItemKind::Unit { name, .. } => (name, SymbolKind::Unit),
                    ItemKind::Struct { name, .. } => (name, SymbolKind::Struct),
                    ItemKind::Enum { name, .. } => (name, SymbolKind::Enum),
                    ItemKind::Fn(f) => (&f.name, SymbolKind::Fn),
                    ItemKind::Policy { name, .. } => (name, SymbolKind::Policy),
                    ItemKind::Provide { .. }
                    | ItemKind::Report { .. }
                    | ItemKind::Xray { .. }
                    | ItemKind::Check { .. }
                    | ItemKind::Require { .. }
                    | ItemKind::Reject { .. } => {
                        symbols.push(Vec::new());
                        continue;
                    }
                };
                let id = cx.symbol(index, name, kind, item.public, item.span.start);
                symbols.push(vec![id]);
                if let ItemKind::Enum { variants, .. } = &item.kind {
                    let start = item.span.start;
                    let mut ids = Vec::new();
                    for (order, variant) in variants.iter().enumerate() {
                        let kind = SymbolKind::Variant;
                        let variant = cx.symbol(index, &variant.name, kind, item.public, start);
                        cx.symbols[variant.0 as usize].def = Definition::Variant {
                            parent: id,
                            index: order as u32,
                            args: Vec::new(),
                        };
                        ids.push(variant);
                    }
                    cx.symbols[id.0 as usize].def = Definition::Enum { variants: ids };
                }
            }
            items.push(symbols);
        }
        (cx, items)
    }

    fn symbol(
        &mut self,
        module: usize,
        name: &Ident,
        kind: SymbolKind,
        public: bool,
        start: usize,
    ) -> SymbolId {
        let id = SymbolId(self.symbols.len() as u32);
        self.symbols.push(Symbol {
            id: format!("{}.{}", self.modules[module].name, name.name),
            name: name.name.clone(),
            module: ModuleId(module as u32),
            public,
            span: name.span,
            def: Definition::Pending(kind),
            scope: Scope::default(),
        });
        self.item_starts.push(start);
        self.bind(module, name, What::Symbol(id));
        id
    }

    fn bind(&mut self, module: usize, name: &Ident, what: What) {
        if let Some(first) = self.scopes[module].get(&name.name) {
            let first = first.span;
            self.duplicate(module, name, first, "this module");
        } else {
            self.scopes[module].insert(name.name.clone(), Named { what, span: name.span });
        }
    }

    pub fn kind(&self, id: SymbolId) -> SymbolKind {
        self.symbols[id.0 as usize].def.kind()
    }

    pub fn source(&self, module: usize) -> &'a SourceFile {
        self.sources.get(&self.modules[module].path).expect("every module has a source")
    }

    pub fn error(
        &self,
        module: usize,
        span: Span,
        message: impl Into<String>,
        label: &str,
    ) -> Diagnostic {
        Diagnostic::new(Code::EName, message).at(self.source(module), span, label)
    }

    pub fn duplicate(&mut self, module: usize, name: &Ident, first: Span, place: &str) {
        let source = self.source(module);
        let message = format!("`{}` appears twice in {place}.", name.name);
        let diagnostic = self
            .error(module, name.span, message, "second use of this name")
            .related(source, first, "first use")
            .context("name", name.name.clone())
            .help("Rename or delete one of them.");
        self.diagnostics.push(diagnostic);
    }

    /// Finds the declaration a path starts with and how many segments name it.
    /// The rest are fields. Reports and returns `None` when there is none.
    ///
    /// `locals` only improves suggestions. The caller has already ruled them out.
    pub fn find(
        &mut self,
        module: usize,
        path: &Path,
        want: Want,
        locals: &[&str],
    ) -> Option<(Found, usize)> {
        let first = &path.segments[0];
        match self.scopes[module].get(&first.name).map(|n| n.what) {
            Some(What::Symbol(id)) => Some((Found::Symbol(id), 1)),
            Some(What::Module(target)) => self.find_member(module, target?, path, want),
            None => {
                if let Some(builtin) = Builtin::lookup(&first.name) {
                    return Some((Found::Builtin(builtin), 1));
                }
                self.unknown(module, path, want, locals);
                None
            }
        }
    }

    fn find_member(
        &mut self,
        module: usize,
        target: usize,
        path: &Path,
        want: Want,
    ) -> Option<(Found, usize)> {
        let alias = &path.segments[0];
        let Some(member) = path.segments.get(1) else {
            let diagnostic = self
                .error(
                    module,
                    alias.span,
                    format!("`{}` is an imported module, not {}.", alias.name, want.describe()),
                    "module name",
                )
                .context("name", alias.name.clone())
                .help(format!("Name one of its public declarations: `{}.name`.", alias.name));
            self.diagnostics.push(diagnostic);
            return None;
        };
        let name = format!("{}.{}", alias.name, member.name);
        // Aliases of the target's own imports are not re-exported.
        let id = match self.scopes[target].get(&member.name).map(|n| n.what) {
            Some(What::Symbol(id)) => id,
            _ if self.modules[target].broken => return None,
            _ => {
                let near = self.nearby(&member.name, self.public_names(target, want).into_iter());
                let diagnostic = self
                    .error(
                        module,
                        member.span,
                        format!(
                            "`{}` declares nothing named `{}`.",
                            self.modules[target].path, member.name
                        ),
                        "not found",
                    )
                    .context("name", name);
                let diagnostic = self.with_candidates(diagnostic, module, member.span, near);
                self.diagnostics.push(diagnostic);
                return None;
            }
        };
        let symbol = &self.symbols[id.0 as usize];
        if !symbol.public {
            let owner = self.source(target);
            let start = self.item_starts[id.0 as usize];
            let diagnostic = self
                .error(
                    module,
                    member.span,
                    format!("`{name}` is private to `{}`.", owner.path),
                    "not public",
                )
                .related(owner, symbol.span, "declared without `pub`")
                .context("name", name)
                .context("declaration", symbol.id.clone())
                .fix(Fix::suggest(
                    format!("If other modules should depend on it, add `pub` in `{}`.", owner.path),
                    vec![Edit::new(owner, Span::new(start, start), "pub ")],
                ));
            self.diagnostics.push(diagnostic);
            return None;
        }
        Some((Found::Symbol(id), 2))
    }

    fn public_names(&self, module: usize, want: Want) -> Vec<String> {
        self.symbols
            .iter()
            .filter(|s| {
                s.module.0 as usize == module && s.public && want.accepts_symbol(s.def.kind())
            })
            .map(|s| s.name.clone())
            .collect()
    }

    fn nearby(&self, name: &str, names: impl Iterator<Item = String>) -> Vec<String> {
        let names: Vec<String> = names.collect();
        closest(name, names.iter().map(String::as_str)).into_iter().map(str::to_string).collect()
    }

    fn with_candidates(
        &self,
        diagnostic: Diagnostic,
        module: usize,
        span: Span,
        near: Vec<String>,
    ) -> Diagnostic {
        if near.is_empty() {
            return diagnostic;
        }
        let diagnostic = diagnostic.context("candidates", near.join(", "));
        near.iter().fold(diagnostic, |d, name| {
            let edit = Edit::new(self.source(module), span, name.clone());
            d.fix(Fix::suggest(format!("Did you mean `{name}`?"), vec![edit]))
        })
    }

    fn unknown(&mut self, module: usize, path: &Path, want: Want, locals: &[&str]) {
        if self.modules[module].broken {
            return; // Its declaration may be among the text that did not parse.
        }
        let first = &path.segments[0];
        let scope = &self.scopes[module];
        // The same name in an imported module beats any respelling.
        let mut near: Vec<String> = scope
            .iter()
            .filter_map(|(alias, named)| match named.what {
                What::Module(Some(target)) => Some((alias, target)),
                _ => None,
            })
            .filter(|(_, target)| self.public_names(*target, want).contains(&first.name))
            .map(|(alias, _)| format!("{alias}.{}", first.name))
            .collect();
        if near.is_empty() && path.segments.len() == 1 {
            near.extend(renamed(&first.name).map(str::to_string));
        }
        if near.is_empty() {
            let declared = scope.iter().filter(|(_, named)| match named.what {
                What::Symbol(id) => want.accepts_symbol(self.kind(id)),
                What::Module(_) => path.segments.len() > 1,
            });
            let builtins =
                Builtin::all().filter(|b| want.accepts_builtin(*b)).map(|b| b.name().to_string());
            let names = declared.map(|(name, _)| name.clone()).chain(builtins);
            let names = names.chain(locals.iter().map(|l| l.to_string()));
            near = self.nearby(&first.name, names);
        }
        let message = match want {
            Want::Value => format!("Nothing named `{}` is in scope.", first.name),
            want => {
                let what = want.describe().split_once(' ').map_or("", |(_, noun)| noun);
                format!("No {what} named `{}` is in scope.", first.name)
            }
        };
        let mut diagnostic = self
            .error(module, first.span, message, "not found")
            .context("name", first.name.clone());
        if let Some(hint) = absent_hint(&first.name) {
            diagnostic = diagnostic.help(hint);
        }
        if want == Want::Unit {
            let units = Builtin::all().filter(|b| b.kind() == BuiltinKind::Unit).map(Builtin::name);
            let units = units.collect::<Vec<_>>().join(", ");
            diagnostic = diagnostic
                .help(format!("Declare it: `unit {};`. The prelude has {units}.", first.name))
                .context("units", units);
        } else if want == Want::Type && near.is_empty() {
            diagnostic = diagnostic
                .help(format!("If it is a unit of measure, declare it: `unit {};`.", first.name));
        }
        let diagnostic = self.with_candidates(diagnostic, module, first.span, near);
        self.diagnostics.push(diagnostic);
    }

    /// Like [`Self::find`], but also requires the right kind and no leftover segments.
    pub fn find_exact(
        &mut self,
        module: usize,
        path: &Path,
        want: Want,
        locals: &[&str],
    ) -> Option<Found> {
        let (found, used) = self.find(module, path, want, locals)?;
        let accepted = match found {
            Found::Symbol(id) => want.accepts_symbol(self.kind(id)),
            Found::Builtin(builtin) => want.accepts_builtin(builtin),
        };
        if path.segments.len() > used {
            self.no_member(module, path, used, found);
            return None;
        }
        if !accepted {
            self.wrong_kind(module, path, found, want);
            return None;
        }
        Some(found)
    }

    pub fn describe(&self, found: Found) -> &'static str {
        match found {
            Found::Symbol(id) => self.kind(id).describe(),
            Found::Builtin(builtin) => builtin.describe(),
        }
    }

    pub fn wrong_kind(&mut self, module: usize, path: &Path, found: Found, want: Want) {
        let actual = self.describe(found);
        let message = format!("`{}` is {actual}, not {}.", path.text(), want.describe());
        let mut diagnostic = self
            .error(module, path.span, message, &format!("expected {}", want.describe()))
            .context("name", path.text())
            .context("expected", want.describe())
            .context("found", actual);
        if let Found::Symbol(id) = found {
            let symbol = &self.symbols[id.0 as usize];
            let source = self.source(symbol.module.0 as usize);
            diagnostic = diagnostic.related(source, symbol.span, "declared here");
        }
        self.diagnostics.push(diagnostic);
    }

    /// Reports `Growth.Down` and other members that types do not have.
    pub fn no_member(&mut self, module: usize, path: &Path, used: usize, found: Found) {
        let head =
            path.segments[..used].iter().map(|s| s.name.as_str()).collect::<Vec<_>>().join(".");
        let member = &path.segments[used];
        let variant = match found {
            Found::Symbol(id) => match &self.symbols[id.0 as usize].def {
                Definition::Enum { variants } => {
                    variants.iter().any(|v| self.symbols[v.0 as usize].name == member.name)
                }
                _ => false,
            },
            Found::Builtin(_) => false,
        };
        let mut diagnostic = self
            .error(
                module,
                member.span,
                format!(
                    "`{head}` is {} and has no member `{}`.",
                    self.describe(found),
                    member.name
                ),
                "no such member",
            )
            .context("name", path.text());
        if variant {
            // Constructors live in the module namespace, next to their enum.
            let mut direct: Vec<&str> =
                path.segments[..used - 1].iter().map(|s| s.name.as_str()).collect();
            direct.push(&member.name);
            let direct = direct.join(".");
            let span = path.segments[0].span.to(member.span);
            diagnostic = diagnostic.context("candidates", direct.clone()).fix(Fix::suggest(
                format!("Constructors are named directly: `{direct}`."),
                vec![Edit::new(self.source(module), span, direct.clone())],
            ));
        }
        self.diagnostics.push(diagnostic);
    }
}

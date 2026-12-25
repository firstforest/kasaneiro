//! Rust ソースの構文解析。マクロの引数は構文木にならないので、パスとメソッド名はトークン列から拾う。

use proc_macro2::{Delimiter, TokenStream, TokenTree};
use std::collections::BTreeMap;
use syn::visit::{self, Visit};

pub(crate) struct Source {
    file: syn::File,
    tokens: TokenStream,
    /// `use` で取り込んだパス(行, フルパス)。グロブは `std::*` の形
    imports: Vec<(usize, String)>,
    aliases: BTreeMap<String, String>,
}

pub(crate) struct Struct {
    pub(crate) name: String,
    pub(crate) line: usize,
    pub(crate) fields: usize,
    pub(crate) public_fields: usize,
}

impl Source {
    pub(crate) fn parse(text: &str) -> syn::Result<Self> {
        let mut uses = Uses::default();
        let file = syn::parse_file(text)?;
        uses.visit_file(&file);
        Ok(Self {
            file,
            tokens: text.parse()?,
            imports: uses.imports,
            aliases: uses.aliases,
        })
    }

    /// `targets` のどれか、またはその配下を指す参照(行, 解決したパス)
    pub(crate) fn references(&self, targets: &[&str]) -> Vec<(usize, String)> {
        let mut found: Vec<_> = self
            .imports
            .iter()
            .filter(|(_, p)| targets.iter().any(|t| is_under(p, t) || glob_covers(p, t)))
            .cloned()
            .collect();
        let mut paths = Vec::new();
        collect_paths(self.tokens.clone(), &mut paths);
        for (line, path) in paths {
            let path = self.resolve(&path);
            if targets.iter().any(|t| is_under(&path, t)) {
                found.push((line, path));
            }
        }
        found.sort();
        found.dedup();
        found
    }

    /// `.name(` の呼び出し
    pub(crate) fn method_calls(&self, names: &[&str]) -> Vec<(usize, String)> {
        let mut found = Vec::new();
        walk(self.tokens.clone(), &mut |w| {
            if let [
                TokenTree::Punct(dot),
                TokenTree::Ident(id),
                TokenTree::Group(args),
                ..,
            ] = w
                && dot.as_char() == '.'
                && args.delimiter() == Delimiter::Parenthesis
                && names.iter().any(|n| id == n)
            {
                found.push((id.span().start().line, format!(".{id}()")));
            }
        });
        found
    }

    /// `owner.member` の形の参照
    pub(crate) fn member_accesses(&self, owner: &str) -> Vec<(usize, String)> {
        let mut found = Vec::new();
        walk(self.tokens.clone(), &mut |w| {
            if let [
                TokenTree::Ident(id),
                TokenTree::Punct(dot),
                TokenTree::Ident(member),
                ..,
            ] = w
                && id == owner
                && dot.as_char() == '.'
            {
                found.push((id.span().start().line, format!("{owner}.{member}")));
            }
        });
        found
    }

    pub(crate) fn structs(&self) -> Vec<Struct> {
        struct Structs(Vec<Struct>);
        impl Visit<'_> for Structs {
            fn visit_item_struct(&mut self, s: &syn::ItemStruct) {
                self.0.push(Struct {
                    name: s.ident.to_string(),
                    line: s.ident.span().start().line,
                    fields: s.fields.len(),
                    public_fields: s
                        .fields
                        .iter()
                        .filter(|f| matches!(f.vis, syn::Visibility::Public(_)))
                        .count(),
                });
                visit::visit_item_struct(self, s);
            }
        }
        let mut v = Structs(Vec::new());
        v.visit_file(&self.file);
        v.0
    }

    /// 文字列リテラルを (定数 `konst` の中, それ以外) に分けて返す
    pub(crate) fn string_literals(&self, konst: &str) -> (Vec<String>, Vec<String>) {
        struct Literals<'a> {
            konst: &'a str,
            depth: usize,
            inside: Vec<String>,
            outside: Vec<String>,
        }
        impl Visit<'_> for Literals<'_> {
            fn visit_item_const(&mut self, c: &syn::ItemConst) {
                let here = usize::from(c.ident == self.konst);
                self.depth += here;
                visit::visit_item_const(self, c);
                self.depth -= here;
            }
            fn visit_lit_str(&mut self, s: &syn::LitStr) {
                if self.depth > 0 {
                    self.inside.push(s.value());
                } else {
                    self.outside.push(s.value());
                }
            }
        }
        let mut v = Literals {
            konst,
            depth: 0,
            inside: Vec::new(),
            outside: Vec::new(),
        };
        v.visit_file(&self.file);
        (v.inside, v.outside)
    }

    fn resolve(&self, path: &str) -> String {
        let (head, rest) = path.split_once("::").unwrap_or((path, ""));
        let full = self.aliases.get(head).map_or(head, String::as_str);
        let joined = if rest.is_empty() {
            full.to_owned()
        } else {
            format!("{full}::{rest}")
        };
        normalize(&joined)
    }
}

/// eframe の再エクスポートも egui として扱う
fn normalize(path: &str) -> String {
    path.strip_prefix("eframe::")
        .filter(|p| p.starts_with("egui::"))
        .unwrap_or(path)
        .to_owned()
}

fn is_under(path: &str, target: &str) -> bool {
    path.strip_prefix(target)
        .is_some_and(|rest| rest.is_empty() || rest.starts_with("::"))
}

fn glob_covers(path: &str, target: &str) -> bool {
    path.strip_suffix("::*")
        .is_some_and(|parent| target.starts_with(&format!("{parent}::")))
}

#[derive(Default)]
struct Uses {
    imports: Vec<(usize, String)>,
    aliases: BTreeMap<String, String>,
}

impl Uses {
    fn add(&mut self, prefix: &str, tree: &syn::UseTree) {
        let join = |name: &syn::Ident| {
            if name == "self" {
                prefix.to_owned()
            } else if prefix.is_empty() {
                name.to_string()
            } else {
                format!("{prefix}::{name}")
            }
        };
        let mut leaf = |ident: &syn::Ident, alias: String| {
            let full = normalize(&join(ident));
            self.imports.push((ident.span().start().line, full.clone()));
            self.aliases.insert(alias, full);
        };
        match tree {
            syn::UseTree::Path(p) => {
                let next = join(&p.ident);
                self.add(&next, &p.tree);
            }
            syn::UseTree::Name(n) if n.ident == "self" => {
                let last = prefix.rsplit("::").next().unwrap().to_owned();
                leaf(&n.ident, last);
            }
            syn::UseTree::Name(n) => leaf(&n.ident, n.ident.to_string()),
            syn::UseTree::Rename(r) => leaf(&r.ident, r.rename.to_string()),
            syn::UseTree::Glob(g) => self.imports.push((
                g.star_token.spans[0].start().line,
                normalize(&format!("{prefix}::*")),
            )),
            syn::UseTree::Group(g) => {
                for t in &g.items {
                    self.add(prefix, t);
                }
            }
        }
    }
}

impl Visit<'_> for Uses {
    fn visit_item_use(&mut self, u: &syn::ItemUse) {
        self.add("", &u.tree);
    }
}

/// 各トークンから始まる残りの列を、括弧の中も含めて順に渡す
fn walk(tokens: TokenStream, f: &mut impl FnMut(&[TokenTree])) {
    let tokens: Vec<TokenTree> = tokens.into_iter().collect();
    for i in 0..tokens.len() {
        f(&tokens[i..]);
        if let TokenTree::Group(g) = &tokens[i] {
            walk(g.stream(), f);
        }
    }
}

fn collect_paths(tokens: TokenStream, out: &mut Vec<(usize, String)>) {
    let tokens: Vec<TokenTree> = tokens.into_iter().collect();
    let is =
        |i: usize, c: char| matches!(tokens.get(i), Some(TokenTree::Punct(p)) if p.as_char() == c);
    let mut i = 0;
    while i < tokens.len() {
        match &tokens[i] {
            TokenTree::Group(g) => collect_paths(g.stream(), out),
            TokenTree::Ident(first) if i == 0 || !is(i - 1, '.') => {
                let mut path = first.to_string();
                while is(i + 1, ':')
                    && is(i + 2, ':')
                    && let Some(TokenTree::Ident(next)) = tokens.get(i + 3)
                {
                    path.push_str("::");
                    path.push_str(&next.to_string());
                    i += 3;
                }
                out.push((first.span().start().line, path));
            }
            TokenTree::Ident(_) | TokenTree::Punct(_) | TokenTree::Literal(_) => {}
        }
        i += 1;
    }
}

#[test]
fn references_see_through_imports_and_macros() {
    let lines = |src: &str, targets: &[&str]| -> Vec<usize> {
        Source::parse(src)
            .unwrap()
            .references(targets)
            .into_iter()
            .map(|(line, _)| line)
            .collect()
    };
    let fs = &["std::fs"][..];
    assert_eq!(lines("use std::{fmt, fs};", fs), [1]);
    assert_eq!(lines("use std::fs::{self as f, File};", fs), [1, 1]);
    assert_eq!(lines("use std::*;", fs), [1]);
    assert_eq!(lines("use std as s;\nfn f() { s::fs::read(p); }", fs), [2]);
    assert_eq!(
        lines("fn f() {\n assert!(::std::fs::exists(p)); }", fs),
        [2]
    );
    assert!(lines("// std::fs\nuse std::fmt;\nfn f(fs: u8) { x.fs(); }", fs).is_empty());

    let now = &["std::time::Instant::now"][..];
    let src = "use std::time::Instant;\nfn f(at: Instant) {}\nfn g() { Instant::now(); }";
    assert_eq!(lines(src, now), [3]);

    let key = &["egui::Key"][..];
    assert_eq!(
        lines("use eframe::egui;\nfn f() { egui::Key::A; }", key),
        [2]
    );
}

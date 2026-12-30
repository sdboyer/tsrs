// The AST oracle's dump (crates/tsrs_parser/examples/ast_oracle/main.rs, mirror of tools/oracle/ast/main.go), copied
// for the hypercase spike's ast and parse tests. Keep in sync with hypercase/go/dump/ast.go.
#![allow(dead_code)]

mod fields;

use std::fmt::Write as _;

use tsrs_ast::{
    Diagnostic, FileReference, Kind, ModifierList, Node, NodeList,
    SourceFile, TokenFlags,
};
use tsrs_core::P;

pub(crate) struct Dumper {
    sb: String,
    file: &'static SourceFile,
}

fn escape(sb: &mut String, s: &str) {
    sb.push('"');
    for &b in s.as_bytes() {
        if (0x20..0x7f).contains(&b) && b != b'\\' && b != b'"' {
            sb.push(b as char);
        } else {
            let _ = write!(sb, "\\x{b:02x}");
        }
    }
    sb.push('"');
}

fn kind_name(k: Kind) -> String {
    format!("{k:?}")
}

pub(crate) trait ListArg {
    fn opt(self) -> Option<P<NodeList>>;
}
impl ListArg for P<NodeList> {
    fn opt(self) -> Option<P<NodeList>> {
        Some(self)
    }
}
impl ListArg for Option<P<NodeList>> {
    fn opt(self) -> Option<P<NodeList>> {
        self
    }
}

impl Dumper {
    fn node_ref(&self, n: Option<P<Node>>) -> String {
        match n {
            None => "-".to_string(),
            Some(n) if n == self.file.as_node() => "self".to_string(),
            Some(n) => format!("{}@{}:{}", kind_name(n.kind()), n.pos(), n.end()),
        }
    }

    fn name(&mut self, name: &str) {
        self.sb.push(' ');
        self.sb.push_str(name);
    }

    pub(crate) fn field_list(&mut self, name: &str, l: impl ListArg) {
        self.name(name);
        match l.opt() {
            None => self.sb.push('-'),
            Some(l) => {
                let _ = write!(self.sb, "[{},{},{}]", l.pos(), l.end(), l.nodes().len());
            }
        }
    }

    pub(crate) fn field_modlist(&mut self, name: &str, l: Option<P<ModifierList>>) {
        self.name(name);
        match l {
            None => self.sb.push('-'),
            Some(l) => {
                let _ = write!(
                    self.sb,
                    "[{},{},{},{:x}]",
                    l.pos(),
                    l.end(),
                    l.nodes().len(),
                    l.modifier_flags.bits()
                );
            }
        }
    }

    pub(crate) fn field_rawnodes(&mut self, name: &str, nodes: &[P<Node>]) {
        self.name(name);
        self.sb.push('{');
        for (i, n) in nodes.iter().enumerate() {
            if i > 0 {
                self.sb.push(',');
            }
            let _ = write!(self.sb, "{}@{}:{}", kind_name(n.kind()), n.pos(), n.end());
        }
        self.sb.push('}');
    }

    pub(crate) fn field_rawstrings(&mut self, name: &str, strings: &[&str]) {
        self.name(name);
        self.sb.push('{');
        for (i, s) in strings.iter().enumerate() {
            if i > 0 {
                self.sb.push(',');
            }
            escape(&mut self.sb, s);
        }
        self.sb.push('}');
    }

    pub(crate) fn field_bool(&mut self, name: &str, v: bool) {
        self.name(name);
        self.sb.push_str(if v { "=1" } else { "=0" });
    }

    pub(crate) fn field_string(&mut self, name: &str, v: &str) {
        self.name(name);
        self.sb.push('=');
        escape(&mut self.sb, v);
    }

    pub(crate) fn field_tokenflags(&mut self, name: &str, v: TokenFlags) {
        self.name(name);
        let _ = write!(self.sb, "={:x}", { v.bits() });
    }

    pub(crate) fn field_kind(&mut self, name: &str, v: Kind) {
        self.name(name);
        self.sb.push('=');
        self.sb.push_str(&kind_name(v));
    }

    fn node(&mut self, n: P<Node>, depth: usize, parent: Option<P<Node>>, tag: char) {
        self.sb.push(tag);
        let _ = write!(
            self.sb,
            "{} {} {} {} {:x} sf={:x}",
            depth,
            kind_name(n.kind()),
            n.pos(),
            n.end(),
            n.flags().bits(),
            n.subtree_facts().bits()
        );
        fields::dump_fields(&n, self);
        if n.parent() != parent {
            let r = self.node_ref(n.parent());
            self.sb.push_str(" P!");
            self.sb.push_str(&r);
        }
        self.sb.push('\n');
        for &j in n.jsdoc(Some(self.file)) {
            self.node(j, depth + 1, Some(n), 'J');
        }
        n.for_each_child(&mut |c| {
            self.node(c, depth + 1, Some(n), 'N');
            false
        });
    }

    fn diagnostics(&mut self, tag: &str, diags: &[P<Diagnostic>]) {
        for diag in diags {
            let _ = write!(
                self.sb,
                "{} {} {} {} {} ",
                tag,
                diag.code(),
                diag.category() as i32,
                diag.pos().map_or(-1_i64, i64::from),
                diag.len().map_or(-1_i64, i64::from)
            );
            escape(&mut self.sb, diag.message_text());
            let _ = write!(self.sb, " C{} R", diag.message_chain().len());
            for r in diag.related_information() {
                let _ = write!(
                    self.sb,
                    " {}:{}:{}",
                    r.code(),
                    r.pos().map_or(-1_i64, i64::from),
                    r.len().map_or(-1_i64, i64::from)
                );
            }
            self.sb.push('\n');
        }
    }

    fn file_refs(&mut self, tag: &str, refs: &[P<FileReference>]) {
        for r in refs {
            let _ = write!(self.sb, "{} {} {} ", tag, r.pos(), r.end());
            escape(&mut self.sb, &r.file_name);
            let _ = writeln!(self.sb, " {} {}", r.resolution_mode.value(), r.preserve);
        }
    }
}

/// The oracle's dump of one parsed file, less its last two lines (EMI_J, EMI_F), which recompute the file's external
/// module indicator in place and so would change a program's source file.
pub fn dump(file: &'static SourceFile) -> String {
    let mut d = Dumper { sb: String::new(), file };
    let _ = writeln!(
        d.sb,
        "FILE sk={} lv={} decl={} uri={} ids={} nodes={} texts={}",
        file.script_kind.get() as i32,
        file.language_variant.get() as i32,
        file.is_declaration_file.get(),
        file.uses_uri_style_node_core_modules.get() as i32,
        file.identifier_count.get(),
        file.node_count.get(),
        file.text_count.get()
    );
    d.node(file.as_node(), 0, None, 'N');
    d.diagnostics("D", file.diagnostics());
    d.diagnostics("DJS", file.js_diagnostics());
    d.diagnostics("DJD", file.jsdoc_diagnostics());
    for &imp in file.imports() {
        let r = d.node_ref(Some(imp));
        d.sb.push_str("IMP ");
        d.sb.push_str(&r);
        d.sb.push(' ');
        escape(&mut d.sb, imp.text());
        d.sb.push('\n');
    }
    for &aug in file.module_augmentations.get() {
        let r = d.node_ref(Some(aug));
        d.sb.push_str("AUG ");
        d.sb.push_str(&r);
        d.sb.push(' ');
        escape(&mut d.sb, aug.text());
        d.sb.push('\n');
    }
    for name in file.ambient_module_names.get() {
        d.sb.push_str("AMB ");
        escape(&mut d.sb, name);
        d.sb.push('\n');
    }
    for cd in file.comment_directives.get() {
        let _ = writeln!(d.sb, "CD {} {} {}", cd.loc.pos(), cd.loc.end(), cd.kind as i32);
    }
    for &rc in file.reparsed_clones.get() {
        let r = d.node_ref(Some(rc));
        let _ = writeln!(d.sb, "RC {r}");
    }
    for p in file.pragmas.get() {
        let _ = write!(
            d.sb,
            "PRAGMA {} {} {} {} {}",
            p.name,
            p.comment_range.kind as i16,
            p.comment_range.pos(),
            p.comment_range.end(),
            p.comment_range.has_trailing_new_line
        );
        let mut keys: Vec<&String> = p.args.keys().collect();
        keys.sort();
        for k in keys {
            let a = &p.args[k];
            let _ = write!(d.sb, " {}=({},{},", k, a.text_range.pos(), a.text_range.end());
            escape(&mut d.sb, &a.name);
            d.sb.push(',');
            escape(&mut d.sb, &a.value);
            d.sb.push(')');
        }
        d.sb.push('\n');
    }
    d.file_refs("REF", file.referenced_files.get());
    d.file_refs("TREF", file.type_reference_directives.get());
    d.file_refs("LREF", file.lib_reference_directives.get());
    if let Some(c) = file.check_js_directive.get() {
        let _ = writeln!(d.sb, "CHECKJS {} {} {}", c.enabled, c.range.pos(), c.range.end());
    }
    let r = d.node_ref(file.common_js_module_indicator.get());
    let _ = writeln!(d.sb, "CJS {r}");
    let r = d.node_ref(file.external_module_indicator.get());
    let _ = writeln!(d.sb, "EMI {r}");
    d.sb
}

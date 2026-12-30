// Package dump prints the AST and binder oracles' dumps of a source file (tools/oracle/ast and tools/oracle/binder),
// for the spike's harness. The code is the oracles' own, less their command lines: keep it in sync with them, and
// with the Rust harness's copies in hypercase/rust/tests/corpus.
package dump

import (
	"fmt"
	"reflect"
	"sort"
	"strings"
	"unsafe"

	"github.com/microsoft/TypeScript/tsc/internal/ast"
)

type fieldSpec struct {
	name string
	cat  string
}

func escapeAST(sb *strings.Builder, s string) {
	sb.WriteByte('"')
	for i := 0; i < len(s); i++ {
		b := s[i]
		if b >= 0x20 && b < 0x7f && b != '\\' && b != '"' {
			sb.WriteByte(b)
		} else {
			fmt.Fprintf(sb, "\\x%02x", b)
		}
	}
	sb.WriteByte('"')
}

func kindName(k ast.Kind) string {
	return strings.TrimPrefix(k.String(), "Kind")
}

type astDumper struct {
	sb   strings.Builder
	file *ast.SourceFile
}

func (d *astDumper) nodeRef(n *ast.Node) string {
	if n == nil {
		return "-"
	}
	if n == d.file.AsNode() {
		return "self"
	}
	return fmt.Sprintf("%s@%d:%d", kindName(n.Kind), n.Pos(), n.End())
}

func intOf(v reflect.Value) int64 {
	if v.CanInt() {
		return v.Int()
	}
	return int64(v.Uint())
}

func textRange(v reflect.Value) (int64, int64) {
	return v.FieldByName("pos").Int(), v.FieldByName("end").Int()
}

func (d *astDumper) fields(n *ast.Node) {
	typ, okT := kindType[n.Kind]
	if !okT {
		return
	}
	s := reflect.NewAt(typ, unsafe.Pointer(n)).Elem()
	specs, ok := nodeFields[s.Type().Name()]
	if !ok {
		return
	}
	for _, spec := range specs {
		v := s.FieldByName(spec.name)
		if !v.IsValid() {
			panic("no field " + spec.name + " in " + s.Type().Name())
		}
		d.sb.WriteByte(' ')
		d.sb.WriteString(spec.name)
		switch spec.cat {
		case "list", "modlist":
			if v.IsNil() {
				d.sb.WriteString("-")
				continue
			}
			l := v.Elem()
			var loc reflect.Value
			var nodes reflect.Value
			if spec.cat == "modlist" {
				loc = l.FieldByName("NodeList").FieldByName("Loc")
				nodes = l.FieldByName("NodeList").FieldByName("Nodes")
			} else {
				loc = l.FieldByName("Loc")
				nodes = l.FieldByName("Nodes")
			}
			pos, end := textRange(loc)
			fmt.Fprintf(&d.sb, "[%d,%d,%d", pos, end, nodes.Len())
			if spec.cat == "modlist" {
				fmt.Fprintf(&d.sb, ",%x", uint32(intOf(l.FieldByName("ModifierFlags"))))
			}
			d.sb.WriteByte(']')
		case "rawnodes":
			d.sb.WriteByte('{')
			for i := 0; i < v.Len(); i++ {
				if i > 0 {
					d.sb.WriteByte(',')
				}
				e := v.Index(i).Elem()
				pos, end := textRange(e.FieldByName("Loc"))
				fmt.Fprintf(&d.sb, "%s@%d:%d", kindName(ast.Kind(e.FieldByName("Kind").Int())), pos, end)
			}
			d.sb.WriteByte('}')
		case "rawstrings":
			d.sb.WriteByte('{')
			for i := 0; i < v.Len(); i++ {
				if i > 0 {
					d.sb.WriteByte(',')
				}
				escapeAST(&d.sb, v.Index(i).String())
			}
			d.sb.WriteByte('}')
		case "bool":
			if v.Bool() {
				d.sb.WriteString("=1")
			} else {
				d.sb.WriteString("=0")
			}
		case "string":
			d.sb.WriteByte('=')
			escapeAST(&d.sb, v.String())
		case "int":
			fmt.Fprintf(&d.sb, "=%d", intOf(v))
		case "tokenflags":
			fmt.Fprintf(&d.sb, "=%x", uint32(intOf(v)))
		case "kind":
			d.sb.WriteString("=" + kindName(ast.Kind(intOf(v))))
		default:
			panic("bad category " + spec.cat)
		}
	}
}

func (d *astDumper) node(n *ast.Node, depth int, parent *ast.Node, tag byte) {
	d.sb.WriteByte(tag)
	fmt.Fprintf(&d.sb, "%d %s %d %d %x sf=%x", depth, kindName(n.Kind), n.Pos(), n.End(), uint32(n.Flags), uint32(n.SubtreeFacts()))
	d.fields(n)
	if n.Parent != parent {
		d.sb.WriteString(" P!" + d.nodeRef(n.Parent))
	}
	d.sb.WriteByte('\n')
	for _, j := range n.JSDoc(d.file) {
		d.node(j, depth+1, n, 'J')
	}
	n.ForEachChild(func(c *ast.Node) bool {
		d.node(c, depth+1, n, 'N')
		return false
	})
}

func (d *astDumper) diagnostics(tag string, diags []*ast.Diagnostic) {
	for _, diag := range diags {
		fmt.Fprintf(&d.sb, "%s %d %d %d %d ", tag, diag.Code(), int(diag.Category()), diag.Pos(), diag.Len())
		escapeAST(&d.sb, diag.MessageText())
		fmt.Fprintf(&d.sb, " C%d R", len(diag.MessageChain()))
		for _, r := range diag.RelatedInformation() {
			fmt.Fprintf(&d.sb, " %d:%d:%d", r.Code(), r.Pos(), r.Len())
		}
		d.sb.WriteByte('\n')
	}
}

func (d *astDumper) fileRefs(tag string, refs []*ast.FileReference) {
	for _, r := range refs {
		fmt.Fprintf(&d.sb, "%s %d %d ", tag, r.Pos(), r.End())
		escapeAST(&d.sb, r.FileName)
		fmt.Fprintf(&d.sb, " %d %v\n", int(r.ResolutionMode), r.Preserve)
	}
}

// AST is the AST oracle's dump of a parsed file, less its last two lines (EMI_J, EMI_F), which recompute the file's
// external module indicator, and so change the file.
func AST(file *ast.SourceFile) string {
	d := &astDumper{file: file}
	fmt.Fprintf(&d.sb, "FILE sk=%d lv=%d decl=%v uri=%d ids=%d nodes=%d texts=%d\n", int(file.ScriptKind), int(file.LanguageVariant), file.IsDeclarationFile, int(file.UsesUriStyleNodeCoreModules), file.IdentifierCount, file.NodeCount, file.TextCount)
	d.node(file.AsNode(), 0, nil, 'N')
	d.diagnostics("D", file.Diagnostics())
	d.diagnostics("DJS", file.JSDiagnostics())
	d.diagnostics("DJD", file.JSDocDiagnostics())
	for _, imp := range file.Imports() {
		d.sb.WriteString("IMP " + d.nodeRef(imp) + " ")
		escapeAST(&d.sb, imp.Text())
		d.sb.WriteByte('\n')
	}
	for _, aug := range file.ModuleAugmentations {
		d.sb.WriteString("AUG " + d.nodeRef(aug) + " ")
		escapeAST(&d.sb, aug.Text())
		d.sb.WriteByte('\n')
	}
	for _, name := range file.AmbientModuleNames {
		d.sb.WriteString("AMB ")
		escapeAST(&d.sb, name)
		d.sb.WriteByte('\n')
	}
	for _, cd := range file.CommentDirectives {
		fmt.Fprintf(&d.sb, "CD %d %d %d\n", cd.Loc.Pos(), cd.Loc.End(), int(cd.Kind))
	}
	for _, rc := range file.ReparsedClones {
		d.sb.WriteString("RC " + d.nodeRef(rc) + "\n")
	}
	for _, p := range file.Pragmas {
		fmt.Fprintf(&d.sb, "PRAGMA %s %d %d %d %v", p.Name, int(p.Kind), p.Pos(), p.End(), p.HasTrailingNewLine)
		keys := make([]string, 0, len(p.Args))
		for k := range p.Args {
			keys = append(keys, k)
		}
		sort.Strings(keys)
		for _, k := range keys {
			a := p.Args[k]
			fmt.Fprintf(&d.sb, " %s=(%d,%d,", k, a.Pos(), a.End())
			escapeAST(&d.sb, a.Name)
			d.sb.WriteByte(',')
			escapeAST(&d.sb, a.Value)
			d.sb.WriteByte(')')
		}
		d.sb.WriteByte('\n')
	}
	d.fileRefs("REF", file.ReferencedFiles)
	d.fileRefs("TREF", file.TypeReferenceDirectives)
	d.fileRefs("LREF", file.LibReferenceDirectives)
	if c := file.CheckJsDirective; c != nil {
		fmt.Fprintf(&d.sb, "CHECKJS %v %d %d\n", c.Enabled, c.Range.Pos(), c.Range.End())
	}
	d.sb.WriteString("CJS " + d.nodeRef(file.CommonJSModuleIndicator) + "\n")
	d.sb.WriteString("EMI " + d.nodeRef(file.ExternalModuleIndicator) + "\n")
	return d.sb.String()
}

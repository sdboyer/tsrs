package dump

import (
	"fmt"
	"regexp"
	"sort"
	"strings"

	"github.com/microsoft/TypeScript/tsc/internal/ast"
)

const binderNodeFlags = ast.NodeFlagsExportContext | ast.NodeFlagsContainsThis | ast.NodeFlagsHasImplicitReturn |
	ast.NodeFlagsHasExplicitReturn | ast.NodeFlagsThisNodeOrAnySubNodesHasError | ast.NodeFlagsHasAsyncFunctions |
	ast.NodeFlagsUnreachable

func escapeBinder(sb *strings.Builder, s string) {
	s = strings.ReplaceAll(s, ast.InternalSymbolNamePrefix, "@@")
	for i := 0; i < len(s); i++ {
		b := s[i]
		if b >= 0x20 && b < 0x7f && b != '\\' && b != ' ' {
			sb.WriteByte(b)
		} else {
			fmt.Fprintf(sb, "\\x%02x", b)
		}
	}
}

type binderDumper struct {
	sb    strings.Builder
	ids   map[*ast.FlowNode]int
	queue []*ast.FlowNode
}

func (d *binderDumper) flowRef(f *ast.FlowNode) string {
	if f == nil {
		return "-"
	}
	id, ok := d.ids[f]
	if !ok {
		id = len(d.ids) + 1
		d.ids[f] = id
		d.queue = append(d.queue, f)
	}
	return fmt.Sprintf("#%d", id)
}

func (d *binderDumper) flowList(l *ast.FlowList) string {
	var parts []string
	for ; l != nil; l = l.Next {
		parts = append(parts, d.flowRef(l.Flow))
	}
	return "[" + strings.Join(parts, ",") + "]"
}

func binderNodeRef(n *ast.Node) string {
	if n == nil {
		return "-"
	}
	return fmt.Sprintf("%d@%d", int(n.Kind), n.Pos())
}

func (d *binderDumper) table(tag string, t ast.SymbolTable) {
	if t == nil {
		return
	}
	names := make([]string, 0, t.Len())
	for name := range t.Keys() {
		names = append(names, name)
	}
	// Sort on the printed form: the internal-name prefix byte differs between Go and Rust.
	sort.Slice(names, func(i, j int) bool {
		return strings.ReplaceAll(names[i], ast.InternalSymbolNamePrefix, "@@") < strings.ReplaceAll(names[j], ast.InternalSymbolNamePrefix, "@@")
	})
	d.sb.WriteString(" " + tag + "{")
	for i, name := range names {
		if i > 0 {
			d.sb.WriteByte(' ')
		}
		escapeBinder(&d.sb, name)
		fmt.Fprintf(&d.sb, ":%x", uint32(t.Get(name).Flags()))
	}
	d.sb.WriteString("}")
}

func (d *binderDumper) symbol(tag string, s *ast.Symbol) {
	d.sb.WriteString(" " + tag + "(")
	escapeBinder(&d.sb, s.Name())
	fmt.Fprintf(&d.sb, " %x %d %s", uint32(s.Flags()), len(s.Declarations()), binderNodeRef(s.ValueDeclaration()))
	if s.Parent() != nil {
		d.sb.WriteString(" p=")
		escapeBinder(&d.sb, s.Parent().Name())
	}
	if s.ExportSymbol() != nil {
		fmt.Fprintf(&d.sb, " x=%x", uint32(s.ExportSymbol().Flags()))
	}
	d.table("X", s.Exports())
	d.table("M", s.Members())
	d.sb.WriteString(")")
}

func (d *binderDumper) visit(n *ast.Node) bool {
	var line strings.Builder
	old := d.sb
	d.sb = strings.Builder{}
	if f := n.Flags & binderNodeFlags; f != 0 {
		fmt.Fprintf(&d.sb, " F%x", uint32(f))
	}
	if data := n.DeclarationData(); data != nil && data.Symbol != nil {
		d.symbol("S", data.Symbol)
	}
	if data := n.ExportableData(); data != nil && data.LocalSymbol != nil {
		d.symbol("LS", data.LocalSymbol)
	}
	if data := n.LocalsContainerData(); data != nil {
		d.table("L", data.Locals)
		if data.NextContainer != nil {
			fmt.Fprintf(&d.sb, " next=%s", binderNodeRef(data.NextContainer))
		}
	}
	if data := n.FlowNodeData(); data != nil && data.FlowNode != nil {
		d.sb.WriteString(" f=" + d.flowRef(data.FlowNode))
	}
	if data := n.BodyData(); data != nil && data.EndFlowNode != nil {
		d.sb.WriteString(" e=" + d.flowRef(data.EndFlowNode))
	}
	var ret *ast.FlowNode
	switch n.Kind {
	case ast.KindConstructor:
		ret = n.AsConstructorDeclaration().ReturnFlowNode
	case ast.KindFunctionDeclaration:
		ret = n.AsFunctionDeclaration().ReturnFlowNode
	case ast.KindFunctionExpression:
		ret = n.AsFunctionExpression().ReturnFlowNode
	case ast.KindClassStaticBlockDeclaration:
		ret = n.AsClassStaticBlockDeclaration().ReturnFlowNode
	case ast.KindCaseClause, ast.KindDefaultClause:
		if t := n.CaseOrDefaultClauseData().FallthroughFlowNode; t != nil {
			d.sb.WriteString(" t=" + d.flowRef(t))
		}
	}
	if ret != nil {
		d.sb.WriteString(" r=" + d.flowRef(ret))
	}
	body := d.sb.String()
	d.sb = old
	if body != "" {
		fmt.Fprintf(&line, "N %d %d %d%s\n", int(n.Kind), n.Pos(), n.End(), body)
		d.sb.WriteString(line.String())
	}
	return n.ForEachChild(d.visit)
}

func (d *binderDumper) flowNode(id int, f *ast.FlowNode) {
	fmt.Fprintf(&d.sb, "F #%d %x ", id, uint32(f.Flags))
	switch {
	case f.Flags&ast.FlowFlagsSwitchClause != 0:
		data := f.Node.AsFlowSwitchClauseData()
		fmt.Fprintf(&d.sb, "SW(%s,%d,%d)", binderNodeRef(data.SwitchStatement), data.ClauseStart, data.ClauseEnd)
	case f.Flags&ast.FlowFlagsReduceLabel != 0:
		data := f.Node.AsFlowReduceLabelData()
		fmt.Fprintf(&d.sb, "RL(%s,%s)", d.flowRef(data.Target), d.flowList(data.Antecedents))
	default:
		d.sb.WriteString(binderNodeRef(f.Node))
	}
	fmt.Fprintf(&d.sb, " %s %s\n", d.flowRef(f.Antecedent), d.flowList(f.Antecedents))
}

var privateName = regexp.MustCompile(`@@#(\d+)@`)

// renumberPrivateNames renumbers the class symbol ids in private names (@@#<id>@#name) in order of first appearance.
// The id comes from a process-wide counter, so without this the dump would depend on what the process did before, and
// not on the file alone.
func renumberPrivateNames(s string) string {
	ids := map[string]int{}
	return privateName.ReplaceAllStringFunc(s, func(m string) string {
		digits := m[3 : len(m)-1]
		id, ok := ids[digits]
		if !ok {
			id = len(ids) + 1
			ids[digits] = id
		}
		return fmt.Sprintf("@@#%d@", id)
	})
}

// Binder is the binder oracle's dump of a bound file, less the oracle's header line, which names the file, and with
// its private names renumbered (renumberPrivateNames).
func Binder(file *ast.SourceFile) string {
	d := &binderDumper{ids: make(map[*ast.FlowNode]int)}
	d.visit(file.AsNode())
	for i := 0; i < len(d.queue); i++ {
		d.flowNode(i+1, d.queue[i])
	}
	for _, diag := range file.BindDiagnostics() {
		fmt.Fprintf(&d.sb, "B %d %d %d ", diag.Code(), diag.Pos(), diag.Len())
		escapeBinder(&d.sb, diag.MessageText())
		d.sb.WriteString(" R")
		for _, r := range diag.RelatedInformation() {
			fmt.Fprintf(&d.sb, " %d:%d:%d", r.Code(), r.Pos(), r.Len())
		}
		d.sb.WriteByte('\n')
	}
	fmt.Fprintf(&d.sb, "C %d %d\n", file.SymbolCount, len(file.PatternAmbientModules))
	return renumberPrivateNames(d.sb.String())
}

// The Go side of the hypercase spike (notes/hypercase-spike.md): upstream's compiler-test harness over the corpus root
// hypercase/corpus, as one language of the matrix whose other language is tsrs's port of it, in hypercase/rust. Every
// test here has a Rust twin of the same name, description and outputs, and the two commit identical files but where a
// gap or an accepted difference says otherwise.
//
//	go test ./corpus                          (normal run)
//	TSRS_HYPERCASE_UPDATE=1 go test ./corpus  (update)
package corpus

import (
	"errors"
	"flag"
	"fmt"
	"io/fs"
	"maps"
	"os"
	"path/filepath"
	"regexp"
	"slices"
	"strings"
	"sync"
	"testing"

	"github.com/microsoft/TypeScript/tsc/internal/ast"
	"github.com/microsoft/TypeScript/tsc/internal/binder"
	"github.com/microsoft/TypeScript/tsc/internal/compiler"
	"github.com/microsoft/TypeScript/tsc/internal/core"
	"github.com/microsoft/TypeScript/tsc/internal/parser"
	"github.com/microsoft/TypeScript/tsc/internal/repo"
	"github.com/microsoft/TypeScript/tsc/internal/testrunner"
	"github.com/microsoft/TypeScript/tsc/internal/testutil/harnessutil"
	"github.com/microsoft/TypeScript/tsc/internal/tspath"
	"github.com/microsoft/TypeScript/tsc/internal/vfs/osvfs"
	"github.com/microsoft/TypeScript/tsc/tsrshypercase/go/dump"
	"github.com/sdboyer/hypercase"
	"github.com/sdboyer/hypercase/decl"
)

func init() {
	hypercase.Register(
		project,
		hypercase.Root("corpus"),
		hypercase.RootPackage(),
		hypercase.ChildProcess(),
		compilerType,
		projectType,
		hypercase.Own(
			units,
			compile,
			baselineSuite("errors", "errors.txt", "The test's error baseline in the case's configuration.", "The error baseline, named as upstream names it: the test's configured name, then .errors.txt, with a newline appended, since an archive can't hold a file without a final newline."),
			baselineSuite("types", "types", "The test's types baseline in the case's configuration.", "The types baseline, named as upstream names it: the test's configured name, then .types, with a newline appended, since an archive can't hold a file without a final newline."),
			baselineSuite("symbols", "symbols", "The test's symbols baseline in the case's configuration.", "The symbols baseline, named as upstream names it: the test's configured name, then .symbols, with a newline appended, since an archive can't hold a file without a final newline."),
			baselineSuite("js", "js", "The test's emit baseline in the case's configuration.", "The emit baseline, named as upstream names it: the test's configured name, then .js, with a newline appended, since an archive can't hold a file without a final newline."),
			program,
			load,
			tsc,
			dumpSuite("ast", "Dumps the AST of each of the program's source files that the input wrote, as the AST oracle prints it.", "Each such file's name, then the AST oracle's dump of it, but its last two lines.", dump.AST),
			dumpSuite("binder", "Dumps the binder's results for each of the program's source files that the input wrote, as the binder oracle prints them.", "Each such file's name, then the binder oracle's dump of it.", dump.Binder),
			parse,
			bind,
			checkers4,
			reversedFiles,
			mutated,
		),
	)
}

func TestCorpus(t *testing.T) { hypercase.Test(t) }

func TestMain(m *testing.M) {
	core.ApplyDebugStackLimit()
	os.Exit(m.Run())
}

var project = decl.Project{
	UpdateVar: "TSRS_HYPERCASE_UPDATE",
	IssueLinks: []decl.IssueLink{
		{Pattern: `tsrs#(\d+)`, URL: "https://github.com/oxc-project/tsrs/issues/$1"},
		{Pattern: `hypercase#(\d+)`, URL: "https://github.com/sdboyer/hypercase/issues/$1"},
	},
}

// ---- input types

// Compiler is an upstream compiler test: in/test/<its path under tsc/testdata>, and in a variant in/configuration/name.
type Compiler struct{ fs.FS }

var compilerType = decl.Type[Compiler]{
	Dir:         "compiler",
	Description: "An upstream compiler test: its harness-format file under in/test/, at its path in microsoft/TypeScript's tsc/testdata, and, in a variant, in/configuration/name, the one configuration of the test's directives the variant runs, as upstream's harness names it.",
}

func all(pattern, description string) decl.Output {
	return decl.Output{Pattern: pattern, Description: description, Inputs: decl.AllInputs}
}

func errorTxt(description string) decl.Output { return all("error.txt", description) }

// ---- units

// Units is a compiler test split into its units, read from upstream's file at the pin.
type Units struct {
	// path is the test's path on disk, in ts-ref.
	path string
	// config names the configuration the case runs, as upstream names it; "" for a base input.
	config string
	// content is the test file's text, as the harness reads it.
	content        string
	configurations []*harnessutil.NamedTestConfiguration
	payload        testCaseContent
}

func rfp(p string) tspath.RootedFilePath {
	return tspath.RootedFilePath(tspath.RootedPathFromAbsolute(p))
}

var units = hypercase.Converter[Compiler, *Units]{
	Name:        "units",
	Description: "Splits the test file, read from upstream's checkout at the pin, into its units, as upstream's harness does, after checking that the archive holds the same file.",
	Outputs: []decl.Output{
		errorTxt("Why the test can't be split: its file can't be read, or its directives give no configurations the harness reads."),
		all("units.txt", "The case's configuration, the test's current directory, symlinks and file-wide options, then each unit's name, length and text, in order."),
	},
	Run: func(t *hypercase.T, in Compiler) (*Units, error) {
		var tests []string
		err := fs.WalkDir(in, "test", func(p string, d fs.DirEntry, err error) error {
			if err != nil {
				return err
			}
			if !d.IsDir() {
				tests = append(tests, p)
			}
			return nil
		})
		if err != nil {
			return nil, err
		}
		if len(tests) != 1 {
			return nil, fmt.Errorf("in/test/ holds %d files, and a compiler test is one", len(tests))
		}
		rel := strings.TrimPrefix(tests[0], "test/")
		held, err := fs.ReadFile(in, tests[0])
		if err != nil {
			return nil, err
		}
		path := filepath.Join(repo.TestDataPath(), filepath.FromSlash(rel))
		raw, err := os.ReadFile(path)
		if err != nil {
			return nil, fmt.Errorf("reading upstream's %s: %w", rel, err)
		}
		if string(held) != string(raw) && string(held) != string(raw)+"\n" {
			t.Errorf("the archive's in/test/%s isn't upstream's file at the pin", rel)
		}
		u := &Units{path: path}
		if b, err := fs.ReadFile(in, "configuration/name"); err == nil {
			u.config = strings.TrimRight(string(b), " \t\r\n")
		}
		content, ok := osvfs.FS().ReadFile(rfp(path))
		if !ok {
			return nil, fmt.Errorf("reading upstream's %s", rel)
		}
		u.content = content
		if !t.Testing(func(tt *testing.T) { u.configurations = configurations(tt, content) }) {
			return nil, errors.New("the test's directives give no configurations the harness reads")
		}
		u.payload = makeUnitsFromTest(content, path, nil)
		t.WriteFile("units.txt", []byte(renderUnits(u)))
		return u, nil
	},
}

func renderUnits(u *Units) string {
	var s strings.Builder
	config := u.config
	if config == "" {
		config = "-"
	}
	fmt.Fprintf(&s, "configuration %s\n", config)
	dir := u.payload.rawCurrentDirectory
	if dir == "" {
		dir = srcFolder.AsString()
	}
	fmt.Fprintf(&s, "current directory %s\n", dir)
	for _, link := range slices.Sorted(maps.Keys(u.payload.symlinks)) {
		fmt.Fprintf(&s, "symlink %s -> %s\n", link, u.payload.symlinks[link])
	}
	for _, k := range slices.Sorted(maps.Keys(u.payload.globalOptions)) {
		fmt.Fprintf(&s, "option %s=%s\n", k, u.payload.globalOptions[k])
	}
	for _, unit := range u.payload.testUnitData {
		fmt.Fprintf(&s, "unit %s %d\n", unit.name, len(unit.content))
		s.WriteString(unit.content)
		s.WriteByte('\n')
	}
	return s.String()
}

// unconfigured is the error of a base input whose test runs only configured: upstream runs no unconfigured case of it.
func unconfigured(u *Units) error {
	if u.config == "" && len(u.configurations) > 1 {
		return fmt.Errorf("the test's directives give %d configurations, and its base input runs none of them: each variant runs one", len(u.configurations))
	}
	return nil
}

// configuration is the named configuration the case runs: nil where the test has none of that name.
func (u *Units) configuration() *harnessutil.NamedTestConfiguration {
	for _, c := range u.configurations {
		if c.Name == u.config {
			return c
		}
	}
	return nil
}

var tsExtension = regexp.MustCompile(`\.tsx?$`)

// stem is the name of the case's baselines, less their extensions: the test's configured name, as newCompilerTest
// gives it, less its extension, as the tsbaseline functions remove it.
func (u *Units) stem() string {
	basename := tspath.GetBaseFileName(u.path)
	configured := basename
	if u.config != "" {
		ext := tspath.GetAnyExtensionFromPath(basename, nil, tspath.CaseSensitive)
		configured = fmt.Sprintf("%s(%s)%s", basename[:len(basename)-len(ext)], u.config, ext)
	}
	return tsExtension.ReplaceAllString(configured, "")
}

// ---- compile and its baselines

// Baselines are the baselines upstream's harness, or tsrs's port of it, makes for a test in one configuration, by file
// name.
type Baselines map[string]string

var baselineExtensions = []string{"errors.txt", "types", "symbols", "js"}

// harnessRuns holds the baselines of each test upstream's harness has run in this process, by the test's path: the
// harness runs every configuration of a test at once.
var harnessRuns = struct {
	sync.Mutex
	byPath map[string]map[string]string
}{byPath: map[string]map[string]string{}}

// runHarness runs upstream's compiler-test runner on the case's test, in every configuration, and gives the baselines
// of all of them. The runner runs the tests its -run flag's second element names, and compares each baseline with its
// reference, writing it under testdata/baselines/local only where they differ: so each baseline is the local file if
// there is one, else the reference, and absent where neither is, or where the runner asks for the reference's
// deletion.
func runHarness(t *hypercase.T, u *Units) (map[string]string, bool) {
	harnessRuns.Lock()
	defer harnessRuns.Unlock()
	if files, ok := harnessRuns.byPath[u.path]; ok {
		return files, true
	}
	run := flag.Lookup("test.run")
	prev := run.Value.String()
	if err := run.Value.Set("^TestCorpus$/^" + regexp.QuoteMeta(tspath.GetBaseFileName(u.path))); err != nil {
		panic(err)
	}
	ok := t.Testing(func(tt *testing.T) {
		testrunner.NewCompilerBaselineRunner(testrunner.TestTypeRegression).RunTests(tt)
	})
	if err := run.Value.Set(prev); err != nil {
		panic(err)
	}
	names := []string{""}
	if len(u.configurations) > 1 {
		names = names[:0]
		for _, c := range u.configurations {
			names = append(names, c.Name)
		}
	}
	files := map[string]string{}
	baselines := filepath.Join(repo.TestDataPath(), "baselines")
	for _, name := range names {
		stem := (&Units{path: u.path, config: name}).stem()
		for _, ext := range baselineExtensions {
			file := stem + "." + ext
			local := filepath.Join(baselines, "local", "compiler", file)
			if _, err := os.Stat(local + ".delete"); err == nil {
				continue
			}
			for _, p := range []string{local, filepath.Join(baselines, "reference", "compiler", file)} {
				if b, err := os.ReadFile(p); err == nil {
					files[file] = string(b)
					break
				}
			}
		}
	}
	harnessRuns.byPath[u.path] = files
	return files, ok
}

var compile = hypercase.Converter[*Units, Baselines]{
	Name:        "compile",
	Description: "Runs the compiler-test harness on the test in the case's configuration, and keeps the baselines it makes: upstream's harness itself in Go, tsrs's port of it in Rust.",
	Outputs: []decl.Output{
		errorTxt("Why the case has no baselines: it is the base input of a test that runs only configured."),
	},
	Run: func(t *hypercase.T, u *Units) (Baselines, error) {
		if err := unconfigured(u); err != nil {
			return nil, err
		}
		files, ok := runHarness(t, u)
		if !ok {
			t.Error("the harness failed")
		}
		stem := u.stem()
		b := Baselines{}
		for _, ext := range baselineExtensions {
			if text, ok := files[stem+"."+ext]; ok {
				b[stem+"."+ext] = text
			}
		}
		return b, nil
	},
}

func baselineSuite(name, ext, description, output string) hypercase.Suite[Baselines] {
	return hypercase.Suite[Baselines]{
		Name:        name,
		Description: description,
		Outputs:     []decl.Output{all("*."+ext, output)},
		Run: func(t *hypercase.T, b Baselines) {
			for _, file := range slices.Sorted(maps.Keys(b)) {
				if strings.HasSuffix(file, "."+ext) {
					t.WriteFile(file, []byte(b[file]+"\n"))
				}
			}
		},
	}
}

// ---- the program, and the dumps over it

// ProgramOf is a program the compiler built, and the files of it that the input wrote, by file name.
type ProgramOf struct {
	program compiler.ProgramLike
	inputs  map[string]bool
}

var program = hypercase.Converter[*Units, *ProgramOf]{
	Name:        "program",
	Description: "Builds the program the compiler-test harness builds for the test in the case's configuration.",
	Outputs: []decl.Output{
		errorTxt("Why the case has no program: it is the base input of a test that runs only configured."),
	},
	Run: func(t *hypercase.T, u *Units) (*ProgramOf, error) {
		if err := unconfigured(u); err != nil {
			return nil, err
		}
		var harnessConfig harnessutil.TestConfiguration
		if c := u.configuration(); c != nil {
			harnessConfig = maps.Clone(c.Config)
		}
		content := makeUnitsFromTest(u.content, u.path, harnessConfig)
		s := splitUnits(content, harnessConfig)
		inputs := map[string]bool{}
		for _, f := range slices.Concat(s.tsConfigFiles, s.toBeCompiled, s.otherFiles) {
			inputs[f.UnitName] = true
		}
		var result *harnessutil.CompilationResult
		if !t.Testing(func(tt *testing.T) {
			result = harnessutil.CompileFiles(tt, s.toBeCompiled, s.otherFiles, harnessConfig, content.tsConfig, s.currentDirectory, content.symlinks)
		}) {
			return nil, errors.New("the harness failed to compile the test")
		}
		return &ProgramOf{program: result.Program, inputs: inputs}, nil
	},
}

func dumpSuite(name, description, output string, dumpOf func(*ast.SourceFile) string) hypercase.Suite[*ProgramOf] {
	file := name + ".txt"
	return hypercase.Suite[*ProgramOf]{
		Name:        name,
		Description: description,
		Outputs:     []decl.Output{all(file, output)},
		Run: func(t *hypercase.T, p *ProgramOf) {
			var s strings.Builder
			for _, f := range p.program.GetSourceFiles() {
				if p.inputs[f.FileName().AsString()] {
					fmt.Fprintf(&s, "=== %s\n", f.FileName().AsString())
					s.WriteString(dumpOf(f))
				}
			}
			t.WriteFile(file, []byte(s.String()))
		},
	}
}

// ---- parse and bind alone, with options rebuilt from the directives

// Parsed holds the units parse gave, each parsed alone.
type Parsed []*ast.SourceFile

var scriptExtensions = []string{".d.ts", ".ts", ".tsx", ".js", ".jsx", ".mts", ".cts", ".mjs", ".cjs"}

var parse = hypercase.Converter[*Units, Parsed]{
	Name:        "parse",
	Description: "Parses each unit with a script extension alone, with parse options rebuilt from the case's configuration and the test's directives, as the AST oracle rebuilds them: JSX for jsx react-jsx or react-jsxdev, forced module detection for moduleDetection force or a .cjs, .cts, .mjs or .mts file, and neither for a declaration file.",
	Outputs: []decl.Output{
		all("ast.txt", "Each parsed unit's file name, then the AST oracle's dump of it, but its last two lines."),
	},
	Run: func(t *hypercase.T, u *Units) (Parsed, error) {
		var config harnessutil.TestConfiguration
		if u.config != "" {
			if c := u.configuration(); c != nil {
				config = c.Config
			}
		}
		option := func(key string) string {
			v, ok := config[key]
			if !ok {
				v = u.payload.globalOptions[key]
			}
			return strings.ToLower(v)
		}
		jsx := option("jsx") == "react-jsx" || option("jsx") == "react-jsxdev"
		forceAll := option("moduledetection") == "force"
		currentDirectory := srcFolder
		if u.payload.rawCurrentDirectory != "" {
			currentDirectory = tspath.ToRootedDirectoryPath(u.payload.rawCurrentDirectory, srcFolder)
		}
		var files Parsed
		var s strings.Builder
		for _, unit := range u.payload.testUnitData {
			name := tspath.GetNormalizedAbsolutePath(unit.name, currentDirectory)
			if !slices.ContainsFunc(scriptExtensions, func(e string) bool { return strings.HasSuffix(name, e) }) {
				continue
			}
			dts := tspath.IsDeclarationFileName(name)
			force := forceAll || slices.ContainsFunc([]string{".cjs", ".cts", ".mjs", ".mts"}, func(e string) bool { return strings.HasSuffix(name, e) })
			opts := ast.SourceFileParseOptions{
				FileName: rfp(name),
				PathKey:  tspath.PathKey(name),
				ExternalModuleIndicatorOptions: ast.ExternalModuleIndicatorOptions{
					JSX:   jsx && !dts,
					Force: force && !dts,
				},
			}
			file := parser.ParseSourceFile(opts, unit.content, core.EnsureScriptKindFromFileName(rfp(name)))
			fmt.Fprintf(&s, "=== %s\n", name)
			s.WriteString(dump.AST(file))
			files = append(files, file)
		}
		t.WriteFile("ast.txt", []byte(s.String()))
		return files, nil
	},
}

var bind = hypercase.Suite[Parsed]{
	Name:        "bind",
	Description: "Binds each unit parse gave, alone.",
	Outputs: []decl.Output{
		all("binder.txt", "Each bound unit's file name, then the binder oracle's dump of it."),
	},
	Run: func(t *hypercase.T, p Parsed) {
		var s strings.Builder
		for _, f := range p {
			binder.BindSourceFile(f)
			fmt.Fprintf(&s, "=== %s\n", f.FileName().AsString())
			s.WriteString(dump.Binder(f))
		}
		t.WriteFile("binder.txt", []byte(s.String()))
	},
}

package corpus

// The project corpus, tsrs's regressions: the tsc test, which runs tsc -p on a project, and the load converter, which
// builds the program tsc -p builds for it. The command line hands back no program but to an incremental build's
// testing hooks, so load builds it as the command's non-incremental path does. Keep in sync with
// hypercase/rust/tests/corpus/load.rs.

import (
	"context"
	"errors"
	"fmt"
	"io"
	"io/fs"
	"strings"
	"time"

	"github.com/microsoft/TypeScript/tsc/internal/bundled"
	"github.com/microsoft/TypeScript/tsc/internal/compiler"
	"github.com/microsoft/TypeScript/tsc/internal/core"
	"github.com/microsoft/TypeScript/tsc/internal/execute"
	"github.com/microsoft/TypeScript/tsc/internal/tsoptions"
	"github.com/microsoft/TypeScript/tsc/internal/tspath"
	"github.com/microsoft/TypeScript/tsc/internal/vfs"
	"github.com/microsoft/TypeScript/tsc/internal/vfs/vfstest"
	"github.com/sdboyer/hypercase"
	"github.com/sdboyer/hypercase/decl"
)

// Project is a project from tsrs's regressions: its files under in/project/.
type Project struct{ fs.FS }

var projectType = decl.Type[Project]{
	Dir:           "project",
	Description:   "A project from tsrs's regressions: its files under in/project/, its tsconfig.json among them, as tsc -p reads them.",
	Perturbations: []decl.Perturbation[Project]{checkers4, reversedFiles, mutated},
}

// projectRoot is where the project's files are, and the command's current directory.
const projectRoot = "/project"

// tscSys is the command's system: the project's files and the bundled default libraries, and what the command writes.
type tscSys struct {
	fs  vfs.FS
	out strings.Builder
}

func (s *tscSys) Writer() io.Writer      { return &s.out }
func (s *tscSys) ErrorWriter() io.Writer { return io.Discard }
func (s *tscSys) FS() vfs.FS             { return s.fs }
func (s *tscSys) DefaultLibraryPath() tspath.RootedDirectoryPath {
	return bundled.LibPath()
}
func (s *tscSys) GetCurrentDirectory() tspath.RootedDirectoryPath {
	return tspath.RootedDirectoryPathFromNormalized(projectRoot)
}
func (s *tscSys) WriteOutputIsTTY() bool                       { return false }
func (s *tscSys) GetWidthOfTerminal() int                      { return 0 }
func (s *tscSys) GetEnvironmentVariable(string) (string, bool) { return "", false }
func (s *tscSys) Now() time.Time                               { return time.Now() }
func (s *tscSys) SinceStart() time.Duration                    { return 0 }
func (s *tscSys) Spawn([]string, string, io.Writer) (io.ReadWriteCloser, error) {
	return nil, errors.New("the harness starts no processes")
}

// sysOf is the command's system for a project: its files at projectRoot and the bundled default libraries.
func sysOf(in Project) (*tscSys, error) {
	files := map[string]string{}
	err := fs.WalkDir(in, "project", func(p string, d fs.DirEntry, err error) error {
		if err != nil || d.IsDir() {
			return err
		}
		data, err := fs.ReadFile(in, p)
		files[projectRoot+"/"+strings.TrimPrefix(p, "project/")] = string(data)
		return err
	})
	if err != nil {
		return nil, err
	}
	return &tscSys{fs: bundled.WrapFS(vfstest.FromMap(files, tspath.CaseSensitive))}, nil
}

var tsc = hypercase.Suite[Project]{
	Name:        "tsc",
	Description: "Runs tsc -p . --pretty false on the project, with --singleThreaded unless its tsconfig.json sets checkers, its files at /project beside the bundled default libraries.",
	Outputs: []decl.Output{
		all("expected.txt", "What the command wrote, as a regression's expected.txt holds it."),
	},
	Run: func(t *hypercase.T, in Project) {
		sys, err := sysOf(in)
		if err != nil {
			t.Fatal(err)
		}
		args := []string{"-p", ".", "--pretty", "false"}
		if !setsCheckers(in) {
			args = append(args, "--singleThreaded")
		}
		execute.CommandLine(context.Background(), sys, args, nil)
		t.WriteFile("expected.txt", []byte(sys.out.String()))
	},
}

var load = hypercase.Converter[Project, *ProgramOf]{
	Name:        "load",
	Description: "Builds and checks the program tsc -p . builds for the project, its files at /project beside the bundled default libraries, as the command's non-incremental path builds it, without the command's own options.",
	Outputs: []decl.Output{
		all("error.txt", "Why the project has no program: its tsconfig.json can't be read."),
	},
	Run: func(t *hypercase.T, in Project) (*ProgramOf, error) {
		sys, err := sysOf(in)
		if err != nil {
			return nil, err
		}
		configFileName := tspath.RootedFilePathFromNormalized(projectRoot + "/tsconfig.json")
		path := sys.fs.CaseSensitivity().PathKey(tspath.RootedPath(configFileName))
		config, errs := tsoptions.GetParsedCommandLineOfConfigFilePath(configFileName, path, &core.CompilerOptions{}, nil, tsoptions.NewDefaultParseConfigHost(sys.fs), nil)
		if len(errs) != 0 {
			return nil, fmt.Errorf("reading tsconfig.json gave %d errors", len(errs))
		}
		host := compiler.NewCachedFSCompilerHost(sys.fs, bundled.LibPath(), nil, nil, nil)
		ctx := context.Background()
		program, err := compiler.NewProgram(ctx, compiler.ProgramOptions{Config: config, Host: host})
		if err != nil {
			return nil, fmt.Errorf("building the program was canceled: %v", err)
		}
		program.GetSemanticDiagnostics(ctx, nil)
		inputs := map[string]bool{}
		for _, f := range program.GetSourceFiles() {
			if name := f.FileName().AsString(); strings.HasPrefix(name, projectRoot+"/") {
				inputs[name] = true
			}
		}
		return &ProgramOf{program: program, inputs: inputs}, nil
	},
}

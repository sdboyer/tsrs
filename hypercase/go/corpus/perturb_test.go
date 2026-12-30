package corpus

// Perturbations of the project corpus: edits that tsrs's ad hoc multi-run checks make by hand (a checker count, the
// order of the root files, tools/mutate's mutations, fast mode), declared so that each variant runs through every
// test of the project corpus in both languages. Keep in sync with hypercase/rust/tests/corpus/perturb.rs.

import (
	"bytes"
	"errors"
	"fmt"
	"io/fs"
	"os/exec"
	"path/filepath"
	"runtime"
	"slices"
	"strings"

	"github.com/sdboyer/hypercase/decl"
	"github.com/sdboyer/jenny"
)

// projectFiles is a project's files by their paths in its input view, project/ included, in path order.
func projectFiles(in Project) ([]string, map[string][]byte, error) {
	var paths []string
	data := map[string][]byte{}
	err := fs.WalkDir(in, "project", func(p string, d fs.DirEntry, err error) error {
		if err != nil || d.IsDir() {
			return err
		}
		b, err := fs.ReadFile(in, p)
		paths = append(paths, p)
		data[p] = b
		return err
	})
	slices.Sort(paths)
	return paths, data, err
}

// variant is a project's files with the edited ones replaced, as a perturbation's jenny returns them.
func variant(paths []string, data map[string][]byte, edited map[string][]byte) jenny.Files {
	var files jenny.Files
	for _, p := range paths {
		b := data[p]
		if e, ok := edited[p]; ok {
			b = e
		}
		files = append(files, jenny.NewFile(p, b))
	}
	return files
}

const tsconfigPath = "project/tsconfig.json"

// tsconfigEdit is a perturbation that edits the project's tsconfig.json with edit, which returns the edited text, or
// why the project's text can't take the edit.
func tsconfigEdit(name, description string, edit func(string) (string, string)) decl.Perturbation[Project] {
	return decl.Perturbation[Project]{
		Name:        name,
		Description: description,
		Probe: func(base Project) (string, bool) {
			b, err := fs.ReadFile(base, tsconfigPath)
			if err != nil {
				return "the project has no tsconfig.json", false
			}
			_, why := edit(string(b))
			return why, why == ""
		},
		Jenny: jenny.For[Project]().New(name, func(base Project) (jenny.Files, error) {
			paths, data, err := projectFiles(base)
			if err != nil {
				return nil, err
			}
			text, why := edit(string(data[tsconfigPath]))
			if why != "" {
				return nil, errors.New(why)
			}
			return variant(paths, data, map[string][]byte{tsconfigPath: []byte(text)}), nil
		}),
	}
}

// withCheckers is a tsconfig.json's text with "checkers": 4 first in its compilerOptions, or why it can't take it.
func withCheckers(text string) (string, string) {
	if strings.Contains(text, `"checkers"`) || strings.Contains(text, `"singleThreaded"`) {
		return "", "its tsconfig.json already sets how many checkers run"
	}
	i := strings.Index(text, `"compilerOptions"`)
	if i < 0 {
		return "", "its tsconfig.json has no compilerOptions"
	}
	j := strings.IndexByte(text[i:], '{')
	if j < 0 {
		return "", "its tsconfig.json's compilerOptions isn't an object"
	}
	j += i + 1
	if strings.HasPrefix(strings.TrimLeft(text[j:], " \t\r\n"), "}") {
		return "", "its tsconfig.json's compilerOptions is empty"
	}
	return text[:j] + `"checkers": 4, ` + text[j:], ""
}

// withReversedFiles is a tsconfig.json's text with its files list reversed, or why it can't take it.
func withReversedFiles(text string) (string, string) {
	if strings.Contains(text, `"include"`) {
		return "", "its tsconfig.json has include, whose files follow the list's"
	}
	i := strings.Index(text, `"files"`)
	if i < 0 {
		return "", "its tsconfig.json lists no files"
	}
	j := strings.IndexByte(text[i:], '[')
	if j < 0 {
		return "", "its tsconfig.json's files isn't a list"
	}
	j += i + 1
	k := strings.IndexByte(text[j:], ']')
	if k < 0 {
		return "", "its tsconfig.json's files list doesn't end"
	}
	k += j
	var names []string
	for _, s := range strings.Split(text[j:k], ",") {
		s = strings.Trim(s, " \t\r\n")
		if len(s) < 2 || s[0] != '"' || s[len(s)-1] != '"' {
			return "", "its tsconfig.json's files list holds something other than names"
		}
		names = append(names, s)
	}
	if len(names) < 2 {
		return "", "its tsconfig.json lists fewer than two files"
	}
	slices.Reverse(names)
	return text[:j] + strings.Join(names, ", ") + text[k:], ""
}

var checkers4 = tsconfigEdit("checkers-4",
	`The project's tsconfig.json with "checkers": 4 first in its compilerOptions, so tsc checks the project on four checkers, its default count, where the base runs one.`,
	withCheckers)

var reversedFiles = tsconfigEdit("reversed-files",
	"The project's tsconfig.json with its files list in reverse order, so the program takes its root files, and checks them, in the opposite order.",
	withReversedFiles)

// mutateScript is hypercase/mutate-one.mjs, which both languages run for the mutated perturbation.
var mutateScript = func() string {
	_, file, _, _ := runtime.Caller(0)
	return filepath.Join(filepath.Dir(file), "..", "..", "mutate-one.mjs")
}()

// mutable reports whether p is a source file tools/mutate mutates: a .ts file that isn't a declaration file.
func mutable(p string) bool {
	return strings.HasSuffix(p, ".ts") && !strings.HasSuffix(p, ".d.ts")
}

var mutated = decl.Perturbation[Project]{
	Name:        "mutated",
	Description: "One edit from tsrs's tools/mutate in each .ts source file that isn't a declaration file, picked by a fixed seed and the file's path as a tools/mutate batch picks its first attempt at the file, and not checked for syntax.",
	Probe: func(base Project) (string, bool) {
		paths, _, err := projectFiles(base)
		if err == nil && slices.ContainsFunc(paths, mutable) {
			return "", true
		}
		return "the project has no .ts source file that isn't a declaration file", false
	},
	Jenny: jenny.For[Project]().New("mutated", func(base Project) (jenny.Files, error) {
		paths, data, err := projectFiles(base)
		if err != nil {
			return nil, err
		}
		edited := map[string][]byte{}
		for _, p := range paths {
			if !mutable(p) {
				continue
			}
			cmd := exec.Command("node", mutateScript, "1", strings.TrimPrefix(p, "project/"))
			cmd.Stdin = bytes.NewReader(data[p])
			var stderr bytes.Buffer
			cmd.Stderr = &stderr
			out, err := cmd.Output()
			var exit *exec.ExitError
			if errors.As(err, &exit) && exit.ExitCode() == 3 {
				continue
			}
			if err != nil {
				return nil, fmt.Errorf("mutate-one.mjs on %s: %v: %s", p, err, stderr.String())
			}
			edited[p] = out
		}
		if len(edited) == 0 {
			return nil, errors.New("no mutation applies to any of the project's source files")
		}
		return variant(paths, data, edited), nil
	}),
}

// tsrsArgsPath is an input file of tsrs-only command-line arguments, one to a line, which the tsc test gives tsrs in
// place of --singleThreaded, and which tsgo, which has none of them, ignores.
const tsrsArgsPath = "tsrs/args"

var fastRandom2 = decl.Perturbation[Project]{
	Name:        "fast-random-2",
	Description: "The project, and tsrs/args, which holds --fast --checkers 2 --checkerAssignment random:2: tsrs's fast mode on two checkers, with files assigned to them at random from seed 2, as tsrs's determinism job runs regressions, held to tsgo's single-threaded output.",
	Jenny: jenny.For[Project]().New("fast-random-2", func(base Project) (jenny.Files, error) {
		paths, data, err := projectFiles(base)
		if err != nil {
			return nil, err
		}
		return append(variant(paths, data, nil), jenny.NewFile(tsrsArgsPath, []byte("--fast\n--checkers\n2\n--checkerAssignment\nrandom:2\n"))), nil
	}),
}

// setsCheckers reports whether the project's tsconfig.json sets how many checkers run, as the checkers-4 variant's
// does, which --singleThreaded would override.
func setsCheckers(in Project) bool {
	b, err := fs.ReadFile(in, tsconfigPath)
	return err == nil && strings.Contains(string(b), `"checkers"`)
}

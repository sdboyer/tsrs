package corpus

// Copies of the unexported glue in upstream's compiler-test runner (tsc/internal/testrunner at the pin) that the
// harness needs outside a run of the runner itself: reading a test's directives and configurations, and splitting it
// into units. Keep each in sync with the function it names.

import (
	"regexp"
	"slices"
	"strings"
	"testing"

	"github.com/microsoft/TypeScript/tsc/internal/ast"
	"github.com/microsoft/TypeScript/tsc/internal/collections"
	"github.com/microsoft/TypeScript/tsc/internal/core"
	"github.com/microsoft/TypeScript/tsc/internal/parser"
	"github.com/microsoft/TypeScript/tsc/internal/testrunner"
	"github.com/microsoft/TypeScript/tsc/internal/testutil/harnessutil"
	"github.com/microsoft/TypeScript/tsc/internal/tsoptions"
	"github.com/microsoft/TypeScript/tsc/internal/tsoptions/tsoptionstest"
	"github.com/microsoft/TypeScript/tsc/internal/tspath"
)

// srcFolder is compiler_runner.go's srcFolder.
var srcFolder = tspath.RootedDirectoryPathFromNormalized("/.src")

// compilerTestVaryBy is compiler_runner.go's compilerTestVaryBy.
var compilerTestVaryBy = func() *collections.Set[string] {
	s := compilerVaryBy.Clone()
	s.Add("checkorder")
	s.Add("runexternalcode")
	return s
}()

// optionRegex is test_case_parser.go's optionRegex.
var optionRegex = regexp.MustCompile(`(?m)^\/{2}\s*@(\w+)\s*:\s*([^\r\n]*)`)

// extractCompilerSettings is test_case_parser.go's extractCompilerSettings.
func extractCompilerSettings(content string) map[string]string {
	opts := make(map[string]string)
	for _, match := range optionRegex.FindAllStringSubmatch(content, -1) {
		opts[strings.ToLower(match[1])] = strings.TrimSuffix(strings.TrimSpace(match[2]), ";")
	}
	return opts
}

// configurations is getCompilerFileBasedTest's expansion of a test's directives into its configurations.
func configurations(t *testing.T, content string) []*harnessutil.NamedTestConfiguration {
	return harnessutil.GetFileBasedTestConfigurations(t, extractCompilerSettings(content), compilerTestVaryBy)
}

type testUnit struct {
	content string
	name    string
}

// testCaseContent is test_case_parser.go's testCaseContent, with what ParseTestFilesAndSymlinks gives that
// makeUnitsFromTest drops: the raw current directory and the file-wide options.
type testCaseContent struct {
	testUnitData         []*testUnit
	tsConfig             *tsoptions.ParsedCommandLine
	tsConfigFileUnitData *testUnit
	symlinks             map[string]string
	rawCurrentDirectory  string
	globalOptions        map[string]string
}

// makeUnitsFromTest is test_case_parser.go's makeUnitsFromTest.
func makeUnitsFromTest(code string, fileName string, configuration harnessutil.TestConfiguration) testCaseContent {
	testUnits, symlinks, rawCurrentDirectory, globalOptions, _ := testrunner.ParseTestFilesAndSymlinks(
		code,
		fileName,
		func(filename string, content string, fileOptions map[string]string) (*testUnit, error) {
			return &testUnit{content: content, name: filename}, nil
		},
	)

	currentDirectory := srcFolder
	if rawCurrentDirectory != "" {
		currentDirectory = tspath.ToRootedDirectoryPath(rawCurrentDirectory, srcFolder)
	}

	allFiles := make(map[string]string)
	for _, data := range testUnits {
		allFiles[tspath.ToRootedFilePath(data.name, currentDirectory).AsString()] = data.content
	}
	configFS := tsoptionstest.NewVFSWithSymlinks(allFiles, symlinks, currentDirectory, tspath.CaseSensitive)

	runExternalCode, ok := configuration["runexternalcode"]
	if !ok {
		runExternalCode = globalOptions["runexternalcode"]
	}
	var existingOptions *core.CompilerOptions
	if runExternalCode == "true" {
		existingOptions = &core.CompilerOptions{RunExternalCode: core.TSTrue}
	}

	var tsConfig *tsoptions.ParsedCommandLine
	var tsConfigFileUnitData *testUnit
	for i, data := range testUnits {
		if harnessutil.GetConfigNameFromFileName(data.name) != "" {
			configFileName := tspath.ToRootedFilePath(data.name, currentDirectory)
			path := configFS.CaseSensitivity().PathKey(tspath.RootedPath(configFileName))
			configJson := parser.ParseSourceFile(ast.SourceFileParseOptions{
				FileName: configFileName,
				PathKey:  path,
			}, data.content, core.ScriptKindJSON)
			tsConfigSourceFile := &tsoptions.TsConfigSourceFile{
				SourceFile: configJson,
			}
			configDir := configFileName.Directory()
			tsConfig = tsoptions.ParseJsonSourceFileConfigFileContent(
				tsConfigSourceFile,
				tsoptions.NewDefaultParseConfigHost(configFS),
				configDir,
				existingOptions,
				nil,
				nil,
				nil,
			)
			tsConfigFileUnitData = data
			testUnits = slices.Delete(testUnits, i, i+1)
			break
		}
	}

	return testCaseContent{
		testUnitData:         testUnits,
		tsConfig:             tsConfig,
		tsConfigFileUnitData: tsConfigFileUnitData,
		symlinks:             symlinks,
		rawCurrentDirectory:  rawCurrentDirectory,
		globalOptions:        globalOptions,
	}
}

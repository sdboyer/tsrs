// The Rust side of the hypercase spike (notes/hypercase-spike.md): tsrs's compiler-test harness over the corpus root
// hypercase/corpus, as one language of the matrix whose other language is upstream's Go harness, in hypercase/go.
// Every test here has a Go twin of the same name, description and outputs, and the two commit identical files but
// where a gap or an accepted difference says otherwise.
//
//   cargo test --test corpus                            (normal run)
//   TSRS_HYPERCASE_UPDATE=1 cargo test --test corpus    (update)

mod ast_dump;
mod binder_dump;
mod load;
mod perturb;

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use std::sync::OnceLock;

use hypercase::archive::{Name, View};
use hypercase::decl::{CorpusType, CorpusView, Inputs, IssueLink, Output, Project, Type, UpdateVar};
use hypercase::{Converter, Error, Registration, Suite, T};
use jenny::fs::{Fs, Step, walk_dir};
use tsrs_ast::SourceFile;
use tsrs_core::P;
use tsrs_core::tspath;
use tsrs_testrunner::compile::{self, Compiled};
use tsrs_testrunner::compiler_runner::{self, Outcome, TestItem};
use tsrs_testrunner::harnessutil::{OptionTable, TestConfiguration};
use tsrs_testrunner::options::{parse_test_ts_config, tsoptions_option_table};
use tsrs_testrunner::test_case_parser::{TestCaseContent, make_units_from_test};

fn table() -> &'static OptionTable {
    static TABLE: OnceLock<OptionTable> = OnceLock::new();
    TABLE.get_or_init(tsoptions_option_table)
}

// ---- input types

/// An upstream compiler test: in/test/<its path under tsc/testdata>, and in a variant in/configuration/name.
pub struct Compiler(CorpusView);

impl CorpusType for Compiler {
    fn from_view(view: CorpusView) -> Compiler {
        Compiler(view)
    }
    fn view(&self) -> &View {
        self.0.view()
    }
}

fn compiler_type() -> Type<Compiler> {
    Type {
        dir: Name::new("compiler"),
        description: "An upstream compiler test: its harness-format file under in/test/, at its path in microsoft/TypeScript's tsc/testdata, and, in a variant, in/configuration/name, the one configuration of the test's directives the variant runs, as upstream's harness names it.".to_owned(),
        perturbations: Vec::new(),
    }
}

fn all(pattern: &str, description: &str) -> Output {
    Output { pattern: pattern.to_owned(), description: description.to_owned(), inputs: Some(Inputs::All) }
}

fn error_txt(description: &str) -> Output {
    Output { pattern: "error.txt".to_owned(), description: description.to_owned(), inputs: Some(Inputs::All) }
}

/// The files of a view under dir, by their paths below it, sorted.
fn files_under(view: &View, dir: &str) -> Vec<(String, Vec<u8>)> {
    let mut out = Vec::new();
    let _ = walk_dir(view, dir, &mut |p, d, err| {
        if let Some(err) = err {
            return Err(err);
        }
        if d.is_some_and(|d| d.is_dir()) {
            return Ok(Step::Continue);
        }
        let data = view.read_file(p)?;
        out.push((p.strip_prefix(&format!("{dir}/")).unwrap_or(p).to_owned(), data));
        Ok(Step::Continue)
    });
    out
}

// ---- units

/// A compiler test split into its units, read from upstream's file at the pin.
pub struct Units {
    /// The test's path on disk, in ts-ref.
    path: String,
    /// The configuration the case runs, as upstream names it; none for a base input.
    config: Option<String>,
    /// The test file's text, as the harness reads it.
    content: String,
    /// How many configurations the test's directives give.
    configurations: usize,
    payload: TestCaseContent,
}

fn units() -> Converter<Compiler, Units> {
    Converter {
        name: Name::new("units"),
        description: "Splits the test file, read from upstream's checkout at the pin, into its units, as upstream's harness does, after checking that the archive holds the same file.".to_owned(),
        outputs: vec![error_txt("Why the test can't be split: its file can't be read, or its directives give no configurations the harness reads."), all(
            "units.txt",
            "The case's configuration, the test's current directory, symlinks and file-wide options, then each unit's name, length and text, in order.",
        )],
        run: Arc::new(|t: &T, input: &Compiler| {
            let view = input.view();
            let tests = files_under(view, "test");
            let [(rel, held)] = tests.as_slice() else {
                return Err(format!("in/test/ holds {} files, and a compiler test is one", tests.len()).into());
            };
            let path = compiler_runner::testdata_path().join(rel);
            let raw = std::fs::read(&path).map_err(|e| format!("reading upstream's {rel}: {e}"))?;
            let mut raw_nl = raw.clone();
            raw_nl.push(b'\n');
            if *held != raw && *held != raw_nl {
                t.error(format!("the archive's in/test/{rel} isn't upstream's file at the pin"));
            }
            let config = view
                .read_file("configuration/name")
                .ok()
                .map(|b| String::from_utf8_lossy(&b).trim_end().to_owned());
            let path = path.to_string_lossy().into_owned();
            let content = compiler_runner::read_test_file(&path);
            let configurations = compiler_runner::get_configurations(&content, table())?.len();
            let payload = make_units_from_test(&content, &path);
            let u = Units { path, config, content, configurations, payload };
            t.write_file("units.txt", render_units(&u));
            Ok(u)
        }),
    }
}

fn render_units(u: &Units) -> String {
    use std::fmt::Write as _;
    let mut s = String::new();
    let _ = writeln!(s, "configuration {}", u.config.as_deref().unwrap_or("-"));
    let _ = writeln!(s, "current directory {}", u.payload.current_directory);
    for (link, target) in &u.payload.symlinks {
        let _ = writeln!(s, "symlink {link} -> {target}");
    }
    let options: BTreeMap<_, _> = u.payload.global_options.iter().collect();
    for (k, v) in options {
        let _ = writeln!(s, "option {k}={v}");
    }
    for unit in &u.payload.test_unit_data {
        let _ = writeln!(s, "unit {} {}", unit.name, unit.content.len());
        s.push_str(&unit.content);
        s.push('\n');
    }
    s
}

/// The error of a base input whose test runs only configured: upstream runs no unconfigured case of it.
fn unconfigured(u: &Units) -> Option<Error> {
    (u.config.is_none() && u.configurations > 1).then(|| {
        format!(
            "the test's directives give {} configurations, and its base input runs none of them: each variant runs one",
            u.configurations
        )
        .into()
    })
}

fn item(u: &Units) -> TestItem {
    let basename = tspath::get_base_file_name(&u.path);
    let config = u.config.clone().unwrap_or_default();
    TestItem {
        suite: "compiler".to_owned(),
        path: u.path.clone(),
        name: compiler_runner::baseline_stem(&compiler_runner::configured_name(&basename, &config)),
        config,
    }
}

// ---- compile and its baselines

/// The baselines upstream's harness, or tsrs's port of it, makes for a test in one configuration, by file name.
pub struct Baselines(BTreeMap<String, String>);

const NO_CONTENT: &str = "<no content>";

fn compile_converter() -> Converter<Units, Baselines> {
    Converter {
        name: Name::new("compile"),
        description: "Runs the compiler-test harness on the test in the case's configuration, and keeps the baselines it makes: upstream's harness itself in Go, tsrs's port of it in Rust.".to_owned(),
        outputs: vec![error_txt("Why the case has no baselines: it is the base input of a test that runs only configured.")],
        run: Arc::new(|t: &T, u: &Units| {
            if let Some(err) = unconfigured(u) {
                return Err(err);
            }
            let item = item(u);
            match compile::run(&item, table()) {
                Outcome::Skip(why) => {
                    t.error(format!("the harness skipped the case: {why}"));
                    Err(why.into())
                }
                Outcome::Error(e) => {
                    t.error(format!("the harness failed: {e}"));
                    Err(e.into())
                }
                Outcome::Baseline(errors, types_and_symbols, js, _) => {
                    let mut files = BTreeMap::new();
                    let mut keep = |ext: &str, text: Result<String, String>| match text {
                        Ok(text) if text != NO_CONTENT => {
                            files.insert(format!("{}.{ext}", item.name), text);
                        }
                        Ok(_) => {}
                        Err(e) => t.error(format!("making the .{ext} baseline panicked: {e}")),
                    };
                    keep("errors.txt", Ok(errors));
                    if let Some(ts) = types_and_symbols {
                        keep("types", ts.types);
                        keep("symbols", ts.symbols);
                    }
                    if let Some(js) = js {
                        keep("js", js);
                    }
                    Ok(Baselines(files))
                }
            }
        }),
    }
}

fn baseline_suite(name: &'static str, ext: &'static str, description: &str, output: &str) -> Suite<Baselines> {
    Suite {
        name: Name::new(name),
        description: description.to_owned(),
        probe: None,
        outputs: vec![all(&format!("*.{ext}"), output)],
        run: Arc::new(move |t: &T, b: &Baselines| {
            for (file, text) in &b.0 {
                if file.ends_with(&format!(".{ext}")) {
                    t.write_file(file, format!("{text}\n"));
                }
            }
        }),
        classifier: None,
    }
}

// ---- the program, and the dumps over it

/// A program the compiler built, and the files of it that the input wrote, by file name.
pub struct ProgramOf {
    program: &'static tsrs_compiler::Program,
    inputs: BTreeSet<String>,
}

fn program_converter() -> Converter<Units, ProgramOf> {
    Converter {
        name: Name::new("program"),
        description: "Builds the program the compiler-test harness builds for the test in the case's configuration.".to_owned(),
        outputs: vec![error_txt("Why the case has no program: it is the base input of a test that runs only configured.")],
        run: Arc::new(|t: &T, u: &Units| {
            if let Some(err) = unconfigured(u) {
                return Err(err);
            }
            let named = compiler_runner::find_configuration(&u.content, table(), u.config.as_deref().unwrap_or(""))?;
            let mut harness_config: TestConfiguration = named.map_or_default(|c| c.config);
            let ts_config = parse_test_ts_config(&u.payload, &harness_config);
            let split = compiler_runner::split_units(
                &u.payload,
                &mut harness_config,
                ts_config.map(|c| c.get().parsed_config.file_names.as_slice()),
            );
            let inputs = split
                .ts_config_files
                .iter()
                .chain(&split.to_be_compiled)
                .chain(&split.other_files)
                .map(|f| f.unit_name.clone())
                .collect();
            match compile::compile_files(
                &split.to_be_compiled,
                &split.other_files,
                Some(&harness_config),
                ts_config,
                &split.current_directory,
                &u.payload.symlinks,
            )? {
                Compiled::Result(r) => Ok(ProgramOf { program: r.program, inputs }),
                Compiled::Unsupported(why) => {
                    t.error(format!("the harness doesn't support the case's options: {why}"));
                    Err(why.into())
                }
            }
        }),
    }
}

fn dump_suite(name: &'static str, description: &str, output: &str, dump: fn(P<SourceFile>) -> String) -> Suite<ProgramOf> {
    let file = format!("{name}.txt");
    Suite {
        name: Name::new(name),
        description: description.to_owned(),
        probe: None,
        outputs: vec![all(&file, output)],
        run: Arc::new(move |t: &T, p: &ProgramOf| {
            let mut s = String::new();
            for &f in p.program.get_source_files() {
                if p.inputs.contains(f.file_name()) {
                    s.push_str(&format!("=== {}\n", f.file_name()));
                    s.push_str(&dump(f));
                }
            }
            t.write_file(&file, s);
        }),
        classifier: None,
    }
}

fn ast_of(f: P<SourceFile>) -> String {
    ast_dump::dump(f.get())
}

// ---- parse and bind alone, with options rebuilt from the directives

/// The units parse gave, each parsed alone.
pub struct Parsed(Vec<P<SourceFile>>);

const SCRIPT_EXTENSIONS: [&str; 9] = [".d.ts", ".ts", ".tsx", ".js", ".jsx", ".mts", ".cts", ".mjs", ".cjs"];

fn parse_converter() -> Converter<Units, Parsed> {
    Converter {
        name: Name::new("parse"),
        description: "Parses each unit with a script extension alone, with parse options rebuilt from the case's configuration and the test's directives, as the AST oracle rebuilds them: JSX for jsx react-jsx or react-jsxdev, forced module detection for moduleDetection force or a .cjs, .cts, .mjs or .mts file, and neither for a declaration file.".to_owned(),
        outputs: vec![all("ast.txt", "Each parsed unit's file name, then the AST oracle's dump of it, but its last two lines.")],
        run: Arc::new(|t: &T, u: &Units| {
            let config = u
                .config
                .as_deref()
                .and_then(|c| compiler_runner::find_configuration(&u.content, table(), c).ok().flatten())
                .map(|c| c.config)
                .unwrap_or_default();
            let option = |key: &str| {
                config.get(key).or_else(|| u.payload.global_options.get(key)).map(|v| v.to_lowercase())
            };
            let jsx = matches!(option("jsx").as_deref(), Some("react-jsx" | "react-jsxdev"));
            let force_all = option("moduledetection").as_deref() == Some("force");
            let mut files = Vec::new();
            let mut s = String::new();
            for unit in &u.payload.test_unit_data {
                let name = tspath::get_normalized_absolute_path(&unit.name, &u.payload.current_directory);
                if !SCRIPT_EXTENSIONS.iter().any(|e| name.ends_with(e)) {
                    continue;
                }
                let dts = tspath::is_declaration_file_name(&name);
                let force = force_all || [".cjs", ".cts", ".mjs", ".mts"].iter().any(|e| name.ends_with(e));
                let opts = tsrs_ast::SourceFileParseOptions {
                    file_name: name.clone(),
                    path: tspath::Path::new(name.clone()),
                    external_module_indicator_options: tsrs_ast::parseoptions::ExternalModuleIndicatorOptions {
                        jsx: jsx && !dts,
                        force: force && !dts,
                    },
                };
                let file = tsrs_parser::parse_source_file(
                    opts,
                    &unit.content,
                    tsrs_core::ensure_script_kind_from_file_name(&name),
                );
                s.push_str(&format!("=== {name}\n"));
                s.push_str(&ast_dump::dump(file.get()));
                files.push(file);
            }
            t.write_file("ast.txt", s);
            Ok(Parsed(files))
        }),
    }
}

fn bind_suite() -> Suite<Parsed> {
    Suite {
        name: Name::new("bind"),
        description: "Binds each unit parse gave, alone.".to_owned(),
        probe: None,
        outputs: vec![all("binder.txt", "Each bound unit's file name, then the binder oracle's dump of it.")],
        run: Arc::new(|t: &T, p: &Parsed| {
            let mut s = String::new();
            for &f in &p.0 {
                tsrs_binder::bind_source_file(f);
                s.push_str(&format!("=== {}\n", f.file_name()));
                s.push_str(&binder_dump::dump(f));
            }
            t.write_file("binder.txt", s);
        }),
        classifier: None,
    }
}

// ---- registration

fn project() -> Project {
    Project {
        update_var: UpdateVar::new("TSRS_HYPERCASE_UPDATE"),
        render_error: None,
        codes: None,
        positions: None,
        issue_links: vec![
            IssueLink::new(r"tsrs#(\d+)", "https://github.com/oxc-project/tsrs/issues/$1"),
            IssueLink::new(r"hypercase#(\d+)", "https://github.com/sdboyer/hypercase/issues/$1"),
        ],
    }
}

fn registration() -> Registration {
    let mut r = Registration::new();
    r.register([
        project().into(),
        hypercase::root("../corpus").into(),
        hypercase::root_package().into(),
        compiler_type().into(),
        load::project_type().into(),
        hypercase::own([
            units().into(),
            compile_converter().into(),
            baseline_suite("errors", "errors.txt", "The test's error baseline in the case's configuration.", "The error baseline, named as upstream names it: the test's configured name, then .errors.txt, with a newline appended, since an archive can't hold a file without a final newline.").into(),
            baseline_suite("types", "types", "The test's types baseline in the case's configuration.", "The types baseline, named as upstream names it: the test's configured name, then .types, with a newline appended, since an archive can't hold a file without a final newline.").into(),
            baseline_suite("symbols", "symbols", "The test's symbols baseline in the case's configuration.", "The symbols baseline, named as upstream names it: the test's configured name, then .symbols, with a newline appended, since an archive can't hold a file without a final newline.").into(),
            baseline_suite("js", "js", "The test's emit baseline in the case's configuration.", "The emit baseline, named as upstream names it: the test's configured name, then .js, with a newline appended, since an archive can't hold a file without a final newline.").into(),
            program_converter().into(),
            load::load().into(),
            load::tsc().into(),
            dump_suite("ast", "Dumps the AST of each of the program's source files that the input wrote, as the AST oracle prints it.", "Each such file's name, then the AST oracle's dump of it, but its last two lines.", ast_of).into(),
            dump_suite("binder", "Dumps the binder's results for each of the program's source files that the input wrote, as the binder oracle prints them.", "Each such file's name, then the binder oracle's dump of it.", binder_dump::dump).into(),
            parse_converter().into(),
            bind_suite().into(),
            perturb::checkers_4().into(),
            perturb::reversed_files().into(),
            perturb::mutated().into(),
        ])
        .into(),
    ]);
    r
}

fn main() {
    tsrs_testrunner::EXTRA_BASELINES.store(
        tsrs_testrunner::EXTRA_TYPES | tsrs_testrunner::EXTRA_SYMBOLS | tsrs_testrunner::EXTRA_JS,
        std::sync::atomic::Ordering::Relaxed,
    );
    // Upstream's deepest inputs (binderBinaryExpressionStress) overflow the main thread's 8 MiB stack in an
    // unoptimized build, so the run gets the stack tsrs-test gives each item.
    std::thread::Builder::new()
        .name("hypercase".into())
        .stack_size(tsrs_testrunner::worker::WORKER_STACK_SIZE)
        .spawn(|| hypercase::main(registration))
        .unwrap()
        .join()
        .unwrap();
}

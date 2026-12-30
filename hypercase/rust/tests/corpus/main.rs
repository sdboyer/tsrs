// The Rust side of the hypercase spike (notes/hypercase-spike.md): tsrs's compiler-test harness over the corpus root
// hypercase/corpus, as one language of the matrix whose other language is upstream's Go harness, in hypercase/go.
// Every test here has a Go twin of the same name, description and outputs, and the two commit identical files but
// where a gap or an accepted difference says otherwise.
//
//   cargo test --test corpus                            (normal run)
//   TSRS_HYPERCASE_UPDATE=1 cargo test --test corpus    (update)

mod load;
mod perturb;

use std::collections::BTreeMap;
use std::sync::Arc;
use std::sync::OnceLock;

use hypercase::archive::{Name, View};
use hypercase::decl::{CorpusType, CorpusView, Inputs, IssueLink, Output, Project, Type, UpdateVar};
use hypercase::{Converter, Error, Registration, Suite, T};
use jenny::fs::{Fs, Step, walk_dir};
use tsrs_core::tspath;
use tsrs_testrunner::compile::{self};
use tsrs_testrunner::compiler_runner::{self, Outcome, TestItem};
use tsrs_testrunner::harnessutil::OptionTable;
use tsrs_testrunner::options::tsoptions_option_table;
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
            let u = Units { path, config, configurations, payload };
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
            load::tsc().into(),
            perturb::checkers_4().into(),
            perturb::reversed_files().into(),
            perturb::mutated().into(),
            perturb::fast_random_2().into(),
        ])
        .into(),
    ]);
    r
}

fn main() {
    // A tsc case whose arguments set state for the whole process runs in a child process of this binary (load.rs).
    let child = std::env::var_os(load::TSC_CHILD).is_some();
    tsrs_testrunner::EXTRA_BASELINES.store(
        tsrs_testrunner::EXTRA_TYPES | tsrs_testrunner::EXTRA_SYMBOLS | tsrs_testrunner::EXTRA_JS,
        std::sync::atomic::Ordering::Relaxed,
    );
    // Upstream's deepest inputs (binderBinaryExpressionStress) overflow the main thread's 8 MiB stack in an
    // unoptimized build, so the run gets the stack tsrs-test gives each item.
    std::thread::Builder::new()
        .name("hypercase".into())
        .stack_size(tsrs_testrunner::worker::WORKER_STACK_SIZE)
        .spawn(move || if child { load::tsc_child() } else { hypercase::main(registration) })
        .unwrap()
        .join()
        .unwrap();
}

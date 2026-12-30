// The project corpus, tsrs's regressions, and the tsc test, which runs `tsc -p` on a project. Keep in sync with
// hypercase/go/corpus/load_test.go.

use std::io::{Read, Write};
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use hypercase::archive::{Name, View};
use hypercase::decl::{CorpusType, CorpusView, Type};
use hypercase::{Suite, T};
use jenny::fs::Fs as _;
use tsrs_execute::tsc::{ReadWriteCloser, System};
use tsrs_vfs::FS;

use crate::{all, files_under};

/// A project from tsrs's regressions: its files under in/project/.
pub struct Project(CorpusView);

impl CorpusType for Project {
    fn from_view(view: CorpusView) -> Project {
        Project(view)
    }
    fn view(&self) -> &View {
        self.0.view()
    }
}

pub fn project_type() -> Type<Project> {
    Type {
        dir: Name::new("project"),
        description: "A project from tsrs's regressions: its files under in/project/, its tsconfig.json among them, as tsc -p reads them.".to_owned(),
        perturbations: vec![
            crate::perturb::checkers_4(),
            crate::perturb::reversed_files(),
            crate::perturb::mutated(),
            crate::perturb::fast_random_2(),
        ],
    }
}

/// Where the project's files are, and the command's current directory.
const ROOT: &str = "/project";

/// The command's system: the project's files and the bundled default libraries, and what the command writes.
struct Sys {
    fs: Arc<dyn FS>,
    lib: String,
    out: Mutex<String>,
}

impl System for Sys {
    fn fs(&self) -> Arc<dyn FS> {
        self.fs.clone()
    }
    fn default_library_path(&self) -> &str {
        &self.lib
    }
    fn get_current_directory(&self) -> &str {
        ROOT
    }
    fn write(&self, text: &str) {
        self.out.lock().unwrap().push_str(text);
    }
    fn flush(&self) {}
    fn write_output_is_tty(&self) -> bool {
        false
    }
    fn get_environment_variable(&self, _name: &str) -> Option<String> {
        None
    }
    fn spawn(
        &self,
        _command: &[String],
        _dir: &str,
        _stderr: Option<Box<dyn std::io::Write + Send>>,
    ) -> Result<ReadWriteCloser, String> {
        Err("the harness starts no processes".to_owned())
    }
    fn now(&self) -> Instant {
        Instant::now()
    }
    fn since_start(&self) -> Duration {
        Duration::ZERO
    }
}

/// The command's system for a project's files, by their paths under project/: the files at ROOT and the bundled
/// default libraries.
fn sys_of(files: Vec<(String, Vec<u8>)>) -> &'static Sys {
    let files: Vec<(String, Vec<u8>)> = files.into_iter().map(|(p, d)| (format!("{ROOT}/{p}"), d)).collect();
    let fs: Arc<dyn FS> = Arc::new(tsrs_vfs::bundled::wrap_fs(tsrs_vfs::vfstest::from_map(files, true)));
    Box::leak(Box::new(Sys { fs, lib: tsrs_vfs::bundled::lib_path(), out: Mutex::default() }))
}

pub fn tsc() -> Suite<Project> {
    Suite {
        name: Name::new("tsc"),
        description: "Runs tsc -p . --pretty false on the project, with --singleThreaded unless its tsconfig.json sets checkers, its files at /project beside the bundled default libraries. Where the input holds tsrs/args, tsrs takes the arguments it lists in place of --singleThreaded, in a child process, since they set state for the whole process; tsgo, which has none of those options, ignores the file.".to_owned(),
        probe: None,
        outputs: vec![all("expected.txt", "What the command wrote, as a regression's expected.txt holds it.")],
        run: Arc::new(|t: &T, input: &Project| {
            let files = files_under(input.view(), "project");
            let mut args = ["-p", ".", "--pretty", "false"].map(String::from).to_vec();
            if let Ok(listed) = input.view().read_file(crate::perturb::TSRS_ARGS) {
                args.extend(String::from_utf8_lossy(&listed).lines().map(str::to_owned));
                match in_child(&files, &args) {
                    Ok(out) => t.write_file("expected.txt", out),
                    Err(err) => t.fatal(err),
                }
                return;
            }
            if !crate::perturb::sets_checkers(input) {
                args.push("--singleThreaded".to_owned());
            }
            let sys = sys_of(files);
            tsrs_execute::execute::command_line(&tsrs_compiler::Context::background(), sys, args);
            t.write_file("expected.txt", sys.out.lock().unwrap().clone());
        }),
        classifier: None,
    }
}

/// The environment variable that makes the test binary a tsc case's child process, which tsc_child runs.
pub const TSC_CHILD: &str = "TSRS_HYPERCASE_TSC_CHILD";

/// Runs the command with args in a child process of the test binary, on the project's files, by their paths under
/// project/, and returns what it wrote. Arguments such as --fast set state for the whole process, which would reach
/// every case after it in this one.
fn in_child(files: &[(String, Vec<u8>)], args: &[String]) -> Result<Vec<u8>, String> {
    let mut stdin = Vec::new();
    for (p, data) in files {
        stdin.extend_from_slice(format!("{p}\n{}\n", data.len()).as_bytes());
        stdin.extend_from_slice(data);
    }
    let exe = std::env::current_exe().map_err(|e| format!("finding the test binary: {e}"))?;
    let mut child = Command::new(exe)
        .args(args)
        .env(TSC_CHILD, "1")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("starting tsc's child process: {e}"))?;
    child.stdin.take().expect("piped stdin").write_all(&stdin).map_err(|e| format!("writing the project's files: {e}"))?;
    let out = child.wait_with_output().map_err(|e| format!("waiting on tsc's child process: {e}"))?;
    if !out.status.success() {
        return Err(format!("tsc's child process exited with {}: {}", out.status, String::from_utf8_lossy(&out.stderr)));
    }
    Ok(out.stdout)
}

/// The child process of a tsc case that runs in one: reads the project's files from stdin, as in_child writes them,
/// runs the command with this process's arguments, and prints what it wrote.
pub fn tsc_child() {
    let mut data = Vec::new();
    std::io::stdin().read_to_end(&mut data).expect("reading the project's files");
    let mut files = Vec::new();
    let mut rest = data.as_slice();
    while !rest.is_empty() {
        let (path, after) = line(rest);
        let (len, after) = line(after);
        let len: usize = std::str::from_utf8(len).ok().and_then(|l| l.parse().ok()).expect("a file's length");
        files.push((String::from_utf8(path.to_vec()).expect("a file's path"), after[..len].to_vec()));
        rest = &after[len..];
    }
    let sys = sys_of(files);
    tsrs_execute::execute::command_line(&tsrs_compiler::Context::background(), sys, std::env::args().skip(1).collect());
    std::io::stdout().write_all(sys.out.lock().unwrap().as_bytes()).expect("writing what the command wrote");
}

/// Splits data at its first newline, which it drops.
fn line(data: &[u8]) -> (&[u8], &[u8]) {
    let i = data.iter().position(|&b| b == b'\n').expect("a line");
    (&data[..i], &data[i + 1..])
}

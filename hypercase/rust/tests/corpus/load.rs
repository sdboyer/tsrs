// The project corpus, tsrs's regressions, and the tsc test, which runs `tsc -p` on a project. Keep in sync with
// hypercase/go/corpus/load_test.go.

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use hypercase::archive::{Name, View};
use hypercase::decl::{CorpusType, CorpusView, Type};
use hypercase::{Suite, T};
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
        perturbations: vec![crate::perturb::checkers_4(), crate::perturb::reversed_files(), crate::perturb::mutated()],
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

/// The command's system for a project: its files at ROOT and the bundled default libraries.
fn sys_of(input: &Project) -> &'static Sys {
    let files: Vec<(String, Vec<u8>)> =
        files_under(input.view(), "project").into_iter().map(|(p, d)| (format!("{ROOT}/{p}"), d)).collect();
    let fs: Arc<dyn FS> = Arc::new(tsrs_vfs::bundled::wrap_fs(tsrs_vfs::vfstest::from_map(files, true)));
    Box::leak(Box::new(Sys { fs, lib: tsrs_vfs::bundled::lib_path(), out: Mutex::default() }))
}

pub fn tsc() -> Suite<Project> {
    Suite {
        name: Name::new("tsc"),
        description: "Runs tsc -p . --pretty false on the project, with --singleThreaded unless its tsconfig.json sets checkers, its files at /project beside the bundled default libraries.".to_owned(),
        probe: None,
        outputs: vec![all("expected.txt", "What the command wrote, as a regression's expected.txt holds it.")],
        run: Arc::new(|t: &T, input: &Project| {
            let sys = sys_of(input);
            let mut args = ["-p", ".", "--pretty", "false"].map(String::from).to_vec();
            if !crate::perturb::sets_checkers(input) {
                args.push("--singleThreaded".to_owned());
            }
            tsrs_execute::execute::command_line(&tsrs_compiler::Context::background(), sys, args);
            t.write_file("expected.txt", sys.out.lock().unwrap().clone());
        }),
        classifier: None,
    }
}

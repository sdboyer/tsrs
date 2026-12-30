// Perturbations of the project corpus: edits that tsrs's ad hoc multi-run checks make by hand (a checker count, the
// order of the root files, tools/mutate's mutations, fast mode), declared so that each variant runs through every
// test of the project corpus in both languages. Keep in sync with hypercase/go/corpus/perturb_test.go.

use std::io::Write;
use std::process::{Command, Stdio};
use std::sync::Arc;

use hypercase::archive::Name;
use hypercase::decl::{CorpusType, Perturbation};
use jenny::Files;
use jenny::fs::Fs;

use crate::files_under;
use crate::load::Project;

const TSCONFIG: &str = "project/tsconfig.json";

/// A project's files by their paths in its input view, project/ included, in path order.
fn project_files(input: &Project) -> Vec<(String, Vec<u8>)> {
    let mut files: Vec<(String, Vec<u8>)> =
        files_under(input.view(), "project").into_iter().map(|(p, d)| (format!("project/{p}"), d)).collect();
    files.sort_by(|a, b| a.0.cmp(&b.0));
    files
}

/// A project's files with the edited ones replaced, as a perturbation's jenny returns them.
fn variant(files: Vec<(String, Vec<u8>)>, edited: &[(String, Vec<u8>)]) -> Files {
    let mut out = Files::default();
    for (p, data) in files {
        let data = edited.iter().find(|(e, _)| *e == p).map(|(_, d)| d.clone()).unwrap_or(data);
        out.push(jenny::new_file(&p, data, &[]).into());
    }
    out
}

/// The project's tsconfig.json, as text, if it has one.
fn tsconfig(input: &Project) -> Option<String> {
    input.view().read_file(TSCONFIG).ok().map(|d| String::from_utf8_lossy(&d).into_owned())
}

type Edit = fn(&str) -> Result<String, String>;

/// A perturbation that edits the project's tsconfig.json with edit, which returns the edited text, or why the
/// project's text can't take the edit.
fn tsconfig_edit(name: &'static str, description: &str, edit: Edit) -> Perturbation<Project> {
    Perturbation {
        name: Name::new(name),
        description: description.to_owned(),
        gives: Vec::new(),
        keeps: Vec::new(),
        probe: Some(Arc::new(move |base: &Project| match tsconfig(base) {
            None => Err("the project has no tsconfig.json".to_owned()),
            Some(text) => edit(&text).map(|_| ()),
        })),
        jenny: jenny::r#for::<Project>([]).new(name, move |base: &Project| -> Result<Files, jenny::Error> {
            let text = tsconfig(base).ok_or_else(|| jenny::Error::new("the project has no tsconfig.json"))?;
            let edited = edit(&text).map_err(jenny::Error::new)?;
            Ok(variant(project_files(base), &[(TSCONFIG.to_owned(), edited.into_bytes())]))
        }),
    }
}

const SPACE: &[char] = &[' ', '\t', '\r', '\n'];

/// A tsconfig.json's text with "checkers": 4 first in its compilerOptions, or why it can't take it.
fn with_checkers(text: &str) -> Result<String, String> {
    if text.contains("\"checkers\"") || text.contains("\"singleThreaded\"") {
        return Err("its tsconfig.json already sets how many checkers run".to_owned());
    }
    let i = text.find("\"compilerOptions\"").ok_or("its tsconfig.json has no compilerOptions")?;
    let j = text[i..].find('{').ok_or("its tsconfig.json's compilerOptions isn't an object")? + i + 1;
    if text[j..].trim_start_matches(SPACE).starts_with('}') {
        return Err("its tsconfig.json's compilerOptions is empty".to_owned());
    }
    Ok(format!("{}\"checkers\": 4, {}", &text[..j], &text[j..]))
}

/// A tsconfig.json's text with its files list reversed, or why it can't take it.
fn with_reversed_files(text: &str) -> Result<String, String> {
    if text.contains("\"include\"") {
        return Err("its tsconfig.json has include, whose files follow the list's".to_owned());
    }
    let i = text.find("\"files\"").ok_or("its tsconfig.json lists no files")?;
    let j = text[i..].find('[').ok_or("its tsconfig.json's files isn't a list")? + i + 1;
    let k = text[j..].find(']').ok_or("its tsconfig.json's files list doesn't end")? + j;
    let mut names = Vec::new();
    for s in text[j..k].split(',') {
        let s = s.trim_matches(SPACE);
        if s.len() < 2 || !s.starts_with('"') || !s.ends_with('"') {
            return Err("its tsconfig.json's files list holds something other than names".to_owned());
        }
        names.push(s);
    }
    if names.len() < 2 {
        return Err("its tsconfig.json lists fewer than two files".to_owned());
    }
    names.reverse();
    Ok(format!("{}{}{}", &text[..j], names.join(", "), &text[k..]))
}

pub fn checkers_4() -> Perturbation<Project> {
    tsconfig_edit(
        "checkers-4",
        "The project's tsconfig.json with \"checkers\": 4 first in its compilerOptions, so tsc checks the project on four checkers, its default count, where the base runs one.",
        with_checkers,
    )
}

pub fn reversed_files() -> Perturbation<Project> {
    tsconfig_edit(
        "reversed-files",
        "The project's tsconfig.json with its files list in reverse order, so the program takes its root files, and checks them, in the opposite order.",
        with_reversed_files,
    )
}

/// Whether p is a source file tools/mutate mutates: a .ts file that isn't a declaration file.
fn mutable(p: &str) -> bool {
    p.ends_with(".ts") && !p.ends_with(".d.ts")
}

pub fn mutated() -> Perturbation<Project> {
    Perturbation {
        name: Name::new("mutated"),
        description: "One edit from tsrs's tools/mutate in each .ts source file that isn't a declaration file, picked by a fixed seed and the file's path as a tools/mutate batch picks its first attempt at the file, and not checked for syntax.".to_owned(),
        gives: Vec::new(),
        keeps: Vec::new(),
        probe: Some(Arc::new(|base: &Project| {
            if project_files(base).iter().any(|(p, _)| mutable(p)) {
                Ok(())
            } else {
                Err("the project has no .ts source file that isn't a declaration file".to_owned())
            }
        })),
        jenny: jenny::r#for::<Project>([]).new("mutated", |base: &Project| -> Result<Files, jenny::Error> {
            // hypercase/mutate-one.mjs, which both languages run.
            let script = concat!(env!("CARGO_MANIFEST_DIR"), "/../mutate-one.mjs");
            let files = project_files(base);
            let mut edited = Vec::new();
            for (p, data) in &files {
                if !mutable(p) {
                    continue;
                }
                let mut child = Command::new("node")
                    .args([script, "1", p.strip_prefix("project/").unwrap_or(p)])
                    .stdin(Stdio::piped())
                    .stdout(Stdio::piped())
                    .stderr(Stdio::piped())
                    .spawn()?;
                child.stdin.take().expect("piped stdin").write_all(data)?;
                let out = child.wait_with_output()?;
                match out.status.code() {
                    Some(0) => edited.push((p.clone(), out.stdout)),
                    Some(3) => {}
                    _ => {
                        return Err(jenny::Error::new(format!(
                            "mutate-one.mjs on {p}: {}: {}",
                            out.status,
                            String::from_utf8_lossy(&out.stderr)
                        )));
                    }
                }
            }
            if edited.is_empty() {
                return Err(jenny::Error::new("no mutation applies to any of the project's source files"));
            }
            Ok(variant(files, &edited))
        }),
    }
}

/// An input file of tsrs-only command-line arguments, one to a line, which the tsc test gives tsrs in place of
/// --singleThreaded, and which tsgo, which has none of them, ignores.
pub const TSRS_ARGS: &str = "tsrs/args";

pub fn fast_random_2() -> Perturbation<Project> {
    Perturbation {
        name: Name::new("fast-random-2"),
        description: "The project, and tsrs/args, which holds --fast --checkers 2 --checkerAssignment random:2: tsrs's fast mode on two checkers, with files assigned to them at random from seed 2, as tsrs's determinism job runs regressions, held to tsgo's single-threaded output.".to_owned(),
        gives: Vec::new(),
        keeps: Vec::new(),
        probe: None,
        jenny: jenny::r#for::<Project>([]).new("fast-random-2", |base: &Project| -> Result<Files, jenny::Error> {
            let mut files = variant(project_files(base), &[]);
            files.push(jenny::new_file(TSRS_ARGS, b"--fast\n--checkers\n2\n--checkerAssignment\nrandom:2\n".to_vec(), &[]).into());
            Ok(files)
        }),
    }
}

/// Whether the project's tsconfig.json sets how many checkers run, as the checkers-4 variant's does, which
/// --singleThreaded would override.
pub fn sets_checkers(input: &Project) -> bool {
    tsconfig(input).is_some_and(|t| t.contains("\"checkers\""))
}

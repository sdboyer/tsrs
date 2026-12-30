// Compares one language's committed baselines in the spike's corpus with upstream's reference baselines at the pin:
// the witness check, as a script, for the spike. Each baseline output has one newline appended (an archive can't hold
// a file without a final newline), which this strips.
//
//   node hypercase/witness.mjs rust|go
import fs from "node:fs";
import path from "node:path";

const lang = process.argv[2] ?? "go";
const repo = path.resolve(import.meta.dirname, "..");
const reference = path.join(repo, "ts-ref/tsc/testdata/baselines/reference/compiler");
const dir = path.join(repo, "hypercase/corpus/testdata/compiler");

// sections parses a txtar archive into its sections, as hypercase reads it: a line "-- name --" starts one.
function sections(data) {
  const out = new Map();
  let name = null, start = 0;
  const re = /^-- (.+?) --$/gm;
  let m;
  while ((m = re.exec(data)) !== null) {
    if (name !== null) out.set(name, data.slice(start, m.index));
    name = m[1];
    start = m.index + m[0].length + 1;
  }
  if (name !== null) out.set(name, data.slice(start));
  return out;
}

let same = 0, differ = 0, missing = 0, extra = 0;
for (const f of fs.readdirSync(dir).sort()) {
  const s = sections(fs.readFileSync(path.join(dir, f), "latin1"));
  const seen = new Set();
  for (const [name, data] of s) {
    const m = new RegExp(`^(?:variant/[^/]+/)?out/(errors|types|symbols|js)/${lang}/(.+)$`).exec(name);
    if (!m || m[2] === "inputs" || m[2] === "outcome") continue;
    const file = m[2];
    seen.add(file);
    const ref = path.join(reference, file);
    if (!fs.existsSync(ref)) {
      extra++;
      console.log(`extra   ${f}: ${file} has no reference`);
      continue;
    }
    const want = fs.readFileSync(ref, "latin1");
    if (data === want + "\n") same++;
    else {
      differ++;
      console.log(`differs ${f}: ${file}`);
    }
  }
  // Every reference baseline of the archive's configurations should have its output.
  const configs = [...s.keys()].filter((k) => k.endsWith("/in/configuration/name")).map((k) => s.get(k).trim());
  const test = [...s.keys()].find((k) => k.startsWith("in/test/"));
  const base = path.basename(test).replace(/\.tsx?$/, "");
  const stems = configs.length ? configs.map((c) => `${base}(${c})`) : [base];
  for (const stem of stems) {
    for (const ext of ["errors.txt", "types", "symbols", "js"]) {
      const file = `${stem}.${ext}`;
      if (fs.existsSync(path.join(reference, file)) && !seen.has(file)) {
        missing++;
        console.log(`missing ${f}: ${file}`);
      }
    }
  }
}
console.log(`${lang}: ${same} same as the reference, ${differ} differ, ${missing} missing, ${extra} without a reference`);
process.exitCode = differ || missing || extra ? 1 : 0;

// Projects: the tsc test's expected.txt against the regression's expected.txt, which tsrs captured from tsgo at the
// pin. The archive holds the command's output as written: no newline is appended to it.
const pdir = path.join(repo, "hypercase/corpus/testdata/project");
let psame = 0, pdiffer = 0, pnone = 0;
for (const f of fs.readdirSync(pdir).sort()) {
  const s = sections(fs.readFileSync(path.join(pdir, f), "latin1"));
  const got = s.get(`out/tsc/${lang}/expected.txt`);
  // A project written by hand, such as an issue's reproduction, has no regression to witness it.
  const expected = path.join(repo, "testdata/regressions", f.replace(/\.txtar$/, ""), "expected.txt");
  if (!fs.existsSync(expected)) {
    pnone++;
    console.log(`no regression ${f}`);
    continue;
  }
  const want = fs.readFileSync(expected, "latin1");
  if (got === want) psame++;
  else {
    pdiffer++;
    console.log(`differs ${f}: tsc's expected.txt`);
  }
}
console.log(`${lang}: ${psame} projects' tsc output same as the regression's expected.txt, ${pdiffer} differ, ${pnone} with no regression`);
if (pdiffer) process.exitCode = 1;

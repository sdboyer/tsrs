#!/usr/bin/env node
// The mutated perturbation's edit (hypercase/go/corpus/perturb_test.go, hypercase/rust/tests/corpus/perturb.rs): one
// mutation from tools/mutate's mutators in a source file, picked as a tools/mutate batch picks its first attempt at
// that file. Both languages run this, so their variants get the same bytes.
//   node hypercase/mutate-one.mjs <seed> <path in the project>  < source  > mutated source
// Exits 3, writing nothing, when no mutation applies to the file.
import { createHash } from "node:crypto";
import { pickMutation } from "../tools/mutate/mutators.mjs";
import { random } from "../tools/lib/cli.mjs";

const [seed, rel] = process.argv.slice(2);
if (!seed || !rel) {
    process.stderr.write("usage: mutate-one.mjs <seed> <path in the project>\n");
    process.exit(2);
}
let src = "";
process.stdin.setEncoding("utf8");
for await (const chunk of process.stdin) src += chunk;
const state = createHash("sha256").update(`${seed}:${rel}:0`).digest().readUInt32LE();
let edit;
try {
    edit = pickMutation(rel, src, random(state));
} catch {
    edit = null;
}
if (!edit) process.exit(3);
process.stdout.write(src.slice(0, edit.start) + edit.repl + src.slice(edit.end));

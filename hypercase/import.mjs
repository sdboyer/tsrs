// Imports the hypercase spike's thin slice into hypercase/corpus/testdata/: upstream compiler tests from ts-ref (at
// the pin in Cargo.toml) as compiler archives, one variant per configuration, and tsrs regressions as project
// archives. A spike tool: the native adapter (sdboyer/hypercase#271) would read upstream in place instead.
//
//   node hypercase/import.mjs
//
// An archive can't hold a file without a final newline (hypercase's archive.Holds), and half of upstream's inputs have
// none, so a compiler archive holds its test with one added; both harnesses read upstream's file at the pin and check
// the archive's copy against it.
import fs from "node:fs";
import path from "node:path";
import { execFileSync } from "node:child_process";

const repo = path.resolve(import.meta.dirname, "..");
const tsRef = path.join(repo, "ts-ref");
const cases = path.join(tsRef, "tsc/testdata/tests/cases");
const reference = path.join(tsRef, "tsc/testdata/baselines/reference");
const out = path.join(repo, "hypercase/corpus/testdata");

const pin = /typescript\][^[]*?commit\s*=\s*"([0-9a-f]+)"/s.exec(fs.readFileSync(path.join(repo, "Cargo.toml"), "utf8"))[1];
const head = execFileSync("git", ["-C", tsRef, "rev-parse", "HEAD"], { encoding: "utf8" }).trim();
if (head !== pin) throw new Error(`ts-ref is at ${head}, not the pin ${pin}`);

// Upstream compiler tests: chosen to cover configurations (target, module, checkOrder), tsconfig units, module
// detection and package scope (which parse reads), JSX, the one difference tsrs accepts by design
// (regexInvalidUtf8WithUnicodeFlag), one case tsrs keeps fast-mode baselines for (circularBaseTypesCheckOrder) and the
// input that overflows an unoptimized build's 8 MiB stack (binderBinaryExpressionStress), and the tests TypeScript 7.1.2
// added for declaration emit of export names that aren't identifiers (declarationEmitNonIdentifierExportName*).
const compiler = [
  "regexInvalidUtf8WithUnicodeFlag.ts", "circularBaseTypesCheckOrder.ts", "tsconfigSimpleTest.ts",
  "tsconfigMalformedNonObject.ts", "restElementWithNumberPropertyName.ts", "promiseDefinitionTest.ts",
  "accessorWithLineTerminator.ts", "es5ExportDefaultExpression.ts", "privateFieldAssignabilityFromUnknown.ts",
  "useStrictLikePrologueString01.ts", "declarationEmitDefaultImportPrivateClass.ts", "ambientRequireFunction.ts",
  "isolatedModulesExternalModuleForced.ts", "sideEffectImports3.ts", "nodeNextDirectoryImportExtensionSuggestion.ts",
  "verbatimModuleSyntaxDefaultValue.ts", "emitReactJsxSelfClosingElement.tsx", "jsxAttributeValueBinaryExpression.tsx",
  "exportAssignmentWithDeclareModifier.ts", "commentOnImportStatement2.ts", "unusedVariablesinForLoop2.ts",
  "asiAbstract.ts", "overloadConsecutiveness.ts", "referenceSatisfiesExpression.ts",
  "isolatedModulesExportImportUninstantiatedNamespace.ts", "controlFlowNullTypeAndLiteral.ts",
  "constructorsWithSpecializedSignatures.ts", "inheritedOverloadedSpecializedSignatures.ts",
  "uncalledFunctionChecksInConditional.ts", "declarationEmitObjectAssignedDefaultExport.ts",
  "binderBinaryExpressionStress.ts", "declarationEmitNonIdentifierExportName.ts",
  "declarationEmitNonIdentifierExportNameBarrel.ts", "declarationEmitNonIdentifierExportNameNamespaceImport.ts",
];

// tsrs regressions, with what each reproduces: from the header of the integration test that runs it where one does,
// else written for the import from the case's code.
const projects = {
  "indexed-access-during-member-resolution": null,
  "indexed-access-during-base-cycle": null,
  "deferred-type-argument-check": null,
  "shared-results-diagnostics": null,
  "base-type-cycle-reset-indexed-access": null,
  "base-type-cycle-entry": null,
  "shared-results-reuse": null,
  "assignment-at-file-start": "A block-scoped variable used before its declaration at the very start of a file, and a possibly undefined property access later in it: tsc reports TS2448 and TS2532.",
  "async-generator-invalid-thenable-yield": "Async generators that yield, or delegate with yield*, objects with a callable then member that is no valid promise, including a then whose callback takes its own type: tsc reports TS1321, TS1322 and TS1062 at each such yield, and the generators' inferred types where they are assigned to string.",
  "union-too-complex-cross-product": "Relating an arrow function to GetModel needs the write constraint of ModelMap[T], the intersection of three unions of 50 object types, a cross product of 125,000 constituents, over the TS2590 limit (issue #218). x/a.ts evaluates it first under // @ts-ignore, and x/zz.ts again without one. tsc caches the error type one level up, so it reports TS2590 at x/zz.ts only where another checker evaluated the type first: nothing on one checker, the error on three or four.",
  "derived-variance-keyof-optional": "A fuzz finding for derived variance: {} and { a?: string } are assignable to each other, but keyof tells them apart, so a type B<T> with a keyof T member must not take its variance from the markers alone: tsc reports TS2322 for the subtype D<{ a?: string }> assigned to B<{}>.",
};

// kebab turns an upstream camelCase name into hypercase's naming rule: lowercase words joined by single hyphens.
const kebab = (s) =>
  s.replace(/([a-z0-9])([A-Z])/g, "$1-$2").replace(/([A-Z])([A-Z][a-z])/g, "$1-$2").toLowerCase()
    .replace(/[^a-z0-9]+/g, "-").replace(/^-+|-+$/g, "");

function section(name, data) {
  const s = Buffer.isBuffer(data) ? data : Buffer.from(data);
  const body = s.length && s[s.length - 1] !== 10 ? Buffer.concat([s, Buffer.from("\n")]) : s;
  return Buffer.concat([Buffer.from(`-- ${name} --\n`), body]);
}

// configurations returns the configuration names upstream's harness gives a test, read from its reference baselines'
// names, test(name).ext; none where the test has a single, unnamed configuration.
function configurations(dir, base) {
  const re = new RegExp(`^${base.replace(/[.*+?^${}()|[\]\\]/g, "\\$&")}\\((.+?)\\)\\.`);
  return [...new Set(fs.readdirSync(path.join(reference, dir)).map((f) => re.exec(f)?.[1]).filter(Boolean))].sort();
}

// writeArchive writes an archive from parts, and keeps from the archive it replaces the sections people write, a
// differences or gaps section of the input or of a variant: the import makes everything else.
function writeArchive(dir, name, parts) {
  fs.mkdirSync(path.join(out, dir), { recursive: true });
  const file = path.join(out, dir, `${name}.txtar`);
  const kept = [];
  if (fs.existsSync(file)) {
    const old = fs.readFileSync(file);
    const text = old.toString("latin1");
    const headers = [...text.matchAll(/^-- (.+) --\n/gm)];
    headers.forEach((m, i) => {
      if (/^(variant\/[^/]+\/)?(differences|gaps)$/.test(m[1])) {
        kept.push(old.subarray(m.index, i + 1 < headers.length ? headers[i + 1].index : old.length));
      }
    });
  }
  fs.writeFileSync(file, Buffer.concat([...parts, ...kept]));
}

const names = new Map();
for (const file of compiler) {
  const rel = `tests/cases/compiler/${file}`;
  const base = file.replace(/\.tsx?$/, "");
  const name = kebab(base);
  if (names.has(name)) throw new Error(`${file} and ${names.get(name)} both import as ${name}`);
  names.set(name, file);
  const configs = configurations("compiler", base);
  const comment =
    `Upstream's compiler test ${file}, imported from microsoft/TypeScript at ${pin.slice(0, 8)}, where it is ${rel}.` +
    (configs.length
      ? ` Upstream's harness runs it in the ${configs.length === 1 ? "configuration" : "configurations"} its reference baselines name, each a variant here; the base input has no configuration, and upstream runs no unconfigured case of it.`
      : "") + "\n";
  const parts = [Buffer.from(comment), section(`in/test/${rel}`, fs.readFileSync(path.join(cases, "compiler", file)))];
  const variants = new Map();
  for (const config of configs) {
    const v = kebab(config);
    if (variants.has(v)) throw new Error(`${file}: configurations ${config} and ${variants.get(v)} both name ${v}`);
    variants.set(v, config);
    parts.push(section(`variant/${v}/about`, `The test in its configuration ${config}, as upstream's harness names it.\n`));
    parts.push(section(`variant/${v}/in/configuration/name`, `${config}\n`));
  }
  writeArchive("compiler", name, parts);
}

const regressions = path.join(repo, "testdata/regressions");
const integration = fs.readdirSync(path.join(repo, "crates"))
  .flatMap((c) => {
    const d = path.join(repo, "crates", c, "tests/integration");
    return fs.existsSync(d) ? fs.readdirSync(d).filter((f) => f.endsWith(".rs")).map((f) => path.join(d, f)) : [];
  });
function described(name) {
  for (const f of integration) {
    const text = fs.readFileSync(f, "utf8");
    if (!text.startsWith(`// testdata/regressions/${name}:`)) continue;
    const lines = [];
    for (const line of text.split("\n")) {
      if (!line.startsWith("//")) break;
      lines.push(line.replace(/^\/\/ ?/, ""));
    }
    return lines.join(" ").replace(`testdata/regressions/${name}: `, "").replace(/\s+/g, " ").trim();
  }
  return null;
}
for (const [name, given] of Object.entries(projects)) {
  const dir = path.join(regressions, name);
  if (!fs.existsSync(dir)) {
    console.error(`skipping ${name}: no such regression`);
    continue;
  }
  const about = given ?? described(name);
  if (!about) {
    console.error(`skipping ${name}: no description`);
    continue;
  }
  const parts = [Buffer.from(`tsrs's regression ${name}: ${about}\n`)];
  for (const f of fs.readdirSync(dir, { recursive: true }).sort()) {
    const p = path.join(dir, f);
    if (fs.statSync(p).isDirectory() || /^expected(\.fast)?\.txt$/.test(f)) continue;
    parts.push(section(`in/project/${f.split(path.sep).join("/")}`, fs.readFileSync(p)));
  }
  writeArchive("project", name, parts);
}
console.log(`imported ${names.size} compiler tests and the regressions above into ${path.relative(repo, out)}`);

import { resolve, dirname, join } from "node:path";
import { pathToFileURL, fileURLToPath } from "node:url";
import { mkdir, readFile, writeFile } from "node:fs/promises";
import process from "node:process";

const sdk = process.env.CLPSI_PSIDE_SDK;
if (!sdk?.startsWith("/")) throw Error("Set CLPSI_PSIDE_SDK to your installed PsiDE SDK");
if (!process.argv[2]) throw Error("Choose a new output directory outside the project");
const root = dirname(dirname(fileURLToPath(import.meta.url)));
const out = resolve(process.argv[2]);
if (out === root || out.startsWith(root + "/")) throw Error("Keep host output outside the source tree");
const load = (path: string) => import(pathToFileURL(join(sdk, path + ".mjs")).href);
const { checkPinned } = await load("network/pinned");
const project = new Map<string, Uint8Array>();
for (const file of [
  "pside.lock",
  "rust/dns-core/Cargo.toml", "rust/dns/Cargo.toml", "rust/x-dns/Cargo.toml",
  "rust/dns-core/src/lib.rs", "rust/dns/src/lib.rs",
  "rust/x-dns/src/lib.rs", "rust/x-dns/src/wire.rs",
]) project.set(file, await readFile(join(root, file)));
// The host service has its own target. Keep it out of the consensus
// application folder and use the same manifest planner for its local crates.
project.set("app.toml", new TextEncoder().encode(
  'account = "x-dns"\n[service]\nsource = "rust/x-dns"\n',
));
if (!(await checkPinned(project))) throw Error("Missing SDK lock");
const { unitDriver } = await load("network/unit-driver");
const { unitPlan } = await load("network/units");
const { generateBindingSchemas } = await load("network/cargo-schema");
const { optimizeService } = await load("network/cargo-opt");
const { embedSchemas, verifySchemas } = await load("network/schema");
const encode = (value: unknown) => new TextEncoder().encode(JSON.stringify(value) + "\n");
const { driver, graph } = await unitDriver(project, console.log, {
  recipe: { name: "release", optLevel: "1" },
});
const plan = unitPlan(project, graph);
const target = plan.at(-1);
if (target?.name !== "x-dns" || target.role !== "service") throw Error("Wrong host service target");
for (const { name, root, entry, externs, files, cfg } of plan) {
  for (const file of files) driver.fs.writeFile(driver.root + "/" + file, project.get(file));
  driver.units.set(name, {
    root,
    entry,
    externs,
    types: ["rlib"],
    package: { description: name },
    cfg,
  });
  await driver.compile(name, "rlib");
}
const raw = await driver.helper(
  "reflect_x_dns",
  `
use application::service_wasm_interface::psibase::ToServiceSchema;
type Service = application::service_wasm_interface::Wrapper;
#[no_mangle]
pub extern "C" fn pside_schema(_:u32)->u64 {
    let bytes = psio::to_ijson(&Service::schema()).into_bytes();
    let data = Box::leak(bytes.into_boxed_slice());
    ((data.len() as u64)<<32)|(data.as_ptr() as u64)
}
`,
  { application: "@x-dns", psio: target.externs.psio },
);
const schemas = await generateBindingSchemas(driver.tools.schema(raw), ["x-dns"]);
const schema = JSON.parse(new TextDecoder().decode(schemas.get("x-dns")));
if (schema.service !== "x-dns" || Object.keys(schema.actions).join(",") !== "answer")
  throw Error("Expected the host-only DNS action");
// XAdmin treats an absent HTTP server as an optional string, not a null value.
const info = encode({ flags: ["isPrivileged"], schema });
const metadata = new Map([["service.schema.json", info]]);
const code = driver.tools.finish(await optimizeService(await driver.service("x-dns"), driver.optLevel));
const wasm = embedSchemas(code, metadata);
verifySchemas(wasm, metadata);
await mkdir(out);
await writeFile(join(out, "x-dns.wasm"), wasm);
await writeFile(join(out, "x-dns.json"), info);
console.log("Built x-dns", wasm.length, "bytes");

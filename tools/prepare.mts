import { readFile, writeFile } from "node:fs/promises";
import { join } from "node:path";
import { pathToFileURL } from "node:url";

const sdk = process.env.CLPSI_PSIDE_SDK;
if (!sdk?.startsWith("/") || !process.argv[2])
  throw Error("Set CLPSI_PSIDE_SDK and supply /pql-schema file");
const { loadSchema, prepareTyped } = await import(
  pathToFileURL(join(sdk, "sdk/pql/pql-prepare.js")).href
);
const schema = loadSchema(new Uint8Array(await readFile(process.argv[2])));
const operation =
  "query($owner: AccountNumber!, $zone: String!, $label: String!) { snapshot(owner:$owner,zone:$zone,label:$label) { serial primary secondary mailbox ttl recordTtl records { kind value } } }";
const query = prepareTyped(schema, operation, { name: "Snapshot" });
await writeFile(new URL("../ui/snapshot.ts", import.meta.url), query.module);

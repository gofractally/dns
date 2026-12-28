import { readFile } from "node:fs/promises";
import { request } from "node:http";
import { join } from "node:path";
import { pathToFileURL } from "node:url";
import assert from "node:assert/strict";

const [sdk, socketPath] = process.argv.slice(2);
const { pqlQuery } = await import(pathToFileURL(join(sdk, "sdk/pql/pql-runtime.js")).href);
const text = await readFile(new URL("../ui/snapshot.ts", import.meta.url), "utf8");
const artifact = text.match(/export const snapshotArtifact =\s*"([^"]+)"/)?.[1];
assert(artifact);
const snapshot = pqlQuery(artifact);
const ask = async (label: string) => {
  const data = snapshot.request({ owner: { value: 655149500968468480n }, zone: "example.test", label });
  const reply = await new Promise<Buffer>((resolve, reject) => {
    const req = request(
      {
        socketPath,
        path: "/pql",
        method: "POST",
        headers: {
          Host: "dns.lab.localhost",
          "Content-Type": "application/x-pql",
          "Content-Length": data.length,
        },
      },
      (res) => {
        const chunks: Buffer[] = [];
        res.on("data", (chunk: Buffer) => chunks.push(chunk));
        res.on("error", reject);
        res.on("end", () =>
          res.statusCode === 200
            ? resolve(Buffer.concat(chunks))
            : reject(Error("HTTP " + res.statusCode)),
        );
      },
    );
    req.on("error", reject);
    req.end(data);
  });
  const result = snapshot.read(reply);
  assert(result.data?.snapshot, result.reason ?? "Missing snapshot");
  return result.data.snapshot;
};
const item = await ask("www");
assert.equal(item.serial, 2);
assert.equal(item.recordTtl, 60);
assert.equal(item.records[0].kind, "A");
assert.equal(item.records[0].value, "192.0.2.1");
assert.equal(item.records[1].kind, "TXT");
assert.equal(item.records[1].value, "hello");
assert.equal((await ask("missing")).records.length, 0);
console.log("Prepared binary PQL matches the signed zone and DNS wire replies");

import { readFile } from "node:fs/promises";
import { pathToFileURL } from "node:url";
import { join } from "node:path";
import assert from "node:assert/strict";
const [sdk, out] = process.argv.slice(2);
const psio = await import(pathToFileURL(join(sdk, "sdk/pql/index.js")).href);
const { u64, u32, optional, utf8, bytes, record, list } = psio;
const envelope = record("Envelope", {
  instance: u64,
  request: u64,
  inReplyTo: optional(u64),
  from: utf8,
  to: utf8,
  method: utf8,
  body: bytes,
  onBehalfOf: optional(u64),
  origin: optional(utf8),
});
const login = record("Login", { user: utf8, service: utf8, chain: utf8 });
const configure = record("Configure", {
  zone: utf8,
  expected: u32,
  primary: utf8,
  secondary: utf8,
  mailbox: utf8,
  ttl: u32,
});
const change = record("Change", {
  zone: utf8,
  expected: u32,
  label: utf8,
  ttl: u32,
  kinds: list(utf8),
  values: list(utf8),
});
const submit = record("Submit", { actions: list(record("Action", { method: utf8, data: bytes })) });
const sent: any[] = [];
let ptr: WebAssembly.Memory;
function send(start: number, len: number) {
  sent.push(envelope.decode(new Uint8Array(ptr.buffer, start, len).slice()));
}
const wasm = await WebAssembly.compile(await readFile(join(out, "client/client-plugin.wasm")));
const noop = () => 0;
const { exports } = await WebAssembly.instantiate(wasm, {
  psi: { send, now_ms: () => 1n, log: noop },
  wasi_snapshot_preview1: {
    environ_get: noop,
    environ_sizes_get: noop,
    random_get: noop,
    fd_write: noop,
    proc_exit: () => {
      throw Error("Unexpected exit");
    },
  },
});
const plugin = exports as unknown as {
  memory: WebAssembly.Memory;
  _initialize(): void;
  alloc(length: number): number;
  deliver(at: number, size: number): void;
};
ptr = plugin.memory;
plugin._initialize();
let id = 1n;
function dispatch(method: string, body: Uint8Array, from = "dns/view", origin = "dns") {
  const request = envelope.encode({
    instance: 1n,
    request: id++,
    inReplyTo: null,
    from,
    to: "dns",
    method,
    body,
    onBehalfOf: null,
    origin,
  });
  const at = plugin.alloc(request.length);
  new Uint8Array(ptr.buffer, at, request.length).set(request);
  plugin.deliver(at, request.length);
  assert.equal(sent.length, 1);
  return sent.shift();
}
const logged = dispatch(
  "login",
  login.encode({ user: "alice", service: "dns", chain: "test" }),
  "host",
);
assert.equal(logged.method, "ok");
const config = configure.encode({
  zone: "example.test",
  expected: 0,
  primary: "ns1.example.test",
  secondary: "ns2.example.test",
  mailbox: "hostmaster.example.test",
  ttl: 300,
});
assert.equal(dispatch("configure", config, "other/view", "other").method, "error");
const request = dispatch("configure", config);
assert.equal(request.method, "submit");
const actions = submit.decode(request.body).actions;
assert.equal(actions[0].method, "configure");
const data = change.encode({
  zone: "example.test",
  expected: 1,
  label: "www",
  ttl: 60,
  kinds: ["A", "TXT"],
  values: ["192.0.2.1", "hello"],
});
const edit = dispatch("set", data);
assert.equal(edit.method, "submit");
const changes = submit.decode(edit.body).actions;
assert.equal(changes[0].method, "set");

const info = JSON.parse(await readFile(join(out, "schema/dns.json"), "utf8")).schema;
const schema = psio.PsszSchema.fromJson(JSON.stringify(info.types));
const unpack = (name: string, bytes: Uint8Array) =>
  schema.type(info.actions[name].params.value.Type.type).decode(bytes);
const identity = { owner: { value: 655149500968468480n }, zone: "example.test" };
assert.deepEqual(unpack("configure", actions[0].data), {
  ...identity,
  expected: 0,
  primary: "ns1.example.test",
  secondary: "ns2.example.test",
  mailbox: "hostmaster.example.test",
  ttl: 300,
});
assert.deepEqual(unpack("set", changes[0].data), {
  ...identity,
  expected: 1,
  label: "www",
  ttl: 60,
  values: [
    { type: "A", value: 3221225985 },
    { type: "Txt", value: "hello" },
  ],
});
const mixed = change.encode({
  zone: "example.test",
  expected: 2,
  label: "",
  ttl: 300,
  kinds: ["AAAA", "MX", "SRV", "CAA"],
  values: ["2001:db8::1", "10 mx.example.test", "1 2 443 web.example.test", "0 issue ca.example.test"],
});
const body = dispatch("set", mixed);
assert.equal(body.method, "submit");
const mixedRow = unpack("set", submit.decode(body.body).actions[0].data);
assert.deepEqual(
  mixedRow.values.map((v: { type: string }) => v.type),
  ["Aaaa", "Mx", "Srv", "Caa"],
);
const broken = change.encode({
  zone: "example.test",
  expected: 2,
  label: "",
  ttl: 300,
  kinds: ["A"],
  values: ["192.0.2.256"],
});
assert.equal(dispatch("set", broken).method, "error");
console.log(
  "Client Wasm actions decoded by the built service schema. Configure " +
    actions[0].data.length +
    " bytes, set A + TXT " +
    changes[0].data.length +
    " bytes.",
);

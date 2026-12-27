import { editor, type Config, type Change } from "../ui/console";
import { snapshotQuery } from "../ui/snapshot";
import { zonesFor, route } from "../tools/routing.ts";
import { test, equal, run } from "./suite";

function packet(name: string) {
  const labels = name.split(".").flatMap((s) => [s.length, ...new TextEncoder().encode(s)]);
  return new Uint8Array([1, 2, 1, 0, 0, 1, 0, 0, 0, 0, 0, 0, ...labels, 0, 0, 1, 0, 1]);
}
test("Authority", "Only the operator can assign zones", () => {
  const zones = zonesFor(["example.test=alice", "team.example.test=bob"]);
  equal(route(packet("TeAm.EXAMPLE.test"), zones), "bob/team.example.test");
  equal(route(packet("www.example.test"), zones), "alice/example.test");
  equal(route(packet("notexample.test"), zones), "");
  equal(route(packet("example.test.invalid"), zones), "");
});
test("Authority", "Reject malformed questions and duplicate policies", () => {
  const zones = zonesFor(["example.test=alice"]);
  const raw = packet("example.test");
  raw[12] = 192;
  equal(route(raw, zones), undefined);
  raw[5] = 2;
  equal(route(raw, zones), undefined);
  for (const values of [
    [],
    ["example.test=alice", "example.test=bob"],
    ["*.test=alice"],
    ["example.test=a/b"],
  ]) {
    let failed = false;
    try {
      zonesFor(values);
    } catch {
      failed = true;
    }
    equal(failed, true);
  }
});
test("Query", "Use the prepared PQL projection", () => {
  const owner = { value: 655149500968468480n };
  const bytes = snapshotQuery.request({ owner, zone: "example.test", label: "www" });
  equal(bytes instanceof Uint8Array, true);
  equal(bytes.length < 512, true);
});
const turn = () => new Promise<void>((done) => setTimeout(done, 0));
const read = {
  serial: 7,
  primary: "ns1.example.test",
  secondary: "ns2.example.test",
  mailbox: "hostmaster.example.test",
  ttl: 300,
  recordTtl: 60,
  records: [{ kind: "A", value: "192.0.2.1" }],
};
function fixture(configured: boolean) {
  const root = document.createElement("main");
  document.body.append(root);
  let state = configured ? read : null;
  let config: Config | undefined, change: Change | undefined;
  editor(root, {
    async read() {
      return state;
    },
    async configure(data) {
      config = data;
      state = { ...read, serial: 1 };
      return "ok";
    },
    async set(data) {
      change = data;
      state = { ...read, serial: 8 };
      return "ok";
    },
  });
  const inputs = root.querySelectorAll<HTMLInputElement>(".lookup input");
  inputs[0].value = "Example.Test.";
  inputs[1].value = "www";
  root
    .querySelector<HTMLFormElement>(".lookup")!
    .dispatchEvent(new Event("submit", { cancelable: true }));
  return { root, config: () => config, change: () => change };
}
test("Zone console", "New zones require explicit settings", async () => {
  const { root, config } = fixture(false);
  await turn();
  equal(root.querySelector(".status")?.textContent, "New zone · Configure its name servers first.");
  equal(root.querySelector(".records"), null);
  const names = root.querySelectorAll<HTMLInputElement>(".config input");
  names[0].value = read.primary;
  names[1].value = read.secondary;
  names[2].value = read.mailbox;
  root
    .querySelector<HTMLFormElement>(".config")!
    .dispatchEvent(new Event("submit", { cancelable: true }));
  equal(config()?.zone, "example.test");
  equal(config()?.expected, 0);
  equal(config()?.ttl, 300);
});
test("Zone console", "Load one label and preserve its revision", async () => {
  const { root, change } = fixture(true);
  await turn();
  const input = root.querySelector<HTMLInputElement>(".entry input")!;
  equal(input.value, "192.0.2.1");
  input.value = "192.0.2.2";
  root
    .querySelector<HTMLFormElement>(".records")!
    .dispatchEvent(new Event("submit", { cancelable: true }));
  equal(change()?.values[0], "192.0.2.2");
  equal(change()?.label, "www");
  equal(change()?.ttl, 60);
  equal(change()?.expected, 7);
  await turn();
  await turn();
  equal(root.querySelector(".status")?.textContent, "Serial 8 · Saved");
  const finder = root.querySelector<HTMLInputElement>(".lookup input")!;
  finder.dispatchEvent(new Event("input", { bubbles: true }));
  equal(root.querySelector(".records"), null);
});
await run();

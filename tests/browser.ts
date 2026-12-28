import { editor, type Config, type Change } from "../ui/console";
import { snapshotQuery } from "../ui/snapshot";
import { test, equal, run } from "./suite";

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
function fixture(configured: boolean, servers: Partial<Pick<Config, "primary" | "secondary">> = {}) {
  const root = document.createElement("main");
  document.body.append(root);
  const snapshot = { ...read, ...servers };
  let state = configured ? snapshot : null;
  let config: Config | undefined, change: Change | undefined;
  editor(root, {
    async read() {
      return state;
    },
    async configure(data) {
      config = data;
      state = { ...snapshot, serial: 1 };
      return "ok";
    },
    async set(data) {
      change = data;
      state = { ...snapshot, serial: 8 };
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
  equal(root.querySelector(".registrar"), null);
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
  await turn();
  equal(root.querySelector(".registrar")?.textContent?.includes("SOA serial 1."), true);
});
test("Zone console", "Explain registrar glue only for names inside the saved zone", async () => {
  const { root, change, config } = fixture(true, {
    primary: "dns.eu.example.test",
    secondary: "ns.notexample.test",
  });
  await turn();
  const guide = root.querySelector<HTMLDetailsElement>(".registrar")!;
  equal(guide.open, false);
  const summary = guide.querySelector("summary")!;
  equal(summary.textContent, "Connect at your registrar");
  summary.click();
  equal(guide.open, true);
  const cards = guide.querySelectorAll("dd");
  equal(cards[0].querySelector("code")?.textContent, "dns.eu.example.test");
  equal(cards[0].querySelector("small")?.textContent, "Name in this zone · dns.eu");
  equal(cards[1].querySelector("code")?.textContent, "ns.notexample.test");
  equal(cards[1].querySelector("small")?.textContent, "External DNS");
  for (const phrase of ["Glue records", "DNS provider", "UDP and TCP port 53", "DS record", "SOA serial 7."])
    equal(guide.textContent?.includes(phrase), true);
  equal(change(), undefined);
  equal(config(), undefined);
});
test("Zone console", "External providers manage their own addresses", async () => {
  const { root } = fixture(true, { primary: "ns1.other.test", secondary: "ns2.other.test" });
  await turn();
  const guide = root.querySelector(".registrar")!;
  equal(guide.textContent?.includes("Glue records"), false);
  equal(guide.textContent?.includes("DNS provider"), true);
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
  equal(root.querySelector(".registrar")?.textContent?.includes("SOA serial 8."), true);
  const finder = root.querySelector<HTMLInputElement>(".lookup input")!;
  finder.dispatchEvent(new Event("input", { bubbles: true }));
  equal(root.querySelector(".records"), null);
  equal(root.querySelector(".registrar"), null);
});
await run();

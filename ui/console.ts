import type { SnapshotData } from "./snapshot";
type Snapshot = NonNullable<SnapshotData["snapshot"]>;
type Base = { zone: string; expected: number; ttl: number };
export type Config = Base & Pick<Snapshot, "primary" | "secondary" | "mailbox">;
export type Change = Base & { label: string; kinds: string[]; values: string[] };
type Backend = {
  read(zone: string, label: string): Promise<Snapshot | null>;
  configure(data: Config): Promise<string>;
  set(data: Change): Promise<string>;
};

const hints: Record<string, string> = {
  A: "192.0.2.1",
  AAAA: "2001:db8::1",
  CNAME: "app.example.test",
  MX: "10 mail.example.test",
  TXT: "Plain text",
  SRV: "10 1 443 app.example.test",
  CAA: "0 issue ca.example.test",
};
function el<K extends keyof HTMLElementTagNameMap>(tag: K, text = "", cls = "") {
  const node = document.createElement(tag);
  node.textContent = text;
  if (cls) node.className = cls;
  return node;
}
function field(parent: HTMLElement, title: string, hint: string, value = "") {
  const label = el("label", title);
  const input = el("input");
  input.maxLength = 120;
  input.autocomplete = "off";
  input.spellcheck = false;
  input.autocapitalize = "none";
  input.required = true;
  input.placeholder = hint;
  input.value = value;
  label.append(input);
  parent.append(label);
  return input;
}
function ttl(parent: HTMLElement, seconds: number) {
  const input = field(parent, "TTL in seconds", "300", String(seconds));
  input.type = "number";
  input.min = "30";
  input.max = "86400";
  return input;
}
function button(text: string, cls = "") {
  const node = el("button", text, cls);
  node.type = "button";
  return node;
}

function registrar(zone: string, state: Snapshot) {
  const guide = el("details", "", "registrar");
  const servers = el("dl");
  const steps = el("ol");
  let inZone = 0;
  for (const key of ["primary", "secondary"] as const) {
    const host = state[key];
    const local = host === zone || host.endsWith("." + zone);
    if (local) inZone++;
    const card = el("div");
    const server = el("dd");
    const label = local
      ? "Name in this zone · " + (host === zone ? "@" : host.slice(0, -zone.length - 1))
      : "External DNS";
    server.append(el("code", host), el("small", label));
    card.append(el("dt", key === "primary" ? "Primary" : "Secondary"), server);
    servers.append(card);
  }
  if (inZone)
    steps.append(
      el(
        "li",
        "For each name in this zone, add the replica’s public A (IPv4) or AAAA (IPv6) records. Register each host with the same IPs at your registrar under Child hosts or Glue records.",
      ),
    );
  if (inZone < 2)
    steps.append(
      el("li", "For external names, confirm the public A or AAAA records with their DNS provider."),
    );
  steps.append(
    el(
      "li",
      "Have each operator verify authoritative replies on public UDP and TCP port 53 with SOA serial " +
        state.serial +
        ".",
    ),
    el(
      "li",
      "This zone is unsigned. If you use DNSSEC, plan DS record removal with your provider and wait for cached DS records to expire before switching.",
    ),
    el(
      "li",
      "Choose Custom nameservers at your registrar and enter both hostnames above. Keep your old DNS service running while the change propagates.",
    ),
  );
  guide.append(
    el("summary", "Connect at your registrar"),
    el(
      "p",
      "Copy all existing records for " + zone + " here first. Saving a zone does not change its delegation.",
    ),
    servers,
    steps,
  );
  return guide;
}

export function editor(root: HTMLElement, api: Backend) {
  const body = el("article");
  const intro = el("header");
  intro.append(
    el("h1", "Manage a zone"),
    el("p", "Edit public records for your account. A host must approve the zone before serving it."),
  );
  const finder = el("form", "", "lookup");
  const zoneInput = field(finder, "Domain", "example.test");
  const labelInput = field(finder, "Name", "Apex or www");
  labelInput.required = false;
  const open = button("Load records");
  open.type = "submit";
  finder.append(open);
  const status = el("p", "", "status");
  status.setAttribute("role", "status");
  const panel = el("section");
  body.append(intro, finder, status, panel);
  root.replaceChildren(body);
  finder.oninput = () => {
    panel.replaceChildren();
    status.textContent = "";
  };
  const busy = (loading: boolean) => {
    body.toggleAttribute("inert", loading);
    body.setAttribute("aria-busy", String(loading));
  };
  function problem(e: unknown) {
    status.textContent = e instanceof Error ? e.message : String(e);
    busy(false);
  }
  async function load(zone: string, label: string, after = 0) {
    busy(true);
    panel.replaceChildren();
    status.textContent = "Reading the latest records…";
    try {
      const state = await api.read(zone, label);
      if (after && (!state || state.serial <= after))
        throw Error("Waiting for the signed change. Reload records before editing again.");
      status.textContent = state
        ? "Serial " + state.serial + (after ? " · Saved" : "")
        : "New zone · Configure its name servers first.";
      const heading = el("h2", label ? label + "." + zone : zone);
      panel.append(heading);
      const expected = state?.serial ?? 0;
      async function save(submit: () => Promise<string>) {
        busy(true);
        status.textContent = "Waiting for your signed transaction…";
        try {
          await submit();
          await load(zone, label, expected);
        } catch (e) {
          problem(e);
        }
      }
      if (state) {
        const form = el("form", "", "records");
        const rows = el("div");
        const controls = el("div", "", "actions");
        const add = button("+ Add record", "secondary");
        const seconds = ttl(controls, state.recordTtl);
        const submit = button("Save records");
        submit.type = "submit";
        let deleting = false;
        const refresh = () => {
          deleting = false;
          add.disabled = rows.children.length >= 4;
          submit.textContent = rows.children.length ? "Save records" : "Delete records";
          submit.disabled = !rows.children.length && !state.records.length;
        };
        const row = (kind: string, value: string) => {
          const line = el("div", "", "entry");
          const type = el("select");
          type.setAttribute("aria-label", "Record type");
          for (const key of Object.keys(hints)) type.append(new Option(key, key));
          type.value = kind;
          const content = document.createElement(
            kind === "TXT" || kind === "CAA" ? "textarea" : "input",
          );
          content.setAttribute("aria-label", "Record value");
          content.required = true;
          content.maxLength = 255;
          content.spellcheck = false;
          content.placeholder = hints[kind];
          content.value = value;
          type.onchange = () => {
            content.placeholder = hints[type.value];
          };
          const remove = button("Remove", "quiet");
          remove.onclick = () => {
            line.remove();
            refresh();
          };
          line.append(type, content, remove);
          rows.append(line);
          refresh();
        };
        for (const record of state.records) row(record.kind, record.value);
        if (!state.records.length) row("A", "");
        add.onclick = () => row("A", "");
        controls.append(add, submit);
        form.append(rows, controls);
        form.onsubmit = (event) => {
          event.preventDefault();
          const kinds = Array.from(rows.querySelectorAll("select"), (i) => i.value);
          const values = Array.from(
            rows.querySelectorAll<HTMLInputElement | HTMLTextAreaElement>("input,textarea"),
            (i) => i.value,
          );
          if (!values.length && !deleting) {
            deleting = true;
            submit.textContent = "Confirm deletion";
            status.textContent =
              "This will remove every record at " + heading.textContent + ". Reload to cancel.";
            return;
          }
          void save(() =>
            api.set({ zone, label, expected, ttl: seconds.valueAsNumber, kinds, values }),
          );
        };
        panel.append(form);
      }
      const settings = el("details");
      settings.open = !state;
      const config = el("form", "", "config");
      const primary = field(config, "Primary name server", "ns1.example.test", state?.primary);
      const secondary = field(config, "Secondary name server", "ns2.example.test", state?.secondary);
      const mailbox = field(config, "SOA mailbox", "hostmaster.example.test", state?.mailbox);
      const seconds = ttl(config, state?.ttl ?? 300);
      const submit = button(state ? "Save settings" : "Create zone");
      submit.type = "submit";
      config.append(submit);
      config.onsubmit = (event) => {
        event.preventDefault();
        void save(() =>
          api.configure({
            zone,
            expected,
            primary: primary.value,
            secondary: secondary.value,
            mailbox: mailbox.value,
            ttl: seconds.valueAsNumber,
          }),
        );
      };
      settings.append(el("summary", "Zone settings"), config);
      panel.append(settings);
      if (state) panel.append(registrar(zone, state));
      busy(false);
    } catch (e) {
      problem(e);
    }
  }
  finder.onsubmit = (event) => {
    event.preventDefault();
    const zone = zoneInput.value.trim().toLowerCase().replace(/\.$/, "");
    const label = labelInput.value.trim().toLowerCase().replace(/^@$/, "");
    const valid = (s: string, relative: boolean) =>
      s
        .split(".")
        .every(
          (l) =>
            l.length > 0 &&
            l.length <= 63 &&
            !l.startsWith("-") &&
            !l.endsWith("-") &&
            (relative ? /^[a-z0-9_-]+$/ : /^[a-z0-9-]+$/).test(l),
        );
    if (!valid(zone, false) || (label && !valid(label, true))) {
      status.textContent = "Use a domain and relative name, such as example.test and www.";
      return;
    }
    zoneInput.value = zone;
    labelInput.value = label;
    void load(zone, label);
  };
}

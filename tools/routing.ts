export type Zones = Map<string, string>;

export function validHost(host: string): boolean {
  return (
    host.length <= 120 &&
    host.split(".").every((label) => /^[a-z0-9](?:[-a-z0-9]{0,61}[a-z0-9])?$/.test(label))
  );
}

export function zonesFor(specs: string[]): Zones {
  const zones = new Map<string, string>();
  for (const spec of specs) {
    const [zone, account] = spec.split("=");
    if (
      !account ||
      !validHost(zone) ||
      !/^[a-z][a-z0-9-]{0,17}$/.test(account) ||
      zone + "=" + account !== spec ||
      zones.has(zone)
    ) {
      throw new Error("Expected distinct zone=account entries");
    }
    zones.set(zone, account);
  }
  if (!zones.size) throw new Error("Select at least one zone to serve");
  return zones;
}

export function route(packet: Uint8Array, zones: Zones): string | undefined {
  if (packet.length < 17 || packet[4] || packet[5] !== 1) return;
  const labels: string[] = [];
  let i = 12;
  while (packet[i]) {
    const len = packet[i++];
    if (len > 63 || i + len > 266 || i + len >= packet.length) return;
    let part = "";
    for (let j = 0; j < len; ++j) part += String.fromCharCode(packet[i++]);
    if (!/^[a-zA-Z0-9_-]+$/.test(part)) return;
    labels.push(part.toLowerCase());
  }
  if (i + 5 > packet.length) return;
  let name = labels.join(".");
  for (;;) {
    const account = zones.get(name);
    if (account) return account + "/" + name;
    const end = name.indexOf(".");
    if (end === -1) return "";
    name = name.slice(end + 1);
  }
}

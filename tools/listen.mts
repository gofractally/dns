import dgram from "node:dgram";
import http from "node:http";
import net from "node:net";
import { statSync } from "node:fs";
import { isAbsolute } from "node:path";
import { route, validHost, zonesFor } from "./routing.ts";

const [socketPath, host, portText, ...specs] = process.argv.slice(2);
const address = "127.0.0.1";
const port = Number(portText);
if (
  !socketPath ||
  !isAbsolute(socketPath) ||
  !statSync(socketPath).isSocket() ||
  !host ||
  !validHost(host) ||
  !Number.isInteger(port) ||
  port < 1024 ||
  port > 65535
) {
  throw new Error("Usage: node tools/listen.mts /private/socket host.test PORT zone.test=owner ...");
}
const zones = zonesFor(specs);
const limit = 4096;
const upstream = new http.Agent({ keepAlive: true, maxSockets: 16, maxTotalSockets: 16 });
let active = 0;

function answer(raw: Buffer, kind: "tcp" | "udp"): Promise<Buffer | undefined> {
  if (raw.length < 12 || raw.length > limit || raw[2] & 0x80) return Promise.resolve(undefined);
  const failure = (code: number): Buffer => {
    const r = Buffer.alloc(12);
    r.writeUInt16BE(raw.readUInt16BE());
    r[2] = 128 | (raw[2] & 1);
    r[3] = code;
    return r;
  };
  const path = route(raw, zones);
  if (!path) return Promise.resolve(failure(path === "" ? 5 : 1));
  if (active >= 48) return Promise.resolve(failure(2));
  ++active;
  return new Promise<Buffer>((resolve, reject) => {
    const req = http.request(
      {
        socketPath,
        method: "POST",
        agent: upstream,
        path: "/v1/" + kind + "/" + path,
        signal: AbortSignal.timeout(2500),
        headers: {
          Host: "x-dns." + host,
          "Content-Type": "application/dns-message",
          "Content-Length": raw.length,
          "Accept-Encoding": "identity",
        },
      },
      (res) => {
        res.on("error", reject);
        if (res.statusCode !== 200 || res.headers["content-type"] !== "application/dns-message") {
          res.destroy();
          reject(new Error("x-dns unavailable"));
          return;
        }
        const chunks: Buffer[] = [];
        let size = 0;
        res.on("data", (chunk: Buffer) => {
          size += chunk.length;
          if (size > (kind === "udp" ? 1232 : limit)) res.destroy(new Error("Long DNS response"));
          else chunks.push(chunk);
        });
        res.on("end", () => {
          const body = Buffer.concat(chunks);
          resolve(
            body.length >= 12 && body[2] & 128 && body.readUInt16BE() === raw.readUInt16BE()
              ? body
              : failure(2),
          );
        });
      },
    );
    req.on("error", reject);
    req.end(raw);
  })
    .catch(() => failure(2))
    .finally(() => {
      --active;
    });
}

const udp = dgram.createSocket("udp4");
udp.on("message", async (packet, peer) => {
  if (peer.address !== address) return;
  const response = await answer(packet, "udp");
  if (response) udp.send(response, peer.port, peer.address, () => {});
});

const tcp = net.createServer(async (stream) => {
  stream.setTimeout(10_000, () => stream.destroy());
  if (stream.remoteAddress !== address) return stream.destroy();
  let data = Buffer.alloc(0);
  try {
    for await (const incoming of stream) {
      data = Buffer.concat([data, incoming]);
      while (data.length >= 2) {
        const length = data.readUInt16BE();
        if (length < 12 || length > limit) return stream.destroy();
        if (length + 2 > data.length) break;
        const body = await answer(data.subarray(2, length + 2), "tcp");
        if (!body || stream.destroyed) return stream.destroy();
        const prefix = Buffer.alloc(2);
        prefix.writeUInt16BE(body.length);
        await new Promise<void>((resolve, reject) => {
          stream.write(Buffer.concat([prefix, body]), (err) => (err ? reject(err) : resolve()));
        });
        data = data.subarray(2 + length);
      }
    }
  } catch {
    stream.destroy();
  }
});
tcp.maxConnections = 32;
tcp.listen(port, address, () =>
  udp.bind(port, address, () => {
    console.log(
      "Authoritative UDP and TCP on " + address + ":" + port + " for " + [...zones.keys()].join(", "),
    );
  }),
);

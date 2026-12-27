type Job = () => Promise<void> | void;
const suites = new Map<string, Map<string, Job>>();
let assertions = 0;
export function test(suite: string, name: string, job: Job) {
  if (!suites.has(suite)) suites.set(suite, new Map());
  suites.get(suite)!.set(name, job);
}
export function equal(actual: unknown, expected: unknown) {
  ++assertions;
  if (!Object.is(actual, expected)) throw Error("Expected " + expected + ", got " + actual);
}
export async function run() {
  const env = globalThis as typeof globalThis & {
    __psideDiscover?: boolean;
    __psideFilter?: [string, string][];
    __psideTests?: unknown;
  };
  const results = [],
    errors: string[] = [];
  const start = performance.now();
  let total = 0,
    passed = 0;
  for (const [name, jobs] of suites) {
    const t = performance.now(),
      before = passed,
      checks = [];
    for (const [title, job] of jobs) {
      if (
        !env.__psideDiscover &&
        env.__psideFilter &&
        !env.__psideFilter.some(([s, n]) => s === name && n === title)
      )
        continue;
      total++;
      if (env.__psideDiscover) {
        checks.push({ name: title });
        continue;
      }
      const at = performance.now(),
        count = assertions;
      let error = "";
      try {
        await job();
        if (count === assertions) throw Error("No assertions");
        ++passed;
      } catch (e) {
        error = String(e);
        errors.push(title + " — " + error);
      }
      checks.push({ name: title, error, ms: performance.now() - at });
    }
    if (checks.length)
      results.push({
        name,
        checks,
        total: checks.length,
        passed: passed - before,
        ms: performance.now() - t,
      });
  }
  env.__psideTests = {
    status: errors.length ? "failed" : "passed",
    suites: results,
    assertions,
    errors,
    total,
    passed,
    failed: errors.length,
    ms: performance.now() - start,
  };
}

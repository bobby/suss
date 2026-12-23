import { initialize } from "./site/library/index.js";

export async function analyze(text: string) {
  const trace = await initialize();
  try {
    return {
      rejected: trace.ingest(text),
      total: trace.matching("", ""),
      checkoutErrors: trace.matching("checkout", "error"),
      p95: trace.percentile("", "", 95),
      slowest: trace.slowestId("", "")
    };
  } finally {
    trace._util.stop();
  }
}

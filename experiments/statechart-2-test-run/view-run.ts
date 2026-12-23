// Chart of one `rill test` run as the user sees it: what was checked, which
// expectation is running, and how the run ends. Cleanup, the pipe and the
// driver's reading stay inside the states.
import { failureSoFar, list, outcomes, position, step as label, type Vars } from "./labels.ts";

export const title = "One rill test run, as the user sees it";

const end = (v: Vars): string => {
  const how =
    v.outcome === "ended early"
      ? v.program === "killed"
        ? "the run ended early, by a signal"
        : "the run ended early, by a panic"
      : v.outcome === "rejected"
        ? v.found === "finding"
          ? "source finding, nothing ran"
          : "unsupported construct (R0605), nothing ran"
        : outcomes[v.outcome];
  return `Exit ${v.status}: ${how}`;
};

export const state = (v: Vars): string => {
  if (v.driver === "exited") return end(v);
  if (v.program === "not started") return "Checking and building";
  if (v.program === "panicked") return "The program panicked: its message is on standard error";
  if (v.program === "killed") return "A signal ended the program";
  const soFar = failureSoFar(v) ? "a failure recorded" : "no failure so far";
  const count = list(v.evals).length;
  if (count === 0) return "Running: no expectation to evaluate";
  if (v.program === "finishing" || v.program === "exited" || position(v) > count)
    return `Every expectation evaluated, ${soFar}`;
  return `Expectation ${position(v)} runs, ${soFar}`;
};

export const step = (action: string, from: Vars, to: Vars): string | null => {
  switch (action) {
    case "ResultSent":
      return from.value[from.cur] === "true"
        ? `expectation ${from.cur} passes`
        : `expectation ${from.cur} is false: cleanup, one failure, the run continues`;
    case "PanicBegins":
      return `expectation ${from.cur} panics`;
    case "DriverExits":
      return "the driver writes the summary";
    default:
      return label(action, from, to);
  }
};

export const group = (v: Vars): string => {
  if (v.driver !== "exited") return v.program === "not started" ? "before the run" : "running";
  if (v.status === "0") return "success";
  return v.found !== "none" ? "refused" : "failure";
};

export const colors = {
  "before the run": "tan",
  running: "blue",
  success: "teal",
  refused: "orange",
  failure: "pink",
};

// Chart of the test program around one expectation: evaluation, cleanup of
// its temporaries, and the record. The two expectations share the states.
// The driver's steps stay inside the states.
import { step as label, type Vars } from "./labels.ts";

export const title = "One expectation in the test program: cleanup around a result";

export const state = (v: Vars): string => {
  const n = v.cur;
  switch (v.program) {
    case "not started":
      return "Not started";
    case "ready":
      return "Between expectations: no temporaries live";
    case "evaluating":
      return "Evaluating: temporaries live";
    case "settling": {
      const value = v.value[n] === "true" ? "True" : "False";
      return v.temps[n] === "live"
        ? `${value}: temporaries live, nothing sent`
        : `${value}: temporaries cleaned, result not yet sent`;
    }
    case "finishing":
      return "Summary sent";
    case "exited":
      return "Exited with status 0";
    case "killed":
      return "Ended by a signal";
    default:
      return "Ended by a panic (status 101): nothing cleaned, nothing more sent";
  }
};

export const step = (action: string, from: Vars, to: Vars): string | null => {
  switch (action) {
    case "BeginEvaluation":
      return "the next expectation starts";
    case "SummaryIsSent":
      return "the program sends its summary [after the last expectation]";
    default:
      return label(action, from, to);
  }
};

export const group = (v: Vars): string =>
  v.program === "panicked" || v.program === "killed"
    ? "ended, no cleanup"
    : v.program === "settling"
      ? "after the result"
      : v.program === "exited" || v.program === "finishing"
        ? "finished"
        : "running";

export const colors = {
  running: "blue",
  "after the result": "orange",
  finished: "teal",
  "ended, no cleanup": "pink",
};

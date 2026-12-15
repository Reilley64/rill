// Chart of the driver alone: what it does and every status it can end with.
// The test program's steps stay inside the states.
import { outcomes, step as label, type Vars } from "./labels.ts";

export const title = "The driver in one rill test run, and its exits";

export const state = (v: Vars): string => {
  switch (v.driver) {
    case "validating":
      return "Checking the arguments";
    case "checking":
      return "Checking the source";
    case "building":
      return "Building the test program";
    case "reading":
      if (v.violation) return "Reading: a record arrived that cannot be";
      return v.summaryRead ? "Summary read, pipe still open" : "Reading result records";
    default:
      if (v.outcome === "rejected")
        return v.found === "finding"
          ? "Exit 1: source finding, nothing ran"
          : "Exit 1: unsupported construct (R0605), nothing ran";
      if (v.outcome === "ended early")
        return `Exit ${v.status}: the run ended early, by a ${v.program === "killed" ? "signal" : "panic"}`;
      return `Exit ${v.status}: ${outcomes[v.outcome]}`;
  }
};

export const step = (action: string, from: Vars, to: Vars): string | null => {
  switch (action) {
    case "ProgramStarts":
      return "the build succeeds and the test program starts";
    case "DriverExits":
      if (to.outcome === "all passed" || to.outcome === "some failed")
        return `the pipe closes, the program exited with status 0, ${to.outcome === "all passed" ? "every record is a pass" : "a record is a failure"}`;
      return label(action, from, to);
    default:
      return label(action, from, to);
  }
};

export const group = (v: Vars): string => {
  if (v.driver !== "exited") return v.driver === "reading" ? "the program runs" : "before the run";
  if (v.status === "0") return "success";
  if (v.status === "3") return "tool failure";
  return v.found !== "none" ? "refused" : "failure";
};

export const colors = {
  "before the run": "tan",
  "the program runs": "blue",
  success: "teal",
  refused: "orange",
  failure: "pink",
  "tool failure": "purple",
};

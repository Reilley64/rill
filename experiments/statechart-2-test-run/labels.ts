// Labels shared by the views: every step of the model, and the detailed
// state of the test program and of the driver. This file is not a view.
type Rec = { kind: string; id: number; result: string };
type Seq<T> = { [index: number]: T } | T[];
export type Vars = {
  driver: string;
  found: string;
  program: string;
  cur: number;
  startupRuns: number;
  evals: Seq<number>;
  value: Seq<string>;
  temps: Seq<string>;
  written: Seq<Rec>;
  read: number;
  report: Seq<Rec>;
  summaryRead: boolean;
  violation: boolean;
  status: string;
  outcome: string;
  counts: { evaluated: number; passed: number; failed: number };
};

// A TLA+ sequence arrives as an object with keys from 1.
export const list = <T>(s: Seq<T>): T[] => Object.values(s ?? {});
const at = <T>(s: Seq<T>, i: number): T => (s as { [index: number]: T })[i];

const sent = (v: Vars, id: number): number =>
  list(v.written).filter((r) => r.kind === "result" && r.id === id).length;

// A failure is recorded once the program has sent it.
export const failureSoFar = (v: Vars): boolean =>
  list(v.written).some((r) => r.result === "failed");

// The expectation that the program is at, or that it starts next.
export const position = (v: Vars): number => (v.program === "ready" ? v.cur + 1 : v.cur);

export const programState = (v: Vars): string => {
  const n = v.cur;
  switch (v.program) {
    case "not started":
      return "Not started";
    case "ready": {
      if (n === 0)
        return v.startupRuns > 0 ? "Started: the startup statements ran" : "Started: startup skipped";
      return sent(v, n) > 1 ? `Expectation ${n} done, its record sent twice` : `Expectation ${n} done`;
    }
    case "evaluating":
      return `Evaluating expectation ${n}`;
    case "settling": {
      const is = `Expectation ${n} is ${at(v.value, n)}`;
      if (at(v.evals, n) > 1) return `${is}, evaluated twice`;
      if (sent(v, n) > 0) return `${is}: result sent, temporaries still live`;
      return at(v.temps, n) === "live"
        ? `${is}: temporaries live, nothing sent`
        : `${is}: temporaries cleaned, result not yet sent`;
    }
    case "finishing":
      return "Summary sent";
    case "exited":
      return "Exited with status 0";
    case "killed":
      return "Ended by a signal";
    default:
      return at(v.temps, n) === "cleaned"
        ? "Ended by a panic (status 101), temporaries cleaned after it"
        : "Ended by a panic (status 101), nothing cleaned";
  }
};

const results = (records: Rec[]): string =>
  records.length === 0 ? "no result" : records.map((r) => `${r.id} ${r.result}`).join(", ");

export const outcomes: Record<string, string> = {
  "invalid invocation": "invalid arguments, nothing checked",
  rejected: "refused, nothing ran",
  "build failed": "the build failed, nothing ran",
  "all passed": "every expectation ran and passed",
  "some failed": "an expectation was false",
  "ended early": "the run ended early",
  "zero tests": "zero tests",
  "tool failure": "the program sent records that cannot be",
};

export const driverState = (v: Vars): string => {
  switch (v.driver) {
    case "validating":
      return "Checking the arguments";
    case "checking":
      return "Checking the source";
    case "building":
      return v.found === "unsupported"
        ? "Building despite an unsupported construct"
        : "Building the test program";
    case "reading": {
      if (v.violation) return "Reading: a record arrived that cannot be";
      const summary = v.summaryRead ? ", summary read" : "";
      return `Reading; report: ${results(list(v.report))}${summary}`;
    }
    default: {
      const exit = `Exit ${v.status}: ${outcomes[v.outcome] ?? v.outcome}`;
      if (v.found !== "none" && v.program === "not started") return exit;
      const c = v.counts;
      return `${exit}; report: ${results(list(v.report))}; counts: ${c.evaluated} evaluated, ${c.passed} passed, ${c.failed} failed`;
    }
  }
};

const ended = (v: Vars): string =>
  v.program === "panicked"
    ? "the program ended with status 101"
    : v.program === "killed"
      ? "a signal ended the program"
      : "the program exited with status 0";

export const step = (action: string, from: Vars, to: Vars): string | null => {
  switch (action) {
    case "ArgumentsInvalid":
      return "the arguments are invalid";
    case "ArgumentsValid":
      return "the arguments are valid";
    case "SourceHasFinding":
      return "the source has a finding";
    case "SourceUnsupported":
      return to.driver === "building"
        ? "an expectation reaches a construct the compiler cannot compile yet, and the driver goes on"
        : "an expectation reaches a construct the compiler cannot compile yet";
    case "SourceAccepted":
      return "the check passes";
    case "BuildFails":
      return "the build fails";
    case "ProgramStarts":
      return to.startupRuns > 0
        ? "the test program starts and runs the startup statements"
        : "the test program starts, startup is skipped";
    case "BeginEvaluation":
      return `expectation ${to.cur} starts`;
    case "ExpressionIsTrue":
      return "the expression is true";
    case "ExpressionIsFalse":
      return "the expression is false";
    case "PanicBegins":
      return from.program === "settling" ? "a panic begins during cleanup" : "a panic begins";
    case "TemporariesCleaned":
      return "the temporaries are cleaned up";
    case "CleanupAfterPanic":
      return "the temporaries are cleaned up after the panic";
    case "EvaluatedAgain":
      return "the expression is evaluated again for the report";
    case "ResultSent":
      return at(from.value, from.cur) === "true"
        ? "the program sends a pass"
        : "the program sends one failure";
    case "ResultSentAgain":
      return "the program sends the same record again";
    case "SummaryIsSent":
      return "the program sends its summary";
    case "ProgramExits":
      return "the program exits with status 0";
    case "SignalKills":
      return "a signal ends the program";
    case "RecordRead": {
      if (to.violation) return from.violation ? "the driver reads on" : "the driver reads a record that cannot be";
      if (to.summaryRead && !from.summaryRead) return "the driver reads the summary";
      const r = at(to.report, list(to.report).length);
      return r.result === "passed" ? "the driver reads a pass" : "the driver reads a failure";
    }
    case "DriverExits":
      return `the pipe closes ${from.summaryRead ? "after" : "before"} the summary, ${ended(from)}`;
    case "DriverStopsEarly":
      return "the driver stops at the first failure";
    case "Done":
      return null;
    default:
      return action;
  }
};

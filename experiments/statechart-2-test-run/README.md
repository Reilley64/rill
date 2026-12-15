# Statechart 2: one `rill test` run

Bead ri-s8wk3, for M6 slice 2 (bead ri-qlh, owner decision Q9 of 2026-12-15). This is a TLA+ model of one `rill test` run of a small program, from the driver's view and from the test program's view, checked with TLC and drawn as Mermaid statecharts. It is the proposed acceptance model for slice 2: each rule below is to get one named test, and each exit one named test.

The model was written from the documents, not extracted from the compiler. `rill test` is not implemented (it prints "not implemented in this scaffold" and exits 2), so no rule here has been observed at run time. The owner has not yet agreed the rules.

## Scope

One run of a program with zero, two or three expectations.

```rill
// a.rill                               // b.rill, imported by a.rill
function add(a: i32, b: i32): i32 {     expect add(1, 1) == 2;
    return a + b;
}
log("startup");                         // startup: `rill test` skips it
expect add(2, 3) == 5;
expect add(2, 2) == 5;                  // false
expect add(2147483647i32, 1) == 0;      // panics: checked i32 addition
```

The expectations are numbered in test order: canonical module identity, then source position. The model takes that order as given.

- **Driver.** It checks its arguments, checks the source, builds one test executable and starts it. It reads records from a dedicated pipe until the pipe closes, writes the report and ends with a status.
- **Test program.** Its runtime entry skips the startup statements. It evaluates each expectation once, in order. After a Boolean result it cleans up the temporaries of that evaluation, sends one record and goes on. After the last record it sends a summary record and exits. A panic ends it with status 101 and no cleanup.
- **What the driver cannot rule out.** A signal ends the program at any moment. The pipe closes before the summary. A record arrives that the protocol does not allow.

## Sources

Read at `origin/main` `6746cb44`. Line numbers are for that revision.

- RFC1: `docs/rfcs/0001-top-level-expectations.md` (Accepted).
- DC: `docs/diagnostic-contracts.md`.
- ADR 0035: `docs/adr/0035-panic-ends-the-program-with-status-101.md`.
- Statechart 1 rules R1 to R10 and decisions S1 to S9 (bead ri-qlh, comment of 2026-11-24 11:24).
- Q1 to Q9: the owner's slice 2 decisions (bead ri-qlh, comment of 2026-12-15 02:34).
- Facts: `~/.t3/evidence/rill/ci-npid1/slice2-facts.md`.

## Rules

Each rule is a TLA+ invariant in `TestRun.tla`. T1 to T9 are about the test program, T10 to T17 about the driver.

| # | Invariant | The rule in plain words | Source |
| --- | --- | --- | --- |
| T1 | `StartupNeverRuns` | The startup statements never run in a test run. | RFC1:91 "Test execution skips ordinary startup statements" |
| T2 | `ExpectationEvaluatedAtMostOnce` | No expectation is evaluated twice, also not to fill a failure report. | RFC1:99 "Evaluate its expression once"; RFC1:104 no "another evaluation for diagnostics" |
| T3 | `ExpectationsRunInTestOrder` | Expectations run one at a time in test order: one starts only after every earlier one has sent its result. | RFC1:83 "run sequentially in canonical module-identity order"; DC:79 |
| T4 | `NothingRunsAfterAPanic` | After a panic begins, no expectation is evaluated and no record is sent. | RFC1:106 "ends current Rill execution"; ADR 0035:9 |
| T5 | `PanicCleansNothing` | A panic cleans nothing: temporaries that were live stay as they were. | ADR 0035:9 "A panic runs no cleanup"; statechart 1 R8; S9 for a panic during cleanup |
| T6 | `TemporariesCleanedBeforeResultIsSent` | An expectation's temporaries are cleaned up before its result is sent. With T3, a failed expectation's temporaries are cleaned before the next one starts. | RFC1:100-101 step 2 before step 3; DC:81 "false finishes ordinary expression cleanup, reports one failed expectation and continues" |
| T7 | `OneRecordPerBooleanResult` | The program sends at most one record per expectation, only for a Boolean result, and the record says what the expression produced. | Q3 "one record per result"; RFC1:101 "a pass for `true` or one failure for `false`" |
| T8 | `RecordsSentInTestOrder` | Records enter the pipe in test order, and none is skipped. A record out of order should be impossible. | Q3 "evaluates expectations in order and sends one record per result" |
| T9 | `ProgramFinishesOnlyAfterEveryExpectation` | The program sends its summary, and exits normally, only after every expectation has sent its result. A false expectation does not stop the run. | RFC1:102 "Continue to the next expectation after an ordinary Boolean outcome"; RFC1 case E2 |
| T10 | `RefusedRunStartsNothingAndFails` | A refused run starts nothing and fails: status 2 for an invalid invocation, status 1 for a source finding, an unsupported expectation or a failed build. | Q2 "status 1, nothing run"; Q7; RFC1:108 "A front-end rejection means expectations did not run"; DC:53, DC:60-61 |
| T11 | `ReportInTestOrder` | The report holds at most one result per expectation, in test order. | DC:35 "Expectation results follow test order" |
| T12 | `ReportIsWhatTheProgramSent` | The report holds what the program sent: the driver invents no result and, when it exits, has dropped none. This holds also when the run ends early. | Q3 "the driver writes the report" |
| T13 | `SuccessOnlyWhenEveryExpectationPassed` | The driver exits 0 only when it read a passing record for every expectation and the summary, and the program exited normally. | RFC1:110 "Successful testing requires complete checking and execution with no failed expectations"; DC:59 |
| T14 | `StatusSummaryAndRecordsAgree` | The exit status, the summary and the records agree. A failed record in the report gives a non-zero status. A complete run with a false expectation gives status 1. The status is one of 0, 1, 2 and 3. | DC:59-62 driver status table; DC:75 |
| T15 | `PanicReportedAsEndedEarlyWithStatus1` | After a panic the driver reports the run as ended early and exits 1, not 101. | Q6 |
| T16 | `CountsAreTheRecordsReported` | The counts in the summary are the records in the report. | DC:75 "counts"; RFC1:108 |
| T17 | `EmptySuiteReportsZeroTests` | An empty suite reports zero tests evaluated and zero passed, and not "all passed". | RFC1:108 "It does not invent a pass"; DC:65 |

`NoDeadlock` also holds: every run ends with the driver exited and the program not running.

The model takes these behaviors as fixed, with no invariant of their own. Each one is an assumption marked in an open question below: the program sends a summary record (O1), the program exits 0 after a complete run also when an expectation was false (O1), a signal death gives status 1 (O2), a record that cannot be gives status 3 (O3).

## Results

TLC 2.19, run on 2026-12-15. No rule T1 to T17 breaks without a seeded fault.

| Config | Expectations | Each can | Also | Chart | Distinct states | Rules |
| --- | --- | --- | --- | --- | --- | --- |
| `run` | 2 | pass, be false, panic | every refusal | `view-run.ts` | 93 | all hold |
| `cleanup` | 2 | pass, be false, panic | cleanup can panic | `view-cleanup.ts` | 105 | all hold |
| `exits` | 2 | pass, be false; the second can panic | every refusal, signal | `view-exits.ts` | 175 | all hold |
| `empty` | 0 | | every refusal, signal | `view-run.ts`, `view-exits.ts` | 18 | all hold |
| `three` | 3 | pass, be false, panic | every refusal, signal, cleanup can panic | none: above the chart budget | 533 | all hold |

The fault configs are not claims about the compiler. Each seeds one wrong behavior to show that a rule can fail in this model, so that a pass above is not vacuous. Every rule breaks under at least one fault. Each has two expectations, except the last, which has none.

| Fault config | Seeded behavior | Rules that break |
| --- | --- | --- |
| `fault-startup-runs` | The program runs the startup statements. | T1 |
| `fault-failure-evaluated-again` | The program evaluates a false expression again to fill the report. | T2 |
| `fault-expectation-skipped` | The program can skip an expectation. | T3, T8, T9 |
| `fault-run-continues-after-a-panic` | The program goes on to the next expectation after a panic. | T4, T3, T8, T9, T12 |
| `fault-panic-runs-cleanup` | Cleanup runs after a panic. | T5 |
| `fault-result-recorded-before-cleanup` | The program sends the result before it cleans up the temporaries. | T6 |
| `fault-record-sent-twice` | The program sends a record twice. | T7 |
| `fault-run-stops-at-the-first-failure` | The program sends its summary after the first false expectation. | T9 |
| `fault-runs-despite-unsupported` | The driver builds and starts a program with an unsupported expectation. | T10, T13 |
| `fault-driver-accepts-records-in-any-order` | The program can skip an expectation, and the driver does not check the order or the count. | T11, T13, T14, T3, T8, T9 |
| `fault-driver-stops-at-the-first-failure` | The driver exits when it reads the first failure. | T12, T15 |
| `fault-pipe-closing-counts-as-finished` | The driver takes a closed pipe as a finished run and ignores the program's status. | T13, T14, T15 |
| `fault-status-ignores-failures` | The driver exits 0 after a complete run with a failure. | T14, T13 |
| `fault-panic-status-passed-through` | The driver exits with the program's 101. | T15, T14 |
| `fault-empty-suite-reported-as-a-pass` | The driver counts one pass for an empty suite. | T16, T17 |

In `fault-expectation-skipped`, `fault-record-sent-twice` and `fault-run-stops-at-the-first-failure` the program is wrong and the driver is not. T11 to T17 hold there: the driver sees a record that cannot be, reports nothing more and does not exit 0.

## Rule-breaking paths

### Without a fault: two sentences of the assignment as written

The assignment asks for "one record per evaluated expectation". The configs `as-written-panic` and `as-written-signal` add two invariants that say this literally. Both break without a fault. Rules T7, T11 and T12 are the forms that hold. Open question O6 asks what the report says about the expectation that has no record.

`EveryEvaluatedExpectationHasARecord`: when the driver exits, every expectation that was evaluated has a record in the report.

The shortest path has 6 steps:
0. Test program Not started, Driver Checking the arguments
1. the arguments are valid: Test program Not started, Driver Checking the source
2. the check passes: Test program Not started, Driver Building the test program
3. the test program starts, startup is skipped: Test program Started: startup skipped, Driver Reading; report: no result
4. expectation 1 starts: Test program Evaluating expectation 1, Driver Reading; report: no result
5. a panic begins: Test program Ended by a panic (status 101), nothing cleaned, Driver Reading; report: no result
6. the pipe closes before the summary, the program ended with status 101: Test program Ended by a panic (status 101), nothing cleaned, Driver Exit 1: the run ended early; report: no result; counts: 0 evaluated, 0 passed, 0 failed

The same rule breaks by a signal (`as-written-signal`):

The shortest path has 6 steps:
0. Test program Not started, Driver Checking the arguments
1. the arguments are valid: Test program Not started, Driver Checking the source
2. the check passes: Test program Not started, Driver Building the test program
3. the test program starts, startup is skipped: Test program Started: startup skipped, Driver Reading; report: no result
4. expectation 1 starts: Test program Evaluating expectation 1, Driver Reading; report: no result
5. a signal ends the program: Test program Ended by a signal, Driver Reading; report: no result
6. the pipe closes before the summary, a signal ended the program: Test program Ended by a signal, Driver Exit 1: the run ended early; report: no result; counts: 0 evaluated, 0 passed, 0 failed

`EveryFalseResultIsReported`: when the driver exits, every expectation whose expression was false has a record in the report. An expression is false, and the program ends before the failure is sent. The report shows no failure, and the status is still 1.

The shortest path has 7 steps:
0. Test program Not started, Driver Checking the arguments
1. the arguments are valid: Test program Not started, Driver Checking the source
2. the check passes: Test program Not started, Driver Building the test program
3. the test program starts, startup is skipped: Test program Started: startup skipped, Driver Reading; report: no result
4. expectation 1 starts: Test program Evaluating expectation 1, Driver Reading; report: no result
5. the expression is false: Test program Expectation 1 is false: temporaries live, nothing sent, Driver Reading; report: no result
6. a panic begins during cleanup: Test program Ended by a panic (status 101), nothing cleaned, Driver Reading; report: no result
7. the pipe closes before the summary, the program ended with status 101: Test program Ended by a panic (status 101), nothing cleaned, Driver Exit 1: the run ended early; report: no result; counts: 0 evaluated, 0 passed, 0 failed

By a signal (`as-written-signal`):

The shortest path has 7 steps:
0. Test program Not started, Driver Checking the arguments
1. the arguments are valid: Test program Not started, Driver Checking the source
2. the check passes: Test program Not started, Driver Building the test program
3. the test program starts, startup is skipped: Test program Started: startup skipped, Driver Reading; report: no result
4. expectation 1 starts: Test program Evaluating expectation 1, Driver Reading; report: no result
5. the expression is false: Test program Expectation 1 is false: temporaries live, nothing sent, Driver Reading; report: no result
6. a signal ends the program: Test program Ended by a signal, Driver Reading; report: no result
7. the pipe closes before the summary, a signal ended the program: Test program Ended by a signal, Driver Exit 1: the run ended early; report: no result; counts: 0 evaluated, 0 passed, 0 failed

### With a seeded fault

One line per rule: the shortest path TLC found in the config that seeds the fault for that rule. `results/<config>/report.md` gives every path in full, with the state after each step. Each path begins with "the arguments are valid, the check passes, the test program starts", which the lines leave out.

| Rule | Config | Path after the program starts |
| --- | --- | --- |
| T1 | `fault-startup-runs` | The program starts and runs the startup statements. |
| T2 | `fault-failure-evaluated-again` | Expectation 1 starts; the expression is false; the expression is evaluated again for the report. |
| T3 | `fault-expectation-skipped` | Expectation 2 starts, and expectation 1 has sent no result. |
| T4 | `fault-run-continues-after-a-panic` | Expectation 1 starts; a panic begins; expectation 2 starts. |
| T5 | `fault-panic-runs-cleanup` | Expectation 1 starts; a panic begins; the temporaries are cleaned up after the panic. |
| T6 | `fault-result-recorded-before-cleanup` | Expectation 1 starts; the expression is true; the program sends a pass while the temporaries are live. |
| T7 | `fault-record-sent-twice` | Expectation 1 starts; the expression is true; the temporaries are cleaned up; the program sends a pass; the program sends the same record again. |
| T8 | `fault-expectation-skipped` | Expectation 2 starts; the expression is true; the temporaries are cleaned up; the program sends a pass for expectation 2 as its first record. |
| T9 | `fault-run-stops-at-the-first-failure` | Expectation 1 starts; the expression is false; the temporaries are cleaned up; the program sends one failure; the program sends its summary, and expectation 2 never ran. |
| T10 | `fault-runs-despite-unsupported` | (From the check.) An expectation reaches a construct the compiler cannot compile yet, and the driver goes on; the test program starts. |
| T11 | `fault-driver-accepts-records-in-any-order` | Expectation 2 starts; the expression is true; the temporaries are cleaned up; the program sends a pass; the driver reads it and puts expectation 2 first in the report. |
| T12 | `fault-driver-stops-at-the-first-failure` | Expectation 1 is false, is cleaned up and sends one failure; expectation 2 starts and is true; the driver reads the failure and exits 1; the program cleans up and sends a pass that no one reports. |
| T13 | `fault-pipe-closing-counts-as-finished` | Expectation 1 starts; a panic begins; the pipe closes before the summary; the driver exits 0 with "every expectation ran and passed" and an empty report. |
| T14 | `fault-status-ignores-failures` | Expectation 1 passes; expectation 2 is false; the driver reads a pass, a failure and the summary; the pipe closes; the driver exits 0 with one failure in the report. |
| T15 | `fault-panic-status-passed-through` | Expectation 1 starts; a panic begins; the pipe closes before the summary; the driver exits 101. |
| T16, T17 | `fault-empty-suite-reported-as-a-pass` | The program sends its summary and exits 0; the driver reads the summary; the pipe closes; the driver exits 0 with "1 evaluated, 1 passed" and an empty report. |

## Charts

Each chart is what the statechart command wrote for one config, unchanged.

### The run as the user sees it

`run`, drawn with `view-run.ts`. Tan is before the run, blue is running, teal is success, orange is a refused run and pink is a failed run.

```mermaid
---
title: "One rill test run, as the user sees it"
---
stateDiagram-v2
  state "Legend" as legend {
    lg0: before the run
    lg1: running
    lg2: success
    lg3: refused
    lg4: failure
  }
  class lg0 tan
  class lg1 blue
  class lg2 teal
  class lg3 orange
  class lg4 pink
  s0: Checking and building
  s1: Exit 2: invalid arguments, nothing checked
  s2: Exit 1: source finding, nothing ran
  s3: Exit 1: unsupported construct (R0605), nothing ran
  s4: Exit 1: the build failed, nothing ran
  s5: Expectation 1 runs, no failure so far
  s6: The program panicked: its message is on standard error
  s7: Exit 1: the run ended early, by a panic
  s8: Expectation 2 runs, a failure recorded
  s9: Expectation 2 runs, no failure so far
  s10: Every expectation evaluated, a failure recorded
  s11: Every expectation evaluated, no failure so far
  s12: Exit 1: an expectation was false
  s13: Exit 0: every expectation ran and passed
  [*] --> s0
  s0 --> s1: the arguments are invalid
  s0 --> s2: the source has a finding
  s0 --> s3: an expectation reaches a construct the compiler cannot compile yet
  s0 --> s4: the build fails
  s0 --> s5: the test program starts, startup is skipped
  s5 --> s6: expectation 1 panics
  s6 --> s7: the driver writes the summary
  s5 --> s8: expectation 1 is false: cleanup, one failure, the run continues
  s5 --> s9: expectation 1 passes
  s8 --> s6: expectation 2 panics
  s9 --> s6: expectation 2 panics
  s8 --> s10: expectation 2 is false: cleanup, one failure, the run continues or expectation 2 passes
  s9 --> s10: expectation 2 is false: cleanup, one failure, the run continues
  s9 --> s11: expectation 2 passes
  s10 --> s12: the driver writes the summary
  s11 --> s13: the driver writes the summary
  class s0 tan
  class s1 orange
  class s2 orange
  class s3 orange
  class s4 orange
  class s5 blue
  class s6 blue
  class s7 pink
  class s8 blue
  class s9 blue
  class s10 blue
  class s11 blue
  class s12 pink
  class s13 teal
```

`empty`, drawn with `view-run.ts`: a suite with no expectation. Here a signal can also end the program.

```mermaid
---
title: "One rill test run, as the user sees it"
---
stateDiagram-v2
  state "Legend" as legend {
    lg0: before the run
    lg1: running
    lg2: success
    lg3: refused
    lg4: failure
  }
  class lg0 tan
  class lg1 blue
  class lg2 teal
  class lg3 orange
  class lg4 pink
  s0: Checking and building
  s1: Exit 2: invalid arguments, nothing checked
  s2: Exit 1: source finding, nothing ran
  s3: Exit 1: unsupported construct (R0605), nothing ran
  s4: Exit 1: the build failed, nothing ran
  s5: Running: no expectation to evaluate
  s6: A signal ended the program
  s7: Exit 1: the run ended early, by a signal
  s8: Exit 0: zero tests
  [*] --> s0
  s0 --> s1: the arguments are invalid
  s0 --> s2: the source has a finding
  s0 --> s3: an expectation reaches a construct the compiler cannot compile yet
  s0 --> s4: the build fails
  s0 --> s5: the test program starts, startup is skipped
  s5 --> s6: a signal ends the program
  s6 --> s7: the driver writes the summary
  s5 --> s8: the driver writes the summary
  class s0 tan
  class s1 orange
  class s2 orange
  class s3 orange
  class s4 orange
  class s5 blue
  class s6 blue
  class s7 pink
  class s8 teal
```

### Cleanup around a failure

`cleanup`, drawn with `view-cleanup.ts`: the test program only. The two expectations share the states. Blue is running, orange is between the result and its record, teal is finished and pink is ended by a panic.

```mermaid
---
title: "One expectation in the test program: cleanup around a result"
---
stateDiagram-v2
  state "Legend" as legend {
    lg0: running
    lg1: after the result
    lg2: finished
    lg3: ended, no cleanup
  }
  class lg0 blue
  class lg1 orange
  class lg2 teal
  class lg3 pink
  s0: Not started
  s1: Between expectations: no temporaries live
  s2: Evaluating: temporaries live
  s3: Ended by a panic (status 101): nothing cleaned, nothing more sent
  s4: False: temporaries live, nothing sent
  s5: True: temporaries live, nothing sent
  s6: False: temporaries cleaned, result not yet sent
  s7: True: temporaries cleaned, result not yet sent
  s8: Summary sent
  s9: Exited with status 0
  [*] --> s0
  s0 --> s1: the test program starts, startup is skipped
  s1 --> s2: the next expectation starts
  s2 --> s3: a panic begins
  s2 --> s4: the expression is false
  s2 --> s5: the expression is true
  s4 --> s3: a panic begins during cleanup
  s4 --> s6: the temporaries are cleaned up
  s5 --> s3: a panic begins during cleanup
  s5 --> s7: the temporaries are cleaned up
  s6 --> s1: the program sends one failure
  s7 --> s1: the program sends a pass
  s1 --> s8: the program sends its summary [after the last expectation]
  s8 --> s9: the program exits with status 0
  class s0 blue
  class s1 blue
  class s2 blue
  class s3 pink
  class s4 orange
  class s5 orange
  class s6 orange
  class s7 orange
  class s8 teal
  class s9 teal
```

### The driver's exits

`exits`, drawn with `view-exits.ts`: the driver only. "Exit 3: the program sent records that cannot be" is not in this chart, because no path reaches it without a fault. `results/fault-expectation-skipped/chart.mmd` shows it.

```mermaid
---
title: "The driver in one rill test run, and its exits"
---
stateDiagram-v2
  state "Legend" as legend {
    lg0: before the run
    lg1: the program runs
    lg2: success
    lg3: refused
    lg4: failure
  }
  class lg0 tan
  class lg1 blue
  class lg2 teal
  class lg3 orange
  class lg4 pink
  s0: Checking the arguments
  s1: Checking the source
  s2: Exit 2: invalid arguments, nothing checked
  s3: Building the test program
  s4: Exit 1: source finding, nothing ran
  s5: Exit 1: unsupported construct (R0605), nothing ran
  s6: Exit 1: the build failed, nothing ran
  s7: Reading result records
  s8: Exit 1: the run ended early, by a signal
  s9: Exit 1: the run ended early, by a panic
  s10: Summary read, pipe still open
  s11: Exit 1: an expectation was false
  s12: Exit 0: every expectation ran and passed
  [*] --> s0
  s0 --> s1: the arguments are valid
  s0 --> s2: the arguments are invalid
  s1 --> s3: the check passes
  s1 --> s4: the source has a finding
  s1 --> s5: an expectation reaches a construct the compiler cannot compile yet
  s3 --> s6: the build fails
  s3 --> s7: the build succeeds and the test program starts
  s7 --> s8: the pipe closes before the summary, a signal ended the program
  s7 --> s9: the pipe closes before the summary, the program ended with status 101
  s7 --> s10: the driver reads the summary
  s10 --> s11: the pipe closes, the program exited with status 0, a record is a failure
  s10 --> s12: the pipe closes, the program exited with status 0, every record is a pass
  s10 --> s8: the pipe closes after the summary, a signal ended the program
  class s0 tan
  class s1 tan
  class s2 orange
  class s3 tan
  class s4 orange
  class s5 orange
  class s6 orange
  class s7 blue
  class s8 pink
  class s9 pink
  class s10 blue
  class s11 pink
  class s12 teal
```

`results/empty-exits/chart.mmd` is the same view for the empty suite. Its only new exit is "Exit 0: zero tests".

What the charts hide:

- Every chart hides the step that keeps a finished run in place, and draws no arrow for a step that stays in one state.
- The run chart keeps the three steps before the program starts inside "Checking and building". It keeps evaluation, cleanup, the pipe and the driver's reading inside "Expectation n runs". It keeps the program's summary and exit inside "Every expectation evaluated".
- The cleanup chart keeps every step of the driver inside the program's states, and does not show which expectation is running.
- The exits chart keeps every step of the program, and each result record that the driver reads, inside "Reading result records" and "Summary read, pipe still open".
- `view-both.ts` hides nothing but the first item. The fault configs and the as-written configs use it, so their charts have about 40 states and are for the reports, not for reading.

## Open questions for the owner

The documents and decisions Q1 to Q9 leave these open. The model does not decide them. Where it needs a behavior, the line says what it assumes, and what the other option changes in the chart.

1. **O1. How the program says it finished.** Q3 names one record per result and no more. The model assumes the program sends a summary record after the last result and then exits 0, also when an expectation was false, so that the records alone carry the results. Options: (a) as modelled; (b) no summary record: the driver takes N results and exit status 0 as a finished run, and the "Summary read" state and its three arrows leave the exits chart; (c) the program exits 1 when an expectation was false: "Exited with status 0" splits in two, and a status that disagrees with the records becomes one more case for O3.
2. **O2. A signal ends the test program.** DC:65 says signals are not normalized into guaranteed statuses. ADR 0035:13 gives `rill run` 128 plus the signal number, by the chief of staff's ruling. Q6 covers only a panic. The model assumes `rill test` treats it as Q6 treats a panic: the run is reported as ended early, status 1. Option: 128 plus the signal number, which changes the label of "Exit 1: the run ended early, by a signal" in two charts, and T14's list of statuses.
3. **O3. A record that cannot be.** A result out of order, a result twice, a result after the summary, a summary before the last result, or exit status 0 with no summary. T8 and T9 say the program never does this. The driver still has to do something when it does. The model assumes: the driver reports no further result, reads the pipe to its end, and exits 3 with a tool failure (DC:62). Options: (a) as modelled; (b) status 1 and "ended early"; (c) the driver stops the program at once instead of reading on. T13 holds under each option.
4. **O4. A signal after a complete summary.** Every expectation passed, the driver read the summary, and then a signal ends the program before it exits. The model assumes this is not success (T13 asks for a normal exit): ended early, status 1 (or O2's status). Option: trust the summary and exit 0, which moves the arrow "the pipe closes after the summary, a signal ended the program" to "Exit 0".
5. **O5. The empty suite.** RFC1:108 and DC:65 say it reports zero tests and no invented pass. Neither gives the status, and neither says whether a program is built. The model assumes status 0 and the same path as any other run: build, start, read a summary. Options: (a) as modelled; (b) status 0 with no build and no program: "Checking and building" goes straight to "Exit 0: zero tests", and a signal cannot end such a run; (c) a non-zero status, so that a suite that lost its tests does not pass unseen.
6. **O6. The expectation that has no record.** After a panic or a signal, the expectation that was running has no record (the paths above). By T3 and T8 it is the first expectation without a record. After a panic that is exact; after a signal the program can have been between two expectations. Options: (a) the report says "ended early" and gives the counts, as modelled; (b) the report also names the first expectation without a record; (c) a third record status beside `passed` and `failed`, which needs a schema change. Under (c) the driver writes a record that the program did not send, and T12 changes.
7. **O7. The word for "ended early" in the JSONL summary.** Schema version 1 has the outcomes `passed`, `rejected`, `failed`, `canceled` and `incomplete`, and requires `analysisComplete: false` with `incomplete`. A run that panicked had a complete analysis. Options: (a) `failed` with a `reason` and counts that show fewer evaluated than discovered; (b) `incomplete`, with the schema changed to allow a complete analysis; (c) a new outcome, which needs a schema version change. The charts do not change.
8. **O8. Startup that the compiler cannot compile yet.** Q2 refuses the run for an unsupported expectation or a function that an expectation reaches. Startup never runs in a test (T1). Does unsupported startup refuse the run? The model assumes no: the driver looks only at what an expectation reaches. Option: yes, which adds a condition to the arrow "an expectation reaches a construct the compiler cannot compile yet" and makes `rill test` refuse every program that `rill build` refuses.
9. **O9. How slice 2 tests T5 and T6.** Q1 limits slice 2 to `bool` and `i32`, so no expectation has a temporary that needs cleanup, and nothing is allocated for the checking allocator (ADR 0032) to count. Options: (a) slice 2 tests the order in the lowered code (`Terminator::FinishExpectation` exports "the staged Bool after expression cleanup", `crates/compiler/src/analysis/ownership.rs`:1277), and the run-time tests wait for the first slice with an owned value in an expectation; (b) slice 2 takes in one expectation with an owned temporary.
10. **O10. An interrupt.** DC:63 gives status 130. The model leaves it out. Does the driver end the test program, and does it write the results it has read? The answer adds one arrow from each of "Building the test program", "Reading result records" and "Summary read" to a new exit.

## What a test would observe

Slice 2's tests run the real `rill` binary, as slice 1's do. These are the observations each rule needs.

| Rule | Observation |
| --- | --- |
| T1 | A program whose startup calls `log`: `rill test` leaves standard output empty. |
| T2, T7 | Not observable with Q1's constructs, which have no effect to count. The report shows one record per expectation; the count of evaluations needs the lowered code or a later slice (as O9). |
| T3, T8, T11 | Two modules with expectations, imported in each of the two orders: the report order is the same both times, by module identity then position. |
| T4, T15 | A passing expectation, one that panics by `i32` overflow in `+`, and a third. Standard error holds `panic: <message>`, the report holds one pass and "ended early", the third has no record, the status is 1. |
| T5, T6 | See O9. |
| T9, T14 | Case E2: `expect false; expect true;` gives one failure, one pass, status 1. |
| T10 | Arguments after the entry: status 2. `expect 1u8;`: R0101, status 1. An expectation that calls a function with a `match`: R0605 at its site, status 1. In each case no executable runs. |
| T12 | A failure followed by a panic: the failure is in the report. |
| T13 | Every expectation passes: status 0, one pass each, a summary. |
| T16, T17 | A module with no expectation: zero discovered, zero evaluated, zero passed. |

The exits to test, one each: 0 all passed; 0 zero tests (O5); 1 false expectation; 1 ended early by a panic; 1 ended early by a signal (O2); 1 source finding; 1 unsupported; 1 build failed; 2 invalid invocation; 3 a record that cannot be (O3; needs a fake test program).

## What the model leaves out

- The compiler and the runtime. A pass says the rules are consistent with each other in this run, not that `rill test` obeys them.
- How the test order is derived: module identity, deduplication of modules reached twice, expectations of standard modules.
- What a record holds: location, expression text, left and right values (Q4), preview limits.
- The report formats and their destinations: human on standard error, JSONL to a file (Q5), the 20-report limit, sequence numbers. A report sink that fails.
- The program's own standard output and standard error, which stay raw (Q3), and the panic line on standard error (ADR 0035). The closed-standard-output bug ri-qlh.84.
- An interrupt (status 130), a resource limit and an internal failure of the driver itself (status 3), a failure to start the built program.
- A driver that dies while the program runs, a pipe that fills, an expectation that never returns. RFC 0001 gives no deadline.
- Goroutines that an expectation starts, required joins and cancellation.
- What the temporaries are and the order of their cleanup: statechart 1 covers one routine.
- More than three expectations, and more than one failure kind per record.

## Reproduce

The statechart command comes from the city repository's `statechart` skill. Its first run installs TLC and Java with mise and needs the network. Run from this directory, with a new output folder each time:

```sh
STATECHART=/path/to/city/.agents/skills/statechart/scripts/statechart ./regenerate.sh /tmp/test-run
```

`regenerate.sh` runs each config with its view. The command exits with status 1 for the fault configs and the as-written configs, because rules break there. `results/` holds the recorded runs; `tlc.out` keeps the original scratch paths. `labels.ts` is shared by the views and is not a view.

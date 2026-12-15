# TestRun

TLC reached 89 states and 131 steps. The chart draws 38 states and 39 arrows.
The view hides 7 steps, so the chart does not draw them.
The step the test program starts, startup is skipped changes Test program and Driver at the same time.

## SuccessOnlyWhenEveryExpectationPassed breaks
The shortest path has 6 steps:
0. Test program Not started, Driver Checking the arguments
1. the arguments are valid: Test program Not started, Driver Checking the source
2. the check passes: Test program Not started, Driver Building the test program
3. the test program starts, startup is skipped: Test program Started: startup skipped, Driver Reading; report: no result
4. expectation 1 starts: Test program Evaluating expectation 1, Driver Reading; report: no result
5. a panic begins: Test program Ended by a panic (status 101), nothing cleaned, Driver Reading; report: no result
6. the pipe closes before the summary, the program ended with status 101: Test program Ended by a panic (status 101), nothing cleaned, Driver Exit 0: every expectation ran and passed; report: no result; counts: 0 evaluated, 0 passed, 0 failed

## StatusSummaryAndRecordsAgree breaks
The shortest path has 6 steps:
0. Test program Not started, Driver Checking the arguments
1. the arguments are valid: Test program Not started, Driver Checking the source
2. the check passes: Test program Not started, Driver Building the test program
3. the test program starts, startup is skipped: Test program Started: startup skipped, Driver Reading; report: no result
4. expectation 1 starts: Test program Evaluating expectation 1, Driver Reading; report: no result
5. a panic begins: Test program Ended by a panic (status 101), nothing cleaned, Driver Reading; report: no result
6. the pipe closes before the summary, the program ended with status 101: Test program Ended by a panic (status 101), nothing cleaned, Driver Exit 0: every expectation ran and passed; report: no result; counts: 0 evaluated, 0 passed, 0 failed

## PanicReportedAsEndedEarlyWithStatus1 breaks
The shortest path has 6 steps:
0. Test program Not started, Driver Checking the arguments
1. the arguments are valid: Test program Not started, Driver Checking the source
2. the check passes: Test program Not started, Driver Building the test program
3. the test program starts, startup is skipped: Test program Started: startup skipped, Driver Reading; report: no result
4. expectation 1 starts: Test program Evaluating expectation 1, Driver Reading; report: no result
5. a panic begins: Test program Ended by a panic (status 101), nothing cleaned, Driver Reading; report: no result
6. the pipe closes before the summary, the program ended with status 101: Test program Ended by a panic (status 101), nothing cleaned, Driver Exit 0: every expectation ran and passed; report: no result; counts: 0 evaluated, 0 passed, 0 failed

## Rules that hold
StartupNeverRuns, ExpectationEvaluatedAtMostOnce, ExpectationsRunInTestOrder, NothingRunsAfterAPanic, PanicCleansNothing, TemporariesCleanedBeforeResultIsSent, OneRecordPerBooleanResult, RecordsSentInTestOrder, ProgramFinishesOnlyAfterEveryExpectation, RefusedRunStartsNothingAndFails, ReportInTestOrder, ReportIsWhatTheProgramSent, CountsAreTheRecordsReported, EmptySuiteReportsZeroTests, NoDeadlock

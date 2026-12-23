# TestRun

TLC reached 9 states and 10 steps. The chart draws 10 states and 8 arrows.
The view hides 1 steps, so the chart does not draw them.
The step the test program starts, startup is skipped changes Test program and Driver at the same time.

## CountsAreTheRecordsReported breaks
The shortest path has 7 steps:
0. Test program Not started, Driver Checking the arguments
1. the arguments are valid: Test program Not started, Driver Checking the source
2. the check passes: Test program Not started, Driver Building the test program
3. the test program starts, startup is skipped: Test program Started: startup skipped, Driver Reading; report: no result
4. the program sends its summary: Test program Summary sent, Driver Reading; report: no result
5. the program exits with status 0: Test program Exited with status 0, Driver Reading; report: no result
6. the driver reads the summary: Test program Exited with status 0, Driver Reading; report: no result, summary read
7. the pipe closes after the summary, the program exited with status 0: Test program Exited with status 0, Driver Exit 0: zero tests; report: no result; counts: 1 evaluated, 1 passed, 0 failed

## EmptySuiteReportsZeroTests breaks
The shortest path has 7 steps:
0. Test program Not started, Driver Checking the arguments
1. the arguments are valid: Test program Not started, Driver Checking the source
2. the check passes: Test program Not started, Driver Building the test program
3. the test program starts, startup is skipped: Test program Started: startup skipped, Driver Reading; report: no result
4. the program sends its summary: Test program Summary sent, Driver Reading; report: no result
5. the program exits with status 0: Test program Exited with status 0, Driver Reading; report: no result
6. the driver reads the summary: Test program Exited with status 0, Driver Reading; report: no result, summary read
7. the pipe closes after the summary, the program exited with status 0: Test program Exited with status 0, Driver Exit 0: zero tests; report: no result; counts: 1 evaluated, 1 passed, 0 failed

## Rules that hold
StartupNeverRuns, ExpectationEvaluatedAtMostOnce, ExpectationsRunInTestOrder, NothingRunsAfterAPanic, PanicCleansNothing, TemporariesCleanedBeforeResultIsSent, OneRecordPerBooleanResult, RecordsSentInTestOrder, ProgramFinishesOnlyAfterEveryExpectation, RefusedRunStartsNothingAndFails, ReportInTestOrder, ReportIsWhatTheProgramSent, SuccessOnlyWhenEveryExpectationPassed, StatusSummaryAndRecordsAgree, PanicReportedAsEndedEarlyWithStatus1, NoDeadlock

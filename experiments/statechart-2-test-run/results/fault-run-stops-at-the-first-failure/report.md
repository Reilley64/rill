# TestRun

TLC reached 96 states and 142 steps. The chart draws 40 states and 42 arrows.
The view hides 8 steps, so the chart does not draw them.
The step the test program starts, startup is skipped changes Test program and Driver at the same time.

## ProgramFinishesOnlyAfterEveryExpectation breaks
The shortest path has 8 steps:
0. Test program Not started, Driver Checking the arguments
1. the arguments are valid: Test program Not started, Driver Checking the source
2. the check passes: Test program Not started, Driver Building the test program
3. the test program starts, startup is skipped: Test program Started: startup skipped, Driver Reading; report: no result
4. expectation 1 starts: Test program Evaluating expectation 1, Driver Reading; report: no result
5. the expression is false: Test program Expectation 1 is false: temporaries live, nothing sent, Driver Reading; report: no result
6. the temporaries are cleaned up: Test program Expectation 1 is false: temporaries cleaned, result not yet sent, Driver Reading; report: no result
7. the program sends one failure: Test program Expectation 1 done, Driver Reading; report: no result
8. the program sends its summary: Test program Summary sent, Driver Reading; report: no result

## Rules that hold
StartupNeverRuns, ExpectationEvaluatedAtMostOnce, ExpectationsRunInTestOrder, NothingRunsAfterAPanic, PanicCleansNothing, TemporariesCleanedBeforeResultIsSent, OneRecordPerBooleanResult, RecordsSentInTestOrder, RefusedRunStartsNothingAndFails, ReportInTestOrder, ReportIsWhatTheProgramSent, SuccessOnlyWhenEveryExpectationPassed, StatusSummaryAndRecordsAgree, PanicReportedAsEndedEarlyWithStatus1, CountsAreTheRecordsReported, EmptySuiteReportsZeroTests, NoDeadlock

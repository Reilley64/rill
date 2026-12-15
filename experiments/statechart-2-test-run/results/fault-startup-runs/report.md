# TestRun

TLC reached 89 states and 131 steps. The chart draws 38 states and 39 arrows.
The view hides 7 steps, so the chart does not draw them.
The step the test program starts and runs the startup statements changes Test program and Driver at the same time.

## StartupNeverRuns breaks
The shortest path has 3 steps:
0. Test program Not started, Driver Checking the arguments
1. the arguments are valid: Test program Not started, Driver Checking the source
2. the check passes: Test program Not started, Driver Building the test program
3. the test program starts and runs the startup statements: Test program Started: the startup statements ran, Driver Reading; report: no result

## Rules that hold
ExpectationEvaluatedAtMostOnce, ExpectationsRunInTestOrder, NothingRunsAfterAPanic, PanicCleansNothing, TemporariesCleanedBeforeResultIsSent, OneRecordPerBooleanResult, RecordsSentInTestOrder, ProgramFinishesOnlyAfterEveryExpectation, RefusedRunStartsNothingAndFails, ReportInTestOrder, ReportIsWhatTheProgramSent, SuccessOnlyWhenEveryExpectationPassed, StatusSummaryAndRecordsAgree, PanicReportedAsEndedEarlyWithStatus1, CountsAreTheRecordsReported, EmptySuiteReportsZeroTests, NoDeadlock

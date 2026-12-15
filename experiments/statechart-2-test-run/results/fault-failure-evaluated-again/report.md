# TestRun

TLC reached 178 states and 268 steps. The chart draws 40 states and 43 arrows.
The chart does not draw 7 steps that stay in one chart state.
The view hides 13 steps, so the chart does not draw them.
The step the test program starts, startup is skipped changes Test program and Driver at the same time.

## ExpectationEvaluatedAtMostOnce breaks
The shortest path has 6 steps:
0. Test program Not started, Driver Checking the arguments
1. the arguments are valid: Test program Not started, Driver Checking the source
2. the check passes: Test program Not started, Driver Building the test program
3. the test program starts, startup is skipped: Test program Started: startup skipped, Driver Reading; report: no result
4. expectation 1 starts: Test program Evaluating expectation 1, Driver Reading; report: no result
5. the expression is false: Test program Expectation 1 is false: temporaries live, nothing sent, Driver Reading; report: no result
6. the expression is evaluated again for the report: Test program Expectation 1 is false, evaluated twice, Driver Reading; report: no result

## Rules that hold
StartupNeverRuns, ExpectationsRunInTestOrder, NothingRunsAfterAPanic, PanicCleansNothing, TemporariesCleanedBeforeResultIsSent, OneRecordPerBooleanResult, RecordsSentInTestOrder, ProgramFinishesOnlyAfterEveryExpectation, RefusedRunStartsNothingAndFails, ReportInTestOrder, ReportIsWhatTheProgramSent, SuccessOnlyWhenEveryExpectationPassed, StatusSummaryAndRecordsAgree, PanicReportedAsEndedEarlyWithStatus1, CountsAreTheRecordsReported, EmptySuiteReportsZeroTests, NoDeadlock

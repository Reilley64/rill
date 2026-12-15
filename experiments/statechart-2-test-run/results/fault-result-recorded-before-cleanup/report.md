# TestRun

TLC reached 105 states and 167 steps. The chart draws 42 states and 47 arrows.
The view hides 7 steps, so the chart does not draw them.
The step the test program starts, startup is skipped changes Test program and Driver at the same time.

## TemporariesCleanedBeforeResultIsSent breaks
The shortest path has 6 steps:
0. Test program Not started, Driver Checking the arguments
1. the arguments are valid: Test program Not started, Driver Checking the source
2. the check passes: Test program Not started, Driver Building the test program
3. the test program starts, startup is skipped: Test program Started: startup skipped, Driver Reading; report: no result
4. expectation 1 starts: Test program Evaluating expectation 1, Driver Reading; report: no result
5. the expression is true: Test program Expectation 1 is true: temporaries live, nothing sent, Driver Reading; report: no result
6. the program sends a pass: Test program Expectation 1 is true: result sent, temporaries still live, Driver Reading; report: no result

## Rules that hold
StartupNeverRuns, ExpectationEvaluatedAtMostOnce, ExpectationsRunInTestOrder, NothingRunsAfterAPanic, PanicCleansNothing, OneRecordPerBooleanResult, RecordsSentInTestOrder, ProgramFinishesOnlyAfterEveryExpectation, RefusedRunStartsNothingAndFails, ReportInTestOrder, ReportIsWhatTheProgramSent, SuccessOnlyWhenEveryExpectationPassed, StatusSummaryAndRecordsAgree, PanicReportedAsEndedEarlyWithStatus1, CountsAreTheRecordsReported, EmptySuiteReportsZeroTests, NoDeadlock

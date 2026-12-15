# TestRun

TLC reached 114 states and 165 steps. The chart draws 40 states and 42 arrows.
The chart does not draw 4 steps that stay in one chart state.
The view hides 10 steps, so the chart does not draw them.
The step the test program starts, startup is skipped changes Test program and Driver at the same time.

## ExpectationsRunInTestOrder breaks
The shortest path has 4 steps:
0. Test program Not started, Driver Checking the arguments
1. the arguments are valid: Test program Not started, Driver Checking the source
2. the check passes: Test program Not started, Driver Building the test program
3. the test program starts, startup is skipped: Test program Started: startup skipped, Driver Reading; report: no result
4. expectation 2 starts: Test program Evaluating expectation 2, Driver Reading; report: no result

## RecordsSentInTestOrder breaks
The shortest path has 7 steps:
0. Test program Not started, Driver Checking the arguments
1. the arguments are valid: Test program Not started, Driver Checking the source
2. the check passes: Test program Not started, Driver Building the test program
3. the test program starts, startup is skipped: Test program Started: startup skipped, Driver Reading; report: no result
4. expectation 2 starts: Test program Evaluating expectation 2, Driver Reading; report: no result
5. the expression is true: Test program Expectation 2 is true: temporaries live, nothing sent, Driver Reading; report: no result
6. the temporaries are cleaned up: Test program Expectation 2 is true: temporaries cleaned, result not yet sent, Driver Reading; report: no result
7. the program sends a pass: Test program Expectation 2 done, Driver Reading; report: no result

## ProgramFinishesOnlyAfterEveryExpectation breaks
The shortest path has 8 steps:
0. Test program Not started, Driver Checking the arguments
1. the arguments are valid: Test program Not started, Driver Checking the source
2. the check passes: Test program Not started, Driver Building the test program
3. the test program starts, startup is skipped: Test program Started: startup skipped, Driver Reading; report: no result
4. expectation 2 starts: Test program Evaluating expectation 2, Driver Reading; report: no result
5. the expression is true: Test program Expectation 2 is true: temporaries live, nothing sent, Driver Reading; report: no result
6. the temporaries are cleaned up: Test program Expectation 2 is true: temporaries cleaned, result not yet sent, Driver Reading; report: no result
7. the program sends a pass: Test program Expectation 2 done, Driver Reading; report: no result
8. the program sends its summary: Test program Summary sent, Driver Reading; report: no result

## Rules that hold
StartupNeverRuns, ExpectationEvaluatedAtMostOnce, NothingRunsAfterAPanic, PanicCleansNothing, TemporariesCleanedBeforeResultIsSent, OneRecordPerBooleanResult, RefusedRunStartsNothingAndFails, ReportInTestOrder, ReportIsWhatTheProgramSent, SuccessOnlyWhenEveryExpectationPassed, StatusSummaryAndRecordsAgree, PanicReportedAsEndedEarlyWithStatus1, CountsAreTheRecordsReported, EmptySuiteReportsZeroTests, NoDeadlock

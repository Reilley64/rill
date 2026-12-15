# TestRun

TLC reached 176 states and 261 steps. The chart draws 39 states and 41 arrows.
The view hides 14 steps, so the chart does not draw them.
The step the test program starts, startup is skipped changes Test program and Driver at the same time.

## RefusedRunStartsNothingAndFails breaks
The shortest path has 3 steps:
0. Test program Not started, Driver Checking the arguments
1. the arguments are valid: Test program Not started, Driver Checking the source
2. an expectation reaches a construct the compiler cannot compile yet, and the driver goes on: Test program Not started, Driver Building despite an unsupported construct
3. the test program starts, startup is skipped: Test program Started: startup skipped, Driver Reading; report: no result

## SuccessOnlyWhenEveryExpectationPassed breaks
The shortest path has 17 steps:
0. Test program Not started, Driver Checking the arguments
1. the arguments are valid: Test program Not started, Driver Checking the source
2. an expectation reaches a construct the compiler cannot compile yet, and the driver goes on: Test program Not started, Driver Building despite an unsupported construct
3. the test program starts, startup is skipped: Test program Started: startup skipped, Driver Reading; report: no result
4. expectation 1 starts: Test program Evaluating expectation 1, Driver Reading; report: no result
5. the expression is true: Test program Expectation 1 is true: temporaries live, nothing sent, Driver Reading; report: no result
6. the temporaries are cleaned up: Test program Expectation 1 is true: temporaries cleaned, result not yet sent, Driver Reading; report: no result
7. the program sends a pass: Test program Expectation 1 done, Driver Reading; report: no result
8. expectation 2 starts: Test program Evaluating expectation 2, Driver Reading; report: no result
9. the expression is true: Test program Expectation 2 is true: temporaries live, nothing sent, Driver Reading; report: no result
10. the driver reads a pass: Test program Expectation 2 is true: temporaries live, nothing sent, Driver Reading; report: 1 passed
11. the temporaries are cleaned up: Test program Expectation 2 is true: temporaries cleaned, result not yet sent, Driver Reading; report: 1 passed
12. the program sends a pass: Test program Expectation 2 done, Driver Reading; report: 1 passed
13. the driver reads a pass: Test program Expectation 2 done, Driver Reading; report: 1 passed, 2 passed
14. the program sends its summary: Test program Summary sent, Driver Reading; report: 1 passed, 2 passed
15. the program exits with status 0: Test program Exited with status 0, Driver Reading; report: 1 passed, 2 passed
16. the driver reads the summary: Test program Exited with status 0, Driver Reading; report: 1 passed, 2 passed, summary read
17. the pipe closes after the summary, the program exited with status 0: Test program Exited with status 0, Driver Exit 0: every expectation ran and passed; report: 1 passed, 2 passed; counts: 2 evaluated, 2 passed, 0 failed

## Rules that hold
StartupNeverRuns, ExpectationEvaluatedAtMostOnce, ExpectationsRunInTestOrder, NothingRunsAfterAPanic, PanicCleansNothing, TemporariesCleanedBeforeResultIsSent, OneRecordPerBooleanResult, RecordsSentInTestOrder, ProgramFinishesOnlyAfterEveryExpectation, ReportInTestOrder, ReportIsWhatTheProgramSent, StatusSummaryAndRecordsAgree, PanicReportedAsEndedEarlyWithStatus1, CountsAreTheRecordsReported, EmptySuiteReportsZeroTests, NoDeadlock

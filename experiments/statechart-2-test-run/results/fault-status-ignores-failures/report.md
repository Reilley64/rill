# TestRun

TLC reached 89 states and 131 steps. The chart draws 38 states and 39 arrows.
The view hides 7 steps, so the chart does not draw them.
The step the test program starts, startup is skipped changes Test program and Driver at the same time.

## SuccessOnlyWhenEveryExpectationPassed breaks
The shortest path has 17 steps:
0. Test program Not started, Driver Checking the arguments
1. the arguments are valid: Test program Not started, Driver Checking the source
2. the check passes: Test program Not started, Driver Building the test program
3. the test program starts, startup is skipped: Test program Started: startup skipped, Driver Reading; report: no result
4. expectation 1 starts: Test program Evaluating expectation 1, Driver Reading; report: no result
5. the expression is true: Test program Expectation 1 is true: temporaries live, nothing sent, Driver Reading; report: no result
6. the temporaries are cleaned up: Test program Expectation 1 is true: temporaries cleaned, result not yet sent, Driver Reading; report: no result
7. the program sends a pass: Test program Expectation 1 done, Driver Reading; report: no result
8. expectation 2 starts: Test program Evaluating expectation 2, Driver Reading; report: no result
9. the expression is false: Test program Expectation 2 is false: temporaries live, nothing sent, Driver Reading; report: no result
10. the driver reads a pass: Test program Expectation 2 is false: temporaries live, nothing sent, Driver Reading; report: 1 passed
11. the temporaries are cleaned up: Test program Expectation 2 is false: temporaries cleaned, result not yet sent, Driver Reading; report: 1 passed
12. the program sends one failure: Test program Expectation 2 done, Driver Reading; report: 1 passed
13. the driver reads a failure: Test program Expectation 2 done, Driver Reading; report: 1 passed, 2 failed
14. the program sends its summary: Test program Summary sent, Driver Reading; report: 1 passed, 2 failed
15. the program exits with status 0: Test program Exited with status 0, Driver Reading; report: 1 passed, 2 failed
16. the driver reads the summary: Test program Exited with status 0, Driver Reading; report: 1 passed, 2 failed, summary read
17. the pipe closes after the summary, the program exited with status 0: Test program Exited with status 0, Driver Exit 0: an expectation was false; report: 1 passed, 2 failed; counts: 2 evaluated, 1 passed, 1 failed

## StatusSummaryAndRecordsAgree breaks
The shortest path has 17 steps:
0. Test program Not started, Driver Checking the arguments
1. the arguments are valid: Test program Not started, Driver Checking the source
2. the check passes: Test program Not started, Driver Building the test program
3. the test program starts, startup is skipped: Test program Started: startup skipped, Driver Reading; report: no result
4. expectation 1 starts: Test program Evaluating expectation 1, Driver Reading; report: no result
5. the expression is true: Test program Expectation 1 is true: temporaries live, nothing sent, Driver Reading; report: no result
6. the temporaries are cleaned up: Test program Expectation 1 is true: temporaries cleaned, result not yet sent, Driver Reading; report: no result
7. the program sends a pass: Test program Expectation 1 done, Driver Reading; report: no result
8. expectation 2 starts: Test program Evaluating expectation 2, Driver Reading; report: no result
9. the expression is false: Test program Expectation 2 is false: temporaries live, nothing sent, Driver Reading; report: no result
10. the driver reads a pass: Test program Expectation 2 is false: temporaries live, nothing sent, Driver Reading; report: 1 passed
11. the temporaries are cleaned up: Test program Expectation 2 is false: temporaries cleaned, result not yet sent, Driver Reading; report: 1 passed
12. the program sends one failure: Test program Expectation 2 done, Driver Reading; report: 1 passed
13. the driver reads a failure: Test program Expectation 2 done, Driver Reading; report: 1 passed, 2 failed
14. the program sends its summary: Test program Summary sent, Driver Reading; report: 1 passed, 2 failed
15. the program exits with status 0: Test program Exited with status 0, Driver Reading; report: 1 passed, 2 failed
16. the driver reads the summary: Test program Exited with status 0, Driver Reading; report: 1 passed, 2 failed, summary read
17. the pipe closes after the summary, the program exited with status 0: Test program Exited with status 0, Driver Exit 0: an expectation was false; report: 1 passed, 2 failed; counts: 2 evaluated, 1 passed, 1 failed

## Rules that hold
StartupNeverRuns, ExpectationEvaluatedAtMostOnce, ExpectationsRunInTestOrder, NothingRunsAfterAPanic, PanicCleansNothing, TemporariesCleanedBeforeResultIsSent, OneRecordPerBooleanResult, RecordsSentInTestOrder, ProgramFinishesOnlyAfterEveryExpectation, RefusedRunStartsNothingAndFails, ReportInTestOrder, ReportIsWhatTheProgramSent, PanicReportedAsEndedEarlyWithStatus1, CountsAreTheRecordsReported, EmptySuiteReportsZeroTests, NoDeadlock

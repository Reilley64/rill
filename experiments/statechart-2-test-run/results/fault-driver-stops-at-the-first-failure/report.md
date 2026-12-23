# TestRun

TLC reached 114 states and 186 steps. The chart draws 39 states and 46 arrows.
The view hides 13 steps, so the chart does not draw them.
The step the test program starts, startup is skipped changes Test program and Driver at the same time.

## PanicReportedAsEndedEarlyWithStatus1 breaks
The shortest path has 11 steps:
0. Test program Not started, Driver Checking the arguments
1. the arguments are valid: Test program Not started, Driver Checking the source
2. the check passes: Test program Not started, Driver Building the test program
3. the test program starts, startup is skipped: Test program Started: startup skipped, Driver Reading; report: no result
4. expectation 1 starts: Test program Evaluating expectation 1, Driver Reading; report: no result
5. the expression is false: Test program Expectation 1 is false: temporaries live, nothing sent, Driver Reading; report: no result
6. the temporaries are cleaned up: Test program Expectation 1 is false: temporaries cleaned, result not yet sent, Driver Reading; report: no result
7. the program sends one failure: Test program Expectation 1 done, Driver Reading; report: no result
8. expectation 2 starts: Test program Evaluating expectation 2, Driver Reading; report: no result
9. a panic begins: Test program Ended by a panic (status 101), nothing cleaned, Driver Reading; report: no result
10. the driver reads a failure: Test program Ended by a panic (status 101), nothing cleaned, Driver Reading; report: 1 failed
11. the driver stops at the first failure: Test program Ended by a panic (status 101), nothing cleaned, Driver Exit 1: an expectation was false; report: 1 failed; counts: 1 evaluated, 0 passed, 1 failed

## ReportIsWhatTheProgramSent breaks
The shortest path has 13 steps:
0. Test program Not started, Driver Checking the arguments
1. the arguments are valid: Test program Not started, Driver Checking the source
2. the check passes: Test program Not started, Driver Building the test program
3. the test program starts, startup is skipped: Test program Started: startup skipped, Driver Reading; report: no result
4. expectation 1 starts: Test program Evaluating expectation 1, Driver Reading; report: no result
5. the expression is false: Test program Expectation 1 is false: temporaries live, nothing sent, Driver Reading; report: no result
6. the temporaries are cleaned up: Test program Expectation 1 is false: temporaries cleaned, result not yet sent, Driver Reading; report: no result
7. the program sends one failure: Test program Expectation 1 done, Driver Reading; report: no result
8. expectation 2 starts: Test program Evaluating expectation 2, Driver Reading; report: no result
9. the expression is true: Test program Expectation 2 is true: temporaries live, nothing sent, Driver Reading; report: no result
10. the driver reads a failure: Test program Expectation 2 is true: temporaries live, nothing sent, Driver Reading; report: 1 failed
11. the driver stops at the first failure: Test program Expectation 2 is true: temporaries live, nothing sent, Driver Exit 1: an expectation was false; report: 1 failed; counts: 1 evaluated, 0 passed, 1 failed
12. the temporaries are cleaned up: Test program Expectation 2 is true: temporaries cleaned, result not yet sent, Driver Exit 1: an expectation was false; report: 1 failed; counts: 1 evaluated, 0 passed, 1 failed
13. the program sends a pass: Test program Expectation 2 done, Driver Exit 1: an expectation was false; report: 1 failed; counts: 1 evaluated, 0 passed, 1 failed

## Rules that hold
StartupNeverRuns, ExpectationEvaluatedAtMostOnce, ExpectationsRunInTestOrder, NothingRunsAfterAPanic, PanicCleansNothing, TemporariesCleanedBeforeResultIsSent, OneRecordPerBooleanResult, RecordsSentInTestOrder, ProgramFinishesOnlyAfterEveryExpectation, RefusedRunStartsNothingAndFails, ReportInTestOrder, SuccessOnlyWhenEveryExpectationPassed, StatusSummaryAndRecordsAgree, CountsAreTheRecordsReported, EmptySuiteReportsZeroTests, NoDeadlock

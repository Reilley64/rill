# TestRun

TLC reached 114 states and 165 steps. The chart draws 44 states and 46 arrows.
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

## ReportInTestOrder breaks
The shortest path has 8 steps:
0. Test program Not started, Driver Checking the arguments
1. the arguments are valid: Test program Not started, Driver Checking the source
2. the check passes: Test program Not started, Driver Building the test program
3. the test program starts, startup is skipped: Test program Started: startup skipped, Driver Reading; report: no result
4. expectation 2 starts: Test program Evaluating expectation 2, Driver Reading; report: no result
5. the expression is true: Test program Expectation 2 is true: temporaries live, nothing sent, Driver Reading; report: no result
6. the temporaries are cleaned up: Test program Expectation 2 is true: temporaries cleaned, result not yet sent, Driver Reading; report: no result
7. the program sends a pass: Test program Expectation 2 done, Driver Reading; report: no result
8. the driver reads a pass: Test program Expectation 2 done, Driver Reading; report: 2 passed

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

## SuccessOnlyWhenEveryExpectationPassed breaks
The shortest path has 12 steps:
0. Test program Not started, Driver Checking the arguments
1. the arguments are valid: Test program Not started, Driver Checking the source
2. the check passes: Test program Not started, Driver Building the test program
3. the test program starts, startup is skipped: Test program Started: startup skipped, Driver Reading; report: no result
4. expectation 2 starts: Test program Evaluating expectation 2, Driver Reading; report: no result
5. the expression is true: Test program Expectation 2 is true: temporaries live, nothing sent, Driver Reading; report: no result
6. the temporaries are cleaned up: Test program Expectation 2 is true: temporaries cleaned, result not yet sent, Driver Reading; report: no result
7. the program sends a pass: Test program Expectation 2 done, Driver Reading; report: no result
8. the driver reads a pass: Test program Expectation 2 done, Driver Reading; report: 2 passed
9. the program sends its summary: Test program Summary sent, Driver Reading; report: 2 passed
10. the program exits with status 0: Test program Exited with status 0, Driver Reading; report: 2 passed
11. the driver reads the summary: Test program Exited with status 0, Driver Reading; report: 2 passed, summary read
12. the pipe closes after the summary, the program exited with status 0: Test program Exited with status 0, Driver Exit 0: every expectation ran and passed; report: 2 passed; counts: 1 evaluated, 1 passed, 0 failed

## StatusSummaryAndRecordsAgree breaks
The shortest path has 12 steps:
0. Test program Not started, Driver Checking the arguments
1. the arguments are valid: Test program Not started, Driver Checking the source
2. the check passes: Test program Not started, Driver Building the test program
3. the test program starts, startup is skipped: Test program Started: startup skipped, Driver Reading; report: no result
4. expectation 2 starts: Test program Evaluating expectation 2, Driver Reading; report: no result
5. the expression is true: Test program Expectation 2 is true: temporaries live, nothing sent, Driver Reading; report: no result
6. the temporaries are cleaned up: Test program Expectation 2 is true: temporaries cleaned, result not yet sent, Driver Reading; report: no result
7. the program sends a pass: Test program Expectation 2 done, Driver Reading; report: no result
8. the driver reads a pass: Test program Expectation 2 done, Driver Reading; report: 2 passed
9. the program sends its summary: Test program Summary sent, Driver Reading; report: 2 passed
10. the program exits with status 0: Test program Exited with status 0, Driver Reading; report: 2 passed
11. the driver reads the summary: Test program Exited with status 0, Driver Reading; report: 2 passed, summary read
12. the pipe closes after the summary, the program exited with status 0: Test program Exited with status 0, Driver Exit 0: every expectation ran and passed; report: 2 passed; counts: 1 evaluated, 1 passed, 0 failed

## Rules that hold
StartupNeverRuns, ExpectationEvaluatedAtMostOnce, NothingRunsAfterAPanic, PanicCleansNothing, TemporariesCleanedBeforeResultIsSent, OneRecordPerBooleanResult, RefusedRunStartsNothingAndFails, ReportIsWhatTheProgramSent, PanicReportedAsEndedEarlyWithStatus1, CountsAreTheRecordsReported, EmptySuiteReportsZeroTests, NoDeadlock

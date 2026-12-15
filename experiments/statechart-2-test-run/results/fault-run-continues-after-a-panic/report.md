# TestRun

TLC reached 125 states and 179 steps. The chart draws 40 states and 42 arrows.
The chart does not draw 4 steps that stay in one chart state.
The view hides 12 steps, so the chart does not draw them.
The step the test program starts, startup is skipped changes Test program and Driver at the same time.

## ExpectationsRunInTestOrder breaks
The shortest path has 6 steps:
0. Test program Not started, Driver Checking the arguments
1. the arguments are valid: Test program Not started, Driver Checking the source
2. the check passes: Test program Not started, Driver Building the test program
3. the test program starts, startup is skipped: Test program Started: startup skipped, Driver Reading; report: no result
4. expectation 1 starts: Test program Evaluating expectation 1, Driver Reading; report: no result
5. a panic begins: Test program Ended by a panic (status 101), nothing cleaned, Driver Reading; report: no result
6. expectation 2 starts: Test program Evaluating expectation 2, Driver Reading; report: no result

## NothingRunsAfterAPanic breaks
The shortest path has 6 steps:
0. Test program Not started, Driver Checking the arguments
1. the arguments are valid: Test program Not started, Driver Checking the source
2. the check passes: Test program Not started, Driver Building the test program
3. the test program starts, startup is skipped: Test program Started: startup skipped, Driver Reading; report: no result
4. expectation 1 starts: Test program Evaluating expectation 1, Driver Reading; report: no result
5. a panic begins: Test program Ended by a panic (status 101), nothing cleaned, Driver Reading; report: no result
6. expectation 2 starts: Test program Evaluating expectation 2, Driver Reading; report: no result

## RecordsSentInTestOrder breaks
The shortest path has 9 steps:
0. Test program Not started, Driver Checking the arguments
1. the arguments are valid: Test program Not started, Driver Checking the source
2. the check passes: Test program Not started, Driver Building the test program
3. the test program starts, startup is skipped: Test program Started: startup skipped, Driver Reading; report: no result
4. expectation 1 starts: Test program Evaluating expectation 1, Driver Reading; report: no result
5. a panic begins: Test program Ended by a panic (status 101), nothing cleaned, Driver Reading; report: no result
6. expectation 2 starts: Test program Evaluating expectation 2, Driver Reading; report: no result
7. the expression is true: Test program Expectation 2 is true: temporaries live, nothing sent, Driver Reading; report: no result
8. the temporaries are cleaned up: Test program Expectation 2 is true: temporaries cleaned, result not yet sent, Driver Reading; report: no result
9. the program sends a pass: Test program Expectation 2 done, Driver Reading; report: no result

## ProgramFinishesOnlyAfterEveryExpectation breaks
The shortest path has 10 steps:
0. Test program Not started, Driver Checking the arguments
1. the arguments are valid: Test program Not started, Driver Checking the source
2. the check passes: Test program Not started, Driver Building the test program
3. the test program starts, startup is skipped: Test program Started: startup skipped, Driver Reading; report: no result
4. expectation 1 starts: Test program Evaluating expectation 1, Driver Reading; report: no result
5. a panic begins: Test program Ended by a panic (status 101), nothing cleaned, Driver Reading; report: no result
6. expectation 2 starts: Test program Evaluating expectation 2, Driver Reading; report: no result
7. the expression is true: Test program Expectation 2 is true: temporaries live, nothing sent, Driver Reading; report: no result
8. the temporaries are cleaned up: Test program Expectation 2 is true: temporaries cleaned, result not yet sent, Driver Reading; report: no result
9. the program sends a pass: Test program Expectation 2 done, Driver Reading; report: no result
10. the program sends its summary: Test program Summary sent, Driver Reading; report: no result

## ReportIsWhatTheProgramSent breaks
The shortest path has 10 steps:
0. Test program Not started, Driver Checking the arguments
1. the arguments are valid: Test program Not started, Driver Checking the source
2. the check passes: Test program Not started, Driver Building the test program
3. the test program starts, startup is skipped: Test program Started: startup skipped, Driver Reading; report: no result
4. expectation 1 starts: Test program Evaluating expectation 1, Driver Reading; report: no result
5. a panic begins: Test program Ended by a panic (status 101), nothing cleaned, Driver Reading; report: no result
6. the pipe closes before the summary, the program ended with status 101: Test program Ended by a panic (status 101), nothing cleaned, Driver Exit 1: the run ended early; report: no result; counts: 0 evaluated, 0 passed, 0 failed
7. expectation 2 starts: Test program Evaluating expectation 2, Driver Exit 1: the run ended early; report: no result; counts: 0 evaluated, 0 passed, 0 failed
8. the expression is true: Test program Expectation 2 is true: temporaries live, nothing sent, Driver Exit 1: the run ended early; report: no result; counts: 0 evaluated, 0 passed, 0 failed
9. the temporaries are cleaned up: Test program Expectation 2 is true: temporaries cleaned, result not yet sent, Driver Exit 1: the run ended early; report: no result; counts: 0 evaluated, 0 passed, 0 failed
10. the program sends a pass: Test program Expectation 2 done, Driver Exit 1: the run ended early; report: no result; counts: 0 evaluated, 0 passed, 0 failed

## Rules that hold
StartupNeverRuns, ExpectationEvaluatedAtMostOnce, PanicCleansNothing, TemporariesCleanedBeforeResultIsSent, OneRecordPerBooleanResult, RefusedRunStartsNothingAndFails, ReportInTestOrder, SuccessOnlyWhenEveryExpectationPassed, StatusSummaryAndRecordsAgree, PanicReportedAsEndedEarlyWithStatus1, CountsAreTheRecordsReported, EmptySuiteReportsZeroTests, NoDeadlock

# TestRun

TLC reached 165 states and 260 steps. The chart draws 42 states and 59 arrows.
The view hides 30 steps, so the chart does not draw them.
The step the test program starts, startup is skipped changes Test program and Driver at the same time.

## EveryEvaluatedExpectationHasARecord breaks
The shortest path has 6 steps:
0. Test program Not started, Driver Checking the arguments
1. the arguments are valid: Test program Not started, Driver Checking the source
2. the check passes: Test program Not started, Driver Building the test program
3. the test program starts, startup is skipped: Test program Started: startup skipped, Driver Reading; report: no result
4. expectation 1 starts: Test program Evaluating expectation 1, Driver Reading; report: no result
5. a signal ends the program: Test program Ended by a signal, Driver Reading; report: no result
6. the pipe closes before the summary, a signal ended the program: Test program Ended by a signal, Driver Exit 1: the run ended early; report: no result; counts: 0 evaluated, 0 passed, 0 failed

## EveryFalseResultIsReported breaks
The shortest path has 7 steps:
0. Test program Not started, Driver Checking the arguments
1. the arguments are valid: Test program Not started, Driver Checking the source
2. the check passes: Test program Not started, Driver Building the test program
3. the test program starts, startup is skipped: Test program Started: startup skipped, Driver Reading; report: no result
4. expectation 1 starts: Test program Evaluating expectation 1, Driver Reading; report: no result
5. the expression is false: Test program Expectation 1 is false: temporaries live, nothing sent, Driver Reading; report: no result
6. a signal ends the program: Test program Ended by a signal, Driver Reading; report: no result
7. the pipe closes before the summary, a signal ended the program: Test program Ended by a signal, Driver Exit 1: the run ended early; report: no result; counts: 0 evaluated, 0 passed, 0 failed

## Rules that hold
StartupNeverRuns, ExpectationEvaluatedAtMostOnce, ExpectationsRunInTestOrder, NothingRunsAfterAPanic, PanicCleansNothing, TemporariesCleanedBeforeResultIsSent, OneRecordPerBooleanResult, RecordsSentInTestOrder, ProgramFinishesOnlyAfterEveryExpectation, RefusedRunStartsNothingAndFails, ReportInTestOrder, ReportIsWhatTheProgramSent, SuccessOnlyWhenEveryExpectationPassed, StatusSummaryAndRecordsAgree, PanicReportedAsEndedEarlyWithStatus1, CountsAreTheRecordsReported, EmptySuiteReportsZeroTests, NoDeadlock

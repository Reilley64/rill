# TestRun

TLC reached 18 states and 26 steps. The chart draws 9 states and 8 arrows.
The chart does not draw 8 steps that stay in one chart state.
The view hides 7 steps, so the chart does not draw them.

## Rules that hold
StartupNeverRuns, ExpectationEvaluatedAtMostOnce, ExpectationsRunInTestOrder, NothingRunsAfterAPanic, PanicCleansNothing, TemporariesCleanedBeforeResultIsSent, OneRecordPerBooleanResult, RecordsSentInTestOrder, ProgramFinishesOnlyAfterEveryExpectation, RefusedRunStartsNothingAndFails, ReportInTestOrder, ReportIsWhatTheProgramSent, SuccessOnlyWhenEveryExpectationPassed, StatusSummaryAndRecordsAgree, PanicReportedAsEndedEarlyWithStatus1, CountsAreTheRecordsReported, EmptySuiteReportsZeroTests, NoDeadlock

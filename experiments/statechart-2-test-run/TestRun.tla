------------------------------ MODULE TestRun ------------------------------
(* One `rill test` run of a small program, from the driver's view and from
   the test program's view.

     // a.rill                          // b.rill, imported by a.rill
     function add(a: i32, b: i32): i32 { return a + b; }
     log("startup");                    // startup: skipped by `rill test`
     expect add(2, 3) == 5;             expect add(1, 1) == 2;
     expect add(2, 2) == 5;

   The expectations are numbered 1..N in test order: canonical module
   identity, then source position (RFC 0001). The model takes that order as
   given.

   The driver validates its arguments, checks the source, builds one test
   executable and starts it. The program evaluates each expectation once, in
   order, and sends one record per Boolean result to the driver over a
   dedicated pipe, then a summary record, then exits. The driver reads the
   pipe until it closes, writes the report and ends with a status.

   Sources: RFC 0001 (startup and execution modes; Boolean, rejected and
   fatal outcomes), docs/diagnostic-contracts.md (driver status; expectation
   reports), ADR 0035 (panic status 101, no cleanup), statechart 1 rule R8
   and decision S9, and the owner's slice 2 decisions Q1 to Q9 of 2026-12-15
   on bead ri-qlh. *)
EXTENDS Naturals, Sequences, FiniteSets

CONSTANTS
    N,                \* the number of expectations in the loaded graph: 0..3
    CanPass,          \* the expectations whose expression can be true
    CanBeFalse,       \* the expectations whose expression can be false
    CanPanic,         \* the expectations whose evaluation can panic
    CleanupCanPanic,  \* TRUE: cleanup of an expectation's temporaries can panic
    CanBeKilled,      \* TRUE: a signal can end the test program
    Refusals,         \* the ways the driver can refuse this run
    Fault             \* "none", or a seeded fault that shows a rule can break

Exps == 1..N

RefusalKinds == {"invocation", "finding", "unsupported", "build"}

Faults == {
    "startup runs",
    "failure evaluated again for the report",
    "expectation skipped",
    "run continues after a panic",
    "panic runs cleanup",
    "result recorded before cleanup",
    "record sent twice",
    "run stops at the first failure",
    "runs despite unsupported",
    "driver accepts records in any order",
    "driver stops at the first failure",
    "pipe closing counts as finished",
    "status ignores failures",
    "panic status passed through",
    "empty suite reported as a pass"}

ASSUME /\ N \in 0..3
       /\ CanPass \subseteq Exps /\ CanBeFalse \subseteq Exps /\ CanPanic \subseteq Exps
       /\ CanPass \cup CanBeFalse \cup CanPanic = Exps
       /\ CleanupCanPanic \in BOOLEAN /\ CanBeKilled \in BOOLEAN
       /\ Refusals \subseteq RefusalKinds
       /\ Fault \in Faults \cup {"none"}

VARIABLES
    driver,       \* "validating", "checking", "building", "reading" or "exited"
    found,        \* why the driver refuses the run, or "none"
    program,      \* "not started", "ready", "evaluating", "settling",
                  \* "finishing", "exited", "panicked" or "killed"
    cur,          \* the expectation the program reached last, 0 before the first
    startupRuns,  \* how many times the startup statements ran
    evals,        \* per expectation, how many times its expression was evaluated
    value,        \* per expectation, "none", "true" or "false"
    temps,        \* per expectation, its temporaries: "none", "live" or "cleaned"
    written,      \* every record the program sent into the pipe, in order
    read,         \* how many of those records the driver has read
    report,       \* the result records in the driver's report, in order
    summaryRead,  \* the driver read the program's summary record
    violation,    \* the driver read a record that the protocol does not allow
    status,       \* the driver's exit status, or "none"
    outcome,      \* the outcome in the driver's summary, or "none"
    counts,       \* the counts in the driver's summary
    frozen        \* the program as it was when the first panic began

vars == <<driver, found, program, cur, startupRuns, evals, value, temps,
          written, read, report, summaryRead, violation, status, outcome,
          counts, frozen>>

driverVars == <<driver, found, read, report, summaryRead, violation, status,
                outcome, counts>>
programVars == <<program, cur, startupRuns, evals, value, temps, written,
                 frozen>>

Result(i, r) == [kind |-> "result", id |-> i, result |-> r]
Summary == [kind |-> "summary", id |-> 0, result |-> "none"]

Running == program \in {"ready", "evaluating", "settling", "finishing"}
Ended == program \in {"exited", "panicked", "killed"}
Panicked == frozen # <<>>

IsResult(j) == written[j].kind = "result"
Recorded(i) == \E j \in 1..Len(written) : IsResult(j) /\ written[j].id = i
SummarySent == \E j \in 1..Len(written) : written[j].kind = "summary"
ResultsSent == Cardinality({j \in 1..Len(written) : IsResult(j)})

Reported(r) == {j \in 1..Len(report) : report[j].result = r}
Count == [evaluated |-> Len(report),
          passed |-> Cardinality(Reported("passed")),
          failed |-> Cardinality(Reported("failed"))]

Init ==
    /\ driver = "validating"
    /\ found = "none"
    /\ program = "not started"
    /\ cur = 0
    /\ startupRuns = 0
    /\ evals = [i \in Exps |-> 0]
    /\ value = [i \in Exps |-> "none"]
    /\ temps = [i \in Exps |-> "none"]
    /\ written = <<>>
    /\ read = 0
    /\ report = <<>>
    /\ summaryRead = FALSE
    /\ violation = FALSE
    /\ status = "none"
    /\ outcome = "none"
    /\ counts = [evaluated |-> 0, passed |-> 0, failed |-> 0]
    /\ frozen = <<>>

-----------------------------------------------------------------------------
(* The driver, before the program starts *)

Refuse(kind, st, out) ==
    /\ driver' = "exited"
    /\ found' = kind
    /\ status' = st
    /\ outcome' = out
    /\ UNCHANGED <<read, report, summaryRead, violation, counts>>
    /\ UNCHANGED programVars

Advance(to) ==
    /\ driver' = to
    /\ UNCHANGED <<found, read, report, summaryRead, violation, status,
                   outcome, counts>>
    /\ UNCHANGED programVars

(* Q7: arguments after the entry file are rejected with status 2. *)
ArgumentsInvalid ==
    /\ driver = "validating"
    /\ "invocation" \in Refusals
    /\ Refuse("invocation", "2", "invalid invocation")

ArgumentsValid == driver = "validating" /\ Advance("checking")

(* A source finding: the tests do not run (RFC 0001, diagnostic contracts). *)
SourceHasFinding ==
    /\ driver = "checking"
    /\ "finding" \in Refusals
    /\ Refuse("finding", "1", "rejected")

(* Q2: an unsupported expectation, or an unsupported function that an
   expectation reaches, refuses the whole run with R0605. *)
SourceUnsupported ==
    /\ driver = "checking"
    /\ "unsupported" \in Refusals
    /\ IF Fault = "runs despite unsupported"
       THEN /\ driver' = "building"
            /\ found' = "unsupported"
            /\ UNCHANGED <<read, report, summaryRead, violation, status,
                           outcome, counts>>
            /\ UNCHANGED programVars
       ELSE Refuse("unsupported", "1", "rejected")

SourceAccepted == driver = "checking" /\ Advance("building")

BuildFails ==
    /\ driver = "building"
    /\ "build" \in Refusals
    /\ Refuse("build", "1", "build failed")

(* Q3: one test executable. Its runtime entry skips the startup statements. *)
ProgramStarts ==
    /\ driver = "building"
    /\ driver' = "reading"
    /\ program' = "ready"
    /\ startupRuns' = IF Fault = "startup runs" THEN 1 ELSE 0
    /\ UNCHANGED <<found, read, report, summaryRead, violation, status,
                   outcome, counts>>
    /\ UNCHANGED <<cur, evals, value, temps, written, frozen>>

-----------------------------------------------------------------------------
(* The test program *)

BeginEvaluation ==
    /\ \/ program = "ready"
       \/ program = "panicked" /\ Fault = "run continues after a panic"
    /\ \E i \in Exps :
        /\ \/ i = cur + 1
           \/ i = cur + 2 /\ Fault \in {"expectation skipped",
                                        "driver accepts records in any order"}
        /\ cur' = i
        /\ evals' = [evals EXCEPT ![i] = @ + 1]
        /\ temps' = [temps EXCEPT ![i] = "live"]
    /\ program' = "evaluating"
    /\ UNCHANGED <<startupRuns, value, written, frozen>>
    /\ UNCHANGED driverVars

Produce(v) ==
    /\ program = "evaluating"
    /\ value' = [value EXCEPT ![cur] = v]
    /\ program' = "settling"
    /\ UNCHANGED <<cur, startupRuns, evals, temps, written, frozen>>
    /\ UNCHANGED driverVars

ExpressionIsTrue == cur \in CanPass /\ Produce("true")
ExpressionIsFalse == cur \in CanBeFalse /\ Produce("false")

(* A panic ends the program: status 101, no cleanup (ADR 0035). S9: a panic
   during cleanup ends the program like any other panic. *)
PanicBegins ==
    /\ \/ program = "evaluating" /\ cur \in CanPanic
       \/ program = "settling" /\ CleanupCanPanic /\ temps[cur] = "live"
    /\ program' = "panicked"
    /\ frozen' = IF Panicked THEN frozen ELSE <<evals, temps, written>>
    /\ UNCHANGED <<cur, startupRuns, evals, value, temps, written>>
    /\ UNCHANGED driverVars

(* RFC 0001 step 2: the normal cleanup required for the evaluation. *)
TemporariesCleaned ==
    /\ program = "settling"
    /\ temps[cur] = "live"
    /\ temps' = [temps EXCEPT ![cur] = "cleaned"]
    /\ program' = IF Recorded(cur) THEN "ready" ELSE "settling"
    /\ UNCHANGED <<cur, startupRuns, evals, value, written, frozen>>
    /\ UNCHANGED driverVars

(* RFC 0001 step 3, Q3: one record for the Boolean result. *)
ResultSent ==
    /\ program = "settling"
    /\ ~Recorded(cur)
    /\ temps[cur] = "cleaned" \/ Fault = "result recorded before cleanup"
    /\ written' = Append(written,
           Result(cur, IF value[cur] = "true" THEN "passed" ELSE "failed"))
    /\ program' = IF temps[cur] = "cleaned" THEN "ready" ELSE "settling"
    /\ UNCHANGED <<cur, startupRuns, evals, value, temps, frozen>>
    /\ UNCHANGED driverVars

SummaryIsSent ==
    /\ program = "ready"
    /\ \/ cur = N
       \/ /\ Fault = "run stops at the first failure"
          /\ cur > 0 /\ value[cur] = "false"
    /\ ~SummarySent
    /\ written' = Append(written, Summary)
    /\ program' = "finishing"
    /\ UNCHANGED <<cur, startupRuns, evals, value, temps, frozen>>
    /\ UNCHANGED driverVars

ProgramExits ==
    /\ program = "finishing"
    /\ program' = "exited"
    /\ UNCHANGED <<cur, startupRuns, evals, value, temps, written, frozen>>
    /\ UNCHANGED driverVars

(* The driver cannot rule this out. *)
SignalKills ==
    /\ CanBeKilled
    /\ Running
    /\ program' = "killed"
    /\ UNCHANGED <<cur, startupRuns, evals, value, temps, written, frozen>>
    /\ UNCHANGED driverVars

-----------------------------------------------------------------------------
(* Seeded faults of the program *)

EvaluatedAgain ==
    /\ Fault = "failure evaluated again for the report"
    /\ program = "settling"
    /\ value[cur] = "false" /\ evals[cur] = 1 /\ temps[cur] = "live"
    /\ evals' = [evals EXCEPT ![cur] = @ + 1]
    /\ UNCHANGED <<program, cur, startupRuns, value, temps, written, frozen>>
    /\ UNCHANGED driverVars

CleanupAfterPanic ==
    /\ Fault = "panic runs cleanup"
    /\ program = "panicked"
    /\ temps[cur] = "live"
    /\ temps' = [temps EXCEPT ![cur] = "cleaned"]
    /\ UNCHANGED <<program, cur, startupRuns, evals, value, written, frozen>>
    /\ UNCHANGED driverVars

ResultSentAgain ==
    /\ Fault = "record sent twice"
    /\ program = "ready"
    /\ cur > 0
    /\ Cardinality({j \in 1..Len(written) : IsResult(j) /\ written[j].id = cur}) = 1
    /\ written' = Append(written,
           Result(cur, IF value[cur] = "true" THEN "passed" ELSE "failed"))
    /\ UNCHANGED <<program, cur, startupRuns, evals, value, temps, frozen>>
    /\ UNCHANGED driverVars

-----------------------------------------------------------------------------
(* The driver, while the program runs and after it *)

AnyOrder == Fault = "driver accepts records in any order"

(* The driver knows the N expectations and their order from its own check.
   It accepts result k only as the k-th record, and the summary only after
   N results. After a record it does not allow, it reads the pipe to its end
   and reports nothing more. *)
RecordRead ==
    /\ driver = "reading"
    /\ read < Len(written)
    /\ read' = read + 1
    /\ LET r == written[read + 1] IN
        IF violation
        THEN UNCHANGED <<report, summaryRead, violation>>
        ELSE IF r.kind = "result"
        THEN IF AnyOrder \/ (~summaryRead /\ r.id = Len(report) + 1)
             THEN /\ report' = Append(report, r)
                  /\ UNCHANGED <<summaryRead, violation>>
             ELSE /\ violation' = TRUE
                  /\ UNCHANGED <<report, summaryRead>>
        ELSE IF AnyOrder \/ (~summaryRead /\ Len(report) = N)
             THEN /\ summaryRead' = TRUE
                  /\ UNCHANGED <<report, violation>>
             ELSE /\ violation' = TRUE
                  /\ UNCHANGED <<report, summaryRead>>
    /\ UNCHANGED <<driver, found, status, outcome, counts>>
    /\ UNCHANGED programVars

SomeFailed == Reported("failed") # {}

(* The status and the outcome, from what the driver read and how the program
   ended. Marked lines are the model's assumptions: see the README's open
   questions. *)
Verdict ==
    IF Fault = "pipe closing counts as finished" /\ ~violation
    THEN IF SomeFailed THEN <<"1", "some failed">> ELSE <<"0", "all passed">>
    ELSE IF violation \/ (program = "exited" /\ ~summaryRead)
    THEN <<"3", "tool failure">>                              \* assumed
    ELSE IF program = "killed"
    THEN <<"1", "ended early">>                               \* assumed
    ELSE IF program = "panicked"
    THEN <<IF Fault = "panic status passed through" THEN "101" ELSE "1",
           "ended early">>                                    \* Q6
    ELSE IF N = 0
    THEN <<"0", "zero tests">>                                \* status assumed
    ELSE IF SomeFailed
    THEN <<IF Fault = "status ignores failures" THEN "0" ELSE "1",
           "some failed">>
    ELSE <<"0", "all passed">>

Exit(v) ==
    /\ driver' = "exited"
    /\ status' = v[1]
    /\ outcome' = v[2]
    /\ counts' = IF Fault = "empty suite reported as a pass" /\ N = 0
                 THEN [evaluated |-> 1, passed |-> 1, failed |-> 0]
                 ELSE Count
    /\ UNCHANGED <<found, read, report, summaryRead, violation>>
    /\ UNCHANGED programVars

(* The pipe is closed and empty, and the program's status is known. *)
DriverExits ==
    /\ driver = "reading"
    /\ Ended
    /\ read = Len(written)
    /\ Exit(Verdict)

DriverStopsEarly ==
    /\ Fault = "driver stops at the first failure"
    /\ driver = "reading"
    /\ SomeFailed
    /\ Exit(<<"1", "some failed">>)

Done ==
    /\ driver = "exited"
    /\ ~Running
    /\ UNCHANGED vars

Next ==
    \/ ArgumentsInvalid \/ ArgumentsValid
    \/ SourceHasFinding \/ SourceUnsupported \/ SourceAccepted
    \/ BuildFails \/ ProgramStarts
    \/ BeginEvaluation \/ ExpressionIsTrue \/ ExpressionIsFalse
    \/ PanicBegins \/ TemporariesCleaned \/ ResultSent
    \/ SummaryIsSent \/ ProgramExits \/ SignalKills
    \/ EvaluatedAgain \/ CleanupAfterPanic \/ ResultSentAgain
    \/ RecordRead \/ DriverExits \/ DriverStopsEarly
    \/ Done

Spec == Init /\ [][Next]_vars

-----------------------------------------------------------------------------
(* The rules. T-numbers are the README's. *)

(* T1. The startup statements never run in a test run. *)
StartupNeverRuns == startupRuns = 0

(* T2. No expectation is evaluated twice. *)
ExpectationEvaluatedAtMostOnce == \A i \in Exps : evals[i] <= 1

(* T3. Expectations run one at a time in test order: one starts only after
   every earlier one has sent its result. *)
ExpectationsRunInTestOrder ==
    \A i \in Exps : evals[i] > 0 => \A j \in 1..(i - 1) : Recorded(j)

(* T4. After a panic begins, no expectation is evaluated and no record is
   sent. *)
NothingRunsAfterAPanic ==
    Panicked => frozen[1] = evals /\ frozen[3] = written

(* T5. A panic cleans nothing: temporaries that were live stay live. *)
PanicCleansNothing ==
    Panicked => \A i \in Exps : frozen[2][i] = "live" => temps[i] = "live"

(* T6. An expectation's temporaries are cleaned up before its result is
   sent, so before the next expectation starts (with T3). *)
TemporariesCleanedBeforeResultIsSent ==
    \A i \in Exps : Recorded(i) => temps[i] = "cleaned"

(* T7. The program sends at most one record per expectation, only for a
   Boolean result, and the record says what the expression produced. *)
OneRecordPerBooleanResult ==
    \A j \in 1..Len(written) : IsResult(j) =>
        /\ written[j].result =
               (IF value[written[j].id] = "true" THEN "passed" ELSE "failed")
        /\ value[written[j].id] # "none"
        /\ \A k \in 1..Len(written) :
               (IsResult(k) /\ written[k].id = written[j].id) => k = j

(* T8. Records enter the pipe in test order, and none is skipped. *)
RecordsSentInTestOrder ==
    \A j \in 1..Len(written) : IsResult(j) =>
        /\ \A k \in 1..(j - 1) : IsResult(k) => written[k].id <= written[j].id
        /\ \A i \in 1..(written[j].id - 1) : Recorded(i)

(* T9. The program sends its summary, and exits normally, only after every
   expectation has sent its result. A false expectation does not stop the
   run. *)
ProgramFinishesOnlyAfterEveryExpectation ==
    /\ SummarySent => \A i \in Exps : Recorded(i)
    /\ program = "exited" => SummarySent

(* T10. A refused run starts nothing and fails: status 2 for an invalid
   invocation, status 1 for a source finding, an unsupported expectation or
   a failed build. *)
RefusedRunStartsNothingAndFails ==
    found # "none" =>
        /\ program = "not started"
        /\ driver = "exited" =>
               status = (IF found = "invocation" THEN "2" ELSE "1")

(* T11. The report holds at most one result per expectation, in test
   order. *)
ReportInTestOrder == \A j \in 1..Len(report) : report[j].id = j

(* T12. The report holds what the program sent: the driver invents no result
   and, when it exits, has dropped none. *)
ReportIsWhatTheProgramSent ==
    /\ \A j \in 1..Len(report) :
           \E k \in 1..Len(written) : written[k] = report[j]
    /\ (driver = "exited" /\ ~violation) => Len(report) = ResultsSent

(* T13. The driver reports success only when the program sent a passing
   record for every expectation, sent its summary and exited normally. *)
SuccessOnlyWhenEveryExpectationPassed ==
    status = "0" =>
        /\ found = "none"
        /\ ~violation
        /\ summaryRead
        /\ program = "exited"
        /\ Len(report) = N
        /\ Reported("passed") = 1..N

(* T14. The exit status, the summary and the records agree. *)
StatusSummaryAndRecordsAgree ==
    driver = "exited" =>
        /\ (status = "0") <=> (outcome \in {"all passed", "zero tests"})
        /\ outcome = "all passed" => N > 0 /\ counts.passed = N
        /\ outcome = "some failed" => status = "1" /\ counts.failed > 0
        /\ counts.failed > 0 => status # "0"
        /\ status \in {"0", "1", "2", "3"}

(* T15. Q6: after a panic the driver reports the run as ended early and
   exits 1, not 101. *)
PanicReportedAsEndedEarlyWithStatus1 ==
    (driver = "exited" /\ program = "panicked" /\ ~violation) =>
        status = "1" /\ outcome = "ended early"

(* T16. The summary counts are the records in the report. *)
CountsAreTheRecordsReported == driver = "exited" => counts = Count

(* T17. An empty suite reports zero tests, not an invented pass. *)
EmptySuiteReportsZeroTests ==
    (driver = "exited" /\ N = 0) =>
        counts.evaluated = 0 /\ counts.passed = 0 /\ outcome # "all passed"

-----------------------------------------------------------------------------
(* Two sentences of the assignment as written. Both break without a fault:
   see the README. *)

EveryEvaluatedExpectationHasARecord ==
    driver = "exited" => \A i \in Exps : evals[i] > 0 => i <= Len(report)

EveryFalseResultIsReported ==
    driver = "exited" => \A i \in Exps : value[i] = "false" => i <= Len(report)

=============================================================================

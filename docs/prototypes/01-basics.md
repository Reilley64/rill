# 01-basics case inventory

Read the source in [`prototypes/01-basics.rill`](../../prototypes/01-basics.rill). It is the acceptance program of M6 slice 3 (ri-qlh.156), which the slice makes pass: `rill run` prints `hello world` and exits 0, and `rill test` reports six passes. The program is Hello world, pure functions, recursion and top-level expectations; its source comments include expectation failures and rejections. The six expectations are `add(2, 3) == 5`, `add(-1, 1) == 0`, `add(0, 0) == 0`, `fib(0) == 0`, `fib(1) == 1` and `fib(10) == 55`; `add(-1, 1)` needs a negated literal and `fib` needs `match`, subtraction, a recursive call and an arithmetic call argument, so the program reaches the whole of the slice's scope.

## Cases

The table is the slice's case inventory: one row per operator, trap and control form, the families of section 9 of the fact sheet (`~/.t3/evidence/rill/ci-87i44/slice3-facts.md`, probed on main `5631532d`). It is registered in `MATRICES` of `tools/row_tests.py` with the tests directory `crates/cli`, so every row's test is a `crates/cli` test that runs the real `rill` binary, named after the row (planner decision D1, comment on ri-qlh.156). A row is pending until the ticket that owns it removes the pending mark in the commit that adds its test.

A `?` operand is outside slice 3, and no program in this slice can run a `?`. A bool-payload `?` is refused at its own site in `!`, `&&`, `||`, bool comparisons and conditions. An i32-payload `?` in a function that returns `Option<i32>` is not refused at the operator: the program is refused at the call of the Option-returning function, and the body beyond that call is not judged in this slice. In a function that returns `Option<bool>`, the expression over it is refused at its own site. This was observed for hosts returning `Option<i32>` and `Option<bool>`; other hosts were not probed. Slice 5 takes up `?` in scalar operands (ri-qlh.167).

| Row | What it shows | Ticket |
| --- | --- | --- |
| AR1 | i32 `+`, operands that are locals, literals, calls or nested expressions | ri-qlh.156.4 |
| AR2 | i32 `-`, operands that are locals, literals, calls or nested expressions | ri-qlh.156.4 |
| AR3 | i32 `*`, operands that are locals, literals, calls or nested expressions | ri-qlh.156.4 |
| AR4 | i32 `/`, truncating toward zero | ri-qlh.156.4 |
| AR5 | i32 `%`, taking the dividend's sign | ri-qlh.156.4 |
| AR6 | unary `-` on i32 | ri-qlh.156.4 |
| CM1 | i32 `==`, with true and false cases | ri-qlh.156.3 |
| CM2 | i32 `!=`, with true and false cases | ri-qlh.156.3 |
| CM3 | i32 `<`, with true and false cases | ri-qlh.156.3 |
| CM4 | i32 `<=`, with true and false cases | ri-qlh.156.3 |
| CM5 | i32 `>`, with true and false cases | ri-qlh.156.3 |
| CM6 | i32 `>=`, with true and false cases | ri-qlh.156.3 |
| CM7 | bool `==`, with true and false cases | ri-qlh.156.3 |
| CM8 | bool `!=`, with true and false cases | ri-qlh.156.3 |
| BL1 | `!` on a bool local, a call and a comparison | ri-qlh.156.5 |
| BL2 | `&&` of bool operands as a value | ri-qlh.156.5 |
| BL3 | `&&` skips the right operand when the left decides | ri-qlh.156.5 |
| BL4 | `||` of bool operands as a value | ri-qlh.156.5 |
| BL5 | `||` skips the right operand when the left decides | ri-qlh.156.5 |
| LC1 | immutable i32 and bool locals | ri-qlh.156.6 |
| LC2 | `let mut` and `=` on an i32 local | ri-qlh.156.6 |
| LC3 | `=` on a bool local | ri-qlh.156.6 |
| LC4 | `+=` on an i32 local, the right side any admitted expression | ri-qlh.156.6 |
| LC5 | `-=` on an i32 local, the right side any admitted expression | ri-qlh.156.6 |
| LC6 | `*=` on an i32 local, the right side any admitted expression | ri-qlh.156.6 |
| LC7 | `/=` on an i32 local, the right side any admitted expression | ri-qlh.156.6 |
| LC8 | `%=` on an i32 local, the right side any admitted expression | ri-qlh.156.6 |
| TP1 | `+` overflow exits 101 with exactly its text on standard error | ri-qlh.156.4 |
| TP2 | `-` overflow exits 101 with exactly its text on standard error | ri-qlh.156.4 |
| TP3 | `*` overflow exits 101 with exactly its text on standard error | ri-qlh.156.4 |
| TP4 | `/` by zero exits 101 with exactly its text on standard error | ri-qlh.156.4 |
| TP5 | `%` by zero exits 101 with exactly its text on standard error | ri-qlh.156.4 |
| TP6 | MIN `/` -1 exits 101 with exactly its text on standard error | ri-qlh.156.4 |
| TP7 | MIN `%` -1 exits 101 with exactly its text on standard error | ri-qlh.156.4 |
| TP8 | negation of MIN exits 101 with exactly its text on standard error | ri-qlh.156.4 |
| TP9 | a compound assignment traps with its operator's text | ri-qlh.156.6 |
| TP10 | a trap in a skipped operand or an untaken branch does not fire | ri-qlh.156.5 |
| TP11 | a trap whose value is unused still fires, after earlier effects | ri-qlh.156.4 |
| TP12 | a trap inside an expectation ends the test run as a panic: the panic line prints, the run is reported ended early naming the first expectation without a result, and the status is 1 | ri-qlh.156.4 |
| LT1 | a negated literal as a value and as an argument | ri-qlh.156.4 |
| LT2 | `-2147483648i32` and its grouped form | ri-qlh.156.4 |
| LT3 | `-(-2147483648i32)` panics when evaluated | ri-qlh.156.4 |
| IF1 | `if` with no `else` | ri-qlh.156.2 |
| IF2 | `if` / `else` | ri-qlh.156.2 |
| IF3 | `else if` chain | ri-qlh.156.2 |
| IF4 | a literal `true` condition | ri-qlh.156.2 |
| IF5 | a literal `false` condition | ri-qlh.156.2 |
| IF6 | `if` expression as a value | ri-qlh.156.7 |
| IF7 | `if` expression on a literal condition | ri-qlh.156.7 |
| IF8 | a condition that is a comparison, a bool local or a call | ri-qlh.156.2, ri-qlh.156.3 |
| MT1 | match on i32 in value position, the scrutinee evaluated once | ri-qlh.156.7 |
| MT2 | match on i32 in statement position, the scrutinee evaluated once | ri-qlh.156.7 |
| MT3 | match on bool in value position, the scrutinee evaluated once | ri-qlh.156.7 |
| MT4 | match on bool in statement position, the scrutinee evaluated once | ri-qlh.156.7 |
| MT5 | a `_` arm | ri-qlh.156.7 |
| MT6 | a negative literal arm | ri-qlh.156.7 |
| MT7 | a guard | ri-qlh.156.7 |
| MT8 | a guard that fails falls to the next arm | ri-qlh.156.7 |
| LP1 | `while` on a comparison with a mutable counter | ri-qlh.156.8 |
| LP2 | `while (true)` with `break` | ri-qlh.156.2 |
| LP3 | `break` from a conditional loop | ri-qlh.156.8 |
| LP4 | `continue` | ri-qlh.156.8 |
| LP5 | a nested loop's `break` and `continue` reach the inner loop only | ri-qlh.156.8 |
| RC1 | self recursion | ri-qlh.156.9 |
| RC2 | mutual recursion | ri-qlh.156.9 |
| RC3 | a recursive function reached from an expectation | ri-qlh.156.9 |
| PL1 | every admitted form in startup under `rill run` | ri-qlh.156.11 |
| PL2 | every admitted form in a function | ri-qlh.156.11 |
| PL3 | every admitted form in an expectation under `rill test` | ri-qlh.156.11 |
| FD1 | a failed i32 `==` expectation prints its left and right operands | ri-qlh.156.10 |
| FD2 | a failed i32 `!=` expectation prints its left and right operands | ri-qlh.156.10 |
| FD3 | a failed i32 `<` expectation prints its left and right operands | ri-qlh.156.10 |
| FD4 | a failed i32 `<=` expectation prints its left and right operands | ri-qlh.156.10 |
| FD5 | a failed i32 `>` expectation prints its left and right operands | ri-qlh.156.10 |
| FD6 | a failed i32 `>=` expectation prints its left and right operands | ri-qlh.156.10 |
| FD7 | a failed bool `==` expectation prints its left and right operands | ri-qlh.156.10 |
| FD8 | a failed bool `!=` expectation prints its left and right operands | ri-qlh.156.10 |
| FD9 | a grouped comparison prints its left and right operands | ri-qlh.156.10 |
| FD10 | a non-comparison prints no operands | ri-qlh.156.10 |
| FD11 | the JSONL observations carry type i32 or bool and spans that match the human report | ri-qlh.156.10 |
| PR1 | `prototypes/01-basics.rill` under `rill run` prints hello world and exits 0 | ri-qlh.156.11 |
| PR2 | `prototypes/01-basics.rill` under `rill test` reports six passes and status 0 | ri-qlh.156.11 |
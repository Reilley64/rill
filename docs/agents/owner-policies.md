# Owner policies

Policies the owner set for work in this rig. Follow them in every brief and report.

## Branches and merges

1. Merge only on integration branches. Never rebase and never force push. Preserve found work: commit it or carry it forward.
   A branch that feeds both `main` and an integration branch merges into the integration branch before its pull request merges: `git merge-base --is-ancestor <branch> origin/integration/<name>` succeeds first. M6.1's example: `ri-qlh.22.34`, whose PR #82 merged to `main` while the branch was not in `integration/m6-1-hello`; the merger stopped on conflicting workflow files and the integration version was rebuilt as city bead `ci-ocg0`.
2. Keep PR #73 a draft until the chief of staff (`rill/staff.chief-of-staff`) marks it ready.
3. Push nothing to `main`. Every change reaches `main` through a pull request with green checks, docs-only changes included.

## Checks

4. Full test suites and full validation gates run only in CI. Run targeted checks locally: [development.md](development.md) item 3.

## Decisions

5. The chief of staff decides what comes up while a spec is built: planner and subagent questions, review rulings, scope within the spec, deferrals to named beads and changes to rules set for the work. Planners send questions they cannot decide to the chief, not to the owner. The chief also decides, without asking the owner, diagnostic codes and their reuse, user-visible message and panic text, and small scope adjustments inside an agreed slice (owner, 2026-12-15, comment on `ri-qlh`).
6. The chief escalates to the owner a change to a goal or to what done means, final acceptance of a spec or milestone, irreversible or public actions (landing on `main`, a release, marking a PR ready outside the planner exception below, deleting branches or data), and spending or city configuration.
   For a planner-managed spec, the planner may open its integration draft, mark it ready after the exact tip passes review, acceptance and Ubuntu ARM64 CI, request Ubuntu AMD64 and Apple Silicon verification, and return it to draft for corrections. Only the owner merges. A closed, unmerged PR is not delivery. The exception does not apply to PR #73.
7. Post each decision with its reason on the bead it concerns.

## Agents and messages

8. `implementer` does every build. Re-brief a blocked ticket to a fresh `implementer` with the blocker answered, or split it. There is no `senior-implementer`.
9. Wait with `gc session wait --on-beads <ids> --note '<next action>'` (add `--any` to act on the first) and end the turn. Never wait with `sleep` or a polling loop.
10. Mail does not wake a session. Send a message that needs the recipient to act (a question, a ruling, a red CI result) with `gc mail send --notify`. Completion reports need no `--notify`.

## Claims

11. A claim in a ticket, brief or ruling about what the compiler or an RFC accepts cites the RFC line or a `mise run probe:m5 -- <sources file>` result. Check a claim with neither before work depends on it. M6.1's examples: `ri-qlh.26` rested on the premise that `List`, `Option` and `Result` need no import, which RFC 0002 line 318 contradicts (the chief corrected it on 2026-12-01); a citation of RFC 0004 line 442 and RFC 0007 line 171 for `List<&mut User>` licensed nothing, and the chief had it corrected on `ri-qlh.22.11` on 2026-12-02.

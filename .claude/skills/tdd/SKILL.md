---
name: tdd
description: Test-driven development for features and bug fixes. Use when the user wants to build features or fix bugs test-first, mentions "red-green-refactor", asks for a failing or regression test, wants integration tests, or a bug has an obvious cheap local test path.
---

# Test-Driven Development

TDD is the red → green loop. This skill makes that loop produce tests worth keeping: what a good test is, where tests go, the anti-patterns, the rules of the loop, and the evidence you report. Every section applies on every cycle: consult them before and during the loop, not after.

When exploring the codebase, read `GLOSSARY.md` (if it exists) so test names and interface vocabulary match the project's domain language, and respect ADRs in the area you're touching.

## Pick the mode

- **Feature mode**: new behavior. Agree seams, then build in vertical slices. See [Feature mode](#feature-mode).
- **Bug-fix mode**: existing behavior is wrong. Make the bug executable, then fix it. See [Bug-fix mode](#bug-fix-mode).

Both modes share the sections below them: what a good test is, anti-patterns, rules of the loop, and the final report.

## What a good test is

Tests verify behavior through public interfaces, not implementation details. Code can change entirely; tests shouldn't. A good test reads like a specification: "user can checkout with valid cart" tells you exactly what capability exists, and it survives refactors because it doesn't care about internal structure.

See [tests.md](tests.md) for examples and [mocking.md](mocking.md) for mocking guidelines.

**Prefer no new test over a bad test.** A bad test mostly tests mocks, encodes current implementation details, depends on timing or unrelated global state, needs expensive infrastructure for a small change, or would be deleted right after it proves the change.

## Seams: where tests go

A **seam** is the public boundary you test at: the interface where you observe behavior without reaching inside. Tests live at seams, never against internals.

When the shape of that interface is itself in question (how deep the module is, where the seam belongs, what the interface should expose), call the Skill tool with "codebase-design" for the vocabulary. It is the shared source of the module, interface, depth, seam, adapter, leverage and locality terms, and it is a reference to consult, not a session to run.

## Feature mode

1. **Agree the seams.** Before writing any test, write down the seams under test and confirm them with the user. No test is written at an unconfirmed seam. Seams already agreed in a spec, ticket, or grilling Handoff brief count as confirmed: name them and go on. Otherwise ask: "What's the public interface, and which seams should we test?" Give each proposed seam a one-line note on what it catches and what it misses. Agreeing seams up front puts testing effort on critical paths and complex logic, not on every edge case.
2. **Slice vertically.** One seam, one test, one minimal implementation per cycle. Each test is a **tracer bullet** that responds to what the last cycle taught you.
3. **Run red, then green, every cycle.** See [Rules of the loop](#rules-of-the-loop).

## Bug-fix mode

The goal is a focused regression test that fails before the fix and passes after it. The seam is the bug's own codepath, so no seam confirmation is needed.

1. **Understand the bug.** Identify the intended behavior, current behavior, affected path, and smallest observable reproduction.
2. **Choose the narrowest executable check.** Prefer the closest unit, component, integration, or regression test already used for that codepath. If no practical test path is obvious, do not build one from scratch just to satisfy the workflow. See [If a failing test is impractical](#if-a-failing-test-is-impractical).
3. **Write the failing test first.** Add the smallest focused test that would have caught the bug. It encodes intended behavior, not the current implementation.
4. **Run it before fixing.** Confirm it fails for the intended reason. If it passes, or fails for an unrelated reason, correct the test or reproduction before you edit the implementation.
5. **Fix the bug.** Make the smallest production change that gives the intended behavior and keeps nearby contracts.
6. **Rerun the regression test.** Confirm it passes, then run nearby tests.
7. **Stage the commits** so the failing test lands before the fix in git history, when the workflow commits.

### If a failing test is impractical

Skip a new test when it needs broad harness setup, brittle mocks, slow end-to-end infrastructure, production-only state, vague reproduction steps, or large unrelated fixture churn. Use the closest executable regression check instead: a targeted script, a manual reproduction command, browser automation, a snapshot comparison, a log assertion, or a focused integration check.

### Bug-fix guardrails

- Do not change tests only to match a wrong implementation.
- Do not weaken existing assertions unless the expected behavior has truly changed and the reason is clear.
- Keep the regression test focused on the bug. Avoid broad fixture churn or unrelated coverage.
- If the bug is flaky, make the test deterministic where possible and document the signal it locks down.
- If the bug exposes a broader class of failures, land the focused regression test first, then consider sibling coverage.

## Anti-patterns

- **Implementation-coupled**: mocks internal collaborators, tests private methods, or verifies through a side channel (querying the database instead of using the interface). The tell: the test breaks when you refactor but behavior hasn't changed.
- **Tautological**: the assertion recomputes the expected value the way the code does (`expect(add(a, b)).toBe(a + b)`, a snapshot derived by hand the same way, a constant asserted equal to itself), so it passes by construction and can never disagree with the code. Expected values must come from an independent source of truth: a known-good literal, a worked example, the spec.
- **Horizontal slicing**: writing all tests first, then all implementation. Bulk tests verify _imagined_ behavior: you test the _shape_ of things rather than user-facing behavior, the tests go insensitive to real changes, and you commit to test structure before understanding the implementation. Work in vertical slices instead.

## Rules of the loop

- **Red before green.** Write the failing test first and watch it fail for the intended reason. Then write only enough code to pass it. Don't anticipate future tests or add speculative features.
- **One slice at a time.** One seam, one test, one minimal implementation per cycle.
- **Refactoring is not part of the loop.** It belongs to the review stage (see the `code-review` skill), not the red → green cycle.

## Final report

Report the evidence, not just the outcome:

- Name each failing-before test or executable check and the failure it produced.
- Name the passing-after test run and any nearby validation performed.
- If failing-before evidence could not be shown, say why and describe the closest check used instead.

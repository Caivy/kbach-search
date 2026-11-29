---
name: grill-to-poteto
description: Grill the user with docs (glossary and ADRs) until the plan is clear, then hand the agreed plan straight to poteto-mode and build it. Use for /grill-to-poteto.
disable-model-invocation: true
---

# Grill, then poteto

Two phases in one session. Phase 1 settles *what* to build. Phase 2 builds it in poteto style. Do not start Phase 2 before the user confirms the handoff.

## Phase 1: grill with docs

1. Call the Skill tool twice, for `grilling` and `domain-modeling`. This is the same as `/grill-with-docs`.
2. Run the grilling rounds on the user's request (the text after `/grill-to-poteto`). Update `GLOSSARY.md` and write ADRs in `docs/adr/` as decisions settle, as `domain-modeling` says.
3. When the frontier is empty, post a **Handoff brief**:

   ```
   ## Handoff brief
   **Goal:** <one sentence>
   **Smallest change that meets it:** <one or two sentences>
   **Decisions:** <numbered list, one line each>
   **Docs changed:** <GLOSSARY terms added or changed, ADR paths>
   **Test seams:** <public interfaces to test, one line each on what they catch>
   **Out of scope:** <list>
   **Done when:** <checks that prove it works>
   ```

4. Ask one question with `AskUserQuestion`: "Start poteto-mode on this brief?" Options: `Start now (Recommended)`, `Grill more`. On `Grill more`, go back to step 2. Any free-text answer is a correction: apply it, update the brief, and ask again.

## Phase 2: poteto-mode

`poteto-mode` has `disable-model-invocation: true`, so the Skill tool cannot load it. Load it by hand:

1. Read `.claude/skills/poteto-mode/SKILL.md` in full (absolute path: this file's folder, then `../poteto-mode/SKILL.md`). Follow it from now on as if the user typed `/poteto-mode` with the Handoff brief as their message.
2. Its "first message" trigger is met by the Handoff brief. Restate the goal in one line and go on.
3. Pick the playbook from `poteto-mode/playbooks/` that fits the brief (usually `feature.md`, `refactoring.md`, or `bug-fix.md`). Copy its steps into the todo list.
4. Build code with the `tdd` skill: feature mode at the brief's **Test seams** (already confirmed, so do not ask again), bug-fix mode for bugs.
5. Treat the ADRs and glossary terms from Phase 1 as fixed constraints. In every subagent brief, point to the ADR paths and `GLOSSARY.md` instead of copying their text.
6. A new design question that the brief does not answer: if it is reversible, decide it, per poteto's **Never Block on the Human**, and say so in the final report. If it reverses a Phase 1 decision, stop and ask.

## Reporting

`AGENTS.md` rules still apply in both phases: write progress reports in ASD-STE100 Simplified Technical English and use `GLOSSARY.md` terms exactly.

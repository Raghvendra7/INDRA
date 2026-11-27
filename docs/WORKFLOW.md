# Working solo, part-time (under 10 hours/week) with AI agents

Your scarce resource is human time, not code-writing time. Spend your hours on decisions and review, and let agents work between sessions.

## Weekly rhythm (about 8-10 hours)
1. **Plan (30-45 min):** pick 3-5 small tasks from `docs/TASKS.md`. Write each as a prompt using the template below.
2. **Queue agents (15 min):** start the agentic CLI on each task in its own branch. Let it run while you do other things.
3. **Review (3-5 hours):** read diffs against the spec. Run conformance. Approve or send back with specific feedback.
4. **Decide (1-2 hours):** resolve ambiguities the agents reported. Record decisions as ADRs. Update spec only by your hand.
5. **Improve tests (1-2 hours):** review `tests/proposed/`, promote good tests into `tests/conformance/`.
6. **Re-estimate (15 min):** note what actually got done. Adjust the next milestone date honestly.

## Division of labour between tools
- **Agentic CLI (e.g. Claude Code):** multi-file implementation tasks, running tests in a loop, refactors, test generation.
- **IDE assistant:** reading and navigating the code during review, small edits, quick questions.
- **Chat:** design discussion, spec wording, ADR drafts, reviewing risky logic (borrow rules) with fresh eyes.

## Task prompt template
    Task: <one feature, one spec section>
    Read first: AGENTS.md, <spec section>, <related tests>
    Change only: <crate or folder>
    Do NOT edit: spec/, tests/conformance/, tests/diagnostics/
    Done when: <exact commands that must pass>
    Report: summary, spec ambiguities, proposed tests

## Rules of thumb
- Keep every change small enough to review in 20 minutes.
- Never merge without green CI. Never let an agent edit approved tests.
- Always human-review: ownership/borrow rules, `unsafe`, capabilities, spec changes.
- When progress stalls, write a failing test that shows the problem and hand that to the agent.

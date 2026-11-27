# IND-RA (`indra`)

A portable, high-performance systems and backend language designed for humans and AI agents.
Status: **M0 foundations**. Nothing is implemented yet. This repository is the starter kit for building the
language with AI agents. Read `docs/WORKFLOW.md` first, then `AGENTS.md`.

Full design: `IND-RA_Language_Specification.pdf` (Draft 0.2).

## Layout
- `AGENTS.md`          rules every AI agent must follow
- `GLOSSARY.md`        canonical names of concepts
- `spec/`              language spec (Core 0 first)
- `decisions/`         architecture decision records (ADRs)
- `tests/conformance/` program + expected stdout. READ-ONLY for implementer agents
- `tests/diagnostics/` program + expected JSON diagnostic
- `tests/proposed/`    tests proposed by agents, awaiting human review
- `docs/LLM.md`        compact language guide for agents writing IND-RA code
- `docs/TASKS.md`      first tasks and a part-time schedule
- `tools/conformance.py` conformance runner
- `crates/`            Rust workspace (stubs only, UNTESTED: no Rust toolchain was available when created)

## Fast start on a Mac
    scripts/setup-mac.sh        # one time, run by you
    # open this folder in Antigravity and run /sprint (see docs/COMMAND_SHEET.md)

## Quick check (once `indra run` exists)
    python3 tools/conformance.py --bin target/debug/indra

---
description: Run gates and commit if green
---
# /checkpoint

Run `scripts/checkpoint.sh "<type>(<scope>): <message>"`. Use types: feat, fix, test, refactor, docs, chore.
If it refuses, read the log tail, fix the reported problem, and run it again. Never bypass it.

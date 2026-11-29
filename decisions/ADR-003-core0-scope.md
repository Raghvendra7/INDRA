# ADR-003: Build Core 0 before anything else
Status: accepted. Core 0 scope is defined in `spec/01-core0.md`. Borrow inference, traits, async, comptime and effects are deferred.
Why: a small subset proves the whole pipeline early, and keeps part-time progress visible.

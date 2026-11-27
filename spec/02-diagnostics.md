# Diagnostics format (draft, provisional)

Every error is available as JSON with `indra check --format=json`. One object per diagnostic, one per line.

```json
{
  "code": "E0001",
  "severity": "error",
  "message": "cannot find name `y` in this scope",
  "span": { "file": "bad.ind", "start": [3, 11], "end": [3, 12] },
  "causes": [],
  "fixes": []
}
```
- Lines and columns are 1-based. Columns count characters.
- `code` is stable once published. `fixes` holds edits with `applicability`: `machine-applicable`, `maybe-incorrect` or `manual`.
- Initial codes: `E0001` unknown name, `E0002` type mismatch, `E0004` non-exhaustive match, `E0005` invalid `?` use.

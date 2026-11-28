# Stdlib v0: CLI & File I/O (DRAFT)

Status: **DRAFT** for human approval.

## 1. CLI Arguments & Stdin
- `args(): List<String>` — returns the command-line arguments passed to the program (excluding the executable/runner name).
- `read_stdin(): Result<String, String>` — reads all bytes from standard input as UTF-8.

## 2. File I/O
- `read_file(path: String): Result<String, String>` — reads the entire file at `path` as UTF-8.
- `write_file(path: String, content: String): Result<(), String>` — writes `content` to `path`, creating or truncating it.

## 3. String Methods
- `s.lines(): List<String>` — splits `s` on `\n` (stripping trailing `\r` if present; does not emit a trailing empty element after a final `\n`).
- `s.contains(sub: String): Bool` — returns `true` if `sub` occurs in `s`.

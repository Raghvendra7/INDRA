# ADR-002: First backend is C11
Status: accepted. Why: fastest path to native speed and broad portability; use clang or `zig cc` for builds and cross-compiling.
Consequences: debugging info and some optimizations are weaker than LLVM. Cranelift (dev) and LLVM (release) come later and are checked against the MIR interpreter.

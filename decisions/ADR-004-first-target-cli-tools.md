# ADR-004: First target is cross-platform CLI tools
Status: accepted. Why: smallest standard library (args, stdin/stdout, files, strings, JSON), easiest conformance testing, portable via the C backend.
Next targets: backend services (http, json), then OS-level and embedded.

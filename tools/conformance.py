#!/usr/bin/env python3
"""Conformance runner for IND-RA.

Conformance: for each tests/conformance/NAME.ind run `<bin> run NAME.ind`, compare stdout with NAME.out
and the exit code with NAME.exit (default 0).
Diagnostics: for each tests/diagnostics/NAME.ind run `<bin> check --format=json NAME.ind`, compare the first
JSON line with NAME.json (parsed JSON equality).
"""
import argparse, glob, json, os, subprocess, sys, tempfile

def run(cmd):
    try:
        p = subprocess.run(cmd, capture_output=True, text=True, timeout=20)
        return p.returncode, p.stdout, p.stderr
    except FileNotFoundError:
        return None, "", "binary not found: %s" % cmd[0]
    except subprocess.TimeoutExpired:
        return None, "", "timeout"

def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--bin", default="target/debug/indra")
    ap.add_argument("--filter", default="")
    ap.add_argument("--mode", choices=["run", "build"], default="run", help="run = interpreter, build = native via `indra build`")
    ap.add_argument("--suite", choices=["conformance", "diagnostics", "all"], default="all")
    a = ap.parse_args()
    root = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
    fails, total = [], 0

    if a.suite in ("conformance", "all"):
        for src in sorted(glob.glob(os.path.join(root, "tests/conformance/*.ind"))):
            name = os.path.basename(src)[:-4]
            if a.filter and a.filter not in name:
                continue
            total += 1
            want_out = open(src[:-4] + ".out").read()
            ep = src[:-4] + ".exit"
            want_exit = int(open(ep).read().strip()) if os.path.exists(ep) else 0
            if a.mode == "run":
                code, out, err = run([a.bin, "run", src])
            else:
                exe = os.path.join(tempfile.gettempdir(), "indra_conf_" + name)
                c, _, e = run([a.bin, "build", src, "-o", exe])
                code, out, err = (c, "", e) if c != 0 else run([exe])
            if code != want_exit or out != want_out:
                fails.append((name, "exit %s (want %s), stdout mismatch=%s, stderr=%s" % (code, want_exit, out != want_out, err.strip()[:120])))

    if a.suite in ("diagnostics", "all"):
        for src in sorted(glob.glob(os.path.join(root, "tests/diagnostics/*.ind"))):
            name = "diag/" + os.path.basename(src)[:-4]
            if a.filter and a.filter not in name:
                continue
            total += 1
            want = json.load(open(src[:-4] + ".json"))
            code, out, err = run([a.bin, "check", "--format=json", src])
            try:
                got = json.loads(out.splitlines()[0])
                # file path is compared by base name so the runner works from any directory
                got.get("span", {})["file"] = os.path.basename(got.get("span", {}).get("file", ""))
                if got != want:
                    fails.append((name, "diagnostic differs: %s" % json.dumps(got)[:160]))
            except Exception as e:
                fails.append((name, "no valid JSON diagnostic (%s) stderr=%s" % (e, err.strip()[:100])))

    for n, why in fails:
        print("FAIL %-32s %s" % (n, why))
    print("%d/%d passed" % (total - len(fails), total))
    sys.exit(1 if fails else 0)

if __name__ == "__main__":
    main()

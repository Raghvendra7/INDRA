//! `indra` command line entry point.

mod dap;
mod lsp;
mod repl;

use std::env;
use std::fs;
use std::process::{self, Command};

fn main() {
    let args: Vec<String> = env::args().skip(1).collect();
    if args.is_empty() {
        print_help();
        process::exit(2);
    }

    match args[0].as_str() {
        "help" | "--help" | "-h" => {
            print_help();
        }
        "version" | "--version" | "-V" => {
            println!("indra {}", env!("CARGO_PKG_VERSION"));
        }
        "init" => {
            let Some(name) = args.get(1) else {
                eprintln!("usage: indra init <project-name>");
                process::exit(2);
            };
            cmd_init(name);
        }
        "add" => {
            cmd_add(&args[1..]);
        }
        "fetch" => {
            cmd_fetch();
        }
        "update" => {
            cmd_update();
        }
        "publish" => {
            cmd_publish(&args[1..]);
        }
        "clean" => {
            cmd_clean();
        }
        "run" => {
            if let Some(path) = args.get(1) {
                cmd_run(path, &args[2..]);
            } else if let Some(entry) = default_project_entry() {
                cmd_run(&entry, &[]);
            } else {
                eprintln!("usage: indra run <file.ind> [args...]");
                process::exit(2);
            }
        }
        "check" => {
            let mut json = false;
            let mut path: Option<String> = None;
            for arg in &args[1..] {
                if arg == "--format=json" {
                    json = true;
                } else {
                    path = Some(arg.clone());
                }
            }
            let Some(path) = path.or_else(default_project_entry) else {
                eprintln!("usage: indra check [--format=json] <file.ind>");
                process::exit(2);
            };
            cmd_check(&path, json);
        }
        "build" => {
            let mut out_path: Option<String> = None;
            let mut path: Option<String> = None;
            let mut i = 1;
            while i < args.len() {
                if args[i] == "-o" {
                    i += 1;
                    out_path = args.get(i).cloned();
                } else {
                    path = Some(args[i].clone());
                }
                i += 1;
            }
            let Some(path) = path.or_else(default_project_entry) else {
                eprintln!("usage: indra build <file.ind> [-o <output>]");
                process::exit(2);
            };
            let exe = out_path.unwrap_or_else(|| "a.out".to_string());
            cmd_build(&path, &exe);
        }
        "fmt" => {
            let mut check_only = false;
            let mut path: Option<String> = None;
            for arg in &args[1..] {
                if arg == "--check" {
                    check_only = true;
                } else {
                    path = Some(arg.clone());
                }
            }
            let target = if let Some(p) = path {
                p
            } else if std::path::Path::new("indra.toml").is_file()
                && std::path::Path::new("src").is_dir()
            {
                "src".to_string()
            } else {
                eprintln!("usage: indra fmt [--check] <file.ind|dir>");
                process::exit(2);
            };
            cmd_fmt(&target, check_only);
        }
        "doc" => {
            if let Some(path) = args.get(1) {
                cmd_doc(path);
            } else if let Some(entry) = default_project_entry() {
                cmd_doc(&entry);
            } else {
                eprintln!("usage: indra doc <file.ind>");
                process::exit(2);
            }
        }
        "repl" => repl::run_stdio(),
        "lsp" => lsp::run_stdio(),
        "dap" => dap::run_stdio(),
        "test" => {
            if let Some(path) = args.get(1) {
                cmd_test(path);
            } else if std::path::Path::new("indra.toml").is_file() {
                cmd_test_project();
            } else {
                eprintln!("usage: indra test <file.ind>");
                process::exit(2);
            }
        }
        other => {
            eprintln!("indra: unknown subcommand `{other}`");
            process::exit(2);
        }
    }
}

fn print_help() {
    println!(
        "IND-RA compiler & toolchain ({})

Usage: indra <command> [args...]

Commands:
  init <name>                  Create a new IND-RA project
  add <name> <path|--git url>  Add a path, git, or registry (@ver) dependency
  fetch                        Fetch dependencies and update indra.lock
  update                       Re-fetch git dependencies and refresh indra.lock
  publish [--registry dir]     Publish package to a local/shared registry index
  clean                        Remove .indra/ cache and a.out binary
  run [file.ind] [args...]     Run via MIR interpreter (defaults to indra.toml entry)
  build [file.ind] [-o out]    Compile to native binary via C11 + clang
  check [--format=json] [file] Typecheck and report diagnostics
  test [file.ind]              Run #[test] functions
  fmt [--check] <file.ind>     Format IND-RA source
  doc [file.ind]               Generate markdown documentation from /// and //@ comments
  repl                         Start interactive REPL
  lsp                          Start Language Server Protocol stdio server
  dap                          Start Debug Adapter Protocol stdio server
  help, --help                 Show this help message
  version, --version           Print version",
        env!("CARGO_PKG_VERSION")
    );
}

fn cmd_run(path: &str, prog_args: &[String]) {
    let program = load_entry(path);
    let mir = match ind_mir::lower(&program) {
        Ok(m) => m,
        Err(e) => {
            eprintln!("error: {e}");
            process::exit(1);
        }
    };
    if let Err(e) = ind_interp::run_mir(&mir, prog_args) {
        if e.is_panic {
            eprintln!("panic: {}", e.message);
            process::exit(101);
        } else {
            eprintln!("error: {}", e.message);
            process::exit(1);
        }
    }
}

fn cmd_check(path: &str, json: bool) {
    let program = match ind_syntax::load_program(std::path::Path::new(path)) {
        Ok(p) => p,
        Err(e) => {
            if json {
                let span = e.span.unwrap_or_else(|| {
                    ind_syntax::Span::new(ind_syntax::Pos::new(1, 1), ind_syntax::Pos::new(1, 1))
                });
                let d = ind_types::Diagnostic::error("E0000", e.message, span);
                println!("{}", d.to_json(&e.file));
            } else if let Some(s) = e.span {
                eprintln!(
                    "{}:{}:{}: error: {}",
                    e.file, s.start.line, s.start.col, e.message
                );
            } else {
                eprintln!("error: {}", e.message);
            }
            process::exit(1);
        }
    };
    let diags = ind_types::check(&program);
    if diags.is_empty() {
        return;
    }
    for d in &diags {
        if json {
            println!("{}", d.to_json(path));
        } else {
            eprintln!(
                "{path}:{}:{}: error[{}]: {}",
                d.span.start.line, d.span.start.col, d.code, d.message
            );
        }
    }
    process::exit(1);
}

fn cmd_build(path: &str, exe: &str) {
    let program = load_entry(path);
    let diags = ind_types::check(&program);
    if !diags.is_empty() {
        for d in &diags {
            eprintln!(
                "{path}:{}:{}: error[{}]: {}",
                d.span.start.line, d.span.start.col, d.code, d.message
            );
        }
        process::exit(1);
    }
    let mir = match ind_mir::lower(&program) {
        Ok(m) => m,
        Err(e) => {
            eprintln!("error: {e}");
            process::exit(1);
        }
    };
    let c_src = match ind_cg_c::emit_c_mir(&mir) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("error: {e}");
            process::exit(1);
        }
    };
    let c_path = env::temp_dir().join(format!("indra_build_{}.c", process::id()));
    if let Err(e) = fs::write(&c_path, c_src) {
        eprintln!("indra: failed to write temp C file: {e}");
        process::exit(1);
    }
    let mut cc = Command::new("clang");
    cc.arg("-std=c11")
        .arg("-O1")
        .arg(&c_path)
        .arg("-lpthread")
        .arg("-o")
        .arg(exe);
    if let Ok(extra) = env::var("INDRA_CC_FLAGS") {
        for flag in extra.split_whitespace() {
            cc.arg(flag);
        }
    }
    let output = cc.output();
    let _ = fs::remove_file(&c_path);
    match output {
        Ok(o) if o.status.success() => {}
        Ok(o) => {
            eprintln!("clang failed:\n{}", String::from_utf8_lossy(&o.stderr));
            process::exit(1);
        }
        Err(e) => {
            eprintln!("indra: failed to invoke clang: {e}");
            process::exit(1);
        }
    }
}

fn cmd_fmt(path: &str, check_only: bool) {
    let p = std::path::Path::new(path);
    if p.is_dir() {
        let mut files = Vec::new();
        collect_ind_files(p, &mut files);
        for f in files {
            fmt_single_file(&f.to_string_lossy(), check_only);
        }
    } else {
        fmt_single_file(path, check_only);
    }
}

fn collect_ind_files(dir: &std::path::Path, out: &mut Vec<std::path::PathBuf>) {
    let Ok(rd) = fs::read_dir(dir) else {
        return;
    };
    for entry in rd.flatten() {
        let path = entry.path();
        if path.is_dir() {
            collect_ind_files(&path, out);
        } else if path.extension().and_then(|e| e.to_str()) == Some("ind") {
            out.push(path);
        }
    }
}

fn fmt_single_file(path: &str, check_only: bool) {
    let src = read_source(path);
    let program = parse_source(path, &src);
    let formatted = ind_syntax::format_program(&program);
    if check_only {
        if formatted != src {
            eprintln!("{path}: not formatted");
            process::exit(1);
        }
        return;
    }
    if formatted != src {
        if let Err(e) = fs::write(path, formatted) {
            eprintln!("indra: failed to write `{path}`: {e}");
            process::exit(1);
        }
    }
}

fn cmd_test(path: &str) {
    let (passed, failed) = run_tests_in_file(path);
    println!("{passed} passed; {failed} failed");
    if failed > 0 {
        process::exit(1);
    }
}

fn cmd_test_project() {
    let mut files = Vec::new();
    for dir in ["src", "tests"] {
        let p = std::path::Path::new(dir);
        if p.is_dir() {
            collect_ind_files(p, &mut files);
        }
    }
    let mut total_passed = 0usize;
    let mut total_failed = 0usize;
    for f in files {
        let (p, fl) = run_tests_in_file(&f.to_string_lossy());
        total_passed += p;
        total_failed += fl;
    }
    println!("{total_passed} passed; {total_failed} failed");
    if total_failed > 0 {
        process::exit(1);
    }
}

fn run_tests_in_file(path: &str) -> (usize, usize) {
    let program = load_entry(path);
    let diags = ind_types::check(&program);
    if !diags.is_empty() {
        for d in &diags {
            eprintln!(
                "{path}:{}:{}: error[{}]: {}",
                d.span.start.line, d.span.start.col, d.code, d.message
            );
        }
        process::exit(1);
    }
    let mir = match ind_mir::lower(&program) {
        Ok(m) => m,
        Err(e) => {
            eprintln!("error: {e}");
            process::exit(1);
        }
    };
    let test_names: Vec<String> = program
        .items
        .iter()
        .filter_map(|item| match item {
            ind_syntax::ast::Item::Fn(f) if f.is_test => Some(f.name.clone()),
            _ => None,
        })
        .collect();
    let mut passed = 0usize;
    let mut failed = 0usize;
    for name in &test_names {
        match ind_interp::run_mir_fn(&mir, name, &[]) {
            Ok(()) => {
                println!("test {name} ... ok");
                passed += 1;
            }
            Err(e) => {
                println!("test {name} ... FAILED ({})", e.message);
                failed += 1;
            }
        }
    }
    (passed, failed)
}

fn cmd_doc(path: &str) {
    let src = read_source(path);
    let mut docs: Vec<String> = Vec::new();
    println!("# Documentation for `{path}`\n");
    for line in src.lines() {
        let trimmed = line.trim();
        if let Some(rest) = trimmed.strip_prefix("///") {
            docs.push(rest.trim().to_string());
        } else if let Some(rest) = trimmed.strip_prefix("//@") {
            docs.push(format!("*{}*", rest.trim()));
        } else if trimmed.starts_with("fn ")
            || trimmed.starts_with("struct ")
            || trimmed.starts_with("enum ")
        {
            let sig = trimmed.trim_end_matches('{').trim();
            println!("## `{sig}`\n");
            for d in docs.drain(..) {
                println!("{d}");
            }
            println!();
        } else if !trimmed.is_empty() && !trimmed.starts_with("#[") {
            docs.clear();
        }
    }
}

fn default_project_entry() -> Option<String> {
    let toml_path = std::path::Path::new("indra.toml");
    if toml_path.is_file() {
        if let Ok(src) = fs::read_to_string(toml_path) {
            if let Ok(manifest) = ind_syntax::Manifest::parse(&src) {
                if std::path::Path::new(&manifest.entry).exists() {
                    return Some(manifest.entry);
                }
            }
        }
        if std::path::Path::new("src/main.ind").exists() {
            return Some("src/main.ind".to_string());
        }
    }
    None
}

fn cmd_add(args: &[String]) {
    let Some(raw_name) = args.first() else {
        eprintln!("usage: indra add <name>[@ver] | <name> <path> | <name> --git <url>");
        process::exit(2);
    };
    if let Some((name, ver)) = raw_name.split_once('@') {
        let reg = args
            .windows(2)
            .find(|w| w[0] == "--registry")
            .map(|w| w[1].clone());
        let spec = ind_syntax::manifest::DepSpec::Registry {
            version: ver.to_string(),
            registry: reg,
        };
        if let Err(e) = add_dependency_spec(std::path::Path::new("."), name, spec) {
            eprintln!("indra: {e}");
            process::exit(1);
        }
        println!("added registry dependency `{name}` ({ver})");
        return;
    }
    let name = raw_name;
    if args.get(1).map(String::as_str) == Some("--git") {
        let Some(url) = args.get(2) else {
            eprintln!("usage: indra add <name> --git <url> [--branch <b> | --tag <t> | --rev <r>]");
            process::exit(2);
        };
        let mut branch = None;
        let mut tag = None;
        let mut rev = None;
        let mut version = None;
        let mut i = 3;
        while i < args.len() {
            match args[i].as_str() {
                "--branch" => {
                    i += 1;
                    branch = args.get(i).cloned();
                }
                "--tag" => {
                    i += 1;
                    tag = args.get(i).cloned();
                }
                "--rev" => {
                    i += 1;
                    rev = args.get(i).cloned();
                }
                "--version" => {
                    i += 1;
                    version = args.get(i).cloned();
                }
                other => {
                    eprintln!("indra add: unknown option `{other}`");
                    process::exit(2);
                }
            }
            i += 1;
        }
        let spec = ind_syntax::manifest::DepSpec::Git {
            url: url.clone(),
            branch,
            tag,
            rev,
            version,
        };
        if let Err(e) = add_dependency_spec(std::path::Path::new("."), name, spec) {
            eprintln!("indra: {e}");
            process::exit(1);
        }
        println!("added git dependency `{name}` -> `{url}`");
        return;
    }
    let Some(dep_path) = args.get(1) else {
        eprintln!("usage: indra add <name> <path>");
        process::exit(2);
    };
    if let Err(e) = add_dependency(std::path::Path::new("."), name, dep_path) {
        eprintln!("indra: {e}");
        process::exit(1);
    }
    println!("added dependency `{name}` -> `{dep_path}`");
}

fn cmd_fetch() {
    let project_dir = std::path::Path::new(".");
    let toml_path = project_dir.join("indra.toml");
    let src = match fs::read_to_string(&toml_path) {
        Ok(s) => s,
        Err(e) => {
            eprintln!("indra: failed to read `indra.toml`: {e}");
            process::exit(1);
        }
    };
    let manifest = match ind_syntax::Manifest::parse(&src) {
        Ok(m) => m,
        Err(e) => {
            eprintln!("indra: {e}");
            process::exit(1);
        }
    };
    match manifest.fetch_all(project_dir) {
        Ok(deps) => {
            for (name, root) in deps {
                println!("fetched `{name}` -> {}", root.display());
            }
        }
        Err(e) => {
            eprintln!("indra: {e}");
            process::exit(1);
        }
    }
}

fn cmd_update() {
    let project_dir = std::path::Path::new(".");
    let _ = fs::remove_file(project_dir.join("indra.lock"));
    let _ = fs::remove_dir_all(project_dir.join(".indra").join("deps"));
    cmd_fetch();
}

fn cmd_publish(args: &[String]) {
    let reg_arg = args
        .windows(2)
        .find(|w| w[0] == "--registry")
        .map(|w| w[1].as_str());
    match publish_package(std::path::Path::new("."), reg_arg) {
        Ok((name, ver, idx_path)) => {
            println!("published `{name}` {ver} -> {}", idx_path.display());
        }
        Err(e) => {
            eprintln!("indra: {e}");
            process::exit(1);
        }
    }
}

fn publish_package(
    project_dir: &std::path::Path,
    explicit_registry: Option<&str>,
) -> Result<(String, String, std::path::PathBuf), String> {
    let toml_path = project_dir.join("indra.toml");
    let src = fs::read_to_string(&toml_path)
        .map_err(|e| format!("failed to read `{}`: {e}", toml_path.display()))?;
    let manifest = ind_syntax::Manifest::parse(&src)?;
    if manifest.name.is_empty() {
        return Err("indra.toml missing `[package] name`".to_string());
    }
    let _ = ind_syntax::manifest::SemVer::parse(&manifest.version)?;
    let reg_dir = ind_syntax::manifest::resolve_registry_dir(explicit_registry)?;
    fs::create_dir_all(&reg_dir)
        .map_err(|e| format!("failed to create registry `{}`: {e}", reg_dir.display()))?;
    let canon_proj = fs::canonicalize(project_dir)
        .map_err(|e| format!("failed to canonicalize project dir: {e}"))?;
    let index_path = reg_dir.join(format!("{}.toml", manifest.name));
    let mut index = if index_path.is_file() {
        let idx_src = fs::read_to_string(&index_path).unwrap_or_default();
        ind_syntax::manifest::RegistryIndex::parse(&idx_src).unwrap_or_default()
    } else {
        ind_syntax::manifest::RegistryIndex::default()
    };
    index.releases.retain(|r| r.version != manifest.version);
    index.releases.push(ind_syntax::manifest::RegistryRelease {
        version: manifest.version.clone(),
        path: Some(canon_proj.display().to_string()),
        git: None,
        tag: None,
        rev: None,
    });
    fs::write(&index_path, index.to_toml())
        .map_err(|e| format!("failed to write `{}`: {e}", index_path.display()))?;
    Ok((manifest.name, manifest.version, index_path))
}

fn cmd_clean() {
    let project_dir = std::path::Path::new(".");
    if project_dir.join(".indra").exists() {
        let _ = fs::remove_dir_all(project_dir.join(".indra"));
        println!("removed .indra/");
    }
    if project_dir.join("a.out").exists() {
        let _ = fs::remove_file(project_dir.join("a.out"));
        println!("removed a.out");
    }
}

fn add_dependency(project_dir: &std::path::Path, name: &str, dep_path: &str) -> Result<(), String> {
    let resolved = if std::path::Path::new(dep_path).is_absolute() {
        std::path::PathBuf::from(dep_path)
    } else {
        project_dir.join(dep_path)
    };
    if !resolved.exists() {
        return Err(format!("dependency path `{dep_path}` does not exist"));
    }
    add_dependency_spec(
        project_dir,
        name,
        ind_syntax::manifest::DepSpec::Path(std::path::PathBuf::from(dep_path)),
    )
}

fn add_dependency_spec(
    project_dir: &std::path::Path,
    name: &str,
    spec: ind_syntax::manifest::DepSpec,
) -> Result<(), String> {
    let toml_path = project_dir.join("indra.toml");
    let src = fs::read_to_string(&toml_path)
        .map_err(|e| format!("failed to read `{}`: {e}", toml_path.display()))?;
    let mut manifest = ind_syntax::Manifest::parse(&src)?;
    manifest.dependencies.insert(name.to_string(), spec);
    fs::write(&toml_path, manifest.to_toml())
        .map_err(|e| format!("failed to write `{}`: {e}", toml_path.display()))?;
    Ok(())
}

fn cmd_init(name: &str) {
    if let Err(e) = init_project(std::path::Path::new(name), name) {
        eprintln!("indra: {e}");
        process::exit(1);
    }
    println!("created IND-RA project `{name}`");
}

fn init_project(root: &std::path::Path, name: &str) -> Result<(), String> {
    if root.exists() {
        return Err(format!("directory `{}` already exists", root.display()));
    }
    let src_dir = root.join("src");
    fs::create_dir_all(&src_dir)
        .map_err(|e| format!("failed to create `{}`: {e}", src_dir.display()))?;

    let toml =
        format!("[package]\nname = \"{name}\"\nversion = \"0.1.0\"\nentry = \"src/main.ind\"\n");
    fs::write(root.join("indra.toml"), toml)
        .map_err(|e| format!("failed to write indra.toml: {e}"))?;

    let main_ind = "fn greet(who: String): String {\n    \"hello, {who}\"\n}\n\n#[test]\nfn test_greet() {\n    assert(greet(\"IND-RA\") == \"hello, IND-RA\")\n}\n\nfn main() {\n    \"IND-RA\" |> greet |> print\n}\n";
    fs::write(src_dir.join("main.ind"), main_ind)
        .map_err(|e| format!("failed to write src/main.ind: {e}"))?;

    fs::write(root.join(".gitignore"), "a.out\ntarget/\n.indra/\n")
        .map_err(|e| format!("failed to write .gitignore: {e}"))?;
    Ok(())
}

fn load_entry(path: &str) -> ind_syntax::Program {
    match ind_syntax::load_program(std::path::Path::new(path)) {
        Ok(p) => p,
        Err(e) => {
            if let Some(s) = e.span {
                eprintln!(
                    "{}:{}:{}: error: {}",
                    e.file, s.start.line, s.start.col, e.message
                );
            } else {
                eprintln!("error: {}", e.message);
            }
            process::exit(1);
        }
    }
}

fn read_source(path: &str) -> String {
    match fs::read_to_string(path) {
        Ok(s) => s,
        Err(e) => {
            eprintln!("indra: failed to read `{path}`: {e}");
            process::exit(1);
        }
    }
}

fn parse_source(path: &str, src: &str) -> ind_syntax::Program {
    match ind_syntax::parse(src) {
        Ok(p) => p,
        Err(e) => {
            eprintln!(
                "{path}:{}:{}: error: {}",
                e.span.start.line, e.span.start.col, e.message
            );
            process::exit(1);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{add_dependency, add_dependency_spec, init_project};
    use std::fs;

    #[test]
    fn git_dependencies_fetch_lock_and_run() {
        let root = std::env::temp_dir().join(format!("indra_git_pkg_test_{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let remote_src = root.join("remote_src");
        let app_dir = root.join("app");

        init_project(&remote_src, "greeter").expect("init greeter");
        fs::write(
            remote_src.join("src/lib.ind"),
            "fn hello_pkg(who: String): String {\n    \"hi, {who}!\"\n}\n",
        )
        .expect("write lib.ind");
        let git_init = std::process::Command::new("git")
            .arg("init")
            .current_dir(&remote_src)
            .output()
            .expect("git init");
        assert!(git_init.status.success());
        let git_add = std::process::Command::new("git")
            .args(["add", "."])
            .current_dir(&remote_src)
            .output()
            .expect("git add");
        assert!(git_add.status.success());
        let git_commit = std::process::Command::new("git")
            .args([
                "-c",
                "user.name=Test",
                "-c",
                "user.email=test@example.com",
                "commit",
                "-m",
                "init",
            ])
            .current_dir(&remote_src)
            .output()
            .expect("git commit");
        assert!(git_commit.status.success());

        init_project(&app_dir, "app").expect("init app");
        add_dependency_spec(
            &app_dir,
            "greeter",
            ind_syntax::manifest::DepSpec::Git {
                url: remote_src.display().to_string(),
                branch: None,
                tag: None,
                rev: None,
                version: Some("^0.1.0".to_string()),
            },
        )
        .expect("add git dep");
        fs::write(
            app_dir.join("src/main.ind"),
            "import \"greeter\"\n\nfn main() {\n    print(hello_pkg(\"IND-RA\"))\n}\n",
        )
        .expect("write app main.ind");

        let bin = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/debug/indra");
        let run_out = std::process::Command::new(&bin)
            .arg("run")
            .current_dir(&app_dir)
            .output()
            .expect("indra run");
        assert!(
            run_out.status.success(),
            "indra run failed: {}",
            String::from_utf8_lossy(&run_out.stderr)
        );
        assert_eq!(
            String::from_utf8_lossy(&run_out.stdout).trim(),
            "hi, IND-RA!"
        );
        assert!(app_dir.join("indra.lock").is_file());
        let lock = ind_syntax::manifest::Lockfile::load(&app_dir.join("indra.lock"));
        assert!(lock.get_rev("greeter").is_some());

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn package_dependencies_resolve_in_run_and_build() {
        let root = std::env::temp_dir().join(format!("indra_pkg_test_{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let lib_dir = root.join("mathlib");
        let app_dir = root.join("app");

        init_project(&lib_dir, "mathlib").expect("init mathlib");
        fs::write(
            lib_dir.join("src/lib.ind"),
            "fn triple(x: Int): Int {\n    x * 3\n}\n",
        )
        .expect("write lib.ind");
        fs::write(
            lib_dir.join("src/extra.ind"),
            "fn add_one(x: Int): Int {\n    x + 1\n}\n",
        )
        .expect("write extra.ind");

        init_project(&app_dir, "app").expect("init app");
        add_dependency(&app_dir, "mathlib", "../mathlib").expect("add dependency");
        fs::write(
            app_dir.join("src/main.ind"),
            "import \"mathlib\"\nimport \"mathlib/extra\"\n\nfn main() {\n    print(add_one(triple(7)))\n}\n",
        )
        .expect("write app main.ind");

        let bin = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/debug/indra");
        let run_out = std::process::Command::new(&bin)
            .arg("run")
            .current_dir(&app_dir)
            .output()
            .expect("indra run");
        assert!(
            run_out.status.success(),
            "indra run failed: {}",
            String::from_utf8_lossy(&run_out.stderr)
        );
        assert_eq!(String::from_utf8_lossy(&run_out.stdout).trim(), "22");

        let exe = root.join("app_bin");
        let build_out = std::process::Command::new(&bin)
            .arg("build")
            .arg("-o")
            .arg(&exe)
            .current_dir(&app_dir)
            .output()
            .expect("indra build");
        assert!(
            build_out.status.success(),
            "indra build failed: {}",
            String::from_utf8_lossy(&build_out.stderr)
        );
        let native_out = std::process::Command::new(&exe)
            .output()
            .expect("run native");
        assert!(native_out.status.success());
        assert_eq!(String::from_utf8_lossy(&native_out.stdout).trim(), "22");

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn publish_and_install_from_registry() {
        let root = std::env::temp_dir().join(format!("indra_reg_test_{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let reg_dir = root.join("registry");
        let lib_dir = root.join("strutils");
        let app_dir = root.join("app");

        init_project(&lib_dir, "strutils").expect("init strutils");
        fs::write(
            lib_dir.join("src/lib.ind"),
            "fn shout(s: String): String {\n    s.to_upper()\n}\n",
        )
        .expect("write lib.ind");
        super::publish_package(&lib_dir, Some(&reg_dir.to_string_lossy())).expect("publish");

        init_project(&app_dir, "app").expect("init app");
        add_dependency_spec(
            &app_dir,
            "strutils",
            ind_syntax::manifest::DepSpec::Registry {
                version: "^0.1.0".to_string(),
                registry: Some(reg_dir.to_string_lossy().to_string()),
            },
        )
        .expect("add registry dep");
        fs::write(
            app_dir.join("src/main.ind"),
            "import \"strutils\"\n\nfn main() {\n    print(shout(\"indra\"))\n}\n",
        )
        .expect("write app main.ind");

        let bin = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/debug/indra");
        let run_out = std::process::Command::new(&bin)
            .arg("run")
            .current_dir(&app_dir)
            .output()
            .expect("indra run");
        assert!(
            run_out.status.success(),
            "indra run failed: {}",
            String::from_utf8_lossy(&run_out.stderr)
        );
        assert_eq!(String::from_utf8_lossy(&run_out.stdout).trim(), "INDRA");

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn publish_and_use_http_package() {
        let manifest_dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
        let http_pkg = manifest_dir.join("../../packages/http");
        let bin = manifest_dir.join("../../target/debug/indra");

        let test_out = std::process::Command::new(&bin)
            .arg("test")
            .current_dir(&http_pkg)
            .output()
            .expect("indra test packages/http");
        assert!(
            test_out.status.success(),
            "indra test packages/http failed: {}\n{}",
            String::from_utf8_lossy(&test_out.stdout),
            String::from_utf8_lossy(&test_out.stderr)
        );

        let root = std::env::temp_dir().join(format!("indra_http_reg_test_{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let reg_dir = root.join("registry");
        let app_dir = root.join("app");

        super::publish_package(&http_pkg, Some(&reg_dir.to_string_lossy())).expect("publish http");
        init_project(&app_dir, "http_app").expect("init http_app");
        add_dependency_spec(
            &app_dir,
            "http",
            ind_syntax::manifest::DepSpec::Registry {
                version: "^0.1.0".to_string(),
                registry: Some(reg_dir.to_string_lossy().to_string()),
            },
        )
        .expect("add http dep");
        fs::write(
            app_dir.join("src/main.ind"),
            "import \"http\"\n\nfn main() {\n    let raw_req = format_request(\"GET\", \"localhost\", \"/ping\", \"\")\n    match parse_request(raw_req) {\n        Ok(req) => {\n            let resp = if req.path == \"/ping\" { http_ok(\"ok\") } else { http_not_found(\"no\") }\n            let raw_resp = format_response(resp)\n            match parse_response(raw_resp) {\n                Ok(r) => print(\"{r.status}:{r.body}\"),\n                Err(e) => print(e),\n            }\n        }\n        Err(e) => print(e),\n    }\n}\n",
        )
        .expect("write http_app main.ind");

        let run_out = std::process::Command::new(&bin)
            .arg("run")
            .current_dir(&app_dir)
            .output()
            .expect("indra run http_app");
        assert!(
            run_out.status.success(),
            "indra run http_app failed: {}",
            String::from_utf8_lossy(&run_out.stderr)
        );
        assert_eq!(String::from_utf8_lossy(&run_out.stdout).trim(), "200:ok");

        let exe = root.join("http_app_bin");
        let build_out = std::process::Command::new(&bin)
            .arg("build")
            .arg("-o")
            .arg(&exe)
            .current_dir(&app_dir)
            .output()
            .expect("indra build http_app");
        assert!(
            build_out.status.success(),
            "indra build http_app failed: {}",
            String::from_utf8_lossy(&build_out.stderr)
        );
        let bin_out = std::process::Command::new(&exe)
            .output()
            .expect("run http_app_bin");
        assert!(bin_out.status.success());
        assert_eq!(String::from_utf8_lossy(&bin_out.stdout).trim(), "200:ok");

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn fmt_formats_directory_recursively() {
        let dir = std::env::temp_dir().join(format!("indra_fmt_dir_test_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("sub")).expect("mkdir");
        let f1 = dir.join("a.ind");
        let f2 = dir.join("sub/b.ind");
        fs::write(&f1, "fn main(){\nprint(1)\n}\n").expect("write a");
        fs::write(&f2, "fn foo():Int{\n42\n}\n").expect("write b");

        super::cmd_fmt(&dir.to_string_lossy(), false);
        super::cmd_fmt(&dir.to_string_lossy(), true);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn init_creates_valid_project_layout() {
        let dir = std::env::temp_dir().join(format!("indra_init_test_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        init_project(&dir, "demo").expect("init_project");
        assert!(dir.join("indra.toml").exists());
        assert!(dir.join(".gitignore").exists());
        let main_src = fs::read_to_string(dir.join("src/main.ind")).expect("read main.ind");
        let prog = ind_syntax::parse(&main_src).expect("parse main.ind");
        assert!(ind_types::check(&prog).is_empty());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn all_proposed_tests_pass_run_and_build() {
        let bin = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/debug/indra");
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/proposed");
        let mut count = 0usize;
        for entry in fs::read_dir(&dir).expect("read proposed dir") {
            let path = entry.expect("entry").path();
            if path.extension().and_then(|e| e.to_str()) != Some("ind") {
                continue;
            }
            let out_path = path.with_extension("out");
            if !out_path.exists() {
                continue;
            }
            let want = fs::read_to_string(&out_path).expect("read .out");
            let run_out = std::process::Command::new(&bin)
                .arg("run")
                .arg(&path)
                .output()
                .expect("run indra");
            assert!(
                run_out.status.success(),
                "indra run failed on {}: {}",
                path.display(),
                String::from_utf8_lossy(&run_out.stderr)
            );
            assert_eq!(
                String::from_utf8_lossy(&run_out.stdout).trim_end(),
                want.trim_end(),
                "run stdout mismatch on {}",
                path.display()
            );

            let exe = std::env::temp_dir().join(format!(
                "indra_prop_{}_{}",
                std::process::id(),
                path.file_stem().unwrap().to_string_lossy()
            ));
            let build_out = std::process::Command::new(&bin)
                .arg("build")
                .arg(&path)
                .arg("-o")
                .arg(&exe)
                .output()
                .expect("build indra");
            assert!(
                build_out.status.success(),
                "indra build failed on {}: {}",
                path.display(),
                String::from_utf8_lossy(&build_out.stderr)
            );
            let native_out = std::process::Command::new(&exe)
                .output()
                .expect("run native");
            let _ = fs::remove_file(&exe);
            assert!(native_out.status.success());
            assert_eq!(
                String::from_utf8_lossy(&native_out.stdout).trim_end(),
                want.trim_end(),
                "native stdout mismatch on {}",
                path.display()
            );
            count += 1;
        }
        assert!(count >= 10, "expected >= 10 proposed tests, ran {count}");
    }

    #[test]
    fn vscode_extension_files_are_valid() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../editors/vscode");
        let pkg = fs::read_to_string(root.join("package.json")).expect("package.json");
        let lang_cfg =
            fs::read_to_string(root.join("language-configuration.json")).expect("lang cfg");
        let grammar =
            fs::read_to_string(root.join("syntaxes/indra.tmLanguage.json")).expect("tmLanguage");
        let ext_js = fs::read_to_string(root.join("extension.js")).expect("extension.js");

        assert!(pkg.contains("\"id\": \"indra\""));
        assert!(pkg.contains("\"type\": \"indra\""));
        assert!(pkg.contains("\"indra.runTest\""));
        assert!(pkg.contains("\"indra.runMain\""));
        assert!(lang_cfg.contains("\"lineComment\": \"//\""));
        assert!(grammar.contains("\"scopeName\": \"source.indra\""));
        assert!(ext_js.contains("[\"lsp\"]"));
        assert!(ext_js.contains("[\"dap\"]"));
    }
}

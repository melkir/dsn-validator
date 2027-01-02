use std::{
    io::Write,
    process::{Command, Output, Stdio},
};

fn run(args: &[&str], input: &[u8]) -> (Option<i32>, String, String) {
    let mut child = Command::new(env!("CARGO_BIN_EXE_dsn"))
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child.stdin.take().unwrap().write_all(input).unwrap();
    let Output { status, stdout, stderr } = child.wait_with_output().unwrap();
    let text = |bytes| String::from_utf8(bytes).unwrap();
    (status.code(), text(stdout), text(stderr))
}

#[test]
fn exit_codes_separate_errors_from_unchecked_files() {
    for (args, expected) in [
        (&["check", "tests/cases/valid.dsn"][..], 0),
        (&["check", "tests/cases/valid.dsn", "tests/cases/invalid.dsn"], 1),
        (&["check", "missing.dsn", "tests/cases/invalid.dsn"], 2),
        (&["check", "--json", "tests/cases/valid.dsn", "tests/cases/invalid.dsn"], 1),
        (&["check", "--fix"], 2),
        (&["check", "--fix", "-"], 2),
        (&["check", "--dry-run", "tests/cases/valid.dsn"], 2),
        (&["check", "--fix", "--dry-run", "--json", "tests/cases/valid.dsn"], 2),
        (&["edit", "tests/cases/valid.dsn", "--dry-run"], 2),
        (&["check", "--fix", "missing.dsn"], 2),
        (&["show", "tests/cases/valid.dsn", "2-3"], 0),
        (&["show", "tests/cases/valid.dsn", "99"], 2),
        (&["show", "tests/cases/valid.dsn", "S10.G00.02.004"], 0),
        (&["show", "tests/cases/valid.dsn", "S99.G00.02.004"], 2),
        (&["edit", "tests/cases/valid.dsn", "--set", "S99.G00.02.004=1"], 2),
        (&["edit", "tests/cases/valid.dsn", "--set", "2-3=1"], 2),
        (&["edit", "tests/cases/valid.dsn"], 2),
        (&["edit", "-", "--delete", "2"], 2),
        (&["edit", "tests/cases/valid.dsn", "--set", "99=1"], 2),
        (&["edit", "tests/cases/valid.dsn", "--delete", "3-2"], 2),
        (&["edit", "tests/cases/valid.dsn", "--move", "3-5:4"], 2),
        (&["describe", "S21.G00.30.001", "--fix"], 2),
        (&["check", "--json"], 2),
        (&["tests/cases/valid.dsn"], 2),
        (&["describe", "S21.G00.30.001"], 0),
        (&["describe", "S99.G00.30.001"], 2),
        (&["setup"], 2),
        (&["--help"], 0),
        (&["--version"], 0),
    ] {
        let (code, _, errors) = run(args, b"");
        assert_eq!(code, Some(expected), "{args:?}");
        assert_eq!(errors.is_empty(), expected != 2, "{args:?} {errors}");
    }
}

#[test]
fn text_points_to_the_line() {
    let (_, text, _) = run(&["check", "tests/cases/invalid.dsn"], b"");
    assert!(
        text.starts_with(
            "tests/cases/invalid.dsn:7: erreur S10.G00.00.008/CCH-11 (Type de l'envoi)\n  Un envoi"
        ),
        "{text}"
    );
    assert!(!text.contains("avertissement"), "{text}");
    let (_, text, _) = run(&["check", "tests/cases/valid.dsn"], b"");
    assert!(text.starts_with("tests/cases/valid.dsn : aucune erreur trouvée ("), "{text}");
}

#[test]
fn text_groups_errors_and_suggests_corrections() {
    let input = std::fs::read_to_string("tests/cases/valid.dsn").unwrap();
    let input = input
        .replace("P26V01", "P27V01")
        .replace("S10.G00.01.003,'TEST'", "S10.G00.01.003,'TEST '")
        .replace("S10.G00.02.002,'TEST'", "S10.G00.02.002,'TEST'\nS21.G00.06.003,'6201Z'");
    let (_, text, _) = run(&["check", "-"], input.as_bytes());
    assert!(text.contains("Correction automatique possible avec --fix"), "{text}");
    let removed =
        "S21.G00.06.003\n  La rubrique n'existe pas dans la norme.\n  1 autre fois, ligne ";
    assert_eq!(text.matches("CV10 S21.G00.06.003").count(), 1, "{text}");
    assert!(text.contains(removed), "{text}");
    assert!(text.contains("n'existe que dans la norme P26V01"), "{text}");
}

#[test]
fn text_puts_warnings_last() {
    let (_, text, _) = run(&["check", "tests/cases/2027/attachment-period.dsn"], b"");
    let last_error = text.rfind(": erreur ").unwrap();
    assert!(text.find(": avertissement ").unwrap() > last_error, "{text}");
}

#[test]
fn json_prints_one_report_per_file() {
    let input = std::fs::read_to_string("tests/cases/valid.dsn").unwrap();
    let input = input.replace("P26V01", "P25V01");
    let (code, text, _) = run(&["check", "--json", "-", "tests/cases/valid.dsn"], input.as_bytes());
    let outcomes: Vec<_> = text
        .lines()
        .map(|line| serde_json::from_str::<serde_json::Value>(line).unwrap()["outcome"].clone())
        .collect();
    assert_eq!(code, Some(3));
    assert_eq!(outcomes, ["not_checked", "no_errors"]);
}

#[test]
fn each_file_follows_the_norm_that_it_names() {
    let files = ["tests/cases/valid.dsn", "tests/cases/2027/rights-ok.dsn"];
    let (_, text, _) = run(&[&["check", "--json"], &files[..]].concat(), b"");
    let reports = text.lines().map(|line| serde_json::from_str::<serde_json::Value>(line).unwrap());
    let norms: Vec<_> = reports.map(|report| report["norm"].clone()).collect();
    assert_eq!(norms, ["P26V01", "P27V01"]);
}

/// The norms are in the program: it needs no other file.
#[test]
fn both_norms_work_without_any_file() {
    let folder = tempfile::tempdir().unwrap();
    for (name, input, norm) in [
        ("valid.dsn", &include_bytes!("cases/valid.dsn")[..], "P26V01"),
        ("rights-ok.dsn", &include_bytes!("cases/2027/rights-ok.dsn")[..], "P27V01"),
    ] {
        std::fs::write(folder.path().join(name), input).unwrap();
        let output = Command::new(env!("CARGO_BIN_EXE_dsn"))
            .args(["check", "--json", name])
            .current_dir(folder.path())
            .env_clear()
            .output()
            .unwrap();
        let report: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
        assert_eq!(report["norm"], norm);
    }
}

#[test]
fn fix_corrects_the_file_and_reports_what_is_left() {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("in.dsn");
    let file = path.to_str().unwrap();
    let valid = std::fs::read_to_string("tests/cases/valid.dsn").unwrap();
    let broken = valid.replace("90.001,'39'", "90.001,'12'");
    std::fs::write(&path, &broken).unwrap();
    let (code, text, _) = run(&["check", file], b"");
    assert_eq!(code, Some(1));
    assert!(text.contains("possible avec --fix"), "{text}");
    assert_eq!(std::fs::read_to_string(&path).unwrap(), broken);

    let (code, text, _) = run(&["check", file, "--fix"], b"");
    assert_eq!(code, Some(0));
    assert!(text.contains("1 ligne corrigée"), "{text}");
    assert!(text.contains("- S90.G00.90.001,'12'\n  + S90.G00.90.001,'39'"), "{text}");
    assert_eq!(std::fs::read_to_string(&path).unwrap(), valid);

    // Contradicting lines need a choice, so they stay as they are.
    let linked = std::fs::read_to_string("tests/cases/linked-contract.dsn").unwrap();
    std::fs::write(&path, &linked).unwrap();
    let (code, text, _) = run(&["check", "--fix", "--json", file], b"");
    let report: serde_json::Value = serde_json::from_str(&text).unwrap();
    assert_eq!((code, report["diagnostics"].as_array().unwrap().len()), (Some(1), 4));
    assert_eq!(std::fs::read_to_string(&path).unwrap(), linked);
    assert_eq!(std::fs::read_dir(folder.path()).unwrap().count(), 1);
}

/// The lines of a file in Latin-1, as text.
fn lines(path: &std::path::Path) -> Vec<String> {
    let text: String = std::fs::read(path).unwrap().into_iter().map(char::from).collect();
    text.lines().map(Into::into).collect()
}

#[test]
fn edit_changes_only_the_named_lines_and_keeps_accents() {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("in.dsn");
    let file = path.to_str().unwrap();
    let valid = std::fs::read_to_string("tests/cases/linked-contract.dsn").unwrap();
    let name = valid.lines().position(|line| line.starts_with("S21.G00.30.002")).unwrap() + 1;
    std::fs::write(&path, &valid).unwrap();

    let (_, text, errors) = run(&["edit", file, "--set", &format!("{name}=LEFÈVRE")], b"");
    assert!(text.contains("+ S21.G00.30.002,'LEFÈVRE'"), "{text}{errors}");
    assert!(std::fs::read(&path).unwrap().windows(3).any(|bytes| bytes == b"F\xc8V"));
    let (_, text, _) = run(&["show", file, &name.to_string()], b"");
    assert_eq!(text, format!("{name:>5}  S21.G00.30.002,'LEFÈVRE'  (Nom de famille)\n"));

    // Numbers are those of the file before the command, for every option.
    let before = lines(&path);
    let contract = before.iter().position(|line| line.starts_with("S21.G00.40.009")).unwrap() + 1;
    let set = format!("{contract}=00001");
    let (first, last) = (name + 1, name + 2);
    let moved = format!("{first}-{last}:{}", contract + 1);
    let (code, text, _) =
        run(&["edit", file, "--delete", "2", "--move", &moved, "--set", &set], b"");
    let mut expected = before;
    expected[contract - 1] = "S21.G00.40.009,'00001'".into();
    let block: Vec<_> = expected.drain(first - 1..last).collect();
    expected.splice(contract - 1..contract - 1, block);
    expected.remove(1);
    let total = expected.iter().position(|line| line.starts_with("S90.G00.90.001")).unwrap();
    expected[total] = format!("S90.G00.90.001,'{}'", expected.len());
    assert_eq!(lines(&path), expected, "{text}");
    assert_eq!(code, Some(1));
}

#[test]
fn a_field_names_its_line_only_if_it_occurs_once() {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("in.dsn");
    let file = path.to_str().unwrap();
    std::fs::copy("tests/cases/linked-contract.dsn", &path).unwrap();
    let before = lines(&path);
    let pay = "S21.G00.51.010";
    let numbered = (1..).zip(&before).filter(|(_, line)| line.starts_with(pay));
    let found: Vec<String> = numbered.map(|(number, _): (usize, _)| number.to_string()).collect();
    assert!(found.len() > 1);
    let (code, text, _) = run(&["show", file, pay], b"");
    let shown: Vec<_> = text.lines().map(|line| line.split_whitespace().next().unwrap()).collect();
    assert_eq!((code, shown), (Some(0), found.iter().map(String::as_str).collect()));

    let (code, _, errors) = run(&["edit", file, "--set", &format!("{pay}=00002")], b"");
    assert_eq!(code, Some(2));
    assert!(errors.contains(&found.join(", ")), "{errors}");
    assert_eq!(lines(&path), before);

    let (code, text, _) = run(&["edit", file, "--set", "S21.G00.40.009=00001"], b"");
    assert_eq!(code, Some(0), "{text}");
    assert!(text.contains("+ S21.G00.40.009,'00001'"), "{text}");
}

#[test]
fn a_folder_stands_for_its_declarations() {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().to_str().unwrap();
    assert_eq!(run(&["check", path], b"").0, Some(2));
    std::fs::create_dir(folder.path().join("juin")).unwrap();
    for (name, from) in [("a.dsn", "valid"), ("juin/b.DSN", "invalid"), ("c.txt", "invalid")] {
        std::fs::copy(format!("tests/cases/{from}.dsn"), folder.path().join(name)).unwrap();
    }
    let (code, text, _) = run(&["check", "--json", path], b"");
    let files = text.lines().map(|line| {
        let row: serde_json::Value = serde_json::from_str(line).unwrap();
        row["file"].as_str().unwrap().to_string()
    });
    assert_eq!(files.collect::<Vec<_>>(), [format!("{path}/a.dsn"), format!("{path}/juin/b.DSN")]);
    assert_eq!(code, Some(1));
}

#[test]
fn files_checked_together_are_reported_in_order() {
    let folder = tempfile::tempdir().unwrap();
    let sample = std::fs::read("tests/sample.dsn").unwrap();
    let paths: Vec<_> = (0..60).map(|n| folder.path().join(format!("{n:02}.dsn"))).collect();
    for (n, path) in paths.iter().enumerate() {
        // The first of each ten is not a declaration, and ends before the others.
        std::fs::write(path, if n % 10 == 0 { b"" } else { sample.as_slice() }).unwrap();
    }
    let missing = folder.path().join("missing.dsn");
    let mut args = vec!["check", "--json"];
    args.extend(paths.iter().map(|path| path.to_str().unwrap()));
    args.insert(20, missing.to_str().unwrap());
    let (code, out, err) = run(&args, b"");
    let files = out.lines().map(|line| {
        let row: serde_json::Value = serde_json::from_str(line).unwrap();
        row["file"].as_str().unwrap().to_string()
    });
    let expected = paths.iter().map(|path| path.to_str().unwrap().to_string());
    assert_eq!(files.collect::<Vec<_>>(), expected.collect::<Vec<_>>());
    assert!(err.contains("missing.dsn"), "{err}");
    assert_eq!(code, Some(2));
}

#[test]
fn an_edit_that_could_damage_the_file_is_refused() {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("a.dsn");
    let file = path.to_str().unwrap();
    let valid = std::fs::read_to_string("tests/cases/valid.dsn").unwrap();
    let accented = valid.replacen("'TEST'", "'ÉTÉ'", 1);
    let unknown = valid.replace("P26V01", "P25V01");
    for (input, args, reason) in [
        (&unknown, ["--delete", "20"], "pas prise en charge"),
        (&(valid.clone() + &valid), ["--delete", "20"], "plusieurs envois"),
        (&accented, ["--set", "S10.G00.02.002=ÉRIC"], "UTF-8"),
        (&valid, ["--delete", "1-9999999999999"], "n'existe pas"),
        (&valid, ["--move", "2-9999999999999:1"], "n'existe pas"),
    ] {
        std::fs::write(&path, input).unwrap();
        let (code, _, error) = run(&[&["edit", file], &args[..]].concat(), b"");
        assert_eq!(code, Some(2), "{error}");
        assert!(error.contains(reason), "{error}");
        assert_eq!(&std::fs::read_to_string(&path).unwrap(), input);
    }
    let (_, text, _) = run(&["check", "-"], accented.as_bytes());
    assert!(text.contains("UTF-8"), "{text}");
    // An edit may correct the norm itself.
    std::fs::write(&path, &unknown).unwrap();
    let (code, text, _) = run(&["edit", file, "--set", "S10.G00.00.006=P26V01"], b"");
    assert_eq!(code, Some(0), "{text}");
}

#[cfg(unix)]
#[test]
fn a_file_is_replaced_whole_or_not_at_all() {
    use std::os::unix::fs::{PermissionsExt, symlink};
    let folder = tempfile::tempdir().unwrap();
    let (path, link) = (folder.path().join("a.dsn"), folder.path().join("link.dsn"));
    std::fs::copy("tests/cases/valid.dsn", &path).unwrap();
    symlink(&path, &link).unwrap();
    let mode = |mode| std::fs::set_permissions(&path, PermissionsExt::from_mode(mode)).unwrap();
    let edit = |value: &str| {
        let set = format!("S10.G00.02.002={value}");
        run(&["edit", link.to_str().unwrap(), "--set", &set], b"").0
    };
    mode(0o640);
    assert_eq!(edit("MARTIN"), Some(0));
    assert!(link.is_symlink());
    assert_eq!(std::fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o640);
    let saved = std::fs::read(&path).unwrap();
    mode(0o440);
    assert_eq!(edit("DURAND"), Some(2));
    assert_eq!(std::fs::read(&path).unwrap(), saved);
    // Nothing else is left behind.
    assert_eq!(std::fs::read_dir(folder.path()).unwrap().count(), 2);
}

#[test]
fn the_version_names_the_releases_of_dsn_val() {
    let (_, text, _) = run(&["--version"], b"");
    for norm in ["(P26V01)", "(P27V01)"] {
        assert!(text.lines().any(|line| line.starts_with("DSN-Val 20") && line.ends_with(norm)));
    }
}

#[test]
fn stale_corrections_leave_the_newer_file_alone() {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("test.dsn");
    std::fs::write(&path, b"new").unwrap();
    let error = dsn_validator::replace_if_unchanged(&path, b"old", b"fixed").unwrap_err();
    assert!(error.to_string().starts_with("le fichier a changé"));
    assert_eq!(std::fs::read(&path).unwrap(), b"new");
}

#[test]
fn a_dry_run_shows_the_changes_without_writing() {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("test.dsn");
    let file = path.to_str().unwrap();
    let sample = std::fs::read("tests/sample.dsn").unwrap();
    for args in [&["check", file, "--fix"][..], &["edit", file, "--delete", "41"]] {
        std::fs::write(&path, &sample).unwrap();
        let (code, shown, _) = run(&[args, &["--dry-run"]].concat(), b"");
        assert!(shown.contains("à corriger, rien n'est écrit"), "{shown}");
        assert_eq!(std::fs::read(&path).unwrap(), sample);
        let (written, text, _) = run(args, b"");
        assert_ne!(std::fs::read(&path).unwrap(), sample);
        // Only the first line differs.
        let rest = |text: &str| text.split_once('\n').unwrap().1.to_string();
        assert_eq!((code, rest(&shown)), (written, rest(&text)));
    }
}

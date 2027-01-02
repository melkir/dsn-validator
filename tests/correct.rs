//! Corrections with the local model. Synthetic values only.
use dsn_validator::{Correction, Diagnostic, Edit, Edition, Norm, Outcome};
use std::{sync::LazyLock, time::Instant};

static NORM: LazyLock<&Norm> = LazyLock::new(|| Norm::get(Edition::P26V01));
const VALID: &str = include_str!("cases/valid.dsn");
const NAME: &str = "S10.G00.01.003";

/// The input is never freed, as the output may be the same bytes.
fn run(input: &str, edits: &[Edit]) -> anyhow::Result<Correction<'static>> {
    let bytes: &[u8] = input.chars().map(|c| u8::try_from(c).unwrap()).collect::<Vec<_>>().leak();
    let correction = NORM.correct(bytes, NORM.check(bytes, 2026), edits, 2026)?;
    assert_report(&correction);
    Ok(correction)
}

fn assert_report(correction: &Correction<'_>) {
    let expected = NORM.check(&correction.output, 2026);
    let actual = &correction.after;
    assert_eq!(actual.outcome, expected.outcome);
    assert_eq!(actual.diagnostics, expected.diagnostics);
    assert_eq!(actual.checked, expected.checked);
    assert_eq!(actual.skipped, expected.skipped);
}

fn text(correction: &Correction<'_>) -> String {
    correction.output.iter().map(|&b| char::from(b)).collect()
}

/// The one-based line and the content of a field in the valid file.
fn find(field: &str) -> (usize, &'static str) {
    let mut lines = VALID.lines().enumerate();
    let (index, line) = lines.find(|(_, line)| line.starts_with(field)).unwrap();
    (index + 1, line)
}

fn codes(findings: &[Diagnostic]) -> Vec<&str> {
    findings.iter().map(|f| f.code.as_str()).collect()
}

fn edits(json: serde_json::Value) -> Vec<Edit> {
    serde_json::from_value(json).unwrap()
}

#[test]
fn a_valid_file_is_returned_unchanged() {
    for input in [VALID.to_string(), VALID.replace('\n', "\r\n"), VALID.trim_end().into()] {
        let correction = run(&input, &[]).unwrap();
        assert_eq!(text(&correction), input);
        assert!(correction.changes.is_empty());
        assert_eq!(correction.after.outcome, Outcome::NoErrors);
    }
}

#[test]
fn spaces_and_totals_are_fixed() {
    let (line, record) = find("S10.G00.02.002");
    let value = record.split_once(",'").unwrap().1.trim_end_matches('\'');
    let input = VALID
        .replace(record, &format!("S10.G00.02.002 , ' {value}  '"))
        .replace("S90.G00.90.001,'39'", "S90.G00.90.001,'12'")
        .replace("S90.G00.90.002,'1'", "S90.G00.90.002,'7'")
        .replace('\n', "\r\n");
    let correction = run(&input, &[]).unwrap();
    assert_eq!(text(&correction), VALID.replace('\n', "\r\n"));
    let lines: Vec<_> = correction.changes.iter().map(|c| c.line).collect();
    assert_eq!(lines, [line, 38, 39]);
    assert!(correction.changes.iter().all(|c| c.reason.is_some()));
    assert_eq!(correction.changes[1].before.as_deref(), Some("S90.G00.90.001,'12'"));
    assert!(correction.introduced.is_empty(), "{:?}", correction.introduced);
    assert_eq!(correction.after.outcome, Outcome::NoErrors);
}

/// The time must follow the size of the file, not its square. It is compared with the time of a
/// check, as computers differ.
#[test]
fn many_lines_are_fixed_quickly() {
    const LINES: usize = 40_000;
    let (line, record) = find("S10.G00.02.002");
    let spaced = record.replace(",'", ", '") + "\n";
    let input = VALID.replace(&format!("{record}\n"), &spaced.repeat(LINES));
    let start = Instant::now();
    NORM.check(input.as_bytes(), 2026);
    let check = start.elapsed();
    let start = Instant::now();
    let correction = run(&input, &[]).unwrap();
    let fix = start.elapsed();
    let fixed = correction.changes.iter().filter(|c| (line..line + LINES).contains(&c.line));
    assert_eq!(fixed.count(), LINES);
    assert!(fix < check * 20, "{fix:?} to fix, {check:?} to check");
}

#[test]
fn a_missing_total_does_not_replace_another_line() {
    for input in
        [VALID.replace("S90.G00.90.002,'1'\n", ""), VALID.replace("S90.G00.90.001,'39'\n", "")]
    {
        let correction = run(&input, &[]).unwrap();
        let fields = |text: &str| {
            text.lines().map(|line| line.split(',').next().unwrap().to_string()).collect::<Vec<_>>()
        };
        assert_eq!(fields(&text(&correction)), fields(&input));
        assert!(correction.introduced.is_empty(), "{:?}", correction.introduced);
        assert_eq!(correction.after.outcome, Outcome::Errors);
    }
}

#[test]
fn ambiguous_values_are_left_alone() {
    let (_, record) = find("S10.G00.02.002");
    for value in ["'   '", "'TE\tST'", "' TE\u{1}ST'"] {
        let input = VALID.replace(record, &format!("S10.G00.02.002,{value}"));
        let correction = run(&input, &[]).unwrap();
        assert_eq!(text(&correction), input);
        assert!(correction.changes.is_empty());
        assert_eq!(correction.after.outcome, Outcome::Errors);
    }
}

#[test]
fn a_space_that_may_stand_for_a_digit_is_kept() {
    let (_, record) = find("S20.G00.05.005");
    let input = VALID.replace(record, "S20.G00.05.005,' 1012026'");
    let correction = run(&input, &[]).unwrap();
    assert_eq!(text(&correction), input);
    assert!(correction.changes.is_empty());
}

#[test]
fn edits_are_placed_and_totals_follow() {
    let (line, record) = find(NAME);
    let input = VALID.replace(&format!("{record}\n"), "");
    // Any line of the block will do.
    let (first, _) = find("S10.G00.01.001");
    let value = record.split_once(",'").unwrap().1.trim_end_matches('\'');
    let insert = edits(serde_json::json!([
        {"action": "insert", "line": first, "field": NAME, "value": value}
    ]));
    let correction = run(&input, &insert).unwrap();
    assert_eq!(text(&correction), VALID);
    assert_eq!(correction.changes.len(), 1);
    assert_eq!((correction.changes[0].line, &correction.changes[0].before), (line, &None));
    assert!(codes(&correction.resolved).contains(&"CST-03"));
    assert!(correction.introduced.is_empty(), "{:?}", correction.introduced);

    let delete = edits(serde_json::json!([{"action": "delete", "line": line, "field": NAME}]));
    let correction = run(VALID, &delete).unwrap();
    assert_eq!(text(&correction), input.replace("'39'", "'38'"));
    assert_eq!(codes(&correction.introduced), ["CST-03"]);
    assert_eq!(correction.after.outcome, Outcome::Errors);
}

#[test]
fn replacing_reports_what_it_breaks() {
    let (line, record) = find("S10.G00.02.004");
    let replace = |value: &str| {
        let edit = serde_json::json!({
            "action": "replace", "line": line, "field": "S10.G00.02.004", "value": value
        });
        run(VALID, &edits(serde_json::json!([edit])))
    };
    let correction = replace("invalide").unwrap();
    assert_eq!(correction.changes[0].before.as_deref(), Some(record));
    assert_eq!(codes(&correction.introduced), ["S10.G00.02.004/CSL-11"]);
    assert_eq!(correction.introduced[0].line, Some(line));
    replace("a@b.fr'\nS10.G00.02.005,'x").unwrap_err();
    replace("€").unwrap_err();
}

#[test]
fn outdated_or_conflicting_edits_are_refused() {
    let (line, _) = find(NAME);
    let replace = serde_json::json!(
        {"action": "replace", "line": line, "field": NAME, "value": "X"});
    for (json, expected) in [
        (
            serde_json::json!([{"action": "delete", "line": line + 1, "field": NAME}]),
            "ne contient pas",
        ),
        (serde_json::json!([{"action": "delete", "line": 0, "field": NAME}]), "n'existe pas"),
        (serde_json::json!([{"action": "delete", "line": 999, "field": NAME}]), "n'existe pas"),
        (serde_json::json!([replace, replace]), "deux fois"),
        (
            serde_json::json!([{"action": "insert", "line": line, "field": NAME, "value": "X"}]),
            "existe déjà",
        ),
        (
            serde_json::json!([{"action": "insert", "line": line, "field": "S99.G00.00.001", "value": "X"}]),
            "norme",
        ),
    ] {
        let error = run(VALID, &edits(json.clone())).unwrap_err().to_string();
        assert!(error.contains(expected), "{json}: {error}");
    }
}

#[test]
fn values_written_differently_are_fixed() {
    const DATE: &str = "S20.G00.05.005";
    const CODE: &str = "S20.G00.05.001";
    const TAX: &str = "S21.G00.50.009";
    const PAY: &str = "S21.G00.50.002";
    let sample = include_str!("sample.dsn");
    let fixed = |input: &str, field: &str| {
        let output = text(&run(input, &[]).unwrap());
        let line = output.lines().find(|line| line.starts_with(field)).unwrap();
        line.split_once(',').unwrap().1.trim_matches('\'').to_string()
    };
    for (field, value, expected) in [
        (DATE, "01/01/2026", "01012026"),
        (DATE, "2026-01-01", "01012026"),
        // Not a date, or not enough to know which one.
        (DATE, "01/13/2026", "01/13/2026"),
        (DATE, "1/1/2026", "1/1/2026"),
        (CODE, "1", "01"),
        (CODE, " 1", " 1"),
        (CODE, "987", "987"),
    ] {
        let input = VALID.replace(find(field).1, &format!("{field},'{value}'"));
        assert_eq!(fixed(&input, field), expected, "{value}");
    }
    // The taxable pay and the tax, which another rule compares with its rate.
    for (field, valid, value, expected) in [
        (TAX, "34,40", "34,40", "34.40"),
        (TAX, "34,40", "34.4", "34.40"),
        (TAX, "34,40", "34", "34"),
        (TAX, "34,40", "1,034", "1,034"),
        // Well written, but wrong: a person must look at it.
        (TAX, "34,40", "1 034,40", "1 034,40"),
        (PAY, "1720.00", "1 720,00", "1720.00"),
        (PAY, "1720.00", "1\u{a0}720,00", "1720.00"),
        (PAY, "1720.00", "17 20,00", "17 20,00"),
    ] {
        let line = |value: &str| format!("{field},'{value}'");
        assert!(sample.contains(&line(valid)));
        let input = sample.replace(&line(valid), &line(value));
        assert_eq!(fixed(&input, field), expected, "{value}");
    }
}

#[test]
fn an_edit_leaves_the_other_lines_alone() {
    let sample = include_str!("sample.dsn");
    let changed = |action: &str, line: usize, field: &str, value: &str| {
        let edit = serde_json::json!([
            {"action": action, "line": line, "field": field, "value": value}
        ]);
        let correction = run(sample, &edits(edit)).unwrap();
        correction.changes.into_iter().map(|c| (c.line, c.after.unwrap())).collect::<Vec<_>>()
    };
    let line = |line: usize, record: &str| (line, record.to_string());
    let unnamed = serde_json::json!([{"action": "replace", "line": 43, "value": "PARIS"}]);
    let correction = run(sample, &edits(unnamed)).unwrap();
    assert_eq!(correction.changes[0].after.as_deref(), Some("S21.G00.30.007,'PARIS'"));
    run(sample, &edits(serde_json::json!([{"action": "insert", "line": 43, "value": "X"}])))
        .unwrap_err();
    // The same value again only fixes how the line is written.
    let place = changed("replace", 43, "S21.G00.30.007", "PARIS");
    assert_eq!(place, [line(43, "S21.G00.30.007,'PARIS'")]);
    let tax = changed("replace", 80, "S21.G00.50.009", "34,40");
    assert_eq!(tax, [line(80, "S21.G00.50.009,'34.40'")]);
    let total = changed("replace", 121, "S90.G00.90.001", "123");
    assert_eq!(total, [line(121, "S90.G00.90.001,'122'")]);
    // One more line makes the total right, as it was one too high.
    let scheme = changed("insert", 50, "S21.G00.40.039", "200");
    assert_eq!(scheme.len(), 1);
}

/// The results that web/index.html shows.
#[test]
fn the_landing_page_shows_real_results() {
    const PAY_LINES: [usize; 4] = [85, 90, 98, 103];
    let input = include_str!("cases/linked-contract.dsn");
    let errors: Vec<_> = {
        let correction = run(input, &[]).unwrap();
        correction.before.diagnostics.iter().map(|found| found.line.unwrap()).collect()
    };
    assert_eq!(errors, [57, 85, 118, 121]);
    let replace = |lines: &[(usize, &str)], value: &str| {
        let list = lines.iter().map(|(line, field)| {
            serde_json::json!({"action": "replace", "line": line, "field": field, "value": value})
        });
        let correction = run(input, &edits(list.collect())).unwrap();
        (correction.resolved.len(), correction.introduced.len())
    };
    let mut others = PAY_LINES.map(|line| (line, "S21.G00.51.010")).to_vec();
    assert_eq!(replace(&others[..1], "00002"), (1, 2));
    others.push((121, "S21.G00.86.005"));
    assert_eq!(replace(&others, "00002"), (4, 0));
    assert_eq!(replace(&[(57, "S21.G00.40.009")], "00001"), (4, 0));

    // The answer of the server example.
    let page = include_str!("../web/index.html");
    let shown = page.split_once("| jq</summary><pre>").unwrap().1.split_once("</pre>").unwrap().0;
    let shown = shown.replace("<span class=\"text\">", "").replace("</span>", "");
    let correction = run(&VALID.replace("90.001,'39'", "90.001,'12'"), &[]).unwrap();
    let report = serde_json::to_value(&correction.before).unwrap();
    assert_eq!(serde_json::from_str::<serde_json::Value>(&shown).unwrap(), report);
}

#[test]
fn a_fix_that_reveals_an_error_does_not_block_the_others() {
    let sample = include_str!("sample.dsn");
    // Written as 02 or 01, these codes enable checks that fail on other lines.
    for (field, code) in [("S10.G00.00.007", "2"), ("S20.G00.05.001", "1")] {
        let culprit = format!("{field},'{code}'");
        let input = sample.replace(&format!("{field},'01'"), &culprit);
        assert_ne!(input, sample);
        let fixed = run(&input, &[]).unwrap();
        let output = text(&fixed);
        assert!(fixed.introduced.is_empty(), "{:?}", fixed.introduced);
        assert!(output.contains(&culprit));
        assert!(output.contains("S90.G00.90.001,'122'"), "{field}");
        assert!(run(&output, &[]).unwrap().changes.is_empty());
        if field == "S10.G00.00.007" {
            assert_eq!(fixed.changes.len(), 3);
            assert!(output.contains("S21.G00.30.007,'PARIS'"));
            assert!(output.contains("S21.G00.50.009,'34.40'"));
        }
    }
}

#[test]
fn totals_follow_an_edit_whose_value_cannot_be_rewritten() {
    let sample = text(&run(include_str!("sample.dsn"), &[]).unwrap());
    let edits = edits(serde_json::json!([
        {"action": "replace", "line": 6, "value": "2"},
        {"action": "delete", "line": 41}
    ]));
    let output = text(&run(&sample, &edits).unwrap());
    assert!(output.contains("S10.G00.00.007,'2'"));
    assert!(output.contains("S90.G00.90.001,'121'"));
}

#[test]
fn mixed_endings_survive_corrections_and_insertions() {
    let mixed = VALID.trim_end().replace('\n', "\r\n").replacen("\r\n", "\n", 1);
    let spaced = mixed.replace("S10.G00.00.002,'TEST'", "S10.G00.00.002,' TEST '");
    let fixed = run(&spaced, &[]).unwrap();
    assert_eq!(text(&fixed), mixed);
    let missing = mixed.replace("S10.G00.00.002,'TEST'\r\n", "");
    let add = edits(serde_json::json!([
        {"action":"insert", "line":1, "field":"S10.G00.00.002", "value":"TEST"}
    ]));
    assert_eq!(text(&run(&missing, &add).unwrap()), mixed);
}

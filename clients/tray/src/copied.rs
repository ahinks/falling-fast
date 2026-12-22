//! Small jobs on what the person copied, done here with no model: "add up
//! what I copied", "tidy the copied JSON", "turn the clipboard into CSV".
//! Only a request that is nothing but that; anything longer goes on to the
//! assistant like every other request.

use serde::de::IgnoredAny;

/// More than this is left to a proper tool.
const MOST: usize = 2_000_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Job {
    Sum,
    Average,
    Count,
    TidyJson,
    Csv,
    Sort,
    Unique,
    Upper,
    Lower,
}

/// What the person hears, and what is on the clipboard afterwards (None: as
/// it was).
#[derive(Debug, PartialEq, Eq)]
pub struct Done {
    pub say: String,
    pub copy: Option<String>,
}

const JOBS: [(Job, &[(&str, &str)]); 9] = [
    (
        Job::Sum,
        &[
            ("add up ", ""),
            ("sum ", ""),
            ("sum up ", ""),
            ("total ", ""),
            ("what is the sum of ", ""),
        ],
    ),
    (
        Job::Average,
        &[("average ", ""), ("average of ", ""), ("what is the average of ", "")],
    ),
    (
        Job::Count,
        &[
            ("count ", ""),
            ("count the words in ", ""),
            ("how many words are in ", ""),
        ],
    ),
    (Job::TidyJson, &[("tidy ", ""), ("tidy up ", ""), ("format ", "")]),
    (
        Job::Csv,
        &[
            ("turn ", " into csv"),
            ("turn ", " into a csv"),
            ("convert ", " to csv"),
            ("make ", " csv"),
        ],
    ),
    (Job::Sort, &[("sort ", ""), ("sort the lines of ", "")]),
    (
        Job::Unique,
        &[("remove duplicates from ", ""), ("remove the duplicates from ", "")],
    ),
    (Job::Upper, &[("make ", " uppercase"), ("make ", " upper case")]),
    (Job::Lower, &[("make ", " lowercase"), ("make ", " lower case")]),
];
const THINGS: [&str; 13] = [
    "what i copied",
    "what i just copied",
    "what's copied",
    "the clipboard",
    "my clipboard",
    "what is on the clipboard",
    "what's on the clipboard",
    "the copied text",
    "the copied numbers",
    "the copied lines",
    "the copied list",
    "the copied table",
    "the copied json",
];

/// The job a request asks for, when it asks for nothing else.
pub fn asked(request: &str) -> Option<Job> {
    let words = request.to_lowercase().replace('\u{2019}', "'");
    let words = words.split_whitespace().collect::<Vec<_>>().join(" ");
    let words = words.trim_end_matches(['.', '!', '?']);
    let words = words.strip_prefix("please ").unwrap_or(words);
    JOBS.iter()
        .find(|(_, ways)| {
            ways.iter().any(|(before, after)| {
                words
                    .strip_prefix(before)
                    .and_then(|rest| rest.strip_suffix(after))
                    .is_some_and(|thing| THINGS.contains(&thing))
            })
        })
        .map(|(job, _)| *job)
}

/// Does `job` on the copied text. Err: why not, in words for the person.
pub fn run(job: Job, text: &str) -> Result<Done, String> {
    if text.trim().is_empty() {
        return Err("I see no text on the clipboard. Copy it first, then ask with this window open.".into());
    }
    if text.len() > MOST {
        return Err("That is too much text for this.".into());
    }
    let changed = |say: String, copy: String| Ok(Done { say, copy: Some(copy) });
    let lines = || text.lines().map(str::trim_end).filter(|l| !l.trim().is_empty());
    match job {
        Job::Sum | Job::Average => {
            let (found, left_out) = numbers(text);
            if found.is_empty() {
                return Err("There are no numbers in what you copied.".into());
            }
            let decimals = found.iter().map(|(_, d)| *d).max().unwrap_or(0);
            let sum: f64 = found.iter().map(|(v, _)| v).sum();
            let (what, value) = if job == Job::Sum {
                ("sum", format!("{sum:.decimals$}"))
            } else {
                ("average", format!("{:.*}", decimals.max(2), sum / found.len() as f64))
            };
            let left = match left_out {
                0 => String::new(),
                1 => " One cell was not a number.".into(),
                n => format!(" {n} cells were not numbers."),
            };
            let of = found.len();
            let say = format!(
                "The {what} of {of} number{} is {}. It is copied.{left}",
                if of == 1 { "" } else { "s" },
                grouped(&value)
            );
            changed(say, value)
        }
        Job::Count => Ok(Done {
            say: format!(
                "{} words, {} characters, {} lines.",
                text.split_whitespace().count(),
                text.trim().chars().count(),
                text.trim().lines().count()
            ),
            copy: None,
        }),
        Job::TidyJson => match serde_json::from_str::<IgnoredAny>(text) {
            Ok(_) => changed("The JSON is tidied and copied.".into(), tidy(text.trim())),
            Err(e) => Err(format!("That is not valid JSON: {e}.")),
        },
        Job::Csv => {
            let rows: Vec<Vec<String>> = lines().map(cells).filter(|r| !r.is_empty()).collect();
            let wide = rows.iter().map(Vec::len).max().unwrap_or(0);
            if wide < 2 {
                return Err("That is not a table: no tabs or | between columns.".into());
            }
            let csv: String = rows.iter().map(|r| csv_row(r, wide)).collect();
            changed(format!("{} rows as CSV, copied.", rows.len()), csv)
        }
        Job::Sort | Job::Unique => {
            let mut list: Vec<&str> = lines().collect();
            let before = list.len();
            if job == Job::Sort {
                list.sort_by_cached_key(|l| (l.to_lowercase(), *l));
                return changed(format!("{before} lines sorted and copied."), list.join("\n"));
            }
            let mut seen = std::collections::HashSet::new();
            list.retain(|l| seen.insert(*l));
            let gone = before - list.len();
            changed(
                format!("{gone} repeated lines removed, {} left. Copied.", list.len()),
                list.join("\n"),
            )
        }
        Job::Upper => changed("In upper case, and copied.".into(), text.to_uppercase()),
        Job::Lower => changed("In lower case, and copied.".into(), text.to_lowercase()),
    }
}

/// The numbers in the copied cells (or words, when it is one line), each with
/// its decimals, and how many cells were something else.
fn numbers(text: &str) -> (Vec<(f64, usize)>, usize) {
    let split: Vec<&str> = if text.trim().contains(['\n', '\t']) {
        text.split(['\n', '\t', '\r']).collect()
    } else {
        text.split(|c: char| c.is_whitespace() || c == ';').collect()
    };
    let cells: Vec<&str> = split.into_iter().map(str::trim).filter(|c| !c.is_empty()).collect();
    let found: Vec<(f64, usize)> = cells.iter().filter_map(|c| number(c)).collect();
    let left_out = cells.len() - found.len();
    (found, left_out)
}

/// "1,234.50", "€ 1.234,50", "-3", "(12.00)" and "+5" as a number with its
/// decimals. A lone comma or point with three digits after it is read as
/// English writes it: 1,234 is a thousand, 1.234 is not.
fn number(cell: &str) -> Option<(f64, usize)> {
    let (cell, minus) = match cell.strip_prefix('(').and_then(|c| c.strip_suffix(')')) {
        Some(inner) => (inner, true),
        None => (cell, false),
    };
    let cell = cell.trim_matches(|c: char| c.is_whitespace() || "$€£¥₹".contains(c));
    let (cell, minus) = match cell.strip_prefix(['-', '\u{2212}']) {
        Some(rest) => (rest, !minus),
        None => (cell.strip_prefix('+').unwrap_or(cell), minus),
    };
    let cell = cell.trim_matches(|c: char| c.is_whitespace() || "$€£¥₹".contains(c));
    let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    let thousands = |s: &str, mark: char| {
        let mut groups = s.split(mark);
        let first = groups.next().is_some_and(|g| digits(g) && g.len() <= 3);
        first && groups.all(|g| digits(g) && g.len() == 3)
    };
    let (comma, point) = (cell.rfind(','), cell.rfind('.'));
    let (whole, part, mark) = match (comma, point) {
        (Some(c), Some(p)) => {
            let (at, mark) = if c > p { (c, '.') } else { (p, ',') };
            (&cell[..at], &cell[at + 1..], mark)
        }
        (Some(_), None) if thousands(cell, ',') => (cell, "", ','),
        (None, Some(_)) if cell.matches('.').count() > 1 => (cell, "", '.'),
        (Some(at), None) | (None, Some(at)) => (&cell[..at], &cell[at + 1..], '\0'),
        (None, None) => (cell, "", '\0'),
    };
    let grouped = mark != '\0' && whole.contains(mark);
    let good = if grouped { thousands(whole, mark) } else { digits(whole) };
    if !good || !(part.is_empty() || digits(part)) {
        return None;
    }
    let plain: String = whole.chars().filter(char::is_ascii_digit).collect();
    let value: f64 = format!("{plain}.{part}0").parse().ok()?;
    Some((if minus { -value } else { value }, part.len()))
}

/// 1234567.5 as 1,234,567.5.
fn grouped(value: &str) -> String {
    let (sign, rest) = value.strip_prefix('-').map_or(("", value), |r| ("-", r));
    let (whole, part) = rest.split_once('.').map_or((rest, None), |(w, p)| (w, Some(p)));
    let mut out = String::from(sign);
    for (i, c) in whole.chars().enumerate() {
        if i > 0 && (whole.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    part.map_or(out.clone(), |p| format!("{out}.{p}"))
}

/// Valid JSON with two spaces a level. Only the space between its parts
/// changes, so the order of keys and every digit stay as they were.
fn tidy(json: &str) -> String {
    let (mut out, mut depth, mut in_text, mut escaped) = (String::new(), 0usize, false, false);
    let line = |out: &mut String, depth: usize| {
        out.push('\n');
        out.push_str(&"  ".repeat(depth));
    };
    let mut rest = json.chars().peekable();
    while let Some(c) = rest.next() {
        if in_text {
            out.push(c);
            in_text = escaped || c != '"';
            escaped = !escaped && c == '\\';
            continue;
        }
        match c {
            '"' => {
                in_text = true;
                out.push(c);
            }
            '{' | '[' => {
                while rest.next_if(|n| n.is_whitespace()).is_some() {}
                out.push(c);
                if let Some(close) = rest.next_if(|n| matches!(n, '}' | ']')) {
                    out.push(close);
                } else {
                    depth += 1;
                    line(&mut out, depth);
                }
            }
            '}' | ']' => {
                depth = depth.saturating_sub(1);
                line(&mut out, depth);
                out.push(c);
            }
            ',' => {
                out.push(c);
                line(&mut out, depth);
            }
            ':' => out.push_str(": "),
            c if c.is_whitespace() => {}
            c => out.push(c),
        }
    }
    out
}

/// A copied table row: cells between tabs, or between | as in Markdown (whose
/// line of dashes is no row).
fn cells(line: &str) -> Vec<String> {
    let line = line.trim_matches([' ', '\r']);
    if line.contains('\t') || !line.contains('|') {
        return line.split('\t').map(|c| c.trim().to_string()).collect();
    }
    let row: Vec<&str> = line.trim_matches('|').split('|').map(str::trim).collect();
    let dashes = |c: &&str| !c.is_empty() && c.chars().all(|x| matches!(x, '-' | ':'));
    if row.iter().all(dashes) {
        return Vec::new();
    }
    row.into_iter().map(str::to_string).collect()
}

fn csv_row(row: &[String], wide: usize) -> String {
    let cell = |i: usize| {
        let c = row.get(i).map_or("", String::as_str);
        if c.contains([',', '"', '\n']) {
            format!("\"{}\"", c.replace('"', "\"\""))
        } else {
            c.to_string()
        }
    };
    (0..wide).map(cell).collect::<Vec<_>>().join(",") + "\n"
}

#[cfg(test)]
mod tests {
    use super::*;

    fn copied(job: Job, text: &str) -> String {
        run(job, text).unwrap().copy.unwrap()
    }

    #[test]
    fn only_a_request_that_is_just_that_is_done_here() {
        assert_eq!(asked("Add up what I copied."), Some(Job::Sum));
        assert_eq!(asked("please tidy the copied  JSON"), Some(Job::TidyJson));
        assert_eq!(asked("turn the clipboard into CSV"), Some(Job::Csv));
        assert_eq!(asked("make what I copied uppercase"), Some(Job::Upper));
        assert_eq!(asked("What\u{2019}s copied"), None);
        for not in [
            "add up the numbers in the sheet",
            "sum",
            "add up what I copied and email it to Ana",
            "tidy the desktop",
        ] {
            assert_eq!(asked(not), None, "{not}");
        }
    }

    #[test]
    fn numbers_are_read_as_people_write_them() {
        for (cell, value) in [
            ("1,234.50", Some((1234.5, 2))),
            ("\u{20ac} 1.234,50", Some((1234.5, 2))),
            ("1,234", Some((1234.0, 0))),
            ("1.234", Some((1.234, 3))),
            ("1.234.567", Some((1_234_567.0, 0))),
            ("3,5", Some((3.5, 1))),
            ("(12.00)", Some((-12.0, 2))),
            ("-$5", Some((-5.0, 0))),
            ("7", Some((7.0, 0))),
            ("12,34,56", None),
            ("1.2.3", None),
            ("12:30", None),
            ("Room 5", None),
            ("1e5", None),
            ("", None),
            ("-", None),
        ] {
            assert_eq!(number(cell), value, "{cell}");
        }
    }

    #[test]
    fn a_column_is_added_up_and_says_what_it_left_out() {
        let done = run(Job::Sum, "Price\n1,000.10\n0.20\n\n0.05\n").unwrap();
        assert_eq!(
            done.say,
            "The sum of 3 numbers is 1,000.35. It is copied. One cell was not a number."
        );
        assert_eq!(done.copy.as_deref(), Some("1000.35"));
        assert_eq!(copied(Job::Sum, "1 2 3"), "6");
        assert_eq!(copied(Job::Average, "1\t2"), "1.50");
        assert!(run(Job::Sum, "no numbers").is_err());
        assert!(run(Job::Sum, "  ").unwrap_err().contains("Copy it first"));
    }

    #[test]
    fn json_keeps_its_order_and_its_digits() {
        let tidied = copied(
            Job::TidyJson,
            r#"{"b":[1, 2.50,{}],"a":"x, \"{y}\"","n":12345678901234567890123,"e":[ ]}"#,
        );
        assert_eq!(
            tidied,
            "{\n  \"b\": [\n    1,\n    2.50,\n    {}\n  ],\n  \"a\": \"x, \\\"{y}\\\"\",\n  \"n\": 12345678901234567890123,\n  \"e\": []\n}"
        );
        assert!(
            run(Job::TidyJson, "{oops")
                .unwrap_err()
                .starts_with("That is not valid JSON")
        );
    }

    #[test]
    fn tables_become_csv() {
        assert_eq!(
            copied(Job::Csv, "Name\tNote\nAna\tsays \"hi\", twice\nBo"),
            "Name,Note\nAna,\"says \"\"hi\"\", twice\"\nBo,\n"
        );
        assert_eq!(copied(Job::Csv, "| a | b |\n|---|:-:|\n| 1 | 2 |"), "a,b\n1,2\n");
        assert!(run(Job::Csv, "just words").is_err());
    }

    #[test]
    fn lines_are_sorted_and_made_unique() {
        assert_eq!(copied(Job::Sort, "pear\nApple\nfig\n"), "Apple\nfig\npear");
        let done = run(Job::Unique, "a\nb\na\na\n").unwrap();
        assert_eq!(
            (done.say.as_str(), done.copy.as_deref()),
            ("2 repeated lines removed, 2 left. Copied.", Some("a\nb"))
        );
        assert_eq!(
            run(Job::Count, "two words\n").unwrap().say,
            "2 words, 9 characters, 1 lines."
        );
    }
}

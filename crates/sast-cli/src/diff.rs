use std::path::Path;

#[derive(Copy, Clone, Debug, Eq, PartialEq)]
enum Op {
    Equal,
    Delete,
    Insert,
}

/// Render a small unified diff using three lines of context.
///
/// This intentionally implements a line-oriented LCS diff rather than pulling in
/// an external diff dependency. Input lines are compared exactly after removing
/// their terminating LF; embedded CR characters therefore remain significant.
pub(crate) fn unified_diff(path: &Path, before: &str, after: &str) -> String {
    if before == after {
        return String::new();
    }

    let before_lines = split_lines(before);
    let after_lines = split_lines(after);
    let ops = diff_ops(&before_lines, &after_lines);
    if ops.iter().all(|op| *op == Op::Equal) {
        return String::new();
    }

    let mut old_positions = Vec::with_capacity(ops.len());
    let mut new_positions = Vec::with_capacity(ops.len());
    let mut old_line = 0usize;
    let mut new_line = 0usize;
    for op in &ops {
        old_positions.push(old_line);
        new_positions.push(new_line);
        match op {
            Op::Equal => {
                old_line += 1;
                new_line += 1;
            }
            Op::Delete => old_line += 1,
            Op::Insert => new_line += 1,
        }
    }

    let change_positions = ops
        .iter()
        .enumerate()
        .filter_map(|(index, op)| (*op != Op::Equal).then_some(index))
        .collect::<Vec<_>>();
    let mut change_groups: Vec<(usize, usize)> = Vec::new();
    for position in change_positions {
        if let Some((_, last)) = change_groups.last_mut()
            && position - *last - 1 <= 6
        {
            *last = position;
            continue;
        }
        change_groups.push((position, position));
    }

    let mut ranges = Vec::new();
    for (first_change, last_change) in change_groups {
        let mut start = first_change;
        let mut context = 0usize;
        while start > 0 && ops[start - 1] == Op::Equal && context < 3 {
            start -= 1;
            context += 1;
        }

        let mut end = last_change + 1;
        context = 0;
        while end < ops.len() && ops[end] == Op::Equal && context < 3 {
            end += 1;
            context += 1;
        }
        ranges.push((start, end));
    }

    let display = path.display();
    let mut output = format!("--- {display}\n+++ {display}\n");
    let mut old_cursor = 0usize;
    let mut new_cursor = 0usize;
    for (start, end) in ranges {
        while old_cursor < old_positions[start] {
            old_cursor += 1;
        }
        while new_cursor < new_positions[start] {
            new_cursor += 1;
        }

        let hunk_old_start = old_positions[start];
        let hunk_new_start = new_positions[start];
        let mut old_count = 0usize;
        let mut new_count = 0usize;
        for op in &ops[start..end] {
            match op {
                Op::Equal => {
                    old_count += 1;
                    new_count += 1;
                }
                Op::Delete => old_count += 1,
                Op::Insert => new_count += 1,
            }
        }

        output.push_str(&format!(
            "@@ -{} +{} @@\n",
            format_range(hunk_old_start, old_count),
            format_range(hunk_new_start, new_count)
        ));

        let mut old_index = hunk_old_start;
        let mut new_index = hunk_new_start;
        for op in &ops[start..end] {
            match op {
                Op::Equal => {
                    push_diff_line(&mut output, ' ', before_lines[old_index]);
                    old_index += 1;
                    new_index += 1;
                }
                Op::Delete => {
                    push_diff_line(&mut output, '-', before_lines[old_index]);
                    old_index += 1;
                }
                Op::Insert => {
                    push_diff_line(&mut output, '+', after_lines[new_index]);
                    new_index += 1;
                }
            }
        }
        old_cursor = old_index;
        new_cursor = new_index;
    }
    output
}

fn format_range(zero_based_start: usize, count: usize) -> String {
    let start = if count == 0 {
        zero_based_start
    } else {
        zero_based_start + 1
    };
    if count == 1 {
        start.to_string()
    } else {
        format!("{start},{count}")
    }
}

fn push_diff_line(output: &mut String, prefix: char, line: &str) {
    output.push(prefix);
    output.push_str(line.strip_suffix('\n').unwrap_or(line));
    output.push('\n');
    if !line.ends_with('\n') {
        output.push_str("\\ No newline at end of file\n");
    }
}

fn split_lines(text: &str) -> Vec<&str> {
    if text.is_empty() {
        Vec::new()
    } else {
        text.split_inclusive('\n').collect()
    }
}

fn diff_ops(before: &[&str], after: &[&str]) -> Vec<Op> {
    let rows = before.len() + 1;
    let cols = after.len() + 1;
    let mut lengths = vec![vec![0usize; cols]; rows];
    for i in (0..before.len()).rev() {
        for j in (0..after.len()).rev() {
            lengths[i][j] = if before[i] == after[j] {
                lengths[i + 1][j + 1] + 1
            } else {
                lengths[i + 1][j].max(lengths[i][j + 1])
            };
        }
    }

    let mut ops = Vec::new();
    let mut i = 0usize;
    let mut j = 0usize;
    while i < before.len() && j < after.len() {
        if before[i] == after[j] {
            ops.push(Op::Equal);
            i += 1;
            j += 1;
        } else if lengths[i + 1][j] >= lengths[i][j + 1] {
            ops.push(Op::Delete);
            i += 1;
        } else {
            ops.push(Op::Insert);
            j += 1;
        }
    }
    while i < before.len() {
        ops.push(Op::Delete);
        i += 1;
    }
    while j < after.len() {
        ops.push(Op::Insert);
        j += 1;
    }
    ops
}

#[cfg(test)]
mod tests {
    use super::unified_diff;
    use std::path::Path;

    #[test]
    fn unified_diff_empty_for_identical_input() {
        assert!(unified_diff(Path::new("a.sas"), "x\n", "x\n").is_empty());
    }

    #[test]
    fn unified_diff_handles_empty_and_missing_trailing_newline() {
        let diff = unified_diff(Path::new("a.sas"), "", "x");
        assert!(diff.contains("--- a.sas"));
        assert!(diff.contains("+++ a.sas"));
        assert!(diff.contains("@@"));
        assert!(diff.contains("+x"));
        assert!(diff.contains("\\ No newline at end of file"));

        let diff = unified_diff(Path::new("a.sas"), "é\nold\n", "é\nnew\n");
        assert!(diff.contains("-old"));
        assert!(diff.contains("+new"));
    }
    #[test]
    fn unified_diff_separates_distant_hunks() {
        let before = (1..=20)
            .map(|line| format!("line{line}"))
            .collect::<Vec<_>>()
            .join("\n");
        let mut after_lines = before.split('\n').collect::<Vec<_>>();
        after_lines[1] = "changed2";
        after_lines[17] = "changed18";
        let after = after_lines.join("\n");
        let diff = unified_diff(Path::new("a.sas"), &before, &after);
        assert_eq!(diff.matches("@@ ").count(), 2, "{diff}");
        assert!(diff.contains("-line2"), "{diff}");
        assert!(diff.contains("+changed2"), "{diff}");
        assert!(diff.contains("-line18"), "{diff}");
        assert!(diff.contains("+changed18"), "{diff}");
    }
    #[test]
    fn unified_diff_detects_added_trailing_newline() {
        let diff = unified_diff(Path::new("a.sas"), "data x;", "data x;\n");
        assert!(diff.contains("-data x;"), "{diff}");
        assert!(diff.contains("+data x;"), "{diff}");
        assert!(diff.contains("\\ No newline at end of file"), "{diff}");
    }
}

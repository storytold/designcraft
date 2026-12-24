//! `cargo xtask release-notes`: draft Markdown release notes from the merged pull requests
//! between two refs. Read-only: it runs `git` and `gh api graphql` queries and writes nothing
//! to GitHub.

use std::path::Path;
use std::process::Command;

use serde_json::Value;

const DEFAULT_REPO: &str = "storytold/designcraft";
const CHUNK: usize = 50;

#[derive(Debug, Clone, Default)]
struct Issue {
    number: u64,
    title: String,
    url: String,
    labels: Vec<String>,
}

#[derive(Debug, Clone, Default)]
struct Pr {
    number: u64,
    /// Position in merge order, oldest 0; PR numbers are not merge order (an open PR can be retitled later).
    merged: usize,
    title: String,
    url: String,
    author_type: String,
    author_login: String,
    labels: Vec<String>,
    issues: Vec<Issue>,
}

#[derive(Debug, Default)]
struct Notes<'a> {
    features: Vec<&'a Pr>,
    fixes: Vec<&'a Pr>,
    other: Vec<&'a Pr>,
    maintenance: Vec<&'a Pr>,
    fixed_issues: Vec<Issue>,
    contributors: Vec<String>,
}

pub fn run(root: &Path, args: &[&str]) -> Result<(), String> {
    let mut from = None;
    let mut to = "HEAD".to_string();
    let mut repo = DEFAULT_REPO.to_string();
    let mut out = None;
    let mut it = args.iter();
    while let Some(&a) = it.next() {
        let mut val = |name: &str| it.next().map(|s| s.to_string()).ok_or_else(|| format!("{name} needs a value"));
        match a {
            "--from" => from = Some(val("--from")?),
            "--to" => to = val("--to")?,
            "--repo" => repo = val("--repo")?,
            "--out" => out = Some(val("--out")?),
            other => return Err(format!("unknown argument `{other}`")),
        }
    }
    let from = match from {
        Some(f) => f,
        None => newest_stable_tag(root)?,
    };
    let from_main = resolve_main(root, &from)?;
    let to_main = resolve_main(root, &to)?;
    let range = format!("{from_main}..{to_main}");

    // Topological order: a revert is paired by its place in history, which date order can put wrong across branches.
    let subjects = git(root, &["log", "--topo-order", "--format=%s", &range])?;
    let numbers = pr_numbers(subjects.lines());
    let prs = fetch_prs(&repo, &numbers)?;
    let highlights = highlights(&git(root, &["diff", &from_main, &to_main, "--", "ROADMAP.md"])?);

    let notes = classify(&prs);
    let md = render(&notes, &highlights, (&from, &to), (&from_main, &to_main), &repo);
    eprintln!(
        "release-notes: {} PR numbers found, {} listed: {} features, {} fixes, {} other, {} maintenance, {} fixed issues",
        numbers.len(),
        prs.len(),
        notes.features.len(),
        notes.fixes.len(),
        notes.other.len(),
        notes.maintenance.len(),
        notes.fixed_issues.len()
    );
    match out {
        Some(path) => std::fs::write(&path, md).map_err(|e| format!("write {path}: {e}")),
        None => {
            print!("{md}");
            Ok(())
        }
    }
}

fn git(root: &Path, args: &[&str]) -> Result<String, String> {
    let out = Command::new("git").current_dir(root).args(args).output().map_err(|e| format!("cannot run git: {e}"))?;
    if !out.status.success() {
        return Err(format!("git {} failed: {}", args.join(" "), String::from_utf8_lossy(&out.stderr).trim()));
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

fn newest_stable_tag(root: &Path) -> Result<String, String> {
    let tags = git(root, &["tag", "--list", "v*", "--sort=-v:refname"])?;
    tags.lines().find(|t| !t.contains('-')).map(str::to_string).ok_or_else(|| "no stable v* tag found; pass --from".to_string())
}

/// A release is a merge commit `Release: ...` whose second parent is the main commit it was
/// cut from; any other ref stands for itself.
fn resolve_main(root: &Path, r: &str) -> Result<String, String> {
    let info = git(root, &["log", "-1", "--format=%P%n%s", r])?;
    let mut lines = info.lines();
    let parents = lines.next().unwrap_or("").split_whitespace().count();
    let subject = lines.next().unwrap_or("");
    if parents == 2 && subject.starts_with("Release: ") {
        Ok(git(root, &["rev-parse", &format!("{r}^2")])?.trim().to_string())
    } else {
        Ok(git(root, &["rev-parse", r])?.trim().to_string())
    }
}

fn digits_after(s: &str, prefix: &str) -> Option<u64> {
    let rest = s.strip_prefix(prefix)?;
    let end = rest.find(|c: char| !c.is_ascii_digit()).unwrap_or(rest.len());
    rest[..end].parse().ok()
}

/// PR (or issue) numbers named by `Merge pull request #N from ...`, `Merge PR #N: ...` and `... (#N)` subjects,
/// in first-seen order without duplicates.
fn pr_numbers<'a>(subjects: impl Iterator<Item = &'a str>) -> Vec<u64> {
    let mut out: Vec<u64> = Vec::new();
    for s in subjects {
        let n = digits_after(s, "Merge pull request #").or_else(|| digits_after(s, "Merge PR #")).or_else(|| {
            let inner = s.trim_end().strip_suffix(')')?;
            let pos = inner.rfind("(#")?;
            let digits = &inner[pos + 2..];
            if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
                return None;
            }
            digits.parse().ok()
        });
        if let Some(n) = n
            && !out.contains(&n)
        {
            out.push(n);
        }
    }
    out
}

fn labels_of(v: &Value) -> Vec<String> {
    v["labels"]["nodes"].as_array().map(|a| a.iter().filter_map(|l| l["name"].as_str()).map(str::to_string).collect()).unwrap_or_default()
}

fn s(v: &Value) -> String {
    v.as_str().unwrap_or("").to_string()
}

fn parse_pr(v: &Value) -> Pr {
    Pr {
        number: v["number"].as_u64().unwrap_or(0),
        merged: 0,
        title: s(&v["title"]),
        url: s(&v["url"]),
        author_type: s(&v["author"]["__typename"]),
        author_login: s(&v["author"]["login"]),
        labels: labels_of(v),
        issues: v["closingIssuesReferences"]["nodes"]
            .as_array()
            .map(|a| {
                a.iter()
                    .map(|i| Issue { number: i["number"].as_u64().unwrap_or(0), title: s(&i["title"]), url: s(&i["url"]), labels: labels_of(i) })
                    .collect()
            })
            .unwrap_or_default(),
    }
}

fn fetch_prs(repo: &str, numbers: &[u64]) -> Result<Vec<Pr>, String> {
    let (owner, name) = repo.split_once('/').ok_or("--repo must be owner/name")?;
    let mut prs = Vec::new();
    for chunk in numbers.chunks(CHUNK) {
        let mut q = format!("query {{ repository(owner: \"{owner}\", name: \"{name}\") {{ ");
        for n in chunk {
            q.push_str(&format!(
                "p{n}: issueOrPullRequest(number: {n}) {{ __typename ... on PullRequest {{ number title url author {{ __typename login }} labels(first: 20) {{ nodes {{ name }} }} closingIssuesReferences(first: 10) {{ nodes {{ number title url labels(first: 20) {{ nodes {{ name }} }} }} }} }} }} "
            ));
        }
        q.push_str("} }");
        let out = Command::new("gh").args(["api", "graphql", "-f"]).arg(format!("query={q}")).output().map_err(|e| {
            if e.kind() == std::io::ErrorKind::NotFound {
                "`gh` is not installed; install the GitHub CLI and run `gh auth login`".into()
            } else {
                format!("cannot run gh: {e}")
            }
        })?;
        if !out.status.success() {
            return Err(format!("gh api graphql failed (is `gh auth login` done?): {}", String::from_utf8_lossy(&out.stderr).trim()));
        }
        let json: Value = serde_json::from_slice(&out.stdout).map_err(|e| format!("cannot parse gh output: {e}"))?;
        if let Some(errs) = json.get("errors") {
            // Numbers that do not exist show up as errors next to a null alias; real
            // failures have no data.
            if json["data"]["repository"].is_null() {
                return Err(format!("GraphQL error: {errs}"));
            }
        }
        for n in chunk {
            let v = &json["data"]["repository"][format!("p{n}")];
            if v["__typename"] == "PullRequest" {
                let mut pr = parse_pr(v);
                // `numbers` is the history newest first.
                pr.merged = numbers.iter().position(|x| *x == pr.number).map_or(0, |i| numbers.len() - 1 - i);
                prs.push(pr);
            }
        }
    }
    prs.sort_by_key(|p| p.number);
    Ok(prs)
}

/// Added `- ` bullets of the ROADMAP.md diff, each joined with the added indented lines after it.
fn highlights(diff: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut cur: Option<String> = None;
    for line in diff.lines() {
        let added = line.strip_prefix('+').filter(|_| !line.starts_with("+++"));
        match added {
            Some(a) if a.starts_with("- ") => {
                out.extend(cur.take());
                cur = Some(a.trim_end().to_string());
            }
            Some(a) if a.starts_with(' ') && !a.trim().is_empty() && cur.is_some() => {
                if let Some(c) = cur.as_mut() {
                    c.push('\n');
                    c.push_str(a.trim_end());
                }
            }
            _ => out.extend(cur.take()),
        }
    }
    out.extend(cur);
    out
}

fn has_label(labels: &[String], wanted: &[&str]) -> bool {
    labels.iter().any(|l| wanted.iter().any(|w| l.eq_ignore_ascii_case(w)))
}

/// The type and scope of a conventional-commit title (`fix(ui): …` → `("fix", "ui")`), lowercased.
fn conventional(title: &str) -> Option<(String, String)> {
    let t = title.trim_start().to_ascii_lowercase();
    let end = t.find(|c: char| !c.is_ascii_alphanumeric()).unwrap_or(t.len());
    let (kind, rest) = t.split_at(end);
    let (scope, rest) = match rest.strip_prefix('(') {
        Some(r) => r.split_once(')')?,
        None => ("", rest),
    };
    let rest = rest.strip_prefix('!').unwrap_or(rest);
    (!kind.is_empty() && rest.starts_with(':')).then(|| (kind.to_string(), scope.to_string()))
}

fn is_maintenance(p: &Pr) -> bool {
    const KINDS: [&str; 13] =
        ["ci", "build", "chore", "deps", "packaging", "nightly", "release", "contributors", "docs", "test", "tests", "revert", "refactor"];
    const SCOPES: [&str; 6] = ["ci", "build", "deps", "packaging", "nightly", "release"];
    let conv = conventional(&p.title);
    has_label(&p.labels, &["infra", "dependencies", "github_actions"])
        // AutoCraft's bot account opens real fixes and features, so only its titles count.
        || (p.author_type == "Bot" && !p.author_login.contains("autocraft"))
        || conv.is_some_and(|(kind, scope)| KINDS.contains(&kind.as_str()) || SCOPES.contains(&scope.as_str()))
}

fn conventional_kind(p: &Pr, kind: &str) -> bool {
    conventional(&p.title).is_some_and(|(k, _)| k == kind)
}

fn is_bot_login(login: &str) -> bool {
    login.ends_with("-bot") || login.ends_with("[bot]")
}

fn add_contributor(list: &mut Vec<String>, p: &Pr) {
    if p.author_type == "User" && !p.author_login.is_empty() && !is_bot_login(&p.author_login) {
        list.push(p.author_login.clone());
    }
}

fn classify(prs: &[Pr]) -> Notes<'_> {
    let reverts = |t: &str| t.strip_prefix("Revert \"").and_then(|r| r.strip_suffix('"')).map(str::to_string);
    // A revert and the change it reverts cancel out. Deepest reverts go first, so for
    // X, Revert "X" and Revert "Revert "X"" the two reverts cancel and X stays. PRs are
    // paired by position, so a later PR that reapplies X is not cancelled with the first.
    let mut by_depth: Vec<usize> = (0..prs.len()).filter(|&i| reverts(&prs[i].title).is_some()).collect();
    by_depth.sort_by_key(|&i| std::cmp::Reverse(prs[i].title.len()));
    let mut dropped = vec![false; prs.len()];
    for r in by_depth {
        let Some(inner) = reverts(&prs[r].title) else { continue };
        if dropped[r] {
            continue;
        }
        let earlier = |i: &usize| prs[*i].merged < prs[r].merged && !dropped[*i] && prs[*i].title == inner;
        if let Some(target) = (0..prs.len()).filter(earlier).max_by_key(|&i| prs[i].merged) {
            dropped[r] = true;
            dropped[target] = true;
        }
    }
    let mut n = Notes::default();
    for (i, p) in prs.iter().enumerate() {
        if p.title.starts_with("Integration batch") || dropped[i] {
            continue;
        }
        if is_maintenance(p) {
            // Issues closed by maintenance PRs (release trackers, CI chores) are not user-facing.
            n.maintenance.push(p);
            add_contributor(&mut n.contributors, p);
            continue;
        } else if has_label(&p.labels, &["bugfix"])
            || conventional_kind(p, "fix")
            || p.issues.iter().any(|i| has_label(&i.labels, &["bug", "bugfix", "regression"]))
        {
            n.fixes.push(p);
        } else if has_label(&p.labels, &["missing feature", "small extra", "enhancement"])
            || conventional_kind(p, "feat")
            || p.issues.iter().any(|i| has_label(&i.labels, &["enhancement", "missing feature"]))
        {
            n.features.push(p);
        } else {
            n.other.push(p);
        }
        add_contributor(&mut n.contributors, p);
        for i in &p.issues {
            if !n.fixed_issues.iter().any(|x| x.url == i.url) {
                n.fixed_issues.push(i.clone());
            }
        }
    }
    n.fixed_issues.sort_by_key(|i| i.number);
    n.contributors.sort_by_key(|c| c.to_ascii_lowercase());
    n.contributors.dedup_by(|a, b| a.eq_ignore_ascii_case(b));
    n
}

fn pr_line(p: &Pr, with_issues: bool) -> String {
    let mut l = format!("- {} ([#{}]({}))", p.title, p.number, p.url);
    if with_issues {
        for i in &p.issues {
            l.push_str(&format!(" — fixes [#{}]({}) {}", i.number, i.url, i.title));
        }
    }
    l.push('\n');
    l
}

/// `from` and `to` are the refs as given (for the header); `compare` holds the resolved main commits.
fn render(n: &Notes, highlights: &[String], (from, to): (&str, &str), compare: (&str, &str), repo: &str) -> String {
    let mut o = format!("<!-- Draft from cargo xtask release-notes {from}..{to}: review and edit before publishing. -->\n\n");
    if !highlights.is_empty() {
        o.push_str("## Highlights\n\n");
        for h in highlights {
            o.push_str(h);
            o.push('\n');
        }
        o.push('\n');
    }
    for (title, list, issues) in [("New features", &n.features, false), ("Fixes", &n.fixes, true), ("Other changes", &n.other, false)] {
        if list.is_empty() {
            continue;
        }
        o.push_str(&format!("## {title}\n\n"));
        for p in list {
            o.push_str(&pr_line(p, issues));
        }
        o.push('\n');
    }
    if !n.fixed_issues.is_empty() {
        o.push_str("## Fixed issues\n\nReporters can search this list for their issue number.\n\n");
        for i in &n.fixed_issues {
            o.push_str(&format!("- [#{}]({}) {}\n", i.number, i.url, i.title));
        }
        o.push('\n');
    }
    if !n.maintenance.is_empty() {
        o.push_str(&format!("<details><summary>Maintenance ({} pull requests)</summary>\n\n## Maintenance\n\n", n.maintenance.len()));
        for p in &n.maintenance {
            o.push_str(&pr_line(p, false));
        }
        o.push_str("\n</details>\n\n");
    }
    if !n.contributors.is_empty() {
        let list: Vec<String> = n.contributors.iter().map(|c| format!("@{c}")).collect();
        o.push_str(&format!("## Contributors\n\n{}\n\n", list.join(", ")));
    }
    o.push_str(&format!("**Full Changelog**: https://github.com/{repo}/compare/{}...{}\n", compare.0, compare.1));
    o
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pr(number: u64, title: &str, author: (&str, &str), labels: &[&str], issues: Vec<Issue>) -> Pr {
        Pr {
            number,
            merged: number as usize,
            title: title.into(),
            url: format!("https://x/pull/{number}"),
            author_type: author.0.into(),
            author_login: author.1.into(),
            labels: labels.iter().map(|l| l.to_string()).collect(),
            issues,
        }
    }

    #[test]
    fn classifies_and_renders() {
        let bug = Issue { number: 9, title: "Crash on open".into(), url: "https://x/issues/9".into(), labels: vec!["bug".into()] };
        let prs = vec![
            pr(1, "Integration batch 7", ("User", "ann"), &[], vec![]),
            pr(2, "Add snapping to guides", ("User", "Ann"), &[], vec![]),
            pr(3, "Pin runner image", ("User", "bob"), &["infra"], vec![]),
            pr(4, "Open files without crashing", ("User", "cy"), &[], vec![bug]),
            pr(5, "Bump serde", ("Bot", "dependabot"), &[], vec![]),
            pr(6, "fix(ui): draw thumbnails off the interface thread", ("User", "dee"), &[], vec![]),
            pr(7, "fix(nightly): sign Flatpak packages", ("User", "eve"), &[], vec![]),
            pr(8, "CID fonts: embed every glyph used", ("User", "fay"), &[], vec![]),
            pr(9, "fix(circle): close the path", ("User", "gus"), &[], vec![]),
            pr(10, "Snap to baseline grid", ("User", "hal"), &[], vec![]),
            pr(11, "Revert \"Snap to baseline grid\"", ("User", "hal"), &[], vec![]),
            pr(12, "Revert \"Revert \"Snap to baseline grid\"\"", ("User", "hal"), &[], vec![]),
            pr(13, "Draw page shadows", ("User", "ivy"), &[], vec![]),
            pr(14, "Revert \"Draw page shadows\"", ("User", "ivy"), &[], vec![]),
        ];
        let notes = classify(&prs);
        let md = render(&notes, &[], ("v1", "v2"), ("aaa", "bbb"), "o/r");
        assert!(!md.contains("Integration batch"));
        assert!(md.contains("Add snapping to guides"));
        let fixes = md.find("## Fixes").unwrap();
        let fixed = md.find("## Fixed issues").unwrap();
        let maint = md.find("## Maintenance").unwrap();
        let fix_line = md.find("Open files without crashing").unwrap();
        let infra = md.find("Pin runner image").unwrap();
        assert!(fixes < fix_line && fix_line < fixed);
        assert!(fixed < maint && maint < infra);
        assert!(md[fixed..maint].contains("Crash on open"));
        assert!(!md.contains("dependabot"));
        let ui_fix = md.find("draw thumbnails").unwrap();
        assert!(fixes < ui_fix && ui_fix < fixed);
        assert!(md.find("sign Flatpak packages").unwrap() > maint);
        assert!(md.find("CID fonts").unwrap() < maint);
        let circle = md.find("fix(circle)").unwrap();
        assert!(fixes < circle && circle < fixed);
        assert!(md.contains("Snap to baseline grid") && !md.contains("Revert"));
        assert!(!md.contains("Draw page shadows"));
        assert!(md.contains("compare/aaa...bbb"));
    }

    #[test]
    fn a_reapplied_title_survives_its_revert() {
        let prs = vec![
            pr(1, "Draw page shadows", ("User", "ann"), &[], vec![]),
            pr(2, "Revert \"Draw page shadows\"", ("User", "bob"), &[], vec![]),
            pr(3, "Draw page shadows", ("User", "cy"), &[], vec![]),
        ];
        let notes = classify(&prs);
        let kept: Vec<u64> = notes.other.iter().map(|p| p.number).collect();
        assert_eq!(kept, [3]);
        assert_eq!(notes.contributors, ["cy"]);
    }

    #[test]
    fn a_revert_pairs_by_merge_order_not_pr_number() {
        // PR 10 was opened first and retitled as the revert after PR 11 merged.
        let mut prs =
            vec![pr(10, "Revert \"Draw page shadows\"", ("User", "bob"), &[], vec![]), pr(11, "Draw page shadows", ("User", "ann"), &[], vec![])];
        (prs[0].merged, prs[1].merged) = (1, 0);
        let notes = classify(&prs);
        assert!(notes.other.is_empty() && notes.fixes.is_empty() && notes.features.is_empty(), "both cancel");
    }

    #[test]
    fn finds_pr_numbers() {
        let s = ["Merge pull request #12 from a/b", "Fix thing (#7)", "Fix again (#7)", "Merge PR #30: Table menu", "plain"];
        assert_eq!(pr_numbers(s.into_iter()), vec![12, 7, 30]);
    }
}

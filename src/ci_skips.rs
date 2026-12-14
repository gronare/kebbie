use std::path::Path;

use yaml_rust2::Yaml;

use crate::repo::git;

// The events whose runs test a task's branch before or as it lands.
const EVENTS: [&str; 3] = ["push", "pull_request", "pull_request_target"];

// One event of a workflow that runs on a branch, with the path filter it runs under.
#[derive(Debug, PartialEq)]
enum Filter {
    All,
    Paths(Vec<String>),
    Ignore(Vec<String>),
}

// Whether every file `to` changes since `from` is one no workflow starts a run for on a push or a pull request, by their `paths` and `paths-ignore`. Only a repo whose CI declares such a skip has one: no workflow, no change, a change to the workflows themselves, a filter kebbie cannot read or a pattern it cannot match sees every file.
pub fn unseen_since(worktree: &Path, from: &str, to: &str) -> bool {
    let Ok(changed) = git(worktree, &["diff", "--name-only", "--no-renames", from, to]) else { return false };
    let changed: Vec<&str> = changed.lines().filter(|line| !line.is_empty()).collect();
    if changed.is_empty() || changed.iter().any(|file| file.starts_with(".github/")) {
        return false;
    }
    let Some(filters) = filters(worktree, to) else { return false };
    !filters.is_empty() && changed.iter().all(|file| filters.iter().all(|filter| !runs_for(filter, file)))
}

fn filters(worktree: &Path, at: &str) -> Option<Vec<Filter>> {
    let listed = git(worktree, &["ls-tree", "--name-only", at, ".github/workflows/"]).ok()?;
    let mut filters = Vec::new();
    for file in listed.lines().filter(|file| file.ends_with(".yml") || file.ends_with(".yaml")) {
        let text = git(worktree, &["show", &format!("{at}:{file}")]).ok()?;
        filters.extend(workflow(&text)?);
    }
    Some(filters)
}

// The branch events of one workflow file, none when it runs on no push or pull request.
fn workflow(text: &str) -> Option<Vec<Filter>> {
    let documents = yaml_rust2::YamlLoader::load_from_str(text).ok()?;
    let on = &documents.first()?["on"];
    match on {
        Yaml::String(event) => Some(if EVENTS.contains(&event.as_str()) { vec![Filter::All] } else { Vec::new() }),
        Yaml::Array(events) => events.iter().map(|event| event.as_str()).collect::<Option<Vec<_>>>().map(|events| events.iter().filter(|event| EVENTS.contains(event)).map(|_| Filter::All).collect()),
        Yaml::Hash(events) => {
            let mut filters = Vec::new();
            for (name, event) in events {
                if EVENTS.contains(&name.as_str()?) {
                    filters.extend(filter(event)?);
                }
            }
            Some(filters)
        }
        _ => None,
    }
}

// A push filtered on tags alone runs on no branch; `paths` and `paths-ignore` together GitHub refuses, so kebbie reads that as seeing every file.
fn filter(event: &Yaml) -> Option<Option<Filter>> {
    let Yaml::Hash(keys) = event else { return matches!(event, Yaml::Null).then_some(Some(Filter::All)) };
    let has = |key: &str| keys.contains_key(&Yaml::String(key.to_string()));
    if (has("tags") || has("tags-ignore")) && !has("branches") && !has("branches-ignore") {
        return Some(None);
    }
    let patterns = |key: &str| match &event[key] {
        Yaml::Array(patterns) => patterns.iter().map(|pattern| pattern.as_str().map(str::to_string)).collect::<Option<Vec<_>>>(),
        _ => None,
    };
    Some(Some(match (has("paths"), has("paths-ignore")) {
        (true, false) => Filter::Paths(patterns("paths")?),
        (false, true) => Filter::Ignore(patterns("paths-ignore")?),
        _ => Filter::All,
    }))
}

fn runs_for(filter: &Filter, file: &str) -> bool {
    match filter {
        Filter::All => true,
        Filter::Paths(patterns) => patterns.iter().any(|pattern| !matchable(pattern)) || patterns.iter().fold(false, |runs, pattern| match pattern.strip_prefix('!') {
            Some(negated) if glob(negated, file) => false,
            Some(_) => runs,
            None => runs || glob(pattern, file),
        }),
        Filter::Ignore(patterns) => patterns.iter().any(|pattern| !matchable(pattern) || pattern.starts_with('!')) || !patterns.iter().any(|pattern| glob(pattern, file)),
    }
}

// The pattern characters GitHub reads that this matcher leaves out, `?`, `+`, `[` and an escape, make a filter kebbie cannot read.
fn matchable(pattern: &str) -> bool {
    !pattern.contains(['?', '+', '[', ']', '\\'])
}

// GitHub's filter glob: `*` matches within a folder, `**` across folders, and `**/` also matches no folder at all.
fn glob(pattern: &str, path: &str) -> bool {
    if let Some(rest) = pattern.strip_prefix("**") {
        return rest.strip_prefix('/').is_some_and(|after| glob(after, path)) || (0..=path.len()).filter(|&at| path.is_char_boundary(at)).any(|at| glob(rest, &path[at..]));
    }
    if let Some(rest) = pattern.strip_prefix('*') {
        let folder = path.find('/').unwrap_or(path.len());
        return (0..=folder).filter(|&at| path.is_char_boundary(at)).any(|at| glob(rest, &path[at..]));
    }
    match (pattern.chars().next(), path.chars().next()) {
        (None, None) => true,
        (Some(want), Some(got)) if want == got => glob(&pattern[want.len_utf8()..], &path[got.len_utf8()..]),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_glob_matches_as_github_filters_do() {
        assert!(glob("docs/**", "docs/a/b.md") && glob("**.md", "a/b/c.md") && glob("*.md", "README.md"));
        assert!(!glob("*.md", "docs/a.md"), "a single star stays in its folder");
        assert!(glob("**/README.md", "README.md") && glob("**/README.md", "a/README.md"));
        assert!(!glob("docs", "docs/a.md") && !glob("src/**", "srcx/a.rs"));
    }

    #[test]
    fn a_workflow_runs_for_a_file_unless_its_branch_events_filter_it_out() {
        let read = |text: &str| workflow(text).unwrap();
        assert_eq!(read("on: push\n"), [Filter::All]);
        assert_eq!(read("on: [push, workflow_dispatch]\n"), [Filter::All]);
        assert_eq!(read("on: workflow_dispatch\n"), [], "a workflow started by hand tests no branch");
        assert_eq!(read("on:\n  push:\n    tags: ['v*']\n"), [], "a tag push runs on no branch");
        assert_eq!(read("on:\n  push:\n  pull_request:\n    paths: ['src/**']\n"), [Filter::All, Filter::Paths(vec!["src/**".to_string()])]);
        assert_eq!(read("on:\n  push:\n    paths: ['src/**']\n    paths-ignore: ['docs/**']\n"), [Filter::All], "both filters at once GitHub refuses");
        assert_eq!(workflow("on:\n  push:\n    paths-ignore: docs\n"), None, "a filter that is no list is unreadable");
        let paths = Filter::Paths(vec!["src/**".to_string(), "!src/notes/**".to_string()]);
        assert!(runs_for(&paths, "src/a.rs") && !runs_for(&paths, "src/notes/a.md") && !runs_for(&paths, "README.md"));
        let ignore = Filter::Ignore(vec!["docs/**".to_string(), "**.md".to_string()]);
        assert!(!runs_for(&ignore, "docs/x.png") && !runs_for(&ignore, "skills/a/SKILL.md") && runs_for(&ignore, "src/main.rs"));
        assert!(runs_for(&Filter::Ignore(vec!["doc?/**".to_string()]), "docs/a.md"), "a pattern kebbie cannot match sees every file");
        assert!(runs_for(&Filter::Paths(vec!["src/[ab].rs".to_string()]), "README.md"), "and so does an include it cannot match");
    }
}

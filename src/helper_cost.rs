use std::collections::BTreeMap;
use std::io::Write;
use std::path::{Path, PathBuf};

use serde_json::{Value, json};

use crate::sh::Result;

fn file_in(state: &Path) -> PathBuf {
    state.join("helper-costs.jsonl")
}

// A helper's answer from Claude's JSON result, with what the run cost written down under "<task>.<step>"; any other output is the answer as it stands.
pub fn answer(stdout: &str, run: &str) -> String {
    let Some(result) = serde_json::from_str::<Value>(stdout.trim()).ok().filter(|value| value["type"] == "result") else {
        return stdout.to_string();
    };
    if let Ok(state) = crate::lead::state_dir() {
        let _ = record_in(&state, run, &result, crate::restart::now());
    }
    result["result"].as_str().unwrap_or_default().to_string()
}

pub fn record_in(state: &Path, run: &str, result: &Value, at: u64) -> Result<()> {
    let (task, step) = run.rsplit_once('.').unwrap_or((run, run));
    let usage = &result["usage"];
    let line = json!({
        "at": at,
        "task": task,
        "step": step,
        "cost_usd": result["total_cost_usd"].as_f64().unwrap_or(0.0),
        "duration_ms": result["duration_ms"].as_u64().unwrap_or(0),
        "turns": result["num_turns"].as_u64().unwrap_or(0),
        "input": usage["input_tokens"].as_u64().unwrap_or(0),
        "cache_read": usage["cache_read_input_tokens"].as_u64().unwrap_or(0),
        "cache_write": usage["cache_creation_input_tokens"].as_u64().unwrap_or(0),
        "output": usage["output_tokens"].as_u64().unwrap_or(0),
        "models": result["modelUsage"].as_object().map(|models| models.keys().cloned().collect::<Vec<_>>()).unwrap_or_default(),
    });
    let file = file_in(state);
    let mut opened = crate::state::append_to(&file).map_err(|error| format!("{}: {error}", file.display()))?;
    writeln!(opened, "{line}").map_err(|error| format!("{}: {error}", file.display()))
}

#[derive(Default)]
struct Total {
    runs: u64,
    cost: f64,
    seconds: f64,
}

// What each helper step cost since a moment, one line a step, dearest first.
pub fn report_in(state: &Path, since: u64) -> String {
    let lines = std::fs::read_to_string(file_in(state)).unwrap_or_default();
    let mut steps: BTreeMap<String, Total> = BTreeMap::new();
    for line in lines.lines().filter_map(|line| serde_json::from_str::<Value>(line).ok()).filter(|line| line["at"].as_u64().unwrap_or(0) >= since) {
        let total = steps.entry(line["step"].as_str().unwrap_or("?").to_string()).or_default();
        total.runs += 1;
        total.cost += line["cost_usd"].as_f64().unwrap_or(0.0);
        total.seconds += line["duration_ms"].as_f64().unwrap_or(0.0) / 1000.0;
    }
    if steps.is_empty() {
        return "No helper run recorded in that time.".to_string();
    }
    let mut rows: Vec<(String, Total)> = steps.into_iter().collect();
    rows.sort_by(|a, b| b.1.cost.total_cmp(&a.1.cost));
    let all: f64 = rows.iter().map(|(_, total)| total.cost).sum();
    let mut out = format!("{:<14} {:>5} {:>9} {:>9} {:>8}\n", "step", "runs", "cost", "per run", "avg s");
    for (step, total) in &rows {
        out += &format!("{:<14} {:>5} {:>9} {:>9} {:>8.0}\n", step, total.runs, format!("${:.2}", total.cost), format!("${:.3}", total.cost / total.runs as f64), total.seconds / total.runs as f64);
    }
    out + &format!("{:<14} {:>5} {:>9}", "all", rows.iter().map(|(_, total)| total.runs).sum::<u64>(), format!("${all:.2}"))
}

pub fn run(days: u64) -> Result<String> {
    let state = crate::lead::state_dir()?;
    Ok(report_in(&state, crate::restart::now().saturating_sub(days * 86_400)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("kebbie-helper-cost-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn result(cost: f64) -> Value {
        json!({"type": "result", "result": "VERDICT: pass", "total_cost_usd": cost, "duration_ms": 30000, "num_turns": 4, "usage": {"input_tokens": 10, "cache_read_input_tokens": 9000, "cache_creation_input_tokens": 2000, "output_tokens": 300}, "modelUsage": {"claude-opus-5-5": {}}})
    }

    #[test]
    fn a_json_result_gives_its_answer_and_plain_text_stays_as_it_is() {
        assert_eq!(answer("plain answer\n", "a@b.rules"), "plain answer\n");
        assert_eq!(answer("{\"type\":\"other\"}", "a@b.rules"), "{\"type\":\"other\"}");
    }

    #[test]
    fn each_run_is_recorded_under_its_task_and_step_and_summed_per_step() {
        let state = scratch("sum");
        record_in(state.as_path(), "fix@kebbie.rules", &result(0.12), 100).unwrap();
        record_in(state.as_path(), "fix@kebbie.rules", &result(0.08), 200).unwrap();
        record_in(state.as_path(), "fix@kebbie.assess", &result(0.30), 300).unwrap();
        let line: Value = serde_json::from_str(std::fs::read_to_string(file_in(state.as_path())).unwrap().lines().next().unwrap()).unwrap();
        assert_eq!((line["task"].as_str(), line["step"].as_str(), line["cache_read"].as_u64(), line["models"][0].as_str()), (Some("fix@kebbie"), Some("rules"), Some(9000), Some("claude-opus-5-5")));
        let report = report_in(state.as_path(), 0);
        assert!(report.lines().nth(1).unwrap().starts_with("assess") && report.contains("rules              2     $0.20    $0.100") && report.ends_with("$0.50"), "{report}");
        assert!(report_in(state.as_path(), 250).contains("assess") && !report_in(state.as_path(), 250).contains("rules"));
        assert_eq!(report_in(state.as_path(), 1000), "No helper run recorded in that time.");
    }
}

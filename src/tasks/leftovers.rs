use std::path::Path;
use std::time::{Duration, SystemTime};

use serde_json::Value;

use crate::herdr;
use crate::repo::name_of;
use super::pool::{Slot, SlotLock, same_path, slots, stop_programs, task_of, task_record};

pub(crate) const EVERY: u64 = 60;

// A task starting has a claimed worktree before its Space and its agent; so long after its claim, it is one that lost them.
const STARTING: Duration = Duration::from_secs(5 * 60);

// A Space herdr lists for the worktree, or else an agent working in it, means the task still runs, so nothing of its is left over; herdr unanswered leaves it alone.
fn without_its_space(slot: &Slot, spaces: Option<&[Value]>, agent_in: &dyn Fn(&Path) -> bool, now: SystemTime) -> bool {
    let Some(spaces) = spaces else { return false };
    let listed = spaces.iter().filter_map(|space| space["worktree"]["checkout_path"].as_str()).any(|path| same_path(Path::new(path), &slot.path));
    let claimed = task_record(&slot.path).and_then(|record| record.metadata().ok()?.modified().ok());
    !listed && !agent_in(&slot.path) && claimed.is_some_and(|claimed| now.duration_since(claimed).is_ok_and(|age| age >= STARTING))
}

// Under the slot lock, so a worktree a task is claiming this moment is never swept as free; an agent working in a free worktree is one kebbie did not start, whose work stays.
fn sweep(repo: &Path, spaces: Option<&[Value]>, procs: &Path, agent_in: &dyn Fn(&Path) -> bool, now: SystemTime) -> Vec<String> {
    let Ok(_alone) = SlotLock::take(repo) else { return Vec::new() };
    let Ok(slots) = slots(repo) else { return Vec::new() };
    slots.iter().filter_map(|slot| {
        let whose = if slot.free && !agent_in(&slot.path) {
            format!("{} (free)", name_of(&slot.path))
        } else if slot.task.is_some() && without_its_space(slot, spaces, agent_in, now) {
            format!("{} ({}, whose Space is gone)", name_of(&slot.path), task_of(slot))
        } else {
            return None;
        };
        stop_programs(&slot.path, procs).map(|line| format!("{whose}: {line}"))
    }).collect()
}

fn agent_in(procs: &Path) -> impl Fn(&Path) -> bool {
    let all = crate::task_processes::table(procs).unwrap_or_default();
    move |worktree: &Path| super::launch::task_tmp(worktree).is_ok_and(|tmp| crate::task_processes::agent_in(worktree, &tmp, &all))
}

// The keeper's look for programs a task left on a worktree no task runs in.
pub(crate) fn tick() -> Vec<String> {
    let procs = Path::new("/proc");
    if !procs.is_dir() {
        return Vec::new();
    }
    let spaces = herdr::workspaces().ok();
    let agent_in = agent_in(procs);
    crate::repo::pooled_checkouts().iter().flat_map(|repo| sweep(repo, spaces.as_deref(), procs, &agent_in, SystemTime::now())).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::repo::git;
    use crate::task_processes::tests::detached_in;
    use super::super::test_support::{cleanup, task_with_a_commit};

    fn space_on(path: &Path) -> Value {
        serde_json::json!({ "workspace_id": "w1", "worktree": { "checkout_path": path.to_string_lossy() } })
    }

    fn claimed_long_ago(slot: &Slot) {
        let record = task_record(&slot.path).unwrap();
        std::fs::write(&record, task_of(slot)).unwrap();
        std::fs::File::options().write(true).open(&record).unwrap().set_modified(SystemTime::now() - STARTING - Duration::from_secs(1)).unwrap();
    }

    #[test]
    fn a_program_left_on_a_free_worktree_is_stopped_unless_an_agent_works_there() {
        if !Path::new("/proc").is_dir() {
            return;
        }
        let (dir, origin, slot, upstream) = task_with_a_commit("billing");
        git(&slot.path, &["switch", "--quiet", "--detach", &crate::repo::tracking(&upstream)]).unwrap();
        git(&dir, &["branch", "-D", "billing"]).unwrap();
        std::fs::remove_file(task_record(&slot.path).unwrap()).unwrap();
        let server = detached_in(&slot.path);
        assert!(sweep(&dir, None, Path::new("/proc"), &|_| true, SystemTime::now()).is_empty(), "a Claude kebbie did not start works there");
        let said = sweep(&dir, None, Path::new("/proc"), &|_| false, SystemTime::now());
        assert!(server.gone(), "{said:?}");
        assert_eq!(said, vec![format!("{} (free): stopped 1 program: sleep (pid {})", name_of(&slot.path), server.pid)]);
        cleanup(dir, origin, &slot);
    }

    #[test]
    fn a_task_whose_space_is_gone_loses_its_programs_and_one_still_running_keeps_them() {
        if !Path::new("/proc").is_dir() {
            return;
        }
        let (dir, origin, slot, _) = task_with_a_commit("billing");
        claimed_long_ago(&slot);
        let server = detached_in(&slot.path);
        assert!(sweep(&dir, None, Path::new("/proc"), &|_| false, SystemTime::now()).is_empty(), "herdr unanswered says nothing of its Space");
        assert!(sweep(&dir, Some(&[space_on(&slot.path)]), Path::new("/proc"), &|_| false, SystemTime::now()).is_empty(), "its Space is listed");
        assert!(sweep(&dir, Some(&[]), Path::new("/proc"), &|_| true, SystemTime::now()).is_empty(), "its agent still works there");
        assert!(sweep(&dir, Some(&[]), Path::new("/proc"), &|_| false, SystemTime::now() - STARTING).is_empty(), "a task just claimed may not have its Space yet");
        let said = sweep(&dir, Some(&[]), Path::new("/proc"), &|_| false, SystemTime::now());
        assert!(server.gone(), "{said:?}");
        assert_eq!(said, vec![format!("{} (billing, whose Space is gone): stopped 1 program: sleep (pid {})", name_of(&slot.path), server.pid)]);
        cleanup(dir, origin, &slot);
    }
}

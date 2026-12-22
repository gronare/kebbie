use super::lab::*;

fn reports(lab: &Lab, state: &str, said: &str) -> String {
    let worktree = lab.item("simulator")["path"].as_str().unwrap().to_string();
    let output = lab.run_as("simulator@app", &["-C", &worktree, "report", "--state", state, "--next", "nothing", said]);
    assert!(output.status.success(), "{}\n{}", stdout(&output), stderr(&output));
    stdout(&output)
}

fn unnamed(lab: &Lab) -> usize {
    lab.to_lead().iter().filter(|text| text.contains("naming no task it waits for")).count()
}

#[test]
fn a_task_that_waits_for_the_leads_go_shows_it_and_the_lead_gets_no_notice_of_what_it_knows() {
    let lab = Lab::new("lead-wait");
    let worktree = lab.start("simulator", "Test on the build machine", &[]);
    reports(&lab, "blocked", "waits for a service that is down");
    assert_eq!(unnamed(&lab), 1, "a wait the lead has not heard of still reaches it: {:?}", lab.to_lead());

    reports(&lab, "working", "building");
    let asked = lab.run_as("simulator@app", &["-C", worktree.to_str().unwrap(), "tell", "lead", "May I take the build machine now?"]);
    assert!(asked.status.success(), "{}\n{}", stdout(&asked), stderr(&asked));
    reports(&lab, "blocked", "waits for its turn on the build machine");
    assert_eq!(unnamed(&lab), 1, "the lead was just asked: {:?}", lab.to_lead());

    let waits = lab.run_as("lead", &["-C", lab.app(), "wait", "simulator", "--on-lead", "its turn on the build machine"]);
    assert!(waits.status.success(), "{}\n{}", stdout(&waits), stderr(&waits));
    let item = lab.item("simulator");
    assert_eq!(item["group"], "WAITING ON", "{item}");
    assert!(item["summary"].as_str().unwrap().contains("Waits for the lead: its turn on the build machine"), "{item}");
    assert!(stdout(&lab.run_as("lead", &["-C", lab.app(), "wait"])).contains("simulator@app waits for the lead: its turn on the build machine"));
    assert!(reports(&lab, "blocked", "still in line").contains("still waits for the lead"));

    let go = lab.run_as("lead", &["-C", lab.app(), "wait", "simulator", "--off"]);
    assert!(go.status.success(), "{}\n{}", stdout(&go), stderr(&go));
    assert_ne!(lab.item("simulator")["group"], "WAITING ON");
    assert_eq!(unnamed(&lab), 1, "{:?}", lab.to_lead());
}

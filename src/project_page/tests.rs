use std::fs;

use super::*;

fn shop(state: &Path) {
    crate::projects::start(state, &crate::projects::Start { name: "shop", goal: Some("A shop that sells coffee"), from: Some("vault:Projects/shop.md"), repos: &["web"] }, 7, &|name| Ok(name.to_string()), &|_| Some(String::new())).unwrap();
}

fn landed(state: &Path, address: &str, image: Option<&Path>) {
    crate::projects::join(state, address, "shop").unwrap();
    let mut built = vec!["The cart shows shipping.".to_string()];
    if let Some(image) = image {
        built.push(format!("![the cart]({})", image.display()));
    }
    let decision = crate::card::Decision { text: "Shipping shows in the cart".to_string(), by: crate::card::By::You, source: None, at: None, replaced_by: None, obstacle: None };
    let data = crate::card::Data { version: 1, changed_at: None, headline: "The cart counts shipping".to_string(), built, decisions: vec![decision], noticed: Vec::new(), recorded: Vec::new(), previous: None };
    crate::card::save(state, address, &data).unwrap();
    crate::projects::leave(state, address);
    crate::report::forget_card_in(state, address, crate::project_landed::Leaving::Landed { onto: "main" });
}

fn asked(id: &str, from: &str, text: &str, mock: Option<&str>) -> Message {
    let question = crate::messages::Question { options: Vec::new(), recommend: 0, plan: None, plan_at: None, comment: Vec::new(), answered: false, waits: true, relayed: None, mock: mock.map(str::to_string), images: Vec::new(), open_question: None, secret: None };
    Message { id: id.to_string(), at: 100, from: from.to_string(), to: "you".to_string(), text: text.to_string(), held: false, report: None, ended: false, question: Some(question), about: None, kind: None, landed: None, why: None, forced: false, fyi: false }
}

#[test]
fn the_page_shows_what_landed_what_runs_what_waits_and_every_mock() {
    let root = crate::sh::test_dir("project-page-data");
    let state = root.join("state");
    shop(&state);
    fs::write(root.join("cart.png"), "pixels").unwrap();
    landed(&state, "cart@web", Some(&root.join("cart.png")));
    crate::projects::join(&state, "pay@web", "shop").unwrap();
    crate::state::write(&state.join("titles").join("pay@web"), "Pay by card\n").unwrap();
    crate::journey::note(&state, "pay@web", 50, "working", None);
    let messages = vec![
        asked("1", "pay@web", "Pay by card or Swish? Both on one page.", None),
        asked("2", "cart@web", "The cart, two screens https://claude.ai/artifact/cart", Some("https://claude.ai/artifact/cart")),
        asked("3", "solo@web", "Not the shop's", None),
        asked("4", "shop.lead", "Approve the spec?", None),
    ];
    let open = [&messages[0], &messages[2], &messages[3]];
    let data = data(&state, "shop", &messages, &open, 200).unwrap();
    assert_eq!((data["name"].as_str(), data["goal"].as_str(), data["from"].as_str()), (Some("shop"), Some("A shop that sells coffee"), Some("vault:Projects/shop.md")));
    let card = &data["landed"][0];
    let id = card["id"].as_str().unwrap();
    assert_eq!((card["headline"].as_str(), card["built"][0].as_str(), card["decisions"][0]["by"].as_str()), (Some("The cart counts shipping"), Some("The cart shows shipping."), Some("you")));
    assert_eq!(card["built"][1], json!({ "i": format!("image/{id}/cart.png"), "a": "the cart" }), "a screenshot is served beside the page");
    assert_eq!(data["running"], json!([{ "task": "pay@web", "title": "Pay by card", "phase": "working" }]), "a task that ended is not running");
    let waiting: Vec<&str> = data["waiting"].as_array().unwrap().iter().map(|wait| wait["text"].as_str().unwrap()).collect();
    assert_eq!(waiting, ["Pay by card or Swish? Both on one page.", "Approve the spec?"], "the project's tasks and its lead wait on the user; another task's question is not the project's");
    assert_eq!(data["mocks"], json!([{ "from": "cart@web", "text": "The cart, two screens", "url": "https://claude.ai/artifact/cart", "reviewing": false, "comments": null, "at": 100 }]), "a mock of a task that landed stays listed, done");
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn the_page_and_its_images_show_only_behind_the_token_for_an_open_project() {
    let root = crate::sh::test_dir("project-page-routes");
    let state = root.join("state");
    shop(&state);
    fs::write(root.join("cart.png"), "pixels").unwrap();
    landed(&state, "cart@web", Some(&root.join("cart.png")));
    let token = "0123456789abcdef0123456789abcdef";
    let get = |path: &str| crate::journey_page::answer(&format!("/{token}/{path}"), token, &state, 200);
    let page = get("project/shop/");
    assert!(page.status == "200 OK" && page.text().contains("fetch('data.json'"), "the page reads its data beside itself");
    assert_eq!(get("project/shop").status, "301 Moved Permanently");
    assert!(get("project/shop/data.json").text().contains("The cart counts shipping"));
    let id = crate::project_landed::all(&state, "shop")[0].0.clone();
    let image = get(&format!("project/shop/image/{id}/cart.png"));
    assert_eq!((image.status, image.kind, image.body.as_slice()), ("200 OK", "image/png", b"pixels".as_slice()));
    for refused in [format!("project/shop/image/{id}/card.json"), format!("project/shop/image/{id}/../../x"), "project/billing/".to_string(), "project/../shop/".to_string()] {
        assert_eq!(get(&refused).status, "404 Not Found", "{refused}");
    }
    assert_eq!(crate::journey_page::answer("/project/shop/", token, &state, 200).status, "404 Not Found", "no page without the token");
    crate::projects::close(&state, "shop").unwrap();
    assert_eq!(get("project/shop/").status, "404 Not Found", "a closed project has no page");
    fs::remove_dir_all(root).unwrap();
}

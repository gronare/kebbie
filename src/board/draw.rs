use std::time::Duration;

use ratatui::layout::{Constraint, Layout, Margin, Rect};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Paragraph, Wrap};
use ratatui::Frame;

use crate::area_page;
use crate::keys::{self, Ctx};
use super::card::{draw_card, draw_fullscreen};
use super::columns::{backlog_lines, work_lines};
use super::confirm::{draw_claimed, draw_dismiss, draw_done, draw_drop, draw_queued, draw_restart_lead, draw_reset};
use super::detail::draw_panel;
use super::editor::draw_editor;
use super::header::header;
use super::inbox::draw_questions;
use super::input::{draw_filter, draw_input};
use super::link::{link_cells, link_urls, start_noting, take_noted};
use crate::notice::Notice;
use super::notices::{TOAST_FOR, draw_notice, draw_toast};
use super::message_log::{Fold, messages_height, messages_lines};
use super::{App, Column, Hit, Mode, Page};
use super::options::draw_options;
use super::push::draw_push;
use super::keys_window;
use super::status_bar::{hint_hits, hint_lines, status_lines};
use super::widgets::{MAUVE, MUTED, PEACH, RED, SUBTEXT, TEAL, TEXT, YELLOW, modal, render_column, style};

pub(super) fn draw(frame: &mut Frame, app: &mut App) {
    app.hits.clear();
    app.links.clear();
    start_noting();
    let full = frame.area();
    let area = full.inner(Margin { horizontal: 2, vertical: 1 });
    let fold = if app.page == Page::Work { app.fold } else { Fold::Hidden };
    let lead_line = app.lead_line_for(area.width as usize).filter(|_| app.page == Page::Work);
    let hub_line = app.hub_banner.clone().filter(|_| app.page == Page::Work).map(|refusal| format!("{refusal} · {} hub", keys::map().label(keys::Act::Hub)));
    let context_line = app.context_line_for(area.width as usize).filter(|_| app.page == Page::Work);
    let promises_line = app.promises_line_for(area.width as usize).filter(|_| app.page == Page::Work);
    let standing = if app.page == Page::Work { app.standing_lines_for(area.width as usize) } else { Vec::new() };
    let banners = standing.into_iter().map(|line| Some((line, TEAL, None))).chain([lead_line.map(|line| (line, MAUVE, Some(keys::Act::RestartLead))), context_line.map(|line| (line, PEACH, Some(keys::Act::RestartLead))), hub_line.map(|line| (line, YELLOW, Some(keys::Act::Hub))), promises_line.map(|line| (line, SUBTEXT, None))]).flatten().collect::<Vec<_>>();
    app.beside.shown = matches!(app.page, Page::Work | Page::Backlog) && app.error.is_none() && app.loaded && app.column != Column::Backlog && area.width >= 86;
    let (full_hints, short_hints) = match app.page {
        Page::Work | Page::Backlog => hint_lines(app.ctx(), app.selected_s_opens(), app.lead_chat.is_some(), app.selected_steps(), &app.pane_hints()),
        Page::Areas => area_page::Page::hint_lines(),
        Page::Routines => crate::routine_page::Page::hint_lines(),
        Page::Settings => app.settings.hint_lines(),
    };
    let updates: &[(String, String)] = if app.page == Page::Work { &app.updates } else { &[] };
    let (full_hints, short_hints) = match app.subtask_keys().filter(|_| app.page == Page::Work) {
        Some(inside) => (inside.clone(), inside),
        None => (full_hints, short_hints),
    };
    let mut status = status_lines(full_hints, short_hints, updates, app.usage.as_ref(), area.width as usize, super::clock::now());
    if let Some(text) = app.leaving_line().or_else(|| app.notice.as_ref().filter(|(_, at)| at.elapsed() < Duration::from_secs(3)).map(|(text, _)| text.clone()))
        && let Some(last) = status.last_mut()
    {
        *last = Line::from(Span::styled(text, style(PEACH)));
    }
    let [top, _, lead_area, body, messages_area, bottom] = Layout::vertical([
        Constraint::Length(1), Constraint::Length(1), Constraint::Length(if banners.is_empty() { 0 } else { banners.len() as u16 + 1 }), Constraint::Min(3), Constraint::Length(messages_height(fold, full.height)), Constraint::Length(status.len() as u16),
    ]).areas(area);
    let (line, tabs) = header(app, top.width);
    frame.render_widget(Paragraph::new(line), top);
    let tab_hits: Vec<(Rect, Hit)> = tabs.into_iter().map(|(x, width, page)| (Rect::new(top.x + x, top.y, width, 1), Hit::Tab(page))).collect();
    if app.page == Page::Areas {
        frame.render_widget(Paragraph::new(status), bottom);
        app.areas.draw(frame, body);
        if app.areas.is_normal() && matches!(app.mode, Mode::Normal) {
            draw_corner(frame, app);
        }
        app.hits = if app.areas.is_normal() { tab_hits } else { Vec::new() };
        return;
    }
    if app.page == Page::Routines {
        frame.render_widget(Paragraph::new(status), bottom);
        app.routines.draw(frame, body);
        if app.routines.is_normal() && matches!(app.mode, Mode::Normal) {
            draw_corner(frame, app);
        }
        app.hits = if app.routines.is_normal() { tab_hits } else { Vec::new() };
        return;
    }
    if app.page == Page::Settings {
        frame.render_widget(Paragraph::new(status), bottom);
        app.settings.draw(frame, body);
        if app.settings.is_normal() && matches!(app.mode, Mode::Normal) {
            draw_corner(frame, app);
        }
        app.hits = if app.settings.is_normal() { tab_hits } else { Vec::new() };
        return;
    }
    let mut tab_hits = tab_hits;
    for (index, (line, color, act)) in banners.into_iter().enumerate() {
        let row = Rect { y: lead_area.y + index as u16, height: 1, ..lead_area };
        frame.render_widget(Paragraph::new(Span::styled(line, style(color))), row);
        if let Some(act) = act {
            tab_hits.push((row, Hit::Key(keys::map().code(act))));
        }
    }
    let panes = if matches!(app.page, Page::Work | Page::Backlog) { app.pane_hints() } else { Vec::new() };
    tab_hits.extend(hint_hits(&status, bottom, app.ctx(), app.selected_s_opens(), app.lead_chat.is_some(), app.selected_steps(), &panes));
    frame.render_widget(Paragraph::new(status), bottom);
    let (message_lines, first_message) = messages_lines(app, fold, messages_area.height as usize, messages_area.width as usize);
    let shown_messages = message_lines.len();
    frame.render_widget(Paragraph::new(message_lines), messages_area);
    if app.in_messages && fold == Fold::Open {
        super::background::paint(frame.buffer_mut(), messages_area, app.focus_tint);
    }
    match fold {
        Fold::Hidden => {}
        Fold::Line => tab_hits.push((messages_area, Hit::Messages(None))),
        Fold::Open => {
            tab_hits.push((Rect { height: 1, ..messages_area }, Hit::Messages(None)));
            for row in 1..shown_messages.min(messages_area.height as usize) {
                let index = first_message + row - 1;
                if index < app.messages.len() {
                    tab_hits.push((Rect::new(messages_area.x, messages_area.y + row as u16, messages_area.width, 1), Hit::Messages(Some(index))));
                }
            }
        }
    }

    app.beside.shown = false;
    if let Some(error) = &app.error {
        frame.render_widget(Paragraph::new(Span::styled(error.clone(), style(RED))).wrap(Wrap { trim: false }), body);
    } else if !app.loaded {
        frame.render_widget(Paragraph::new(Span::styled("looking around…", style(MUTED))), body);
    } else if app.column == Column::Backlog {
        let (backlog, backlog_selected, backlog_rows) = backlog_lines(app, body.width as usize);
        render_column(frame, body, backlog, backlog_selected, backlog_rows, &mut app.hits);
    } else if full.width >= 150 {
        let [work_area, _, panel_area, _, backlog_area] = Layout::horizontal([
            Constraint::Percentage(33), Constraint::Length(2), Constraint::Percentage(38), Constraint::Length(3), Constraint::Min(20),
        ]).areas(body);
        let (work, work_selected, work_rows) = work_lines(app, work_area.width as usize, false, work_area.height as usize);
        render_column(frame, work_area, work, work_selected, work_rows, &mut app.hits);
        app.hits.push((work_area, Hit::Tasks));
        draw_panel(frame, app, panel_area);
        app.draw_beside(frame, backlog_area);
        app.tint_focused(frame, work_area, backlog_area);
    } else if body.width >= 86 {
        let [work_area, _, backlog_area] = Layout::horizontal([Constraint::Percentage(54), Constraint::Length(4), Constraint::Min(20)]).areas(body);
        let (work, work_selected, work_rows) = work_lines(app, work_area.width as usize, true, work_area.height as usize);
        render_column(frame, work_area, work, work_selected, work_rows, &mut app.hits);
        app.hits.push((work_area, Hit::Tasks));
        app.draw_beside(frame, backlog_area);
        app.tint_focused(frame, work_area, backlog_area);
    } else {
        let (lines, work_selected, rows) = work_lines(app, body.width as usize, true, body.height as usize);
        render_column(frame, body, lines, work_selected, rows, &mut app.hits);
        app.hits.push((body, Hit::Tasks));
    }

    let mut modal_hits = Vec::new();
    if let Mode::ItemCard(card) = &mut app.mode {
        super::item_card::draw_item_card(frame, card);
    }
    match &app.mode {
        Mode::Normal | Mode::ItemCard(_) | Mode::Subtasks => {}
        Mode::SubtaskCard(_) => super::subtasks::draw(frame, app),
        Mode::SubtaskOptions(index) => modal_hits = super::subtasks::draw_options(frame, app, *index),
        Mode::NewTask(new) => super::new_task::draw(frame, new),
        Mode::Options(index) => modal_hits = draw_options(frame, app, *index),
        Mode::ReviewMenu(menu) => modal_hits = super::send_review::draw_review_menu(frame, menu),
        Mode::Questions(_) => modal_hits = draw_questions(frame, app),
        Mode::Hub(window) => super::hub_window::draw(frame, window),
        Mode::Next(window) => {
            let mut window = *window;
            modal_hits = super::next_window::draw(frame, &app.next(), &mut window, super::clock::now());
            app.mode = Mode::Next(window);
        }
        Mode::PushAll { order, choice, .. } => modal_hits = super::next_window::draw_push_all(frame, order, *choice),
        Mode::Device { id, .. } => modal_hits = super::next_window::draw_device(frame, app.devices.iter().find(|request| request.key() == *id), super::clock::now()),
        Mode::Update => super::update_window::draw(frame, app),
        Mode::AgentUpdates => super::agent_updates::draw(frame, app),
        Mode::ModelMove => super::model_move::draw(frame, app),
        Mode::Report { id, shown, scroll, read, nudged } => {
            let drawn = super::bug_report::draw_report(frame, id, shown, *scroll, *read, *nudged);
            if let Mode::Report { scroll, read, .. } = &mut app.mode {
                (*scroll, *read) = drawn;
            }
        }
        Mode::ReportAll { shown, scroll, read, nudged } => {
            let drawn = super::bug_report::draw_all(frame, shown, *scroll, *read, *nudged);
            if let Mode::ReportAll { scroll, read, .. } = &mut app.mode {
                (*scroll, *read) = drawn;
            }
        }
        Mode::NoteCard { key, scroll, nudged } => {
            let (key, nudged) = (key.clone(), *nudged);
            let drawn = super::note_card::draw_note_card(frame, app, &key, *scroll, nudged);
            app.mode = Mode::NoteCard { key, scroll: drawn, nudged };
        }
        Mode::TaskNote { .. } => super::note_window::draw(frame, app),
        Mode::Comment { id, scroll, nudged } => {
            let (id, nudged) = (*id, *nudged);
            let drawn = super::comments::draw_comment(frame, app, id, *scroll, nudged);
            app.mode = Mode::Comment { id, scroll: drawn, nudged };
        }
        Mode::Card { .. } => modal_hits = draw_card(frame, app),
        Mode::Fullscreen { .. } => draw_fullscreen(frame, app),
        Mode::Help(scroll) => {
            let mut scroll = *scroll;
            let page = if app.column == Column::Backlog { Ctx::Backlog } else { Ctx::Work };
            keys_window::draw(frame, keys::map(), page, app.lead_chat.is_some(), keys_window::update_hint(&app.updates).as_deref(), &crate::shown_kebbie(), &mut scroll);
            app.mode = Mode::Help(scroll);
        }
        Mode::Message(text) => match Notice::parse(text) {
            Some(notice) => draw_notice(frame, &notice, app.shown.as_ref()),
            None => {
                let mut lines: Vec<Line> = text.lines().map(|line| Line::from(Span::styled(line.to_string(), style(TEXT)))).collect();
                lines.push(Line::from(Span::styled("any key closes", style(MUTED))));
                let title = app.shown.as_ref().map_or("kebbie".to_string(), |subject| subject.kind.clone());
                modal(frame, title, lines, 96);
            }
        },
        Mode::ConfirmReset { name, nudged, .. } => draw_reset(frame, name, *nudged),
        Mode::ConfirmDone { name, discards, nudged, .. } => draw_done(frame, name, discards, *nudged),
        Mode::ConfirmDismiss { name, nudged, .. } => draw_dismiss(frame, name, *nudged),
        Mode::ConfirmUnreviewed { item, nudged, .. } => super::confirm::draw_unreviewed(frame, item, *nudged),
        Mode::ConfirmQueued { name, about, now, nudged } => draw_queued(frame, name, about, *now, *nudged),
        Mode::ConfirmClaimed { entry, about, machine, nudged } => draw_claimed(frame, &entry.title, about, machine, *nudged),
        Mode::ConfirmDrop { name, force, nudged, .. } => draw_drop(frame, name, *force, *nudged),
        Mode::RestartLead(index) => modal_hits = draw_restart_lead(frame, *index, &app.restart_why),
        Mode::FixedOptions(index) => modal_hits = super::bug_report::draw_fixed_options(frame, app.fixed.as_ref(), *index),
        Mode::Park { name, index, date, .. } => modal_hits = super::park::draw_park(frame, name, *index, date.as_deref()),
        Mode::Filter { buffer } => draw_filter(frame, app, buffer),
        Mode::ConfirmPush { .. } => modal_hits = draw_push(frame, app),
        Mode::EditMessage(editor) => draw_editor(frame, editor),
        Mode::CheckingLead(_) => {
            modal(frame, "lead".to_string(), vec![Line::from(Span::styled("Checking the lead…", style(TEXT))), Line::from(Span::styled("esc closes", style(MUTED)))], 72);
        }
        Mode::PushOpening { label, .. } => {
            modal(frame, "push".to_string(), vec![Line::from(Span::styled(label.clone(), style(TEXT))), Line::from(Span::styled("esc closes", style(MUTED)))], 72);
        }
        Mode::Input { label, buffer, .. } => draw_input(frame, label, buffer),
        Mode::Chat(chat) => super::chat::draw_chat(frame, chat, &app.queued_for(&chat.address), &app.side_for(&chat.address), app.price_for(&chat.address)),
    }
    if matches!(app.mode, Mode::Normal) {
        draw_corner(frame, app);
    }
    if matches!(app.mode, Mode::Normal | Mode::Subtasks) {
        app.hits.extend(tab_hits);
    } else {
        app.hits = modal_hits;
    }
    link_urls(frame.buffer_mut(), &take_noted());
    for link in &app.links {
        link_cells(frame.buffer_mut(), link);
    }
}

// Bottom right: the board's last toast, and above it a line for each job under way.
fn draw_corner(frame: &mut Frame, app: &mut App) {
    if app.toast.as_ref().is_some_and(|toast| toast.at.elapsed() >= TOAST_FOR) {
        app.toast = None;
    }
    let top = app.toast.as_ref().and_then(|toast| draw_toast(frame, toast));
    super::jobs::draw_jobs(frame, app, top);
}

#[cfg(test)]
mod tests {
    use crate::board::test_support::*;
    use crate::backlog::Entry;
    use crate::messages;
    use crate::board::message_log::Fold;
    use crate::board::{Column, Mode};
    use ratatui::crossterm::event::KeyCode;

    #[test]
    fn at_170_columns_the_selected_task_has_a_detail_panel_between_work_and_its_card_and_its_link_only_there() {
        let mut app = test_app(vec![served("search-filters"), crate::status::tests::task(Some("working"), None, 0)]);
        with_detail(&mut app);
        let (rows, buffer) = render(&mut app, 170, 40);
        let screen = rows.join("\n");
        let urls = find(&rows, "https://wt2.web.test");
        assert_eq!(urls.len(), 1, "{screen}");
        let (work_x, _) = find(&rows, "WORK")[0];
        let (backlog_x, _) = find(&rows, "CARD")[0];
        assert!(work_x < urls[0].0 && urls[0].0 < backlog_x, "the address is in the middle column: {screen}");
        let (x, y) = urls[0];
        assert_eq!(link_of(&buffer[(x as u16, y as u16)]).map(|link| link.0).as_deref(), Some("https://wt2.web.test"), "the panel's address is a link");
        assert!(screen.contains("search-filters · wt2.web · 2 ahead · 0 behind") && screen.contains("a1f3c2e Wire the price filter"), "{screen}");
        assert!(screen.contains("worker  ○ off · b starts it") && screen.contains("changed app/filters.rb"), "{screen}");
        let row = rows.iter().find(|row| row.contains("▌○ search-filters")).unwrap_or_else(|| panic!("{screen}"));
        assert!(row[..row.find('│').unwrap()].trim_end().ends_with('●'), "a running server is a dot on its row: {row}");
        assert!(!screen.contains(" web https://"), "no web line under the row: {screen}");
    }

    #[test]
    fn below_86_columns_work_stands_alone_and_the_card_opens_only_as_a_window() {
        let mut app = test_app(vec![served("search-filters"), crate::status::tests::task(Some("working"), None, 0)]);
        with_detail(&mut app);
        let (rows, _) = render(&mut app, 84, 50);
        let screen = rows.join("\n");
        let (_, work_y) = find(&rows, "WORK")[0];
        let (_, row_y) = find(&rows, "▌○ search-filters")[0];
        let (_, url_y) = find(&rows, "https://wt2.web.test")[0];
        assert!(work_y < row_y && row_y < url_y, "{screen}");
        assert!(find(&rows, "CARD").is_empty(), "no card under the tasks: {screen}");
        assert!(!screen.contains("a1f3c2e Wire"), "the panel's commit line stays in the wide panel: {screen}");
        assert!(rows[row_y].trim_end().ends_with('●'), "{}", rows[row_y]);
        press(&mut app, key(KeyCode::Right));
        assert!(!app.beside.focused, "→ focuses no card that is not on screen");
    }

    #[test]
    fn at_112_columns_work_and_its_card_sit_side_by_side_with_the_details_unfolded_in_work() {
        let mut app = test_app(vec![served("search-filters"), crate::status::tests::task(Some("working"), None, 0)]);
        with_detail(&mut app);
        let (rows, buffer) = render(&mut app, 112, 40);
        let screen = rows.join("\n");
        let (work_x, work_y) = find(&rows, "WORK")[0];
        let (backlog_x, backlog_y) = find(&rows, "CARD")[0];
        assert!(work_y == backlog_y && work_x < backlog_x, "{screen}");
        let (_, row_y) = find(&rows, "▌○ search-filters")[0];
        let urls = find(&rows, "https://wt2.web.test");
        assert_eq!(urls.len(), 1, "{screen}");
        let (url_x, url_y) = urls[0];
        assert!(url_y > row_y && url_x < backlog_x, "the details unfold under the row, in Work: {screen}");
        assert_eq!(link_of(&buffer[(url_x as u16, url_y as u16)]).map(|link| link.0).as_deref(), Some("https://wt2.web.test"));
        assert!(!screen.contains("a1f3c2e Wire"), "the panel's commit line stays in the wide panel: {screen}");
    }

    #[test]
    fn untrusted_text_on_the_board_never_carries_a_terminal_escape_into_a_cell() {
        let mut item = crate::status::tests::task(Some("idle"), Some("needs-you"), 1);
        item.name = format!("task {ESCAPES}");
        item.place = format!("repo{ESCAPES}");
        item.report.as_mut().unwrap().text = format!("report {ESCAPES}");
        item.report.as_mut().unwrap().report.as_mut().unwrap().next = format!("next {ESCAPES}");
        let mut question = messages::fold(QUESTION).remove(0);
        question.text = format!("question {ESCAPES}");
        question.question.as_mut().unwrap().options[0].0 = format!("label {ESCAPES}");
        item.question = Some(question.clone());
        let mut app = test_app(vec![item]);
        app.fold = Fold::Open;
        let mut message = messages::fold(QUESTION).remove(0);
        message.text = format!("message {ESCAPES}");
        message.from = format!("from{ESCAPES}");
        app.messages = vec![message];
        app.questions = vec![question];
        let (rows, buffer) = render(&mut app, 170, 40);
        no_escape_reaches_the_terminal(&buffer, "the work and messages panels");
        assert!(rows.join("\n").contains("task ]8;;https://evil.example\\click]8;"), "the text shows, stripped of its control characters: {}", rows.join("\n"));
        app.open_questions(Some(0));
        let (_, buffer) = render(&mut app, 170, 40);
        no_escape_reaches_the_terminal(&buffer, "the question window");
        app.mode = Mode::Message(format!("result {ESCAPES}"));
        let (_, buffer) = render(&mut app, 100, 30);
        no_escape_reaches_the_terminal(&buffer, "a result window");
        app.mode = Mode::Normal;
        app.column = Column::Backlog;
        app.backlog.entries.push(Entry { source: "local".to_string(), title: format!("entry {ESCAPES}"), priority: "high".to_string(), area: "app".to_string(), reference: "local:x".to_string(), summary: format!("about {ESCAPES}"), age: "3 d".to_string(), shape: Default::default() });
        let (_, buffer) = render(&mut app, 170, 40);
        no_escape_reaches_the_terminal(&buffer, "the backlog column");
    }

    #[test]
    fn bidi_overrides_and_zero_width_characters_in_untrusted_text_never_reach_a_cell() {
        let mut item = crate::status::tests::task(Some("idle"), None, 0);
        item.name = "push\u{202e}tpircs\u{200b}\u{feff}\u{2066}x".to_string();
        let mut app = test_app(vec![item]);
        let (rows, buffer) = render(&mut app, 120, 30);
        for hidden in ['\u{202e}', '\u{200b}', '\u{feff}', '\u{2066}'] {
            assert!(!buffer.content.iter().any(|cell| cell.symbol().contains(hidden)), "{hidden:?} was drawn");
        }
        assert!(rows.join("\n").contains("pushtpircsx"), "{}", rows.join("\n"));
    }
}

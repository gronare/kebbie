use ratatui::style::{Color, Style};
use ratatui::text::{Line, Span};

use crate::backlog;
use crate::fetch;
use crate::keys::{self, Act};
use crate::status::Group;
use super::{App, Page};
use super::widgets::{BLUE, FAINT, GREEN, MANTLE, MAUVE, MUTED, PEACH, SUBTEXT, SURFACE, TEAL, YELLOW, bold, plural, style};

fn pill(text: String, color: Color, lit: bool) -> Vec<Span<'static>> {
    let color = if lit { color } else { FAINT };
    vec![Span::styled(format!(" {text} "), Style::new().fg(color).bg(MANTLE)), Span::raw(" ")]
}

// A pushed task's check waits under To check, which counts it; the questions pill counts what needs an answer now.
fn is_check(app: &App, question: &crate::messages::Message) -> bool {
    app.tasks.iter().any(|item| item.group() == Group::ToCheck && item.check.as_ref().and_then(|held| held.asked.as_deref()) == Some(question.id.as_str()))
}

fn pills(app: &App, compact: bool) -> Vec<Span<'static>> {
    let count = |group: Group| app.tasks.iter().filter(|item| item.group() == group && app.folded(item).is_none()).count();
    let (needs, working, review, ready) = (count(Group::NeedsYou) + app.devices.len() + app.work_asks().len() + app.questions_without_row(), count(Group::Working), count(Group::InReview), count(Group::ReadyToPush));
    let ci = count(Group::CiRunning);
    let checks = count(Group::ToCheck);
    let questions = app.questions.iter().filter(|question| !is_check(app, question)).count();
    let accept: usize = app.tasks.iter().filter(|item| app.folded(item).is_none()).map(super::steps::accept_count).sum();
    let title = app.project.as_ref().map_or_else(|| "kebbie".to_string(), |project| format!("kebbie · {project}"));
    let mut spans = vec![Span::styled(title, bold(MAUVE)), Span::raw(if compact { "  " } else { "   " })];
    if compact {
        let offers = super::bug_report::indicator(&app.offers, true);
        if let Some(pill_text) = app.update_pill() {
            spans.extend(pill(pill_text.split(' ').next().unwrap_or_default().to_string(), MAUVE, true));
        }
        for (shown, color, lit) in [(format!("● {needs}"), PEACH, needs > 0), (format!("◐ {working}"), BLUE, working > 0), (format!("◇ {review}"), TEAL, review > 0), (format!("✓ {ready}"), GREEN, ready > 0), (format!("◌ {checks}"), SUBTEXT, checks > 0), (format!("◆ {accept}"), YELLOW, accept > 0), (format!("⧗ {ci}"), YELLOW, ci > 0), (format!("? {questions}"), YELLOW, questions > 0), (offers.clone().unwrap_or_default(), YELLOW, offers.is_some()), (format!("↻ {}", app.stale.len()), MAUVE, !app.stale.is_empty()), ("☾".to_string(), MAUVE, app.away)] {
            if lit {
                spans.extend(pill(shown, color, true));
            }
        }
        return spans;
    }
    spans.extend(pill(format!("● {needs} need you"), PEACH, needs > 0));
    spans.extend(pill(format!("◐ {working} working"), BLUE, working > 0));
    if review > 0 {
        spans.extend(pill(format!("◇ {review} in review"), TEAL, true));
    }
    spans.extend(pill(format!("✓ {ready} ready to push"), GREEN, ready > 0));
    if checks > 0 {
        spans.extend(pill(format!("◌ {checks} to check"), SUBTEXT, true));
    }
    if accept > 0 {
        spans.extend(pill(format!("◆ {accept} to accept"), YELLOW, true));
    }
    if ci > 0 {
        spans.extend(pill(format!("⧗ {ci} CI running"), YELLOW, true));
    }
    spans.extend(pill(format!("? {}", plural(questions, "question")), YELLOW, questions > 0));
    if let Some(offers) = super::bug_report::indicator(&app.offers, false) {
        spans.extend(pill(offers, YELLOW, true));
    }
    if !app.stale.is_empty() {
        spans.extend(pill(format!("↻ {} stale", app.stale.len()), MAUVE, true));
    }
    if app.away {
        spans.extend(pill("☾ away".to_string(), MAUVE, true));
    }
    if let Some(update) = app.update_pill() {
        spans.extend(pill(update, MAUVE, true));
    }
    if app.project.is_some() {
        let link = app.progress_link.as_deref().map(|link| format!(" {link}")).unwrap_or_default();
        spans.extend(pill(format!("▤ progress{link} · {}", keys::map().label(Act::Progress)), TEAL, true));
    }
    if app.lead_chat == Some(true) {
        spans.extend(pill(format!("◧ chat hidden · {}", keys::map().label(Act::HideChat)), MAUVE, true));
    }
    spans
}

pub(super) fn header(app: &App, width: u16) -> (Line<'static>, Vec<(u16, u16, Page)>) {
    let mut spans = pills(app, false);
    let shown = app.shown_page();
    let fresh = match shown {
        Page::Work => String::new(),
        Page::Backlog => format!("backlog: {}   ", backlog::freshness(&app.sources, &app.backlog)),
        Page::Areas => format!("vault index: {}   ", backlog::age(app.areas.synced)),
        Page::Routines | Page::Settings => String::new(),
    };
    let fresh = format!("{}{fresh}", fetch::failed_note(&app.fetch_failures));
    let used: usize = spans.iter().map(|span| span.content.chars().count()).sum();
    let waiting = app.routines.waiting();
    let warning = if waiting > 0 { format!("⚠{waiting} ") } else { String::new() };
    let asks = app.backlog_asks().len();
    let asking = if asks > 0 { format!("?{asks} ") } else { String::new() };
    let full = [(" 1 Work ", Page::Work), (" 2 Backlog ", Page::Backlog), (" 3 Areas ", Page::Areas), (" 4 Routines ", Page::Routines), (" , Settings ", Page::Settings)];
    let short = full.map(|(label, page)| if page == shown { (label, page) } else { (&label[..3], page) });
    let width_of = |tabs: &[(&str, Page)]| tabs.iter().map(|(label, _)| label.chars().count()).sum::<usize>() + warning.chars().count() + asking.chars().count();
    let tabs = if used + width_of(&full) <= width as usize { full } else { short };
    if used + width_of(&tabs) > width as usize {
        spans = pills(app, true);
    }
    let used: usize = spans.iter().map(|span| span.content.chars().count()).sum();
    let tabs_width = width_of(&tabs);
    let fresh = if used + fresh.chars().count() + tabs_width < width as usize { fresh } else { String::new() };
    let mut places = Vec::new();
    if used + fresh.chars().count() + tabs_width <= width as usize {
        spans.push(Span::raw(" ".repeat(width as usize - used - fresh.chars().count() - tabs_width)));
        spans.push(Span::styled(fresh, style(MUTED)));
        let mut x = width as usize - tabs_width;
        for (label, page) in tabs {
            let lit = shown == page;
            spans.push(Span::styled(label, if lit { bold(MAUVE).bg(SURFACE) } else { style(MUTED) }));
            let mut taken = label.chars().count();
            if page == Page::Backlog && !asking.is_empty() {
                spans.push(Span::styled(asking.clone(), style(YELLOW)));
                taken += asking.chars().count();
            }
            if page == Page::Routines && !warning.is_empty() {
                spans.push(Span::styled(warning.clone(), style(PEACH)));
                taken += warning.chars().count();
            }
            places.push((x as u16, taken as u16, page));
            x += taken;
        }
    }
    (Line::from(spans), places)
}

#[cfg(test)]
mod tests {
    use crate::backlog::VaultRead;
    use crate::board::test_support::*;
    use crate::config::Source;

    #[test]
    fn the_backlog_page_dates_the_vault_backlog_by_the_snapshot_its_rows_come_from() {
        let mut app = test_app(Vec::new());
        app.column = crate::board::Column::Backlog;
        let now = crate::messages::now();
        app.sources = vec![Source::Vault];
        app.backlog.updated = Some(now - 562 * 3600);
        app.backlog.vault = VaultRead::Synced(Some(now - 60));
        let (header, _) = super::header(&app, 200);
        let text: String = header.spans.iter().map(|span| span.content.as_ref()).collect();
        assert!(text.contains("backlog: vault 1 min ago") && !text.contains("562 h"), "{text}");
    }
}

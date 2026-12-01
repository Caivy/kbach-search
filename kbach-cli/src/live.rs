//! Search as you type in the terminal. Every keystroke runs a keyword-only search (no model call);
//! after a pause, or on Enter, the same query runs again with meaning results added.

use std::io::{stdout, Write};
use std::time::{Duration, Instant};

use anyhow::Result;
use crossterm::event::{self, Event, KeyCode, KeyEventKind, KeyModifiers};
use crossterm::{cursor, execute, queue, style, terminal};
use unicode_width::UnicodeWidthStr;

use kbach_core::search::{Hit, Opts, Searcher, Timing};

fn fit(s: &str, width: usize) -> String {
    let mut out = String::new();
    for c in s.chars() {
        let mut next = out.clone();
        next.push(c);
        if next.width() > width.saturating_sub(1) {
            out.push('…');
            return out;
        }
        out = next;
    }
    out
}

struct Screen {
    query: String,
    hits: Vec<Hit>,
    status: String,
}

fn draw(sc: &Screen) -> Result<()> {
    let (w, h) = terminal::size()?;
    let (w, h) = (w as usize, h as usize);
    let mut o = stdout();
    // Terminals can disagree about the display width of Khmer text.
    queue!(
        o,
        terminal::DisableLineWrap,
        cursor::MoveTo(0, 0),
        terminal::Clear(terminal::ClearType::All)
    )?;
    queue!(o, style::Print(fit(&format!("search> {}", sc.query), w)))?;
    if h > 1 {
        queue!(o, cursor::MoveTo(0, 1), style::Print(fit(&sc.status, w)))?;
    }
    let mut row = 3;
    for (i, hit) in sc.hits.iter().enumerate() {
        if row + 2 > h {
            break;
        }
        let tag = if hit.weak {
            format!("{} · weaker", hit.reason)
        } else {
            hit.reason.clone()
        };
        queue!(
            o,
            cursor::MoveTo(0, row as u16),
            style::Print(fit(&format!("{:>2}. {}  [{}]", i + 1, hit.path, tag), w))
        )?;
        queue!(
            o,
            cursor::MoveTo(0, (row + 1) as u16),
            style::Print(fit(&format!("    <{}> {}", hit.loc, hit.snippet), w))
        )?;
        row += 2;
    }
    if h > 3 && sc.hits.is_empty() && !sc.query.is_empty() {
        queue!(
            o,
            cursor::MoveTo(0, 3),
            style::Print(fit("    no results", w))
        )?;
    }
    let col = format!("search> {}", sc.query)
        .width()
        .min(w.saturating_sub(1));
    queue!(o, cursor::MoveTo(col as u16, 0), terminal::EnableLineWrap)?;
    o.flush()?;
    Ok(())
}

fn meaning_status(tm: &Timing, n: usize) -> String {
    format!(
        "meaning added · {n} results · {:.1} ms (keyword {:.1}, embed {:.1}{}, vectors {:.1})   (Esc quits)",
        tm.total_ms,
        tm.lexical_ms,
        tm.embed_ms,
        if tm.embed_cached { " cached" } else { "" },
        tm.semantic_ms
    )
}

pub fn run(mut s: Searcher, base: Opts, pause_ms: u64) -> Result<()> {
    let mut has_meaning = base.meaning && s.has_vectors();
    terminal::enable_raw_mode()?;
    execute!(stdout(), terminal::EnterAlternateScreen)?;
    let mut sc = Screen {
        query: String::new(),
        hits: vec![],
        status: format!(
            "{} files, {} vectors · type Khmer or English",
            s.n_files(),
            s.n_vectors()
        ),
    };
    if has_meaning {
        sc.status.push_str(" · loading model…");
        draw(&sc)?;
        if let Err(e) = s.load_model() {
            has_meaning = false;
            let error = e.to_string();
            sc.status = format!(
                "model unavailable, keyword only: {}",
                error.lines().next().unwrap_or_default()
            );
        } else {
            sc.status = format!(
                "{} files, {} vectors · model ready in {:.0} ms · type Khmer or English",
                s.n_files(),
                s.n_vectors(),
                s.model_ms
            );
        }
    }
    draw(&sc)?;
    let typing_hint = if has_meaning {
        "Enter or pause adds meaning; Esc quits"
    } else {
        "Esc quits"
    };
    let mut last_key = Instant::now();
    let mut meaning_for: Option<String> = None;
    let result = (|| -> Result<()> {
        loop {
            if event::poll(Duration::from_millis(30))? {
                let Event::Key(k) = event::read()? else {
                    draw(&sc)?; // resize and other events: redraw
                    continue;
                };
                if k.kind == KeyEventKind::Release {
                    continue;
                }
                let mut force = false;
                match k.code {
                    KeyCode::Esc => return Ok(()),
                    KeyCode::Char('c') | KeyCode::Char('d')
                        if k.modifiers.contains(KeyModifiers::CONTROL) =>
                    {
                        return Ok(())
                    }
                    KeyCode::Char('u') if k.modifiers.contains(KeyModifiers::CONTROL) => {
                        sc.query.clear()
                    }
                    KeyCode::Char(c) => sc.query.push(c),
                    KeyCode::Backspace => {
                        sc.query.pop();
                    }
                    KeyCode::Enter => force = true,
                    _ => continue,
                }
                last_key = Instant::now();
                if !force {
                    let (hits, tm) = s.search(
                        &sc.query,
                        Opts {
                            meaning: false,
                            ..base
                        },
                    )?;
                    sc.status = format!(
                        "typing: keyword only · {} results · {:.1} ms   ({typing_hint})",
                        hits.len(),
                        tm.total_ms
                    );
                    sc.hits = hits;
                    meaning_for = None;
                    draw(&sc)?;
                    continue;
                }
            } else if !(has_meaning
                && !sc.query.trim().is_empty()
                && meaning_for.as_deref() != Some(sc.query.as_str())
                && last_key.elapsed() >= Duration::from_millis(pause_ms))
            {
                continue;
            }
            if has_meaning && !sc.query.trim().is_empty() {
                let (hits, tm) = s.search(&sc.query, base)?;
                sc.status = meaning_status(&tm, hits.len());
                sc.hits = hits;
                meaning_for = Some(sc.query.clone());
                draw(&sc)?;
            }
        }
    })();
    execute!(stdout(), terminal::LeaveAlternateScreen)?;
    terminal::disable_raw_mode()?;
    result
}
